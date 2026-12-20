#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::assertion_density,
        tigerstyle::excessive_file_length,
        tigerstyle::function_length,
        tigerstyle::non_trait_imports,
        reason = "Pure zero-I/O domain-type code generator emitting Rust, TypeScript, Lean 4, and canonical Preserves receipts."
    )
)]

//! Pure zero-I/O code generator that turns evaluated Nickel regex contracts
//! (`kamacite.vein-nickel-contracts.v1`) into:
//! 1. `#![no_std]` + `extern crate alloc;` validated Rust newtypes (`domain_types.rs`)
//! 2. TypeScript branded types + runtime type guards (`domain_types.ts`)
//! 3. Self-contained Lean 4 equivalence certificates (`DomainTypesEquiv.lean`,
//!    zero `sorry`, zero custom `axiom`)
//! 4. A canonical Preserves + JSON receipt (`kamacite.domain-types-codegen.v1`)
//!    binding every input source envelope BLAKE3 to every generated artifact's
//!    BLAKE3 digest.
//!
//! Fails closed with structured diagnostics on unsupported regex constructs,
//! invalid or colliding type names, or failed/incomplete Nickel contract manifests.

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::identity::{Blake3Hex, IdentityDomain, WireIdentity, compute_identity};
use crate::preserves_codec::{
    PRESERVES_CANONICAL_CODEC, PreservesLimits, PreservesSchema, encode_typed_preserves,
};
use crate::vein::audit::{
    NickelContractsManifest, VEIN_LEAN_LANGUAGE, VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION,
    VeinSourceEnvelope, audit_lean_proof_source,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub const DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION: &str = "kamacite.domain-types-codegen.v1";
pub const DOMAIN_TYPES_CODEGEN_ROOT_LABEL: &str = "kamacite-domain-types-codegen-v1";

pub const DOMAIN_TYPES_RUST_FILE: &str = "domain_types.rs";
pub const DOMAIN_TYPES_TS_FILE: &str = "domain_types.ts";
pub const DOMAIN_TYPES_LEAN_FILE: &str = "DomainTypesEquiv.lean";

pub const DOMAIN_TYPES_CRATE_MANIFEST_FILE: &str = "Cargo.toml";
pub const DOMAIN_TYPES_CRATE_LIB_FILE: &str = "src/lib.rs";
pub const DOMAIN_TYPES_CRATE_TS_FILE: &str = "ts/domain_types.ts";
pub const DOMAIN_TYPES_CRATE_LEAN_FILE: &str = "lean/DomainTypesEquiv.lean";

pub const DOMAIN_TYPES_CODEGEN_NON_CLAIMS: &[&str] = &[
    "Lean 4 equivalence covers only byte-predicate and modeled validator equality for the anchored ASCII regex slice",
    "generated validators cover only the admitted anchored ASCII regex subset",
    "not Nickel evaluator correctness",
    "not downstream runtime soundness",
];

const REQUIREMENT_CODEGEN_INPUT: &str = "kamacite.vein_codegen.input";
const REQUIREMENT_CODEGEN_REGEX: &str = "kamacite.vein_codegen.regex";
const REQUIREMENT_CODEGEN_NAME: &str = "kamacite.vein_codegen.type_name";
const REQUIREMENT_CODEGEN_RECEIPT: &str = "kamacite.vein_codegen.receipt";

const MAX_QUANTIFIER_BOUND: usize = 65_535;
const MAX_CRATE_NAME_LEN: usize = 64;

/// Admitted ASCII character-class predicate inside an anchored regex.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CharClass {
    /// Sorted, merged inclusive ASCII byte ranges (e.g. `[('0','9'), ('a','f')]`).
    Ranges(Vec<(u8, u8)>),
    /// `.` matching any non-newline ASCII/UTF-8 byte (`b != b'\n' && b != b'\r'`).
    AnyNonNewline,
}

impl CharClass {
    /// Returns `true` if `byte` is accepted by this character class.
    pub fn contains_byte(&self, byte: u8) -> bool {
        match self {
            Self::AnyNonNewline => byte != b'\n' && byte != b'\r',
            Self::Ranges(ranges) => ranges
                .iter()
                .any(|&(start, end)| byte >= start && byte <= end),
        }
    }
}

/// Admitted repetition quantifier on a character class.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Quantifier {
    /// Exact repetition `{N}` (`len >= 1`).
    Exact(usize),
    /// Bounded range `{min,max}` (`min < max`, `max >= 1`).
    Range { min: usize, max: usize },
    /// Minimum repetition `{min,}` (`min >= 1`) or `+` (`min == 1`).
    AtLeast(usize),
    /// Zero or more `*`.
    ZeroOrMore,
}

impl Quantifier {
    pub const fn is_fixed_len(&self) -> bool {
        matches!(self, Self::Exact(_))
    }

    pub const fn min_len(&self) -> usize {
        match self {
            Self::Exact(len) => *len,
            Self::Range { min, .. } | Self::AtLeast(min) => *min,
            Self::ZeroOrMore => 0,
        }
    }

    pub const fn matches_len(&self, len: usize) -> bool {
        match self {
            Self::Exact(expected) => len == *expected,
            Self::Range { min, max } => len >= *min && len <= *max,
            Self::AtLeast(min) => len >= *min,
            Self::ZeroOrMore => true,
        }
    }
}

/// One deterministic segment in an anchored ASCII regex sequence.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RegexSegment {
    /// Non-empty exact ASCII literal bytes (e.g. `b3:`, `/`).
    Literal(String),
    /// Quantified ASCII character class (e.g. `[a-z]`, `[0-9a-f]{64}`, `[a-z0-9_-]{1,63}`).
    CharClass {
        class: CharClass,
        quantifier: Quantifier,
    },
    /// Delimited repeating char-class segments:
    /// `<class><elem_quantifier>(<delimiter><class><elem_quantifier>)*` (or `+`),
    /// where `delimiter` is disjoint from `class` and `elem_quantifier.min_len() >= 1`.
    DelimitedRepeat {
        class: CharClass,
        elem_quantifier: Quantifier,
        delimiter: u8,
        min_groups: usize,
    },
}

/// Parsed, canonicalized anchored ASCII regex specification.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AnchoredRegexSpec {
    pub raw_pattern: String,
    pub segments: Vec<RegexSegment>,
}

impl AnchoredRegexSpec {
    /// Pure reference evaluator for this parsed anchored ASCII regex spec.
    pub fn matches(&self, input: &str) -> bool {
        let mut rest = input.as_bytes();
        let last_idx = self.segments.len().saturating_sub(1);
        for (idx, segment) in self.segments.iter().enumerate() {
            let is_last = idx == last_idx;
            match segment {
                RegexSegment::Literal(lit) => {
                    let Some(next) = rest.strip_prefix(lit.as_bytes()) else {
                        return false;
                    };
                    rest = next;
                }
                RegexSegment::CharClass { class, quantifier } => match quantifier {
                    Quantifier::Exact(len) => {
                        if is_last {
                            return rest.len() == *len
                                && rest.iter().all(|&b| class.contains_byte(b));
                        }
                        if rest.len() < *len {
                            return false;
                        }
                        let (seg, next) = rest.split_at(*len);
                        if !seg.iter().all(|&b| class.contains_byte(b)) {
                            return false;
                        }
                        rest = next;
                    }
                    _ => {
                        if is_last {
                            return quantifier.matches_len(rest.len())
                                && rest.iter().all(|&b| class.contains_byte(b));
                        }
                        let seg_len = rest.iter().take_while(|&&b| class.contains_byte(b)).count();
                        if !quantifier.matches_len(seg_len) {
                            return false;
                        }
                        rest = &rest[seg_len..];
                    }
                },
                RegexSegment::DelimitedRepeat {
                    class,
                    elem_quantifier,
                    delimiter,
                    min_groups,
                } => {
                    let (seg, next) = if is_last {
                        (rest, &[][..])
                    } else {
                        let seg_len = rest
                            .iter()
                            .take_while(|&&b| b == *delimiter || class.contains_byte(b))
                            .count();
                        rest.split_at(seg_len)
                    };
                    if seg.is_empty() {
                        return false;
                    }
                    let mut groups = 0usize;
                    for part in seg.split(|&b| b == *delimiter) {
                        if !elem_quantifier.matches_len(part.len())
                            || !part.iter().all(|&b| class.contains_byte(b))
                        {
                            return false;
                        }
                        groups += 1;
                    }
                    if groups < *min_groups {
                        return false;
                    }
                    rest = next;
                }
            }
        }
        rest.is_empty()
    }
}

/// Options controlling `generate_domain_types_with_options`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DomainTypesCodegenOptions {
    /// When `Some(crate_name)`, emits a workspace-ready `#![no_std]` Cargo crate
    /// (`Cargo.toml`, `src/lib.rs`, `ts/domain_types.ts`, `lean/DomainTypesEquiv.lean`).
    pub emit_crate: Option<String>,
}

/// Deterministic record of a single generated domain type in the receipt.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename = "kamacite-domain-type-contract-v1")]
pub struct GeneratedDomainTypeSpec {
    pub type_name: String,
    pub binding_name: String,
    pub source_path: String,
    pub pattern: String,
}

/// Deterministic digest binding for one generated artifact file.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename = "kamacite-domain-types-artifact-v1")]
pub struct GeneratedArtifactDigest {
    pub filename: String,
    pub language: String,
    pub blake3: Blake3Hex,
    pub target_identity: WireIdentity,
    pub byte_len: u64,
}

/// Canonical Preserves-bound receipt for a domain-types codegen run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DomainTypesCodegenReceipt {
    pub schema_version: String,
    pub canonical_codec: String,
    pub evaluator_id: String,
    pub manifest_identity: WireIdentity,
    pub source_envelopes: Vec<VeinSourceEnvelope>,
    pub contracts: Vec<GeneratedDomainTypeSpec>,
    pub artifacts: Vec<GeneratedArtifactDigest>,
    pub receipt_identity: WireIdentity,
    /// Canonical packed Preserves receipt bytes; `receipt_identity` hashes them.
    pub preserves_bytes: Vec<u8>,
    pub non_claims: Vec<String>,
}

/// Complete pure output of `generate_domain_types` / `generate_domain_types_with_options`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DomainTypesCodegenOutput {
    pub cargo_toml: Option<String>,
    pub rust_source: String,
    pub ts_source: String,
    pub lean_source: String,
    pub receipt: DomainTypesCodegenReceipt,
}

#[derive(Serialize)]
#[serde(rename = "kamacite-domain-types-codegen-v1")]
struct DomainTypesCodegenReceiptBody<'a> {
    schema_version: &'a str,
    evaluator_id: &'a str,
    manifest_identity: &'a WireIdentity,
    source_envelopes: &'a [VeinSourceEnvelope],
    contracts: &'a [GeneratedDomainTypeSpec],
    artifacts: &'a [GeneratedArtifactDigest],
    non_claims: &'a [String],
}

#[derive(Clone, Debug)]
struct ResolvedContract {
    type_name: String,
    binding_name: String,
    source_path: String,
    spec: AnchoredRegexSpec,
}

/// Parses an anchored ASCII regex pattern into an admitted deterministic
/// multi-segment [`AnchoredRegexSpec`].
///
/// Admits finite deterministic sequences of ASCII literals, quantified ASCII
/// character classes, and delimited repeating char-class groups
/// (`<class><quant>(<delim><class><quant>)*` or `+` with `<delim>` disjoint
/// from `<class>`).
///
/// Fails closed with a descriptive [`Diagnostic`] on unanchored patterns,
/// non-ASCII bytes, alternation, arbitrary groups, lookaround, backreferences,
/// negated classes, lazy quantifiers, or overlapping variable-length segments
/// without a disjoint literal separator.
pub fn parse_anchored_ascii_regex(
    binding_name: &str,
    pattern: &str,
) -> Result<AnchoredRegexSpec, Diagnostic> {
    let regex_err = |message: String| {
        Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_CODEGEN_REGEX,
            "vein.codegen.regex",
            message,
        )
        .with_detail("binding", binding_name.to_string())
        .with_detail("pattern", pattern.to_string())
    };

    if !pattern.is_ascii() {
        return Err(regex_err(
            "domain-type codegen only admits ASCII regex patterns".to_string(),
        ));
    }
    let Some(without_start) = pattern.strip_prefix('^') else {
        return Err(regex_err(
            "domain-type regex must be start-anchored with `^`".to_string(),
        ));
    };
    let Some(inner) = without_start.strip_suffix('$') else {
        return Err(regex_err(
            "domain-type regex must be end-anchored with `$`".to_string(),
        ));
    };
    if inner.is_empty() {
        return Err(regex_err(
            "domain-type regex body between `^` and `$` must not be empty".to_string(),
        ));
    }

    let bytes = inner.as_bytes();
    let mut index = 0usize;
    let mut segments: Vec<RegexSegment> = Vec::new();

    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'^' | b'$' | b'|' | b')' => {
                return Err(regex_err(format!(
                    "unsupported regex construct `{}` in domain-type pattern",
                    char::from(byte)
                )));
            }
            b'(' => {
                let (delimited, after_group) =
                    parse_delimited_repeat_group(bytes, index, &mut segments, &regex_err)?;
                segments.push(delimited);
                index = after_group;
            }
            b'[' | b'.' => {
                let (class, after_atom) = if byte == b'.' {
                    (CharClass::AnyNonNewline, index + 1)
                } else {
                    parse_char_class(bytes, index, &regex_err)?
                };
                let (quantifier, after_quant) = parse_quantifier(bytes, after_atom, &regex_err)?;
                segments.push(RegexSegment::CharClass { class, quantifier });
                index = after_quant;
            }
            b'\\' => {
                let Some(&escaped) = bytes.get(index + 1) else {
                    return Err(regex_err(
                        "dangling backslash escape in regex pattern".to_string(),
                    ));
                };
                if !is_admitted_literal_escape(escaped) {
                    return Err(regex_err(format!(
                        "unsupported regex escape `\\{}` in domain-type pattern",
                        char::from(escaped)
                    )));
                }
                if is_quantifier_start(bytes.get(index + 2).copied()) {
                    return Err(regex_err(
                        "quantified literal escapes are not supported; wrap in a character class"
                            .to_string(),
                    ));
                }
                push_literal_byte(&mut segments, escaped);
                index += 2;
            }
            b'*' | b'+' | b'?' | b'{' | b'}' => {
                return Err(regex_err(format!(
                    "unexpected quantifier token `{}` without preceding character class",
                    char::from(byte)
                )));
            }
            literal => {
                if is_quantifier_start(bytes.get(index + 1).copied()) {
                    return Err(regex_err(format!(
                        "quantified bare literal `{}` is not supported; use a character class `[...]`",
                        char::from(literal)
                    )));
                }
                push_literal_byte(&mut segments, literal);
                index += 1;
            }
        }
    }

    validate_segment_determinism(&segments, &regex_err)?;

    Ok(AnchoredRegexSpec {
        raw_pattern: pattern.to_string(),
        segments,
    })
}

fn push_literal_byte(segments: &mut Vec<RegexSegment>, byte: u8) {
    if let Some(RegexSegment::Literal(existing)) = segments.last_mut() {
        existing.push(char::from(byte));
    } else {
        segments.push(RegexSegment::Literal(char::from(byte).to_string()));
    }
}

fn parse_delimited_repeat_group(
    bytes: &[u8],
    open_idx: usize,
    segments: &mut Vec<RegexSegment>,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(RegexSegment, usize), Diagnostic> {
    let mut index = open_idx + 1;
    let Some(&first) = bytes.get(index) else {
        return Err(regex_err(
            "unterminated parenthesized group `(`".to_string(),
        ));
    };
    if first == b'?' {
        return Err(regex_err(
            "lookaround or non-capturing group `(?...)` is not supported in domain-type pattern"
                .to_string(),
        ));
    }
    let delimiter = match first {
        b'\\' => {
            let Some(&escaped) = bytes.get(index + 1) else {
                return Err(regex_err(
                    "dangling backslash inside parenthesized group".to_string(),
                ));
            };
            if !is_admitted_literal_escape(escaped) {
                return Err(regex_err(format!(
                    "unsupported escape `\\{}` inside delimited group",
                    char::from(escaped)
                )));
            }
            index += 2;
            escaped
        }
        b'^' | b'$' | b'|' | b'(' | b')' | b'[' | b']' | b'.' | b'*' | b'+' | b'?' | b'{'
        | b'}' => {
            return Err(regex_err(
                "parenthesized group is only supported for delimited repeating segments `(<delim><class><quant>)*`"
                    .to_string(),
            ));
        }
        lit => {
            index += 1;
            lit
        }
    };

    let Some(&class_start) = bytes.get(index) else {
        return Err(regex_err(
            "unterminated delimited repeating group".to_string(),
        ));
    };
    let (group_class, after_atom) = match class_start {
        b'[' => parse_char_class(bytes, index, regex_err)?,
        b'.' => (CharClass::AnyNonNewline, index + 1),
        _ => {
            return Err(regex_err(
                "delimited repeating group must contain a single literal delimiter followed by a character class"
                    .to_string(),
            ));
        }
    };
    let (group_quant, after_quant) = parse_quantifier(bytes, after_atom, regex_err)?;
    if bytes.get(after_quant) != Some(&b')') {
        return Err(regex_err(
            "unsupported parenthesized group; expected `)` after delimited character class"
                .to_string(),
        ));
    }
    let after_close = after_quant + 1;
    let extra_min = match bytes.get(after_close).copied() {
        Some(b'*') => {
            reject_lazy_modifier(bytes, after_close + 1, regex_err)?;
            0usize
        }
        Some(b'+') => {
            reject_lazy_modifier(bytes, after_close + 1, regex_err)?;
            1usize
        }
        _ => {
            return Err(regex_err(
                "delimited repeating group must be quantified with `*` or `+`".to_string(),
            ));
        }
    };

    if group_quant.min_len() == 0 {
        return Err(regex_err(
            "delimited repeating group element must have minimum length >= 1".to_string(),
        ));
    }
    if group_class.contains_byte(delimiter) {
        return Err(regex_err(format!(
            "delimited repeating group delimiter `{}` must be disjoint from the element character class",
            char::from(delimiter)
        )));
    }

    let matches_prev = matches!(
        segments.last(),
        Some(RegexSegment::CharClass { class, quantifier })
            if class == &group_class && quantifier == &group_quant
    );
    if !matches_prev {
        return Err(regex_err(
            "delimited repeating group must immediately follow an identical character-class segment"
                .to_string(),
        ));
    }
    segments.pop();

    Ok((
        RegexSegment::DelimitedRepeat {
            class: group_class,
            elem_quantifier: group_quant,
            delimiter,
            min_groups: 1 + extra_min,
        },
        after_close + 1,
    ))
}

fn validate_segment_determinism(
    segments: &[RegexSegment],
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(), Diagnostic> {
    for pair in segments.windows(2) {
        let [current, next] = pair else {
            continue;
        };
        match current {
            RegexSegment::Literal(_) => {}
            RegexSegment::CharClass { quantifier, .. } if quantifier.is_fixed_len() => {}
            RegexSegment::CharClass { class, .. } => match next {
                RegexSegment::Literal(lit) => {
                    let Some(&first_byte) = lit.as_bytes().first() else {
                        return Err(regex_err(
                            "empty literal separator after variable-length segment".to_string(),
                        ));
                    };
                    if class.contains_byte(first_byte) {
                        return Err(regex_err(format!(
                            "literal separator starting with `{}` overlaps preceding variable-length character class",
                            char::from(first_byte)
                        )));
                    }
                }
                _ => {
                    return Err(regex_err(
                        "adjacent variable-length regex segments require a disjoint literal separator"
                            .to_string(),
                    ));
                }
            },
            RegexSegment::DelimitedRepeat {
                class, delimiter, ..
            } => match next {
                RegexSegment::Literal(lit) => {
                    let Some(&first_byte) = lit.as_bytes().first() else {
                        return Err(regex_err(
                            "empty literal separator after delimited repeating segment".to_string(),
                        ));
                    };
                    if class.contains_byte(first_byte) || first_byte == *delimiter {
                        return Err(regex_err(format!(
                            "literal separator starting with `{}` overlaps preceding delimited repeating segment",
                            char::from(first_byte)
                        )));
                    }
                }
                _ => {
                    return Err(regex_err(
                        "delimited repeating segment must be at end of pattern or followed by a disjoint literal separator"
                            .to_string(),
                    ));
                }
            },
        }
    }
    Ok(())
}

fn parse_char_class(
    bytes: &[u8],
    open_idx: usize,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(CharClass, usize), Diagnostic> {
    let mut index = open_idx + 1;
    if bytes.get(index) == Some(&b'^') {
        return Err(regex_err(
            "negated character classes `[^...]` are not supported in domain-type codegen"
                .to_string(),
        ));
    }
    let mut ranges: Vec<(u8, u8)> = Vec::new();
    let mut closed = false;

    while index < bytes.len() {
        if bytes[index] == b']' && !ranges.is_empty() {
            closed = true;
            index += 1;
            break;
        }
        let (start_byte, next_idx) = parse_class_atom(bytes, index, regex_err)?;
        if bytes.get(next_idx) == Some(&b'-') && bytes.get(next_idx + 1).is_some_and(|&b| b != b']')
        {
            let (end_byte, after_end) = parse_class_atom(bytes, next_idx + 1, regex_err)?;
            if start_byte > end_byte {
                return Err(regex_err(format!(
                    "invalid descending character range `{}-{}`",
                    char::from(start_byte),
                    char::from(end_byte)
                )));
            }
            ranges.push((start_byte, end_byte));
            index = after_end;
        } else {
            ranges.push((start_byte, start_byte));
            index = next_idx;
        }
    }

    if !closed || ranges.is_empty() {
        return Err(regex_err(
            "unterminated or empty character class `[...]`".to_string(),
        ));
    }

    Ok((CharClass::Ranges(normalize_byte_ranges(ranges)), index))
}

fn parse_class_atom(
    bytes: &[u8],
    index: usize,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(u8, usize), Diagnostic> {
    let Some(&byte) = bytes.get(index) else {
        return Err(regex_err("unexpected end of character class".to_string()));
    };
    if byte == b'\\' {
        let Some(&escaped) = bytes.get(index + 1) else {
            return Err(regex_err(
                "dangling backslash inside character class".to_string(),
            ));
        };
        if !is_admitted_literal_escape(escaped) {
            return Err(regex_err(format!(
                "unsupported character-class escape `\\{}`",
                char::from(escaped)
            )));
        }
        return Ok((escaped, index + 2));
    }
    if byte == b'[' {
        return Err(regex_err(
            "nested character classes are not supported".to_string(),
        ));
    }
    Ok((byte, index + 1))
}

fn parse_quantifier(
    bytes: &[u8],
    index: usize,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(Quantifier, usize), Diagnostic> {
    match bytes.get(index).copied() {
        Some(b'+') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((Quantifier::AtLeast(1), index + 1))
        }
        Some(b'*') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((Quantifier::ZeroOrMore, index + 1))
        }
        Some(b'?') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((Quantifier::Range { min: 0, max: 1 }, index + 1))
        }
        Some(b'{') => {
            let Some(close_rel) = bytes[index + 1..].iter().position(|&b| b == b'}') else {
                return Err(regex_err("unterminated `{...}` quantifier".to_string()));
            };
            let close_idx = index + 1 + close_rel;
            let content = std::str::from_utf8(&bytes[index + 1..close_idx])
                .map_err(|_| regex_err("non-UTF-8 quantifier".to_string()))?;
            reject_lazy_modifier(bytes, close_idx + 1, regex_err)?;
            let quantifier = if let Some((min_str, max_str)) = content.split_once(',') {
                let min = parse_quantifier_number(min_str, regex_err)?;
                if max_str.is_empty() {
                    if min == 0 {
                        Quantifier::ZeroOrMore
                    } else {
                        Quantifier::AtLeast(min)
                    }
                } else {
                    let max = parse_quantifier_number(max_str, regex_err)?;
                    if max == 0 || min > max {
                        return Err(regex_err(format!(
                            "invalid quantifier bounds `{{{content}}}`"
                        )));
                    }
                    if min == max {
                        Quantifier::Exact(min)
                    } else {
                        Quantifier::Range { min, max }
                    }
                }
            } else {
                let len = parse_quantifier_number(content, regex_err)?;
                if len == 0 {
                    return Err(regex_err(
                        "exact quantifier `{0}` is not supported".to_string(),
                    ));
                }
                Quantifier::Exact(len)
            };
            Ok((quantifier, close_idx + 1))
        }
        _ => Ok((Quantifier::Exact(1), index)),
    }
}

fn reject_lazy_modifier(
    bytes: &[u8],
    next_index: usize,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(), Diagnostic> {
    if bytes.get(next_index) == Some(&b'?') {
        return Err(regex_err(
            "non-greedy/lazy quantifier modifiers are not supported".to_string(),
        ));
    }
    Ok(())
}

fn parse_quantifier_number(
    raw: &str,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<usize, Diagnostic> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(regex_err(format!("invalid quantifier bound `{raw}`")));
    }
    let parsed = raw
        .parse::<usize>()
        .map_err(|_| regex_err(format!("quantifier bound overflow `{raw}`")))?;
    if parsed > MAX_QUANTIFIER_BOUND {
        return Err(regex_err(format!(
            "quantifier bound `{parsed}` exceeds maximum admitted bound {MAX_QUANTIFIER_BOUND}"
        )));
    }
    Ok(parsed)
}

const fn is_admitted_literal_escape(byte: u8) -> bool {
    matches!(
        byte,
        b'-' | b'_' | b'.' | b'/' | b':' | b'\\' | b'+' | b'*' | b'?' | b'[' | b']'
    )
}

const fn is_quantifier_start(byte: Option<u8>) -> bool {
    matches!(byte, Some(b'+' | b'*' | b'?' | b'{'))
}

fn normalize_byte_ranges(mut ranges: Vec<(u8, u8)>) -> Vec<(u8, u8)> {
    ranges.sort_unstable();
    let mut merged: Vec<(u8, u8)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut()
            && start <= last.1.saturating_add(1)
        {
            if end > last.1 {
                last.1 = end;
            }
            continue;
        }
        merged.push((start, end));
    }
    merged
}

/// Generates `domain_types.rs`, `domain_types.ts`, `DomainTypesEquiv.lean`, and
/// a canonical Preserves receipt (`kamacite.domain-types-codegen.v1`) from an
/// evaluated [`NickelContractsManifest`].
pub fn generate_domain_types(
    manifest: &NickelContractsManifest,
) -> Result<DomainTypesCodegenOutput, Vec<Diagnostic>> {
    generate_domain_types_with_options(manifest, &DomainTypesCodegenOptions::default())
}

/// Generates domain-type artifacts with explicit [`DomainTypesCodegenOptions`],
/// supporting either standalone module emission or workspace-ready `#![no_std]`
/// Cargo crate emission (`options.emit_crate = Some(crate_name)`).
pub fn generate_domain_types_with_options(
    manifest: &NickelContractsManifest,
    options: &DomainTypesCodegenOptions,
) -> Result<DomainTypesCodegenOutput, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    if manifest.schema_version != VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.manifest.schema_version",
            "domain-type codegen requires kamacite.vein-nickel-contracts.v1 manifest",
        ));
    }
    if !manifest.passed {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingInput,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.manifest.passed",
            "cannot generate domain types from a failed Nickel contracts manifest",
        ));
    }
    if manifest.files.is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingInput,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.manifest.files",
            "Nickel contracts manifest contains no evaluated contract files",
        ));
    }
    let validated_crate_name = match options.emit_crate.as_deref() {
        Some(raw_name) => match validate_crate_name(raw_name) {
            Ok(name) => Some(name),
            Err(diag) => {
                diagnostics.push(diag);
                None
            }
        },
        None => None,
    };
    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }

    let resolved = resolve_contracts(manifest)?;
    let include_serde = validated_crate_name.is_some();
    let cargo_toml = validated_crate_name.as_deref().map(render_cargo_toml);
    let rust_source = render_rust_module(&resolved, include_serde);
    let ts_source = render_typescript_module(&resolved);
    let lean_source = render_lean_certificate(&resolved);

    let lean_audit = audit_lean_proof_source(&lean_source);
    if lean_audit.sorry_count != 0 || lean_audit.custom_axiom_count != 0 {
        return Err(vec![Diagnostic::new(
            DiagnosticCode::MalformedProjectionOutput,
            REQUIREMENT_CODEGEN_RECEIPT,
            "vein.codegen.lean_soundness",
            "generated Lean 4 certificate failed zero-sorry/zero-axiom self-audit",
        )]);
    }

    let mut source_envelopes: Vec<VeinSourceEnvelope> = manifest
        .files
        .iter()
        .map(|file| file.source_envelope.clone())
        .collect();
    source_envelopes.sort();

    let contracts: Vec<GeneratedDomainTypeSpec> = resolved
        .iter()
        .map(|contract| GeneratedDomainTypeSpec {
            type_name: contract.type_name.clone(),
            binding_name: contract.binding_name.clone(),
            source_path: contract.source_path.clone(),
            pattern: contract.spec.raw_pattern.clone(),
        })
        .collect();

    let mut artifacts = if let Some(cargo_toml_src) = cargo_toml.as_deref() {
        vec![
            build_artifact_digest(
                DOMAIN_TYPES_CRATE_MANIFEST_FILE,
                "toml",
                cargo_toml_src.as_bytes(),
            )?,
            build_artifact_digest(DOMAIN_TYPES_CRATE_LIB_FILE, "rust", rust_source.as_bytes())?,
            build_artifact_digest(
                DOMAIN_TYPES_CRATE_TS_FILE,
                "typescript",
                ts_source.as_bytes(),
            )?,
            build_artifact_digest(
                DOMAIN_TYPES_CRATE_LEAN_FILE,
                VEIN_LEAN_LANGUAGE,
                lean_source.as_bytes(),
            )?,
        ]
    } else {
        vec![
            build_artifact_digest(DOMAIN_TYPES_RUST_FILE, "rust", rust_source.as_bytes())?,
            build_artifact_digest(DOMAIN_TYPES_TS_FILE, "typescript", ts_source.as_bytes())?,
            build_artifact_digest(
                DOMAIN_TYPES_LEAN_FILE,
                VEIN_LEAN_LANGUAGE,
                lean_source.as_bytes(),
            )?,
        ]
    };
    artifacts.sort();

    let non_claims: Vec<String> = DOMAIN_TYPES_CODEGEN_NON_CLAIMS
        .iter()
        .map(|claim| (*claim).to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let body = DomainTypesCodegenReceiptBody {
        schema_version: DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION,
        evaluator_id: &manifest.evaluator_id,
        manifest_identity: &manifest.manifest_identity,
        source_envelopes: &source_envelopes,
        contracts: &contracts,
        artifacts: &artifacts,
        non_claims: &non_claims,
    };

    let preserves_bytes = encode_typed_preserves(
        &body,
        PreservesSchema {
            schema_version: DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION,
            root_label: DOMAIN_TYPES_CODEGEN_ROOT_LABEL,
        },
        PreservesLimits::default(),
    )
    .map(|artifact| artifact.packed_bytes)
    .map_err(|error| {
        vec![Diagnostic::new(
            DiagnosticCode::MalformedProjectionOutput,
            REQUIREMENT_CODEGEN_RECEIPT,
            DOMAIN_TYPES_CODEGEN_ROOT_LABEL,
            format!("domain-types codegen Preserves encoding failed: {error}"),
        )]
    })?;

    let receipt_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    let receipt = DomainTypesCodegenReceipt {
        schema_version: DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION.to_string(),
        canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
        evaluator_id: manifest.evaluator_id.clone(),
        manifest_identity: manifest.manifest_identity.clone(),
        source_envelopes,
        contracts,
        artifacts,
        receipt_identity,
        preserves_bytes,
        non_claims,
    };

    Ok(DomainTypesCodegenOutput {
        cargo_toml,
        rust_source,
        ts_source,
        lean_source,
        receipt,
    })
}

fn validate_crate_name(raw_name: &str) -> Result<String, Diagnostic> {
    let err = |message: &str| {
        Diagnostic::new(
            DiagnosticCode::NonCanonicalInput,
            REQUIREMENT_CODEGEN_NAME,
            "vein.codegen.crate_name",
            message,
        )
        .with_detail("crate_name", raw_name.to_string())
    };
    if raw_name.is_empty() || raw_name.len() > MAX_CRATE_NAME_LEN || !raw_name.is_ascii() {
        return Err(err(
            "crate name must be a non-empty ASCII identifier of at most 64 bytes",
        ));
    }
    let bytes = raw_name.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err(err("crate name must start with an ASCII lowercase letter"));
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(err(
            "crate name may only contain ASCII lowercase letters, digits, `-`, or `_`",
        ));
    }
    Ok(raw_name.to_string())
}

fn render_cargo_toml(crate_name: &str) -> String {
    let mut out = String::new();
    out.push_str("# Generated by kamacite-validate generate-domain-types\n");
    out.push_str("# (kamacite.domain-types-codegen.v1). Do not edit by hand.\n\n");
    out.push_str("[package]\n");
    let _ = writeln!(out, "name = \"{crate_name}\"");
    out.push_str("version = \"0.1.0\"\n");
    out.push_str("edition = \"2024\"\n");
    out.push_str("publish = false\n\n");
    out.push_str("[features]\n");
    out.push_str("default = []\n");
    out.push_str("serde = [\"dep:serde\"]\n\n");
    out.push_str("[dependencies]\n");
    out.push_str(
        "serde = { version = \"1\", default-features = false, features = [\"alloc\"], optional = true }\n",
    );
    out
}

fn resolve_contracts(
    manifest: &NickelContractsManifest,
) -> Result<Vec<ResolvedContract>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut by_type_name: BTreeMap<String, ResolvedContract> = BTreeMap::new();

    for file in &manifest.files {
        if let Some(error) = file.error.as_deref() {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingInput,
                    REQUIREMENT_CODEGEN_INPUT,
                    "vein.codegen.manifest.file_error",
                    format!("Nickel contract file evaluation failed: {error}"),
                )
                .with_detail("path", file.source_envelope.path.clone()),
            );
            continue;
        }
        for binding in &file.bindings {
            if binding.regex_patterns.is_empty() {
                continue;
            }
            if binding.regex_patterns.len() > 1 {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::AmbiguousClaim,
                        REQUIREMENT_CODEGEN_REGEX,
                        "vein.codegen.binding.regex_patterns",
                        "domain-type binding declares multiple regex patterns; expected exactly one",
                    )
                    .with_detail("binding", binding.name.clone())
                    .with_detail("path", file.source_envelope.path.clone()),
                );
                continue;
            }
            let Some(pattern) = binding.regex_patterns.first() else {
                continue;
            };
            let type_name = match normalize_type_name(&binding.name) {
                Ok(name) => name,
                Err(diagnostic) => {
                    diagnostics.push(diagnostic);
                    continue;
                }
            };
            let spec = match parse_anchored_ascii_regex(&binding.name, pattern) {
                Ok(spec) => spec,
                Err(diagnostic) => {
                    diagnostics.push(diagnostic);
                    continue;
                }
            };
            if let Some(existing) = by_type_name.get(&type_name) {
                if existing.spec.raw_pattern != spec.raw_pattern {
                    diagnostics.push(
                        Diagnostic::new(
                            DiagnosticCode::DuplicateArtifactIdentity,
                            REQUIREMENT_CODEGEN_NAME,
                            "vein.codegen.type_name",
                            "conflicting domain-type definitions for the same normalized type name",
                        )
                        .with_detail("type_name", type_name)
                        .with_detail("first_pattern", existing.spec.raw_pattern.clone())
                        .with_detail("second_pattern", spec.raw_pattern),
                    );
                }
                continue;
            }
            by_type_name.insert(
                type_name.clone(),
                ResolvedContract {
                    type_name,
                    binding_name: binding.name.clone(),
                    source_path: file.source_envelope.path.clone(),
                    spec,
                },
            );
        }
    }

    if diagnostics.is_empty() && by_type_name.is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingInput,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.contracts",
            "no regex-backed domain-type contracts found in Nickel manifest",
        ));
    }

    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }

    Ok(by_type_name.into_values().collect())
}

fn normalize_type_name(binding_name: &str) -> Result<String, Diagnostic> {
    let err = |message: &str| {
        Diagnostic::new(
            DiagnosticCode::NonCanonicalInput,
            REQUIREMENT_CODEGEN_NAME,
            "vein.codegen.type_name",
            message,
        )
        .with_detail("binding", binding_name.to_string())
    };
    if binding_name.is_empty() || !binding_name.is_ascii() {
        return Err(err("binding name must be a non-empty ASCII identifier"));
    }
    let mut result = String::with_capacity(binding_name.len());
    let mut capitalize_next = true;
    for byte in binding_name.bytes() {
        if byte == b'_' || byte == b'-' {
            capitalize_next = true;
            continue;
        }
        if !byte.is_ascii_alphanumeric() {
            return Err(err(
                "binding name contains unsupported non-identifier characters",
            ));
        }
        let ch = char::from(byte);
        if capitalize_next {
            result.push(ch.to_ascii_uppercase());
            capitalize_next = false;
        } else {
            result.push(ch);
        }
    }
    if result.is_empty()
        || !result
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
    {
        return Err(err(
            "normalized domain type name must start with an ASCII letter",
        ));
    }
    if is_reserved_type_name(&result) {
        return Err(err(
            "normalized domain type name collides with a reserved identifier",
        ));
    }
    Ok(result)
}

fn is_reserved_type_name(name: &str) -> bool {
    matches!(
        name,
        "DomainTypeError"
            | "String"
            | "Result"
            | "Option"
            | "Self"
            | "Error"
            | "Object"
            | "Number"
            | "Boolean"
            | "Nat"
            | "Bool"
            | "List"
            | "UInt8"
    )
}

fn build_artifact_digest(
    filename: &str,
    language: &str,
    bytes: &[u8],
) -> Result<GeneratedArtifactDigest, Vec<Diagnostic>> {
    let byte_len = u64::try_from(bytes.len()).map_err(|error| {
        vec![Diagnostic::new(
            DiagnosticCode::MalformedProjectionOutput,
            REQUIREMENT_CODEGEN_RECEIPT,
            "vein.codegen.artifact.byte_len",
            format!("artifact byte length overflow for {filename}: {error}"),
        )]
    })?;
    Ok(GeneratedArtifactDigest {
        filename: filename.to_string(),
        language: language.to_string(),
        blake3: Blake3Hex::from_bytes(bytes),
        target_identity: compute_identity(IdentityDomain::TargetArtifact, bytes),
        byte_len,
    })
}

fn sort_dedup_diagnostics(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

// ---------------------------------------------------------------------------
// 1. Rust `#![no_std]` + `extern crate alloc;` code generator
// ---------------------------------------------------------------------------

fn render_rust_module(contracts: &[ResolvedContract], include_serde: bool) -> String {
    let mut out = String::new();
    out.push_str("#![no_std]\n");
    out.push_str("#![forbid(unsafe_code)]\n\n");
    out.push_str("//! Generated by `kamacite-validate generate-domain-types`\n");
    out.push_str("//! (`kamacite.domain-types-codegen.v1`). Do not edit by hand.\n\n");
    out.push_str("extern crate alloc;\n\n");
    out.push_str("use alloc::string::String;\n");
    out.push_str("use core::fmt;\n");
    out.push_str("use core::ops::Deref;\n\n");
    out.push_str("/// Error returned when a candidate string violates a domain-type contract.\n");
    out.push_str("#[derive(Clone, Debug, Eq, PartialEq)]\n");
    out.push_str("pub struct DomainTypeError {\n");
    out.push_str("    pub type_name: &'static str,\n");
    out.push_str("    pub pattern: &'static str,\n");
    out.push_str("}\n\n");
    out.push_str("impl fmt::Display for DomainTypeError {\n");
    out.push_str("    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n");
    out.push_str("        write!(\n");
    out.push_str("            f,\n");
    out.push_str("            \"invalid {}: input does not match contract pattern `{}`\",\n");
    out.push_str("            self.type_name, self.pattern\n");
    out.push_str("        )\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");
    out.push_str("impl core::error::Error for DomainTypeError {}\n");

    for contract in contracts {
        render_rust_newtype(&mut out, contract, include_serde);
    }
    out
}

fn segment_byte_fn_name(spec: &AnchoredRegexSpec, seg_idx: usize) -> String {
    let class_count = spec
        .segments
        .iter()
        .filter(|seg| segment_char_class(seg).is_some())
        .count();
    if class_count <= 1 {
        "is_valid_byte".to_string()
    } else {
        format!("is_valid_seg_{seg_idx}_byte")
    }
}

fn render_rust_newtype(out: &mut String, contract: &ResolvedContract, include_serde: bool) {
    let name = &contract.type_name;
    let pattern_lit = escape_rust_string(&contract.spec.raw_pattern);

    let _ = write!(
        out,
        "\n/// Validated domain newtype for Nickel contract `{}` (`{}`).\n",
        contract.binding_name, contract.spec.raw_pattern
    );
    out.push_str("#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]\n");
    let _ = writeln!(out, "pub struct {name}(String);\n");
    let _ = writeln!(out, "impl {name} {{");
    let _ = writeln!(out, "    pub const PATTERN: &'static str = {pattern_lit};");

    for (seg_idx, segment) in contract.spec.segments.iter().enumerate() {
        if let Some(class) = segment_char_class(segment) {
            let fn_name = segment_byte_fn_name(&contract.spec, seg_idx);
            out.push_str("\n    #[inline]\n");
            let _ = writeln!(out, "    pub const fn {fn_name}(b: u8) -> bool {{");
            let _ = writeln!(out, "        {}", render_rust_char_class_expr(class));
            out.push_str("    }\n");
        }
    }

    out.push_str("\n    pub fn is_valid(s: &str) -> bool {\n");
    render_rust_is_valid_body(out, &contract.spec);
    out.push_str("    }\n\n");

    out.push_str("    pub fn new(s: impl Into<String>) -> Result<Self, DomainTypeError> {\n");
    out.push_str("        let value = s.into();\n");
    out.push_str("        if Self::is_valid(&value) {\n");
    out.push_str("            Ok(Self(value))\n");
    out.push_str("        } else {\n");
    out.push_str("            Err(DomainTypeError {\n");
    let _ = writeln!(out, "                type_name: \"{name}\",");
    out.push_str("                pattern: Self::PATTERN,\n");
    out.push_str("            })\n");
    out.push_str("        }\n");
    out.push_str("    }\n\n");

    out.push_str("    #[inline]\n");
    out.push_str("    pub fn as_str(&self) -> &str {\n");
    out.push_str("        &self.0\n");
    out.push_str("    }\n\n");

    out.push_str("    #[inline]\n");
    out.push_str("    pub fn into_inner(self) -> String {\n");
    out.push_str("        self.0\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl Deref for {name} {{");
    out.push_str("    type Target = str;\n\n");
    out.push_str("    #[inline]\n");
    out.push_str("    fn deref(&self) -> &Self::Target {\n");
    out.push_str("        self.as_str()\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl AsRef<str> for {name} {{");
    out.push_str("    #[inline]\n");
    out.push_str("    fn as_ref(&self) -> &str {\n");
    out.push_str("        self.as_str()\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl fmt::Display for {name} {{");
    out.push_str("    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n");
    out.push_str("        f.write_str(self.as_str())\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl TryFrom<&str> for {name} {{");
    out.push_str("    type Error = DomainTypeError;\n\n");
    out.push_str("    fn try_from(value: &str) -> Result<Self, Self::Error> {\n");
    out.push_str("        Self::new(value)\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl TryFrom<String> for {name} {{");
    out.push_str("    type Error = DomainTypeError;\n\n");
    out.push_str("    fn try_from(value: String) -> Result<Self, Self::Error> {\n");
    out.push_str("        Self::new(value)\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "impl core::str::FromStr for {name} {{");
    out.push_str("    type Err = DomainTypeError;\n\n");
    out.push_str("    fn from_str(s: &str) -> Result<Self, Self::Err> {\n");
    out.push_str("        Self::new(s)\n");
    out.push_str("    }\n");
    out.push_str("}\n");

    if include_serde {
        out.push_str("\n#[cfg(feature = \"serde\")]\n");
        let _ = writeln!(out, "impl serde::Serialize for {name} {{");
        out.push_str("    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>\n");
        out.push_str("    where\n");
        out.push_str("        S: serde::Serializer,\n");
        out.push_str("    {\n");
        out.push_str("        serializer.serialize_str(self.as_str())\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        out.push_str("#[cfg(feature = \"serde\")]\n");
        let _ = writeln!(out, "impl<'de> serde::Deserialize<'de> for {name} {{");
        out.push_str("    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>\n");
        out.push_str("    where\n");
        out.push_str("        D: serde::Deserializer<'de>,\n");
        out.push_str("    {\n");
        out.push_str(
            "        let raw = <String as serde::Deserialize<'de>>::deserialize(deserializer)?;\n",
        );
        out.push_str("        Self::new(raw).map_err(serde::de::Error::custom)\n");
        out.push_str("    }\n");
        out.push_str("}\n");
    }
}

fn render_rust_is_valid_body(out: &mut String, spec: &AnchoredRegexSpec) {
    out.push_str("        let rest = s.as_bytes();\n");
    let last_idx = spec.segments.len().saturating_sub(1);
    for (seg_idx, segment) in spec.segments.iter().enumerate() {
        let is_last = seg_idx == last_idx;
        match segment {
            RegexSegment::Literal(lit) => {
                let lit_bytes = format_rust_byte_string(lit);
                let _ = writeln!(
                    out,
                    "        let Some(rest) = rest.strip_prefix({lit_bytes}) else {{"
                );
                out.push_str("            return false;\n");
                out.push_str("        };\n");
                if is_last {
                    out.push_str("        rest.is_empty()\n");
                }
            }
            RegexSegment::CharClass { quantifier, .. } => {
                let byte_fn = segment_byte_fn_name(spec, seg_idx);
                if is_last {
                    let len_expr = render_rust_len_expr("rest.len()", quantifier);
                    if let Some(len_expr) = len_expr {
                        let _ = writeln!(
                            out,
                            "        {len_expr} && rest.iter().all(|&b| Self::{byte_fn}(b))"
                        );
                    } else {
                        let _ = writeln!(out, "        rest.iter().all(|&b| Self::{byte_fn}(b))");
                    }
                } else if let Quantifier::Exact(len) = quantifier {
                    if *len == 1 {
                        out.push_str("        if rest.is_empty() {\n");
                    } else {
                        let _ = writeln!(out, "        if rest.len() < {len} {{");
                    }
                    out.push_str("            return false;\n");
                    out.push_str("        }\n");
                    let _ = writeln!(out, "        let (seg, rest) = rest.split_at({len});");
                    let _ = writeln!(
                        out,
                        "        if !seg.iter().all(|&b| Self::{byte_fn}(b)) {{"
                    );
                    out.push_str("            return false;\n");
                    out.push_str("        }\n");
                } else {
                    let _ = writeln!(
                        out,
                        "        let seg_len = rest.iter().take_while(|&&b| Self::{byte_fn}(b)).count();"
                    );
                    if let Some(len_expr) = render_rust_len_expr("seg_len", quantifier) {
                        let _ = writeln!(out, "        if !({len_expr}) {{");
                        out.push_str("            return false;\n");
                        out.push_str("        }\n");
                    }
                    out.push_str("        let rest = &rest[seg_len..];\n");
                }
            }
            RegexSegment::DelimitedRepeat {
                elem_quantifier,
                delimiter,
                min_groups,
                ..
            } => {
                let byte_fn = segment_byte_fn_name(spec, seg_idx);
                let delim_lit = format_rust_byte_lit(*delimiter);
                if !is_last {
                    let _ = writeln!(
                        out,
                        "        let seg_len = rest.iter().take_while(|&&b| b == {delim_lit} || Self::{byte_fn}(b)).count();"
                    );
                    out.push_str("        let (seg, rest) = rest.split_at(seg_len);\n");
                } else {
                    out.push_str("        let seg = rest;\n");
                }
                out.push_str("        if seg.is_empty() {\n");
                out.push_str("            return false;\n");
                out.push_str("        }\n");
                out.push_str("        let mut groups = 0usize;\n");
                let _ = writeln!(
                    out,
                    "        for part in seg.split(|&b| b == {delim_lit}) {{"
                );
                if let Some(len_expr) = render_rust_len_expr("part.len()", elem_quantifier) {
                    let _ = writeln!(
                        out,
                        "            if !({len_expr}) || !part.iter().all(|&b| Self::{byte_fn}(b)) {{"
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "            if !part.iter().all(|&b| Self::{byte_fn}(b)) {{"
                    );
                }
                out.push_str("                return false;\n");
                out.push_str("            }\n");
                out.push_str("            groups += 1;\n");
                out.push_str("        }\n");
                if is_last {
                    let _ = writeln!(out, "        groups >= {min_groups}");
                } else {
                    let _ = writeln!(out, "        if groups < {min_groups} {{");
                    out.push_str("            return false;\n");
                    out.push_str("        }\n");
                }
            }
        }
    }
}

fn render_rust_len_expr(len_var: &str, quantifier: &Quantifier) -> Option<String> {
    match quantifier {
        Quantifier::Exact(len) => Some(format!("{len_var} == {len}")),
        Quantifier::Range { min, max } => {
            if *min == 0 {
                Some(format!("{len_var} <= {max}"))
            } else {
                Some(format!("({min}..={max}).contains(&{len_var})"))
            }
        }
        Quantifier::AtLeast(min) => Some(format!("{len_var} >= {min}")),
        Quantifier::ZeroOrMore => None,
    }
}

fn format_rust_byte_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 3);
    out.push_str("b\"");
    for byte in value.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7E => out.push(char::from(byte)),
            other => {
                let _ = write!(out, "\\x{other:02X}");
            }
        }
    }
    out.push('"');
    out
}

fn render_rust_char_class_expr(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => "b != b'\\n' && b != b'\\r'".to_string(),
        CharClass::Ranges(ranges) => {
            let arms: Vec<String> = ranges
                .iter()
                .map(|&(start, end)| {
                    if start == end {
                        format_rust_byte_lit(start)
                    } else {
                        format!(
                            "{}..={}",
                            format_rust_byte_lit(start),
                            format_rust_byte_lit(end)
                        )
                    }
                })
                .collect();
            format!("matches!(b, {})", arms.join(" | "))
        }
    }
}

fn format_rust_byte_lit(byte: u8) -> String {
    match byte {
        b'\'' => "b'\\''".to_string(),
        b'\\' => "b'\\\\'".to_string(),
        0x20..=0x7E => format!("b'{}'", char::from(byte)),
        other => format!("0x{other:02X}"),
    }
}

fn escape_rust_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

// ---------------------------------------------------------------------------
// 2. TypeScript branded types + runtime type-guard generator
// ---------------------------------------------------------------------------

fn render_typescript_module(contracts: &[ResolvedContract]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by kamacite-validate generate-domain-types (kamacite.domain-types-codegen.v1).\n",
    );
    out.push_str("// Do not edit by hand; regenerate from source Nickel contracts.\n");

    for contract in contracts {
        let name = &contract.type_name;
        let const_prefix = to_screaming_snake_case(name);
        let pattern_lit = escape_rust_string(&contract.spec.raw_pattern);
        let js_regex = escape_js_regex_literal(&contract.spec.raw_pattern);

        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "export type {name} = string & {{ readonly __brand: \"{name}\" }};"
        );
        let _ = writeln!(
            out,
            "export const {const_prefix}_PATTERN = {pattern_lit} as const;"
        );
        let _ = writeln!(out, "const {const_prefix}_RE = /{js_regex}/;");
        let _ = writeln!(out, "export function is{name}(s: string): s is {name} {{");
        let _ = writeln!(out, "  return {const_prefix}_RE.test(s);");
        out.push_str("}\n");
        let _ = writeln!(out, "export function parse{name}(s: string): {name} {{");
        let _ = writeln!(out, "  if (!is{name}(s)) {{");
        let _ = writeln!(
            out,
            "    throw new Error(`invalid {name}: input does not match ${{{const_prefix}_PATTERN}}`);"
        );
        out.push_str("  }\n");
        out.push_str("  return s;\n");
        out.push_str("}\n");
    }

    out
}

fn escape_js_regex_literal(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut escaped = false;
    for ch in pattern.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            out.push(ch);
            escaped = true;
            continue;
        }
        if ch == '/' {
            out.push_str("\\/");
        } else {
            out.push(ch);
        }
    }
    out
}

fn to_screaming_snake_case(pascal: &str) -> String {
    let mut out = String::with_capacity(pascal.len() + 4);
    let bytes = pascal.as_bytes();
    for (idx, &byte) in bytes.iter().enumerate() {
        let is_upper = byte.is_ascii_uppercase();
        if idx > 0 && is_upper {
            let prev = bytes[idx - 1];
            let next_is_lower = bytes.get(idx + 1).is_some_and(u8::is_ascii_lowercase);
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || next_is_lower {
                out.push('_');
            }
        }
        out.push(char::from(byte.to_ascii_uppercase()));
    }
    out
}

// ---------------------------------------------------------------------------
// 3. Lean 4 equivalence certificate generator (0 sorry, 0 custom axiom)
// ---------------------------------------------------------------------------

fn render_lean_certificate(contracts: &[ResolvedContract]) -> String {
    let mut out = String::new();
    out.push_str("-- Generated by kamacite-validate generate-domain-types\n");
    out.push_str("-- Schema: kamacite.domain-types-codegen.v1\n");
    out.push_str("-- Strict 3-axiom kernel compatibility: propext, Classical.choice, Quot.sound\n");
    out.push_str("-- Zero sorry, zero custom axiom.\n\n");
    out.push_str("namespace KamaciteDomainTypesEquiv\n\n");
    out.push_str("def listStripPrefix (pfx bytes : List UInt8) : Option (List UInt8) :=\n");
    out.push_str("  if pfx.length <= bytes.length && bytes.take pfx.length == pfx then\n");
    out.push_str("    some (bytes.drop pfx.length)\n");
    out.push_str("  else\n");
    out.push_str("    none\n\n");
    out.push_str("def takeWhileLen (pred : UInt8 -> Bool) : List UInt8 -> Nat\n");
    out.push_str("  | [] => 0\n");
    out.push_str("  | b :: rest => if pred b then 1 + takeWhileLen pred rest else 0\n\n");
    out.push_str(
        "def splitOnByteAux (delim : UInt8) (acc : List UInt8) : List UInt8 -> List (List UInt8)\n",
    );
    out.push_str("  | [] => [acc.reverse]\n");
    out.push_str("  | b :: rest =>\n");
    out.push_str("    if b == delim then\n");
    out.push_str("      acc.reverse :: splitOnByteAux delim [] rest\n");
    out.push_str("    else\n");
    out.push_str("      splitOnByteAux delim (b :: acc) rest\n\n");
    out.push_str("def splitOnByte (delim : UInt8) (bytes : List UInt8) : List (List UInt8) :=\n");
    out.push_str("  splitOnByteAux delim [] bytes\n\n");
    out.push_str(
        "def matchDelimited (delim : UInt8) (byteOk : UInt8 -> Bool) (lenOk : Nat -> Bool) (minGroups : Nat) (seg : List UInt8) : Bool :=\n",
    );
    out.push_str("  if seg.isEmpty then\n");
    out.push_str("    false\n");
    out.push_str("  else\n");
    out.push_str("    let parts := splitOnByte delim seg\n");
    out.push_str("    decide (minGroups <= parts.length) &&\n");
    out.push_str("      parts.all (fun part => lenOk part.length && part.all byteOk)\n");

    for contract in contracts {
        render_lean_contract_cert(&mut out, contract);
    }

    out.push_str("\nend KamaciteDomainTypesEquiv\n");
    out
}

fn lean_seg_suffix(spec: &AnchoredRegexSpec, seg_idx: usize) -> String {
    let class_count = spec
        .segments
        .iter()
        .filter(|seg| segment_char_class(seg).is_some())
        .count();
    if class_count <= 1 {
        String::new()
    } else {
        format!("_seg{seg_idx}")
    }
}

fn render_lean_contract_cert(out: &mut String, contract: &ResolvedContract) {
    let name = &contract.type_name;
    let _ = writeln!(
        out,
        "\n-- Contract `{}`: `{}`",
        contract.binding_name, contract.spec.raw_pattern
    );

    let mut rewrite_hyps: Vec<(String, String, String, String)> = Vec::new();
    for (seg_idx, segment) in contract.spec.segments.iter().enumerate() {
        let Some((class, quantifier)) = segment_class_and_quantifier(segment) else {
            continue;
        };
        let suffix = lean_seg_suffix(&contract.spec, seg_idx);
        let rust_byte = format!("rust_{name}{suffix}_byte");
        let nickel_byte = format!("nickel_{name}{suffix}_byte");
        let equiv_byte = format!("equiv_{name}{suffix}_byte");
        let rust_pred = render_lean_u8_predicate(class);
        let nickel_pred = render_lean_nat_predicate(class);

        let _ = writeln!(out, "def {rust_byte} (b : UInt8) : Bool :=");
        let _ = writeln!(out, "  {rust_pred}\n");
        let _ = writeln!(out, "def {nickel_byte} (b : UInt8) : Bool :=");
        let _ = writeln!(out, "  let n := b.toNat");
        let _ = writeln!(out, "  {nickel_pred}\n");
        let _ = writeln!(out, "theorem {equiv_byte} :");
        let _ = writeln!(
            out,
            "    ∀ b : UInt8, {rust_byte} b = {nickel_byte} b := by"
        );
        out.push_str("  intro b\n");
        let _ = writeln!(out, "  unfold {rust_byte} {nickel_byte}");
        out.push_str("  solve | with_reducible rfl | grind | decide | omega | simp | bv_decide\n");
        rewrite_hyps.push((
            format!("h_byte_{seg_idx}"),
            rust_byte,
            nickel_byte,
            equiv_byte,
        ));

        let rust_len = format!("rust_{name}{suffix}_len_ok");
        let nickel_len = format!("nickel_{name}{suffix}_len_ok");
        let equiv_len = format!("equiv_{name}{suffix}_len");
        let len_expr = render_lean_len_expr(quantifier);

        let _ = writeln!(out, "\ndef {rust_len} (n : Nat) : Bool :=");
        let _ = writeln!(out, "  {len_expr}\n");
        let _ = writeln!(out, "def {nickel_len} (n : Nat) : Bool :=");
        let _ = writeln!(out, "  {len_expr}\n");
        let _ = writeln!(out, "theorem {equiv_len} :");
        let _ = writeln!(out, "    ∀ n : Nat, {rust_len} n = {nickel_len} n := by");
        out.push_str("  intro n\n");
        let _ = writeln!(out, "  unfold {rust_len} {nickel_len}");
        out.push_str("  solve | with_reducible rfl | grind | decide | omega | simp | bv_decide\n");
        let is_last = seg_idx + 1 == contract.spec.segments.len();
        let uses_len_fn = is_last
            || !matches!(
                segment,
                RegexSegment::CharClass {
                    quantifier: Quantifier::Exact(_),
                    ..
                }
            );
        if uses_len_fn {
            rewrite_hyps.push((format!("h_len_{seg_idx}"), rust_len, nickel_len, equiv_len));
        }
    }

    let rust_val_expr = render_lean_segments_expr(&contract.spec, name, "rust", 0, "bytes");
    let nickel_val_expr = render_lean_segments_expr(&contract.spec, name, "nickel", 0, "bytes");

    let _ = writeln!(
        out,
        "\ndef rust_{name}_valid (bytes : List UInt8) : Bool :="
    );
    let _ = writeln!(out, "  {rust_val_expr}\n");
    let _ = writeln!(
        out,
        "def nickel_{name}_valid (bytes : List UInt8) : Bool :="
    );
    let _ = writeln!(out, "  {nickel_val_expr}\n");
    let _ = writeln!(out, "theorem equiv_{name}_valid (bytes : List UInt8) :");
    let _ = writeln!(
        out,
        "    rust_{name}_valid bytes = nickel_{name}_valid bytes := by"
    );
    let _ = writeln!(out, "  unfold rust_{name}_valid nickel_{name}_valid");
    if rewrite_hyps.is_empty() {
        out.push_str("  rfl\n");
    } else {
        let mut hyp_names = Vec::with_capacity(rewrite_hyps.len());
        for (hyp_name, lhs, rhs, equiv_thm) in &rewrite_hyps {
            let _ = writeln!(
                out,
                "  have {hyp_name} : {lhs} = {rhs} := funext {equiv_thm}"
            );
            hyp_names.push(hyp_name.as_str());
        }
        let _ = writeln!(out, "  rw [{}]", hyp_names.join(", "));
    }
}

fn render_lean_segments_expr(
    spec: &AnchoredRegexSpec,
    name: &str,
    side: &str,
    seg_idx: usize,
    cur_var: &str,
) -> String {
    let Some(segment) = spec.segments.get(seg_idx) else {
        return format!("{cur_var}.isEmpty");
    };
    let is_last = seg_idx + 1 == spec.segments.len();
    let next_var = format!("s{}", seg_idx + 1);
    let suffix = lean_seg_suffix(spec, seg_idx);
    let byte_fn = format!("{side}_{name}{suffix}_byte");
    let len_fn = format!("{side}_{name}{suffix}_len_ok");

    match segment {
        RegexSegment::Literal(lit) => {
            let pfx_bytes = format_lean_byte_list(lit.as_bytes());
            let cont = render_lean_segments_expr(spec, name, side, seg_idx + 1, &next_var);
            format!(
                "(match listStripPrefix {pfx_bytes} {cur_var} with | none => false | some {next_var} => {cont})"
            )
        }
        RegexSegment::CharClass { quantifier, .. } => {
            if is_last {
                format!("({len_fn} {cur_var}.length && {cur_var}.all {byte_fn})")
            } else if let Quantifier::Exact(len) = quantifier {
                let cont = render_lean_segments_expr(spec, name, side, seg_idx + 1, &next_var);
                format!(
                    "(if decide ({len} <= {cur_var}.length) && ({cur_var}.take {len}).all {byte_fn} then let {next_var} := {cur_var}.drop {len}; {cont} else false)"
                )
            } else {
                let len_var = format!("k{seg_idx}");
                let cont = render_lean_segments_expr(spec, name, side, seg_idx + 1, &next_var);
                format!(
                    "(let {len_var} := takeWhileLen {byte_fn} {cur_var}; if {len_fn} {len_var} then let {next_var} := {cur_var}.drop {len_var}; {cont} else false)"
                )
            }
        }
        RegexSegment::DelimitedRepeat {
            delimiter,
            min_groups,
            ..
        } => {
            if is_last {
                format!(
                    "(matchDelimited ({delimiter} : UInt8) {byte_fn} {len_fn} {min_groups} {cur_var})"
                )
            } else {
                let len_var = format!("k{seg_idx}");
                let cont = render_lean_segments_expr(spec, name, side, seg_idx + 1, &next_var);
                format!(
                    "(let {len_var} := takeWhileLen (fun b => b == ({delimiter} : UInt8) || {byte_fn} b) {cur_var}; if matchDelimited ({delimiter} : UInt8) {byte_fn} {len_fn} {min_groups} ({cur_var}.take {len_var}) then let {next_var} := {cur_var}.drop {len_var}; {cont} else false)"
                )
            }
        }
    }
}

fn render_lean_u8_predicate(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => "(b != (10 : UInt8) && b != (13 : UInt8))".to_string(),
        CharClass::Ranges(ranges) => {
            let clauses: Vec<String> = ranges
                .iter()
                .map(|&(start, end)| {
                    if start == end {
                        format!("(b == ({start} : UInt8))")
                    } else {
                        format!("(({start} : UInt8) <= b && b <= ({end} : UInt8))")
                    }
                })
                .collect();
            clauses.join(" || ")
        }
    }
}

fn render_lean_nat_predicate(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => "(n != 10 && n != 13)".to_string(),
        CharClass::Ranges(ranges) => {
            let clauses: Vec<String> = ranges
                .iter()
                .map(|&(start, end)| {
                    if start == end {
                        format!("(n == {start})")
                    } else {
                        format!("({start} <= n && n <= {end})")
                    }
                })
                .collect();
            clauses.join(" || ")
        }
    }
}

fn render_lean_len_expr(quantifier: &Quantifier) -> String {
    match quantifier {
        Quantifier::Exact(len) => format!("decide (n = {len})"),
        Quantifier::Range { min, max } => format!("decide ({min} <= n && n <= {max})"),
        Quantifier::AtLeast(min) => format!("decide ({min} <= n)"),
        Quantifier::ZeroOrMore => "true".to_string(),
    }
}

fn format_lean_byte_list(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(|b| format!("({b} : UInt8)")).collect();
    format!("[{}]", items.join(", "))
}

const fn segment_char_class(segment: &RegexSegment) -> Option<&CharClass> {
    match segment {
        RegexSegment::Literal(_) => None,
        RegexSegment::CharClass { class, .. } | RegexSegment::DelimitedRepeat { class, .. } => {
            Some(class)
        }
    }
}

const fn segment_class_and_quantifier(segment: &RegexSegment) -> Option<(&CharClass, &Quantifier)> {
    match segment {
        RegexSegment::Literal(_) => None,
        RegexSegment::CharClass { class, quantifier } => Some((class, quantifier)),
        RegexSegment::DelimitedRepeat {
            class,
            elem_quantifier,
            ..
        } => Some((class, elem_quantifier)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vein::audit::{
        EvaluatedNickelContractFile, NickelContractBinding, VEIN_NICKEL_LANGUAGE,
    };

    fn sample_manifest(bindings: Vec<(&str, &str)>) -> Result<NickelContractsManifest, String> {
        let source_envelope =
            VeinSourceEnvelope::from_bytes("contracts.ncl", VEIN_NICKEL_LANGUAGE, b"{}\n")
                .map_err(|error| error.to_string())?;
        let manifest_bindings = bindings
            .into_iter()
            .map(|(name, pattern)| NickelContractBinding {
                name: name.to_string(),
                value_json: format!("\"{pattern}\""),
                value_identity: compute_identity(
                    IdentityDomain::CanonicalValue,
                    pattern.as_bytes(),
                ),
                regex_patterns: vec![pattern.to_string()],
            })
            .collect();
        Ok(NickelContractsManifest {
            schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION.to_string(),
            canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
            evaluator_id: "nickel-reference-cli:1.11.0".to_string(),
            passed: true,
            manifest_identity: compute_identity(IdentityDomain::Receipt, b"sample-manifest"),
            preserves_bytes: Vec::new(),
            files: vec![EvaluatedNickelContractFile {
                source_envelope,
                value_identity: Some(compute_identity(IdentityDomain::CanonicalValue, b"{}")),
                evaluated_value: Some(serde_json::json!({})),
                bindings: manifest_bindings,
                error: None,
            }],
            non_claims: vec!["test".to_string()],
        })
    }

    #[test]
    fn parses_canonical_anchored_ascii_regex_families() -> Result<(), String> {
        let hex = parse_anchored_ascii_regex("Blake3Hex", "^[0-9a-f]{64}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            hex.segments,
            vec![RegexSegment::CharClass {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'a', b'f')]),
                quantifier: Quantifier::Exact(64),
            }]
        );

        let mixed = parse_anchored_ascii_regex("MixedHex", "^[0-9a-fA-F]{32}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            mixed.segments,
            vec![RegexSegment::CharClass {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'A', b'F'), (b'a', b'f')]),
                quantifier: Quantifier::Exact(32),
            }]
        );

        let prefixed = parse_anchored_ascii_regex("B3Digest", "^b3:[0-9a-f]{64}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            prefixed.segments,
            vec![
                RegexSegment::Literal("b3:".to_string()),
                RegexSegment::CharClass {
                    class: CharClass::Ranges(vec![(b'0', b'9'), (b'a', b'f')]),
                    quantifier: Quantifier::Exact(64),
                },
            ]
        );

        let stable_id = parse_anchored_ascii_regex("StableId", "^[a-z][a-z0-9_-]{1,63}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            stable_id.segments,
            vec![
                RegexSegment::CharClass {
                    class: CharClass::Ranges(vec![(b'a', b'z')]),
                    quantifier: Quantifier::Exact(1),
                },
                RegexSegment::CharClass {
                    class: CharClass::Ranges(vec![
                        (b'-', b'-'),
                        (b'0', b'9'),
                        (b'_', b'_'),
                        (b'a', b'z'),
                    ]),
                    quantifier: Quantifier::Range { min: 1, max: 63 },
                },
            ]
        );

        let change_slug = parse_anchored_ascii_regex("ChangeSlug", "^[a-z0-9]+(-[a-z0-9]+)*$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            change_slug.segments,
            vec![RegexSegment::DelimitedRepeat {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'a', b'z')]),
                elem_quantifier: Quantifier::AtLeast(1),
                delimiter: b'-',
                min_groups: 1,
            }]
        );

        let repo_slug = parse_anchored_ascii_regex("RepoSlug", "^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
            .map_err(|diag| diag.message)?;
        let slug_class = CharClass::Ranges(vec![
            (b'-', b'.'),
            (b'0', b'9'),
            (b'A', b'Z'),
            (b'_', b'_'),
            (b'a', b'z'),
        ]);
        assert_eq!(
            repo_slug.segments,
            vec![
                RegexSegment::CharClass {
                    class: slug_class.clone(),
                    quantifier: Quantifier::AtLeast(1),
                },
                RegexSegment::Literal("/".to_string()),
                RegexSegment::CharClass {
                    class: slug_class,
                    quantifier: Quantifier::AtLeast(1),
                },
            ]
        );

        let non_empty =
            parse_anchored_ascii_regex("NonEmpty", "^.+$").map_err(|diag| diag.message)?;
        assert_eq!(
            non_empty.segments,
            vec![RegexSegment::CharClass {
                class: CharClass::AnyNonNewline,
                quantifier: Quantifier::AtLeast(1),
            }]
        );
        Ok(())
    }

    #[test]
    fn evaluates_all_five_fleet_patterns_with_boundary_cases() -> Result<(), String> {
        let blake3 = parse_anchored_ascii_regex("Blake3Hex", "^[0-9a-f]{64}$")
            .map_err(|diag| diag.message)?;
        let valid_hex = "a".repeat(64);
        assert!(blake3.matches(&valid_hex));
        assert!(!blake3.matches(""));
        assert!(!blake3.matches(&"a".repeat(63)));
        assert!(!blake3.matches(&"a".repeat(65)));
        assert!(!blake3.matches(&"A".repeat(64)));
        assert!(!blake3.matches(&format!("{}g", "a".repeat(63))));

        let b3 = parse_anchored_ascii_regex("B3Digest", "^b3:[0-9a-f]{64}$")
            .map_err(|diag| diag.message)?;
        assert!(b3.matches(&format!("b3:{valid_hex}")));
        assert!(!b3.matches(&valid_hex));
        assert!(!b3.matches(&format!("B3:{valid_hex}")));
        assert!(!b3.matches(&format!("b3:{}", "a".repeat(63))));
        assert!(!b3.matches(&format!("b3:{}", "A".repeat(64))));

        let stable = parse_anchored_ascii_regex("StableId", "^[a-z][a-z0-9_-]{1,63}$")
            .map_err(|diag| diag.message)?;
        assert!(stable.matches("a0"));
        assert!(stable.matches("k_1-b"));
        assert!(stable.matches(&format!("a{}", "z".repeat(63))));
        assert!(!stable.matches(""));
        assert!(!stable.matches("a"));
        assert!(!stable.matches(&format!("a{}", "z".repeat(64))));
        assert!(!stable.matches("0abc"));
        assert!(!stable.matches("Aabc"));
        assert!(!stable.matches("_abc"));
        assert!(!stable.matches("-abc"));
        assert!(!stable.matches("aB"));

        let change = parse_anchored_ascii_regex("ChangeSlug", "^[a-z0-9]+(-[a-z0-9]+)*$")
            .map_err(|diag| diag.message)?;
        assert!(change.matches("a"));
        assert!(change.matches("wave43"));
        assert!(change.matches("w43-multi-segment-crates"));
        assert!(!change.matches(""));
        assert!(!change.matches("-"));
        assert!(!change.matches("-leading"));
        assert!(!change.matches("trailing-"));
        assert!(!change.matches("double--dash"));
        assert!(!change.matches("Upper-case"));
        assert!(!change.matches("under_score"));

        let repo = parse_anchored_ascii_regex("RepoSlug", "^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
            .map_err(|diag| diag.message)?;
        assert!(repo.matches("OnixResearch/kamacite"));
        assert!(repo.matches("org.1/repo_2-a"));
        assert!(!repo.matches(""));
        assert!(!repo.matches("/"));
        assert!(!repo.matches("OnixResearch"));
        assert!(!repo.matches("/kamacite"));
        assert!(!repo.matches("OnixResearch/"));
        assert!(!repo.matches("OnixResearch/kamacite/extra"));
        assert!(!repo.matches("OnixResearch//kamacite"));
        assert!(!repo.matches("Onix Research/kamacite"));
        Ok(())
    }

    #[test]
    fn rejects_unsupported_regex_constructs_fail_closed() {
        for unsupported in [
            "[0-9a-f]{64}",
            "^[0-9a-f]{64}",
            "[0-9a-f]{64}$",
            "^(foo|bar)$",
            "^[^a-z]+$",
            "^[a-z]+?[0-9]+$",
            "^[a-z]+[0-9]+$",
            "^[a-z]+[a-z0-9]+$",
            "^[a-z-]+-[a-z]+$",
            "^[a-z0-9-]+(-[a-z0-9-]+)*$",
            "^[a-z0-9]+(-[a-z0-9]+)*-[a-z]+$",
            "^(?=[a-z])[a-z]+$",
            "^(?:[a-z]+)$",
            "^([a-z]+)\\1$",
            "^\\d+$",
            "^[a-z]{10,2}$",
            "^$",
        ] {
            let result = parse_anchored_ascii_regex("Bad", unsupported);
            assert!(
                result.is_err(),
                "expected unsupported regex `{unsupported}` to fail closed"
            );
        }
    }

    #[test]
    fn generates_deterministic_artifacts_and_preserves_receipt() -> Result<(), String> {
        let manifest = sample_manifest(vec![
            ("Blake3Hex", "^[0-9a-f]{64}$"),
            ("B3Digest", "^b3:[0-9a-f]{64}$"),
            ("StableId", "^[a-z][a-z0-9_-]{1,63}$"),
            ("ChangeSlug", "^[a-z0-9]+(-[a-z0-9]+)*$"),
            ("RepoSlug", "^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$"),
        ])?;
        let first = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        let second = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        assert_eq!(first, second);
        assert!(first.cargo_toml.is_none());

        assert!(first.rust_source.starts_with("#![no_std]\n"));
        assert!(first.rust_source.contains("extern crate alloc;"));
        assert!(first.rust_source.contains("pub struct Blake3Hex(String);"));
        assert!(first.rust_source.contains("pub struct B3Digest(String);"));
        assert!(first.rust_source.contains("pub struct StableId(String);"));
        assert!(first.rust_source.contains("pub struct ChangeSlug(String);"));
        assert!(first.rust_source.contains("pub struct RepoSlug(String);"));
        assert!(first.rust_source.contains("strip_prefix(b\"b3:\")"));
        assert!(
            first
                .rust_source
                .contains("impl core::str::FromStr for Blake3Hex")
        );
        assert!(!first.rust_source.contains("serde::Serialize"));

        assert!(
            first
                .ts_source
                .contains("export type Blake3Hex = string & { readonly __brand: \"Blake3Hex\" };")
        );
        assert!(
            first
                .ts_source
                .contains("export function isBlake3Hex(s: string): s is Blake3Hex")
        );
        assert!(
            first
                .ts_source
                .contains("export function isRepoSlug(s: string): s is RepoSlug")
        );

        assert!(first.lean_source.contains("theorem equiv_Blake3Hex_byte"));
        assert!(first.lean_source.contains("theorem equiv_B3Digest_valid"));
        assert!(first.lean_source.contains("theorem equiv_StableId_valid"));
        assert!(first.lean_source.contains("theorem equiv_ChangeSlug_valid"));
        assert!(first.lean_source.contains("theorem equiv_RepoSlug_valid"));
        let audit = audit_lean_proof_source(&first.lean_source);
        assert_eq!(audit.sorry_count, 0);
        assert_eq!(audit.custom_axiom_count, 0);

        assert_eq!(
            first.receipt.schema_version,
            DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION
        );
        assert_eq!(
            first.receipt.receipt_identity,
            compute_identity(IdentityDomain::Receipt, &first.receipt.preserves_bytes)
        );
        assert_eq!(first.receipt.artifacts.len(), 3);
        Ok(())
    }

    #[test]
    fn generates_workspace_ready_crate_with_serde_and_rejects_invalid_crate_names()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![
            ("Blake3Hex", "^[0-9a-f]{64}$"),
            ("ChangeSlug", "^[a-z0-9]+(-[a-z0-9]+)*$"),
        ])?;
        let options = DomainTypesCodegenOptions {
            emit_crate: Some("onix-domain-types".to_string()),
        };
        let first = generate_domain_types_with_options(&manifest, &options)
            .map_err(|diags| format!("{diags:?}"))?;
        let second = generate_domain_types_with_options(&manifest, &options)
            .map_err(|diags| format!("{diags:?}"))?;
        assert_eq!(first, second);

        let cargo_toml = first
            .cargo_toml
            .as_deref()
            .ok_or("expected Cargo.toml in emit_crate mode")?;
        assert!(cargo_toml.contains("name = \"onix-domain-types\""));
        assert!(cargo_toml.contains("edition = \"2024\""));
        assert!(cargo_toml.contains("serde = [\"dep:serde\"]"));
        assert!(cargo_toml.contains("default-features = false, features = [\"alloc\"]"));
        assert!(first.rust_source.contains("#[cfg(feature = \"serde\")]"));
        assert!(
            first
                .rust_source
                .contains("impl serde::Serialize for Blake3Hex")
        );
        assert!(
            first
                .rust_source
                .contains("impl<'de> serde::Deserialize<'de> for ChangeSlug")
        );
        assert_eq!(first.receipt.artifacts.len(), 4);
        let filenames: Vec<&str> = first
            .receipt
            .artifacts
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        assert_eq!(
            filenames,
            vec![
                DOMAIN_TYPES_CRATE_MANIFEST_FILE,
                DOMAIN_TYPES_CRATE_LEAN_FILE,
                DOMAIN_TYPES_CRATE_LIB_FILE,
                DOMAIN_TYPES_CRATE_TS_FILE,
            ]
        );

        for bad_name in ["", "Upper", "123bad", "../escape", "bad name", "bad\"toml"] {
            let bad_opts = DomainTypesCodegenOptions {
                emit_crate: Some(bad_name.to_string()),
            };
            assert!(
                generate_domain_types_with_options(&manifest, &bad_opts).is_err(),
                "expected invalid crate name `{bad_name}` to fail closed"
            );
        }
        Ok(())
    }
}
