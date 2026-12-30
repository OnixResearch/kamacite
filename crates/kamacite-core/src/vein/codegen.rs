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

#[path = "codegen_structured.rs"]
mod structured;

pub use structured::{
    BitmaskEndianness, BitmaskFlagSpec, BitmaskWidth, BoundedIntSpec, BoundedIntWidth,
    CANONICAL_FLEET_DOMAIN_TYPES, ClosedEnumSpec, EnumReprWidth, EnumVariantSpec,
    PolicyBitmaskSpec, ValidatedBitmask, validate_bounded_int, validate_closed_enum,
    validate_policy_bitmask,
};

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::identity::{Blake3Hex, WireIdentity};
#[cfg(feature = "std")]
use crate::identity::{IdentityDomain, compute_identity};
#[cfg(feature = "std")]
use crate::preserves_codec::{
    PRESERVES_CANONICAL_CODEC, PreservesLimits, PreservesSchema, encode_typed_preserves,
};
#[cfg(feature = "std")]
use crate::vein::audit::{
    NickelContractsManifest, VEIN_LEAN_LANGUAGE, VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION,
    VeinSourceEnvelope, audit_lean_proof_source,
};
use alloc::boxed::Box;
#[cfg(feature = "std")]
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
#[cfg(any(feature = "std", test))]
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write as _;
use serde::{Deserialize, Serialize};
#[cfg(feature = "std")]
use structured::{
    BundleTypeIndex, RustSerdeMode, StructuredTypeSpec, parse_structured_type_binding,
    render_lean_structured_cert, render_rust_structured_item, render_ts_structured_item,
    structured_rust_import_needs, validate_bundle_record_references,
};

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
    "Lean 4 equivalence covers only byte-predicate, policy bitmask, closed enum, and bounded-int validator equality for the admitted schema subset",
    "generated validators cover only the admitted anchored ASCII regex and structured schema subset",
    "not Nickel evaluator correctness",
    "not downstream runtime soundness",
];

const REQUIREMENT_CODEGEN_INPUT: &str = "kamacite.vein_codegen.input";
const REQUIREMENT_CODEGEN_REGEX: &str = "kamacite.vein_codegen.regex";
const REQUIREMENT_CODEGEN_NAME: &str = "kamacite.vein_codegen.type_name";
#[cfg(feature = "std")]
const REQUIREMENT_CODEGEN_RECEIPT: &str = "kamacite.vein_codegen.receipt";
#[cfg(feature = "std")]
const REQUIREMENT_FLEET_SPINE_CODEGEN: &str = "kamacite.fleet_spine.domain_codegen";
#[cfg(feature = "std")]
const SCHEMA_BLAKE3_DOMAIN: &[u8] = b"kamacite.domain-types.schema.v1\0";

const MAX_QUANTIFIER_BOUND: usize = 65_535;
#[cfg(feature = "std")]
const MAX_CRATE_NAME_LEN: usize = 64;

/// Admitted ASCII character-class predicate inside an anchored regex.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CharClass {
    /// Sorted, merged inclusive ASCII byte ranges (e.g. `[('0','9'), ('a','f')]`).
    Ranges(Vec<(u8, u8)>),
    /// `.` restricted strictly to ASCII non-newline bytes (`0x00..=0x7F`
    /// excluding `\n` and `\r`), ensuring 100% agreement between Rust UTF-8
    /// byte checks, TypeScript UTF-16 regexes, and Lean 4 byte predicates.
    AnyNonNewline,
}

impl CharClass {
    /// Returns `true` if `byte` is accepted by this character class.
    pub fn contains_byte(&self, byte: u8) -> bool {
        match self {
            Self::AnyNonNewline => byte.is_ascii() && byte != b'\n' && byte != b'\r',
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
    /// Trailing optional deterministic group `(...)?` (e.g. `(/[A-Za-z0-9][A-Za-z0-9._/-]*)?`).
    OptionalGroup(Vec<RegexSegment>),
}

/// Admitted ASCII byte-length comparison operator in Nickel length conjunctions.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LengthOp {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
}

impl LengthOp {
    pub const fn matches(self, len: usize, bound: usize) -> bool {
        match self {
            Self::Gt => len > bound,
            Self::Ge => len >= bound,
            Self::Lt => len < bound,
            Self::Le => len <= bound,
            Self::Eq => len == bound,
        }
    }

    #[cfg(feature = "std")]
    const fn symbol(self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Eq => "==",
        }
    }
}

/// Admitted ASCII byte-length guard (e.g. `std.string.length value > 0`).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LengthGuard {
    pub op: LengthOp,
    pub value: usize,
}

impl LengthGuard {
    pub const fn matches(self, len: usize) -> bool {
        self.op.matches(len, self.value)
    }
}

/// Admitted negated path-traversal guard (e.g. `!(std.string.is_match "^/" value)`).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum NegatedPathGuard {
    /// `!(std.string.is_match "^/" value)` — rejects absolute paths starting with `/`.
    NoLeadingSlash,
    /// `!(std.string.is_match "(^|/)\\.\\.(/|$)" value)` — rejects any `..` path segment.
    NoParentDirSegment,
}

impl NegatedPathGuard {
    pub fn matches(self, bytes: &[u8]) -> bool {
        match self {
            Self::NoLeadingSlash => !bytes.starts_with(b"/"),
            Self::NoParentDirSegment => !bytes.split(|&b| b == b'/').any(|part| part == b".."),
        }
    }

    #[cfg(feature = "std")]
    const fn display_pattern(self) -> &'static str {
        match self {
            Self::NoLeadingSlash => "!^/",
            Self::NoParentDirSegment => "!(^|/)\\.\\.(/|$)",
        }
    }
}

/// Complete parsed domain-type contract predicate specification.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DomainPredicateSpec {
    pub display_pattern: String,
    pub nullable: bool,
    pub length_guards: Vec<LengthGuard>,
    pub match_any: Vec<AnchoredRegexSpec>,
    pub negated_guards: Vec<NegatedPathGuard>,
}

impl DomainPredicateSpec {
    /// Pure reference evaluator for the non-null string predicate.
    pub fn matches(&self, input: &str) -> bool {
        let bytes = input.as_bytes();
        if !self.length_guards.iter().all(|g| g.matches(bytes.len())) {
            return false;
        }
        if !self.negated_guards.iter().all(|g| g.matches(bytes)) {
            return false;
        }
        if self.match_any.is_empty() {
            true
        } else {
            self.match_any.iter().any(|spec| spec.matches(input))
        }
    }

    /// Pure reference evaluator for nullable (`Option<&str>`) contracts.
    pub fn matches_optional(&self, input: Option<&str>) -> bool {
        match input {
            None => self.nullable,
            Some(s) => self.matches(s),
        }
    }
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
        matches_segments(&self.segments, input.as_bytes())
    }
}

fn matches_segments(segments: &[RegexSegment], mut rest: &[u8]) -> bool {
    let last_idx = segments.len().saturating_sub(1);
    for (idx, segment) in segments.iter().enumerate() {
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
                        return rest.len() == *len && rest.iter().all(|&b| class.contains_byte(b));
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
            RegexSegment::OptionalGroup(inner) => {
                if rest.is_empty() {
                    return true;
                }
                return matches_segments(inner, rest);
            }
        }
    }
    rest.is_empty()
}

/// Options controlling `generate_domain_types_with_options`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DomainTypesCodegenOptions {
    /// When `Some(crate_name)`, emits a workspace-ready `#![no_std]` Cargo crate
    /// (`Cargo.toml`, `src/lib.rs`, `ts/domain_types.ts`, `lean/DomainTypesEquiv.lean`).
    pub emit_crate: Option<String>,
    /// When `true`, omits crate-root `#![no_std]` / `#![forbid(unsafe_code)]` / `extern crate alloc;`
    /// headers and emits unconditional `serde::Serialize`/`serde::Deserialize` impls so the
    /// generated Rust file can be included directly as a submodule inside a `#![no_std]` crate.
    pub emit_module: bool,
    /// Optional consumer pin for the canonical schema BLAKE3 digest; fails closed on drift.
    pub expected_schema_blake3: Option<Blake3Hex>,
    /// Optional required PascalCase domain type names; fails closed if any is omitted.
    pub required_types: Vec<String>,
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
#[cfg(feature = "std")]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DomainTypesCodegenReceipt {
    pub schema_version: String,
    pub canonical_codec: String,
    pub evaluator_id: String,
    pub schema_blake3: Blake3Hex,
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
#[cfg(feature = "std")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DomainTypesCodegenOutput {
    pub cargo_toml: Option<String>,
    pub rust_source: String,
    pub ts_source: String,
    pub lean_source: String,
    pub receipt: DomainTypesCodegenReceipt,
}

#[cfg(feature = "std")]
#[derive(Serialize)]
#[serde(rename = "kamacite-domain-types-codegen-v1")]
struct DomainTypesCodegenReceiptBody<'a> {
    schema_version: &'a str,
    evaluator_id: &'a str,
    schema_blake3: &'a Blake3Hex,
    manifest_identity: &'a WireIdentity,
    source_envelopes: &'a [VeinSourceEnvelope],
    contracts: &'a [GeneratedDomainTypeSpec],
    artifacts: &'a [GeneratedArtifactDigest],
    non_claims: &'a [String],
}

#[cfg(feature = "std")]
#[derive(Clone, Debug, Eq, PartialEq)]
enum ResolvedContractKind {
    StringPredicate(DomainPredicateSpec),
    Structured(StructuredTypeSpec),
}

#[cfg(feature = "std")]
impl ResolvedContractKind {
    fn display_pattern(&self) -> String {
        match self {
            Self::StringPredicate(spec) => spec.display_pattern.clone(),
            Self::Structured(spec) => spec.display_pattern(),
        }
    }
}

#[cfg(feature = "std")]
#[derive(Clone, Debug)]
struct ResolvedContract {
    type_name: String,
    binding_name: String,
    source_path: String,
    kind: ResolvedContractKind,
}

/// Parses an anchored ASCII regex pattern into an admitted deterministic
/// multi-segment [`AnchoredRegexSpec`].
///
/// Admits finite deterministic sequences of ASCII literals, quantified ASCII
/// character classes, delimited repeating char-class groups
/// (`<class><quant>(<delim><class><quant>)*` or `+` with `<delim>` disjoint
/// from `<class>`), and trailing optional deterministic groups `(...)?`.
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

    let segments = parse_regex_segments(inner.as_bytes(), true, &regex_err)?;
    validate_segment_determinism(&segments, &regex_err)?;

    Ok(AnchoredRegexSpec {
        raw_pattern: pattern.to_string(),
        segments,
    })
}

fn parse_regex_segments(
    bytes: &[u8],
    allow_optional_group: bool,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<Vec<RegexSegment>, Diagnostic> {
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
                let close_idx = find_matching_regex_paren(bytes, index, regex_err)?;
                match bytes.get(close_idx + 1).copied() {
                    Some(b'?') => {
                        if !allow_optional_group {
                            return Err(regex_err(
                                "nested optional groups `(...)?` are not supported".to_string(),
                            ));
                        }
                        reject_lazy_modifier(bytes, close_idx + 2, regex_err)?;
                        let group_bytes = &bytes[index + 1..close_idx];
                        if group_bytes.is_empty() {
                            return Err(regex_err(
                                "empty optional group `()?` is not supported".to_string(),
                            ));
                        }
                        if group_bytes.first() == Some(&b'?') {
                            return Err(regex_err(
                                "lookaround or non-capturing group `(?...)` is not supported in domain-type pattern"
                                    .to_string(),
                            ));
                        }
                        let inner = parse_regex_segments(group_bytes, false, regex_err)?;
                        validate_segment_determinism(&inner, regex_err)?;
                        segments.push(RegexSegment::OptionalGroup(inner));
                        index = close_idx + 2;
                    }
                    _ => {
                        let (delimited, after_group) =
                            parse_delimited_repeat_group(bytes, index, &mut segments, regex_err)?;
                        segments.push(delimited);
                        index = after_group;
                    }
                }
            }
            b'[' | b'.' => {
                let (class, after_atom) = if byte == b'.' {
                    (CharClass::AnyNonNewline, index + 1)
                } else {
                    parse_char_class(bytes, index, regex_err)?
                };
                let (quantifier, after_quant) = parse_quantifier(bytes, after_atom, regex_err)?;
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

    Ok(segments)
}

fn find_matching_regex_paren(
    bytes: &[u8],
    open_idx: usize,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<usize, Diagnostic> {
    let mut index = open_idx + 1;
    let mut in_class = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\\' {
            index = index.saturating_add(2);
            continue;
        }
        if in_class {
            if byte == b']' {
                in_class = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'[' => in_class = true,
            b'(' => {
                return Err(regex_err(
                    "nested parenthesized groups are not supported in domain-type pattern"
                        .to_string(),
                ));
            }
            b')' => return Ok(index),
            _ => {}
        }
        index += 1;
    }
    Err(regex_err(
        "unterminated parenthesized group `(`".to_string(),
    ))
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
        let next_literal_first = match next {
            RegexSegment::Literal(lit) => lit.as_bytes().first().copied(),
            RegexSegment::OptionalGroup(inner) => match inner.first() {
                Some(RegexSegment::Literal(lit)) => lit.as_bytes().first().copied(),
                _ => None,
            },
            _ => None,
        };
        match current {
            RegexSegment::Literal(_) => {}
            RegexSegment::CharClass { quantifier, .. } if quantifier.is_fixed_len() => {}
            RegexSegment::CharClass { class, .. } => match next_literal_first {
                Some(first_byte) => {
                    if class.contains_byte(first_byte) {
                        return Err(regex_err(format!(
                            "literal separator starting with `{}` overlaps preceding variable-length character class",
                            char::from(first_byte)
                        )));
                    }
                }
                None => {
                    return Err(regex_err(
                        "adjacent variable-length regex segments require a disjoint literal separator"
                            .to_string(),
                    ));
                }
            },
            RegexSegment::DelimitedRepeat {
                class, delimiter, ..
            } => match next_literal_first {
                Some(first_byte) => {
                    if class.contains_byte(first_byte) || first_byte == *delimiter {
                        return Err(regex_err(format!(
                            "literal separator starting with `{}` overlaps preceding delimited repeating segment",
                            char::from(first_byte)
                        )));
                    }
                }
                None => {
                    return Err(regex_err(
                        "delimited repeating segment must be at end of pattern or followed by a disjoint literal separator"
                            .to_string(),
                    ));
                }
            },
            RegexSegment::OptionalGroup(_) => {
                return Err(regex_err(
                    "optional group `(...)?` is only supported at the end of a pattern".to_string(),
                ));
            }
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
            let content = core::str::from_utf8(&bytes[index + 1..close_idx])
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
#[cfg(feature = "std")]
pub fn generate_domain_types(
    manifest: &NickelContractsManifest,
) -> Result<DomainTypesCodegenOutput, Vec<Diagnostic>> {
    generate_domain_types_with_options(manifest, &DomainTypesCodegenOptions::default())
}

#[cfg(feature = "std")]
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct SchemaDigestEntry {
    source_hex: String,
    value_hex: String,
    bindings: Vec<(String, String)>,
}

#[cfg(feature = "std")]
fn compute_manifest_schema_blake3(manifest: &NickelContractsManifest) -> Blake3Hex {
    let mut entries: Vec<SchemaDigestEntry> = manifest
        .files
        .iter()
        .map(|file| {
            let source_hex = file
                .source_envelope
                .source_identity
                .hex
                .as_str()
                .to_string();
            let value_hex = file
                .value_identity
                .as_ref()
                .map(|id| id.hex.as_str().to_string())
                .unwrap_or_default();
            let mut bindings: Vec<(String, String)> = file
                .bindings
                .iter()
                .map(|b| (b.name.clone(), b.value_identity.hex.as_str().to_string()))
                .collect();
            bindings.sort();
            SchemaDigestEntry {
                source_hex,
                value_hex,
                bindings,
            }
        })
        .collect();
    entries.sort();

    let mut hasher = blake3::Hasher::new();
    hasher.update(SCHEMA_BLAKE3_DOMAIN);
    for entry in entries {
        hasher.update(entry.source_hex.as_bytes());
        hasher.update(b"\0");
        hasher.update(entry.value_hex.as_bytes());
        hasher.update(b"\0");
        for (name, binding_hex) in entry.bindings {
            hasher.update(name.as_bytes());
            hasher.update(b"=");
            hasher.update(binding_hex.as_bytes());
            hasher.update(b"\0");
        }
        hasher.update(b"\n");
    }
    let hex = hasher.finalize().to_hex();
    Blake3Hex::parse(hex.as_str()).unwrap_or_else(|_| Blake3Hex::from_bytes(b""))
}

/// Generates domain-type artifacts with explicit [`DomainTypesCodegenOptions`],
/// supporting standalone module emission, workspace-ready `#![no_std]` Cargo
/// crate emission (`options.emit_crate = Some(crate_name)`), or submodule
/// emission (`options.emit_module = true`), plus fail-closed required-type and
/// schema-digest pin verification.
#[cfg(feature = "std")]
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
    if options.emit_crate.is_some() && options.emit_module {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::AmbiguousClaim,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.options",
            "`emit_crate` and `emit_module` are mutually exclusive",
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

    let schema_blake3 = compute_manifest_schema_blake3(manifest);
    if let Some(expected) = options.expected_schema_blake3.as_ref()
        && expected != &schema_blake3
    {
        return Err(vec![
            Diagnostic::new(
                DiagnosticCode::StaleIdentity,
                REQUIREMENT_FLEET_SPINE_CODEGEN,
                "vein.codegen.schema_digest_drift",
                "input Nickel schema BLAKE3 digest does not match consumer pin",
            )
            .with_detail("expected_schema_blake3", expected.as_str().to_string())
            .with_detail("actual_schema_blake3", schema_blake3.as_str().to_string()),
        ]);
    }

    let resolved = resolve_contracts(manifest, &options.required_types)?;
    let serde_mode = if options.emit_module {
        RustSerdeMode::Unconditional
    } else if validated_crate_name.is_some() {
        RustSerdeMode::FeatureGated
    } else {
        RustSerdeMode::None
    };
    let has_records = resolved.iter().any(|c| {
        matches!(
            c.kind,
            ResolvedContractKind::Structured(StructuredTypeSpec::Record(_))
        )
    });
    let cargo_toml = validated_crate_name
        .as_deref()
        .map(|name| render_cargo_toml(name, has_records));
    let rust_source =
        render_rust_module(&resolved, &schema_blake3, serde_mode, options.emit_module);
    let ts_source = render_typescript_module(&resolved, &schema_blake3);
    let lean_source = render_lean_certificate(&resolved, &schema_blake3);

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
            pattern: contract.kind.display_pattern(),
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
        schema_blake3: &schema_blake3,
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
        schema_blake3,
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

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
fn render_cargo_toml(crate_name: &str, has_records: bool) -> String {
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
    if has_records {
        out.push_str(
            "serde = { version = \"1\", default-features = false, features = [\"alloc\", \"derive\"], optional = true }\n",
        );
    } else {
        out.push_str(
            "serde = { version = \"1\", default-features = false, features = [\"alloc\"], optional = true }\n",
        );
    }
    out
}

#[cfg(feature = "std")]
#[derive(Deserialize)]
struct StructuredLengthGuardPayload {
    op: String,
    value: usize,
}

#[cfg(feature = "std")]
#[derive(Deserialize)]
struct StructuredPredicatePayload {
    #[serde(rename = "__kamacite_predicate")]
    version: String,
    #[serde(default)]
    unsupported: bool,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    nullable: bool,
    #[serde(default)]
    length_guards: Vec<StructuredLengthGuardPayload>,
    #[serde(default)]
    match_any: Vec<String>,
    #[serde(default)]
    not_match: Vec<String>,
}

#[cfg(feature = "std")]
fn parse_structured_predicate_binding(
    binding_name: &str,
    source_path: &str,
    value_json: &str,
) -> Option<Result<DomainPredicateSpec, Diagnostic>> {
    let parsed_value: serde_json::Value = serde_json::from_str(value_json).ok()?;
    let obj = parsed_value.as_object()?;
    if !obj.contains_key("__kamacite_predicate") {
        return None;
    }

    let pred_err = |message: String| {
        Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_CODEGEN_REGEX,
            "vein.codegen.predicate",
            message,
        )
        .with_detail("binding", binding_name.to_string())
        .with_detail("path", source_path.to_string())
    };

    let payload: StructuredPredicatePayload = match serde_json::from_value(parsed_value) {
        Ok(p) => p,
        Err(error) => {
            return Some(Err(pred_err(format!(
                "malformed structured Nickel predicate payload: {error}"
            ))));
        }
    };
    if payload.version != "v1" {
        return Some(Err(pred_err(format!(
            "unsupported structured Nickel predicate version `{}`",
            payload.version
        ))));
    }
    if payload.unsupported {
        let detail = payload
            .detail
            .unwrap_or_else(|| "unsupported Nickel predicate clause".to_string());
        return Some(Err(pred_err(format!(
            "unsupported Nickel predicate clause in `{binding_name}`: {detail}"
        ))));
    }

    let mut length_guards = Vec::with_capacity(payload.length_guards.len());
    for raw_guard in &payload.length_guards {
        let op = match raw_guard.op.as_str() {
            "gt" => LengthOp::Gt,
            "ge" => LengthOp::Ge,
            "lt" => LengthOp::Lt,
            "le" => LengthOp::Le,
            "eq" => LengthOp::Eq,
            other => {
                return Some(Err(pred_err(format!(
                    "unsupported length guard operator `{other}`"
                ))));
            }
        };
        length_guards.push(LengthGuard {
            op,
            value: raw_guard.value,
        });
    }

    let mut match_any = Vec::with_capacity(payload.match_any.len());
    for pattern in &payload.match_any {
        match parse_anchored_ascii_regex(binding_name, pattern) {
            Ok(spec) => match_any.push(spec),
            Err(diag) => return Some(Err(diag)),
        }
    }

    let mut negated_guards = Vec::with_capacity(payload.not_match.len());
    for neg_pat in &payload.not_match {
        let guard = match neg_pat.as_str() {
            "^/" => NegatedPathGuard::NoLeadingSlash,
            "(^|/)\\.\\.(/|$)" => NegatedPathGuard::NoParentDirSegment,
            other => {
                return Some(Err(pred_err(format!(
                    "unsupported negated regex guard `{other}` (only `^/` and `(^|/)\\.\\.(/|$)` are admitted)"
                ))));
            }
        };
        if !negated_guards.contains(&guard) {
            negated_guards.push(guard);
        }
    }

    if match_any.is_empty() && negated_guards.is_empty() {
        return Some(Err(pred_err(
            "structured predicate must specify at least one regex or path-traversal guard"
                .to_string(),
        )));
    }

    let display_pattern = format_display_pattern(
        payload.nullable,
        &length_guards,
        &match_any,
        &negated_guards,
    );

    Some(Ok(DomainPredicateSpec {
        display_pattern,
        nullable: payload.nullable,
        length_guards,
        match_any,
        negated_guards,
    }))
}

#[cfg(feature = "std")]
fn format_display_pattern(
    nullable: bool,
    length_guards: &[LengthGuard],
    match_any: &[AnchoredRegexSpec],
    negated_guards: &[NegatedPathGuard],
) -> String {
    if !nullable && length_guards.is_empty() && negated_guards.is_empty() && match_any.len() == 1 {
        return match_any[0].raw_pattern.clone();
    }
    let mut parts: Vec<String> = Vec::new();
    for guard in length_guards {
        parts.push(format!("len {} {}", guard.op.symbol(), guard.value));
    }
    for guard in negated_guards {
        parts.push(guard.display_pattern().to_string());
    }
    if match_any.len() == 1 {
        parts.push(match_any[0].raw_pattern.clone());
    } else if match_any.len() > 1 {
        let alts: Vec<&str> = match_any.iter().map(|s| s.raw_pattern.as_str()).collect();
        parts.push(format!("({})", alts.join(" || ")));
    }
    let core = parts.join(" && ");
    if nullable {
        format!("null || ({core})")
    } else {
        core
    }
}

#[cfg(feature = "std")]
fn resolve_contracts(
    manifest: &NickelContractsManifest,
    required_types: &[String],
) -> Result<Vec<ResolvedContract>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut by_type_name: BTreeMap<String, ResolvedContract> = BTreeMap::new();
    let mut by_const_name: BTreeMap<String, (String, String)> = BTreeMap::new();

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
            let kind = if let Some(structured_type_result) = parse_structured_type_binding(
                &binding.name,
                &file.source_envelope.path,
                &binding.value_json,
            ) {
                match structured_type_result {
                    Ok(structured_spec) => ResolvedContractKind::Structured(structured_spec),
                    Err(mut type_diags) => {
                        diagnostics.append(&mut type_diags);
                        continue;
                    }
                }
            } else if let Some(structured_result) = parse_structured_predicate_binding(
                &binding.name,
                &file.source_envelope.path,
                &binding.value_json,
            ) {
                match structured_result {
                    Ok(spec) => ResolvedContractKind::StringPredicate(spec),
                    Err(diagnostic) => {
                        diagnostics.push(diagnostic);
                        continue;
                    }
                }
            } else {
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
                match parse_anchored_ascii_regex(&binding.name, pattern) {
                    Ok(regex_spec) => ResolvedContractKind::StringPredicate(DomainPredicateSpec {
                        display_pattern: regex_spec.raw_pattern.clone(),
                        nullable: false,
                        length_guards: Vec::new(),
                        match_any: vec![regex_spec],
                        negated_guards: Vec::new(),
                    }),
                    Err(diagnostic) => {
                        diagnostics.push(diagnostic);
                        continue;
                    }
                }
            };

            let type_name = match normalize_type_name(&binding.name) {
                Ok(name) => name,
                Err(diagnostic) => {
                    diagnostics.push(diagnostic);
                    continue;
                }
            };
            if let Some(existing) = by_type_name.get(&type_name) {
                if existing.kind != kind {
                    diagnostics.push(
                        Diagnostic::new(
                            DiagnosticCode::DuplicateArtifactIdentity,
                            REQUIREMENT_CODEGEN_NAME,
                            "vein.codegen.type_name",
                            "conflicting domain-type definitions for the same normalized type name",
                        )
                        .with_detail("type_name", type_name)
                        .with_detail("first_pattern", existing.kind.display_pattern())
                        .with_detail("second_pattern", kind.display_pattern()),
                    );
                }
                continue;
            }
            let const_name = to_screaming_snake_case(&type_name);
            if let Some((first_type, first_binding)) = by_const_name.get(&const_name) {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::DuplicateArtifactIdentity,
                        REQUIREMENT_CODEGEN_NAME,
                        "vein.codegen.const_name",
                        "distinct domain-type names collide on the same TypeScript SCREAMING_SNAKE_CASE constant name",
                    )
                    .with_detail("const_name", const_name)
                    .with_detail("first_type", first_type.clone())
                    .with_detail("first_binding", first_binding.clone())
                    .with_detail("second_type", type_name)
                    .with_detail("second_binding", binding.name.clone()),
                );
                continue;
            }
            by_const_name.insert(const_name, (type_name.clone(), binding.name.clone()));
            by_type_name.insert(
                type_name.clone(),
                ResolvedContract {
                    type_name,
                    binding_name: binding.name.clone(),
                    source_path: file.source_envelope.path.clone(),
                    kind,
                },
            );
        }
    }

    if diagnostics.is_empty() && by_type_name.is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingInput,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.contracts",
            "no domain-type contracts found in Nickel manifest",
        ));
    }

    // Validate cross-references across structured records.
    if diagnostics.is_empty() {
        let mut string_types = BTreeSet::new();
        let mut bitmask_types = BTreeSet::new();
        let mut enum_types = BTreeSet::new();
        let mut bounded_int_types = BTreeSet::new();
        let mut records: BTreeMap<String, &RecordSchemaSpec> = BTreeMap::new();
        for (name, contract) in &by_type_name {
            match &contract.kind {
                ResolvedContractKind::StringPredicate(_) => {
                    string_types.insert(name.clone());
                }
                ResolvedContractKind::Structured(StructuredTypeSpec::Bitmask(_)) => {
                    bitmask_types.insert(name.clone());
                }
                ResolvedContractKind::Structured(StructuredTypeSpec::Enum(_)) => {
                    enum_types.insert(name.clone());
                }
                ResolvedContractKind::Structured(StructuredTypeSpec::BoundedInt(_)) => {
                    bounded_int_types.insert(name.clone());
                }
                ResolvedContractKind::Structured(StructuredTypeSpec::Record(rec)) => {
                    records.insert(name.clone(), rec);
                }
            }
        }
        diagnostics.extend(validate_bundle_record_references(&BundleTypeIndex {
            string_types: &string_types,
            bitmask_types: &bitmask_types,
            enum_types: &enum_types,
            bounded_int_types: &bounded_int_types,
            records: &records,
        }));
    }

    for required in required_types {
        if !by_type_name.contains_key(required) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingInput,
                    REQUIREMENT_FLEET_SPINE_CODEGEN,
                    "vein.codegen.required_type",
                    format!("required fleet domain type `{required}` is missing from Nickel contract bundle"),
                )
                .with_detail("required_type", required.clone()),
            );
        }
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
        // Generated harness / shared core types
        "DomainTypeError"
            // Rust prelude & imported trait/type names
            | "String"
            | "Result"
            | "Option"
            | "Self"
            | "Error"
            | "Deref"
            | "AsRef"
            | "TryFrom"
            | "From"
            | "Into"
            | "TryInto"
            | "Clone"
            | "Copy"
            | "Eq"
            | "PartialEq"
            | "Ord"
            | "PartialOrd"
            | "Hash"
            | "Debug"
            | "Display"
            | "Default"
            | "Drop"
            | "Iterator"
            | "Vec"
            | "Box"
            | "BTreeMap"
            | "Send"
            | "Sync"
            | "Serialize"
            | "Deserialize"
            // TypeScript / ECMAScript built-ins
            | "Object"
            | "Number"
            | "Boolean"
            | "Symbol"
            | "Array"
            | "Record"
            | "Map"
            | "Set"
            | "Function"
            | "RegExp"
            | "Date"
            | "Promise"
            | "BigInt"
            // Lean 4 core types & universe keywords
            | "Nat"
            | "Bool"
            | "List"
            | "UInt8"
            | "Type"
            | "Prop"
            | "Sort"
            | "ByteArray"
    )
}

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
fn render_rust_module(
    contracts: &[ResolvedContract],
    schema_blake3: &Blake3Hex,
    serde_mode: RustSerdeMode,
    emit_module: bool,
) -> String {
    let mut needs_string = false;
    let mut needs_vec = false;
    let mut needs_map = false;
    let mut needs_deref = false;
    for contract in contracts {
        match &contract.kind {
            ResolvedContractKind::StringPredicate(_) => {
                needs_string = true;
                needs_deref = true;
            }
            ResolvedContractKind::Structured(spec) => {
                let (s, v, m) = structured_rust_import_needs(spec);
                needs_string |= s;
                needs_vec |= v;
                needs_map |= m;
            }
        }
    }

    let mut out = String::new();
    if emit_module {
        out.push_str("#![cfg_attr(\n");
        out.push_str("    dylint_lib = \"octet\",\n");
        out.push_str("    allow(\n");
        out.push_str("        tigerstyle::assertion_density,\n");
        out.push_str("        tigerstyle::excessive_file_length,\n");
        out.push_str("        tigerstyle::function_length,\n");
        out.push_str("        tigerstyle::non_trait_imports,\n");
        out.push_str("        reason = \"Generated #![no_std] fleet domain types from canonical Nickel schema.\"\n");
        out.push_str("    )\n");
        out.push_str(")]\n\n");
    } else {
        out.push_str("#![no_std]\n");
        out.push_str("#![forbid(unsafe_code)]\n\n");
    }
    out.push_str("//! Generated by `kamacite-validate generate-domain-types`\n");
    out.push_str("//! (`kamacite.domain-types-codegen.v1`). Do not edit by hand.\n\n");
    if !emit_module {
        out.push_str("extern crate alloc;\n\n");
    }
    if needs_map {
        out.push_str("use alloc::collections::BTreeMap;\n");
    }
    if needs_string {
        out.push_str("use alloc::string::String;\n");
    }
    if needs_vec {
        out.push_str("use alloc::vec::Vec;\n");
    }
    out.push_str("use core::fmt;\n");
    if needs_deref {
        out.push_str("use core::ops::Deref;\n");
    }
    out.push('\n');
    let schema_lit = escape_rust_string(schema_blake3.as_str());
    out.push_str("/// Canonical BLAKE3 digest of the input Nickel contract schema.\n");
    let _ = writeln!(out, "pub const SCHEMA_BLAKE3: &str = {schema_lit};\n");
    out.push_str("/// Error returned when a candidate value violates a domain-type contract.\n");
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
        match &contract.kind {
            ResolvedContractKind::StringPredicate(spec) => {
                render_rust_newtype(&mut out, contract, spec, serde_mode);
            }
            ResolvedContractKind::Structured(spec) => {
                render_rust_structured_item(&mut out, spec, serde_mode);
            }
        }
    }
    out
}

#[cfg(feature = "std")]
fn count_segment_char_classes(segments: &[RegexSegment]) -> usize {
    segments
        .iter()
        .map(|seg| match seg {
            RegexSegment::Literal(_) => 0,
            RegexSegment::CharClass { .. } | RegexSegment::DelimitedRepeat { .. } => 1,
            RegexSegment::OptionalGroup(inner) => count_segment_char_classes(inner),
        })
        .sum()
}

#[cfg(feature = "std")]
fn rust_byte_fn_name(prefix: &str, seg_idx: usize, use_simple_name: bool) -> String {
    if use_simple_name {
        "is_valid_byte".to_string()
    } else if prefix.is_empty() {
        format!("is_valid_seg_{seg_idx}_byte")
    } else {
        format!("is_valid_{prefix}_seg_{seg_idx}_byte")
    }
}

#[cfg(feature = "std")]
fn render_rust_segment_byte_fns(
    out: &mut String,
    segments: &[RegexSegment],
    prefix: &str,
    use_simple_name: bool,
) {
    for (seg_idx, segment) in segments.iter().enumerate() {
        match segment {
            RegexSegment::OptionalGroup(inner) => {
                let sub_prefix = if prefix.is_empty() {
                    format!("opt_{seg_idx}")
                } else {
                    format!("{prefix}_opt_{seg_idx}")
                };
                render_rust_segment_byte_fns(out, inner, &sub_prefix, false);
            }
            _ => {
                if let Some(class) = segment_char_class(segment) {
                    let fn_name = rust_byte_fn_name(prefix, seg_idx, use_simple_name);
                    out.push_str("\n    #[inline]\n");
                    let _ = writeln!(out, "    pub const fn {fn_name}(b: u8) -> bool {{");
                    let _ = writeln!(out, "        {}", render_rust_char_class_expr(class));
                    out.push_str("    }\n");
                }
            }
        }
    }
}

#[cfg(feature = "std")]
fn render_rust_newtype(
    out: &mut String,
    contract: &ResolvedContract,
    spec: &DomainPredicateSpec,
    serde_mode: RustSerdeMode,
) {
    let name = &contract.type_name;
    let pattern_lit = escape_rust_string(&spec.display_pattern);
    let single_alt_simple =
        spec.match_any.len() == 1 && count_segment_char_classes(&spec.match_any[0].segments) <= 1;

    let _ = write!(
        out,
        "\n/// Validated domain newtype for Nickel contract `{}` (`{}`).\n",
        contract.binding_name, spec.display_pattern
    );
    out.push_str("#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]\n");
    let _ = writeln!(out, "pub struct {name}(String);\n");
    let _ = writeln!(out, "impl {name} {{");
    let _ = writeln!(out, "    pub const PATTERN: &'static str = {pattern_lit};");

    if spec.match_any.len() == 1 {
        render_rust_segment_byte_fns(out, &spec.match_any[0].segments, "", single_alt_simple);
    } else {
        for (alt_idx, alt_spec) in spec.match_any.iter().enumerate() {
            let prefix = format!("alt_{alt_idx}");
            render_rust_segment_byte_fns(out, &alt_spec.segments, &prefix, false);
            let _ = writeln!(out, "\n    fn is_valid_alt_{alt_idx}(s: &str) -> bool {{");
            out.push_str("        let rest = s.as_bytes();\n");
            render_rust_segments_body(out, &alt_spec.segments, &prefix, false);
            out.push_str("    }\n");
        }
    }

    out.push_str("\n    pub fn is_valid(s: &str) -> bool {\n");
    render_rust_is_valid_body(out, spec, single_alt_simple);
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

    if spec.nullable {
        out.push_str(
            "    pub fn parse_optional(opt: Option<&str>) -> Result<Option<Self>, DomainTypeError> {\n",
        );
        out.push_str("        match opt {\n");
        out.push_str("            None => Ok(None),\n");
        out.push_str("            Some(value) => Self::new(value).map(Some),\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");
    }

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

    if serde_mode != RustSerdeMode::None {
        out.push('\n');
        if serde_mode == RustSerdeMode::FeatureGated {
            out.push_str("#[cfg(feature = \"serde\")]\n");
        }
        let _ = writeln!(out, "impl serde::Serialize for {name} {{");
        out.push_str("    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>\n");
        out.push_str("    where\n");
        out.push_str("        S: serde::Serializer,\n");
        out.push_str("    {\n");
        out.push_str("        serializer.serialize_str(self.as_str())\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        if serde_mode == RustSerdeMode::FeatureGated {
            out.push_str("#[cfg(feature = \"serde\")]\n");
        }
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

#[cfg(feature = "std")]
fn render_rust_is_valid_body(
    out: &mut String,
    spec: &DomainPredicateSpec,
    single_alt_simple: bool,
) {
    for guard in &spec.length_guards {
        let reject_cond = match (guard.op, guard.value) {
            (LengthOp::Gt, 0) => "s.is_empty()".to_string(),
            (LengthOp::Gt, n) => format!("s.len() <= {n}"),
            (LengthOp::Ge, n) => format!("s.len() < {n}"),
            (LengthOp::Lt, n) => format!("s.len() >= {n}"),
            (LengthOp::Le, n) => format!("s.len() > {n}"),
            (LengthOp::Eq, n) => format!("s.len() != {n}"),
        };
        let _ = writeln!(out, "        if {reject_cond} {{");
        out.push_str("            return false;\n");
        out.push_str("        }\n");
    }
    for guard in &spec.negated_guards {
        match guard {
            NegatedPathGuard::NoLeadingSlash => {
                out.push_str("        if s.as_bytes().starts_with(b\"/\") {\n");
                out.push_str("            return false;\n");
                out.push_str("        }\n");
            }
            NegatedPathGuard::NoParentDirSegment => {
                out.push_str(
                    "        if s.as_bytes().split(|&b| b == b'/').any(|part| part == b\"..\") {\n",
                );
                out.push_str("            return false;\n");
                out.push_str("        }\n");
            }
        }
    }
    if spec.match_any.is_empty() {
        out.push_str("        true\n");
    } else if spec.match_any.len() == 1 {
        out.push_str("        let rest = s.as_bytes();\n");
        render_rust_segments_body(out, &spec.match_any[0].segments, "", single_alt_simple);
    } else {
        let calls: Vec<String> = (0..spec.match_any.len())
            .map(|idx| format!("Self::is_valid_alt_{idx}(s)"))
            .collect();
        let _ = writeln!(out, "        {}", calls.join(" || "));
    }
}

#[cfg(feature = "std")]
fn render_rust_segments_body(
    out: &mut String,
    segments: &[RegexSegment],
    prefix: &str,
    use_simple_name: bool,
) {
    let last_idx = segments.len().saturating_sub(1);
    for (seg_idx, segment) in segments.iter().enumerate() {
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
                let byte_fn = rust_byte_fn_name(prefix, seg_idx, use_simple_name);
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
                let byte_fn = rust_byte_fn_name(prefix, seg_idx, use_simple_name);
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
            RegexSegment::OptionalGroup(inner) => {
                out.push_str("        if rest.is_empty() {\n");
                out.push_str("            return true;\n");
                out.push_str("        }\n");
                let sub_prefix = if prefix.is_empty() {
                    format!("opt_{seg_idx}")
                } else {
                    format!("{prefix}_opt_{seg_idx}")
                };
                render_rust_segments_body(out, inner, &sub_prefix, false);
            }
        }
    }
}

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
fn render_rust_char_class_expr(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => "b.is_ascii() && b != b'\\n' && b != b'\\r'".to_string(),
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

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
fn render_typescript_module(contracts: &[ResolvedContract], schema_blake3: &Blake3Hex) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by kamacite-validate generate-domain-types (kamacite.domain-types-codegen.v1).\n",
    );
    out.push_str("// Do not edit by hand; regenerate from source Nickel contracts.\n\n");
    let schema_lit = escape_rust_string(schema_blake3.as_str());
    let _ = writeln!(out, "export const SCHEMA_BLAKE3 = {schema_lit} as const;");

    for contract in contracts {
        let spec = match &contract.kind {
            ResolvedContractKind::StringPredicate(spec) => spec,
            ResolvedContractKind::Structured(structured_spec) => {
                render_ts_structured_item(&mut out, structured_spec);
                continue;
            }
        };
        let name = &contract.type_name;
        let const_prefix = to_screaming_snake_case(name);
        let pattern_lit = escape_rust_string(&spec.display_pattern);

        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "export type {name} = string & {{ readonly __brand: \"{name}\" }};"
        );
        if spec.nullable {
            let _ = writeln!(out, "export type {name}Option = {name} | null;");
        }
        let _ = writeln!(
            out,
            "export const {const_prefix}_PATTERN = {pattern_lit} as const;"
        );

        let mut checks: Vec<String> = Vec::new();
        for guard in &spec.length_guards {
            let op_js = match guard.op {
                LengthOp::Gt => ">",
                LengthOp::Ge => ">=",
                LengthOp::Lt => "<",
                LengthOp::Le => "<=",
                LengthOp::Eq => "===",
            };
            checks.push(format!("s.length {op_js} {}", guard.value));
        }
        for guard in &spec.negated_guards {
            match guard {
                NegatedPathGuard::NoLeadingSlash => {
                    checks.push("!s.startsWith(\"/\")".to_string());
                }
                NegatedPathGuard::NoParentDirSegment => {
                    checks.push("!s.split(\"/\").includes(\"..\")".to_string());
                }
            }
        }
        if spec.match_any.len() == 1 {
            let js_regex = escape_js_regex_literal(&spec.match_any[0].raw_pattern);
            let _ = writeln!(out, "const {const_prefix}_RE = /{js_regex}/;");
            checks.push(format!("{const_prefix}_RE.test(s)"));
        } else if spec.match_any.len() > 1 {
            let mut alt_tests = Vec::with_capacity(spec.match_any.len());
            for (alt_idx, alt_spec) in spec.match_any.iter().enumerate() {
                let js_regex = escape_js_regex_literal(&alt_spec.raw_pattern);
                let _ = writeln!(out, "const {const_prefix}_ALT_{alt_idx}_RE = /{js_regex}/;");
                alt_tests.push(format!("{const_prefix}_ALT_{alt_idx}_RE.test(s)"));
            }
            checks.push(format!("({})", alt_tests.join(" || ")));
        }

        let condition = if checks.is_empty() {
            "true".to_string()
        } else {
            checks.join(" && ")
        };

        let _ = writeln!(out, "export function is{name}(s: string): s is {name} {{");
        let _ = writeln!(out, "  return {condition};");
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

        if spec.nullable {
            let _ = writeln!(
                out,
                "export function is{name}Option(v: string | null): v is {name}Option {{"
            );
            let _ = writeln!(out, "  return v === null || is{name}(v);");
            out.push_str("}\n");
            let _ = writeln!(
                out,
                "export function parse{name}Option(v: string | null): {name}Option {{"
            );
            out.push_str("  if (v === null) {\n");
            out.push_str("    return null;\n");
            out.push_str("  }\n");
            let _ = writeln!(out, "  return parse{name}(v);");
            out.push_str("}\n");
        }
    }

    out
}

/// Canonical ASCII non-newline character class emitted in TypeScript regexes
/// for [`CharClass::AnyNonNewline`], matching `0x00..=0x7F` excluding `\n`
/// (`0x0A`) and `\r` (`0x0D`).
pub const TS_ASCII_NON_NEWLINE_CLASS: &str = "[\\x00-\\x09\\x0b\\x0c\\x0e-\\x7f]";

#[cfg(feature = "std")]
fn escape_js_regex_literal(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut escaped = false;
    let mut in_char_class = false;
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
        if in_char_class {
            if ch == ']' {
                in_char_class = false;
            }
            if ch == '/' {
                out.push_str("\\/");
            } else {
                out.push(ch);
            }
            continue;
        }
        if ch == '[' {
            in_char_class = true;
            out.push(ch);
        } else if ch == '.' {
            out.push_str(TS_ASCII_NON_NEWLINE_CLASS);
        } else if ch == '/' {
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

#[cfg(feature = "std")]
fn render_lean_certificate(contracts: &[ResolvedContract], schema_blake3: &Blake3Hex) -> String {
    let mut out = String::new();
    out.push_str("-- Generated by kamacite-validate generate-domain-types\n");
    out.push_str("-- Schema: kamacite.domain-types-codegen.v1\n");
    out.push_str("-- Strict 3-axiom kernel compatibility: propext, Classical.choice, Quot.sound\n");
    out.push_str("-- Zero sorry, zero custom axiom.\n\n");
    out.push_str("namespace KamaciteDomainTypesEquiv\n\n");
    let schema_lit = escape_rust_string(schema_blake3.as_str());
    let _ = writeln!(out, "def SCHEMA_BLAKE3 : String := {schema_lit}\n");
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
    out.push_str("      parts.all (fun part => lenOk part.length && part.all byteOk)\n\n");
    out.push_str("def rustNoLeadingSlash (bytes : List UInt8) : Bool :=\n");
    out.push_str("  !(match bytes with | b :: _ => b == (47 : UInt8) | [] => false)\n\n");
    out.push_str("def nickelNoLeadingSlash (bytes : List UInt8) : Bool :=\n");
    out.push_str("  (listStripPrefix [(47 : UInt8)] bytes).isNone\n\n");
    out.push_str("theorem equiv_no_leading_slash (bytes : List UInt8) :\n");
    out.push_str("    rustNoLeadingSlash bytes = nickelNoLeadingSlash bytes := by\n");
    out.push_str("  cases bytes with\n");
    out.push_str("  | nil => rfl\n");
    out.push_str("  | cons b rest =>\n");
    out.push_str("    unfold rustNoLeadingSlash nickelNoLeadingSlash listStripPrefix\n");
    out.push_str("    by_cases h : b = (47 : UInt8)\n");
    out.push_str("    · subst h; rfl\n");
    out.push_str("    · simp [h]\n\n");
    out.push_str("def rustNoParentDirSegment (bytes : List UInt8) : Bool :=\n");
    out.push_str(
        "  !(splitOnByte (47 : UInt8) bytes).any (fun part => part == [(46 : UInt8), (46 : UInt8)])\n\n",
    );
    out.push_str("def nickelNoParentDirSegment (bytes : List UInt8) : Bool :=\n");
    out.push_str(
        "  (splitOnByte (47 : UInt8) bytes).all (fun part => part != [(46 : UInt8), (46 : UInt8)])\n\n",
    );
    out.push_str("theorem list_not_any_eq_all_not {α : Type} (p : α → Bool) :\n");
    out.push_str("    ∀ xs : List α, (!(xs.any p)) = xs.all (fun x => !(p x))\n");
    out.push_str("  | [] => rfl\n");
    out.push_str("  | x :: xs => by\n");
    out.push_str(
        "    simp only [List.any, List.all, Bool.not_or, list_not_any_eq_all_not p xs]\n\n",
    );
    out.push_str("theorem equiv_no_parent_dir_segment (bytes : List UInt8) :\n");
    out.push_str("    rustNoParentDirSegment bytes = nickelNoParentDirSegment bytes := by\n");
    out.push_str("  unfold rustNoParentDirSegment nickelNoParentDirSegment\n");
    out.push_str(
        "  simpa [bne] using list_not_any_eq_all_not (fun part => part == [(46 : UInt8), (46 : UInt8)]) (splitOnByte (47 : UInt8) bytes)\n",
    );

    for contract in contracts {
        match &contract.kind {
            ResolvedContractKind::StringPredicate(spec) => {
                render_lean_contract_cert(&mut out, contract, spec);
            }
            ResolvedContractKind::Structured(spec) => {
                render_lean_structured_cert(&mut out, spec);
            }
        }
    }

    out.push_str("\nend KamaciteDomainTypesEquiv\n");
    out
}

#[cfg(feature = "std")]
fn lean_seg_suffix(prefix: &str, seg_idx: usize, use_simple: bool) -> String {
    if use_simple {
        String::new()
    } else if prefix.is_empty() {
        format!("_seg{seg_idx}")
    } else {
        format!("_{prefix}_seg{seg_idx}")
    }
}

#[cfg(feature = "std")]
fn render_lean_segment_lemmas(
    out: &mut String,
    name: &str,
    segments: &[RegexSegment],
    prefix: &str,
    use_simple: bool,
    rewrite_hyps: &mut Vec<(String, String, String, String)>,
) {
    let last_idx = segments.len().saturating_sub(1);
    for (seg_idx, segment) in segments.iter().enumerate() {
        if let RegexSegment::OptionalGroup(inner) = segment {
            let sub_prefix = if prefix.is_empty() {
                format!("opt{seg_idx}")
            } else {
                format!("{prefix}_opt{seg_idx}")
            };
            render_lean_segment_lemmas(out, name, inner, &sub_prefix, false, rewrite_hyps);
            continue;
        }
        let Some((class, quantifier)) = segment_class_and_quantifier(segment) else {
            continue;
        };
        let suffix = lean_seg_suffix(prefix, seg_idx, use_simple);
        let hyp_tag = if prefix.is_empty() {
            format!("{seg_idx}")
        } else {
            format!("{prefix}_{seg_idx}")
        };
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
            format!("h_byte_{hyp_tag}"),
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
        let is_last = seg_idx == last_idx;
        let uses_len_fn = is_last
            || !matches!(
                segment,
                RegexSegment::CharClass {
                    quantifier: Quantifier::Exact(_),
                    ..
                }
            );
        if uses_len_fn {
            rewrite_hyps.push((format!("h_len_{hyp_tag}"), rust_len, nickel_len, equiv_len));
        }
    }
}

#[cfg(feature = "std")]
fn render_lean_length_guards_expr(guards: &[LengthGuard]) -> String {
    let clauses: Vec<String> = guards
        .iter()
        .map(|guard| match guard.op {
            LengthOp::Gt => format!("decide ({} < n)", guard.value),
            LengthOp::Ge => format!("decide ({} <= n)", guard.value),
            LengthOp::Lt => format!("decide (n < {})", guard.value),
            LengthOp::Le => format!("decide (n <= {})", guard.value),
            LengthOp::Eq => format!("decide (n = {})", guard.value),
        })
        .collect();
    clauses.join(" && ")
}

#[cfg(feature = "std")]
fn render_lean_contract_cert(
    out: &mut String,
    contract: &ResolvedContract,
    spec: &DomainPredicateSpec,
) {
    let name = &contract.type_name;
    let _ = writeln!(
        out,
        "\n-- Contract `{}`: `{}`",
        contract.binding_name, spec.display_pattern
    );

    let mut top_rewrites: Vec<String> = Vec::new();
    let mut rust_clauses: Vec<String> = Vec::new();
    let mut nickel_clauses: Vec<String> = Vec::new();

    if !spec.length_guards.is_empty() {
        let guard_expr = render_lean_length_guards_expr(&spec.length_guards);
        let _ = writeln!(out, "def rust_{name}_guard_len_ok (n : Nat) : Bool :=");
        let _ = writeln!(out, "  {guard_expr}\n");
        let _ = writeln!(out, "def nickel_{name}_guard_len_ok (n : Nat) : Bool :=");
        let _ = writeln!(out, "  {guard_expr}\n");
        let _ = writeln!(out, "theorem equiv_{name}_guard_len :");
        let _ = writeln!(
            out,
            "    ∀ n : Nat, rust_{name}_guard_len_ok n = nickel_{name}_guard_len_ok n := by"
        );
        out.push_str("  intro n\n");
        out.push_str("  rfl\n");
        rust_clauses.push(format!("rust_{name}_guard_len_ok bytes.length"));
        nickel_clauses.push(format!("nickel_{name}_guard_len_ok bytes.length"));
        top_rewrites.push(format!("equiv_{name}_guard_len"));
    }

    for guard in &spec.negated_guards {
        match guard {
            NegatedPathGuard::NoLeadingSlash => {
                rust_clauses.push("rustNoLeadingSlash bytes".to_string());
                nickel_clauses.push("nickelNoLeadingSlash bytes".to_string());
                top_rewrites.push("equiv_no_leading_slash".to_string());
            }
            NegatedPathGuard::NoParentDirSegment => {
                rust_clauses.push("rustNoParentDirSegment bytes".to_string());
                nickel_clauses.push("nickelNoParentDirSegment bytes".to_string());
                top_rewrites.push("equiv_no_parent_dir_segment".to_string());
            }
        }
    }

    let mut inline_funext_hyps: Vec<(String, String, String, String)> = Vec::new();
    if spec.match_any.len() == 1 {
        let regex_spec = &spec.match_any[0];
        let use_simple = count_segment_char_classes(&regex_spec.segments) <= 1;
        render_lean_segment_lemmas(
            out,
            name,
            &regex_spec.segments,
            "",
            use_simple,
            &mut inline_funext_hyps,
        );
        let rust_ctx = LeanSegmentsRenderCtx {
            name,
            side: "rust",
            prefix: "",
            use_simple,
            var_prefix: "s",
        };
        let nickel_ctx = LeanSegmentsRenderCtx {
            name,
            side: "nickel",
            prefix: "",
            use_simple,
            var_prefix: "s",
        };
        let rust_expr = render_lean_segments_expr(&regex_spec.segments, &rust_ctx, 0, "bytes");
        let nickel_expr = render_lean_segments_expr(&regex_spec.segments, &nickel_ctx, 0, "bytes");
        rust_clauses.push(rust_expr);
        nickel_clauses.push(nickel_expr);
    } else if spec.match_any.len() > 1 {
        let mut rust_alts = Vec::with_capacity(spec.match_any.len());
        let mut nickel_alts = Vec::with_capacity(spec.match_any.len());
        for (alt_idx, alt_spec) in spec.match_any.iter().enumerate() {
            let prefix = format!("alt{alt_idx}");
            let var_prefix = format!("a{alt_idx}_s");
            let mut alt_hyps: Vec<(String, String, String, String)> = Vec::new();
            render_lean_segment_lemmas(
                out,
                name,
                &alt_spec.segments,
                &prefix,
                false,
                &mut alt_hyps,
            );
            let rust_ctx = LeanSegmentsRenderCtx {
                name,
                side: "rust",
                prefix: &prefix,
                use_simple: false,
                var_prefix: &var_prefix,
            };
            let nickel_ctx = LeanSegmentsRenderCtx {
                name,
                side: "nickel",
                prefix: &prefix,
                use_simple: false,
                var_prefix: &var_prefix,
            };
            let rust_alt_expr =
                render_lean_segments_expr(&alt_spec.segments, &rust_ctx, 0, "bytes");
            let nickel_alt_expr =
                render_lean_segments_expr(&alt_spec.segments, &nickel_ctx, 0, "bytes");
            let _ = writeln!(
                out,
                "\ndef rust_{name}_alt{alt_idx}_valid (bytes : List UInt8) : Bool :="
            );
            let _ = writeln!(out, "  {rust_alt_expr}\n");
            let _ = writeln!(
                out,
                "def nickel_{name}_alt{alt_idx}_valid (bytes : List UInt8) : Bool :="
            );
            let _ = writeln!(out, "  {nickel_alt_expr}\n");
            let _ = writeln!(
                out,
                "theorem equiv_{name}_alt{alt_idx}_valid (bytes : List UInt8) :"
            );
            let _ = writeln!(
                out,
                "    rust_{name}_alt{alt_idx}_valid bytes = nickel_{name}_alt{alt_idx}_valid bytes := by"
            );
            let _ = writeln!(
                out,
                "  unfold rust_{name}_alt{alt_idx}_valid nickel_{name}_alt{alt_idx}_valid"
            );
            if alt_hyps.is_empty() {
                out.push_str("  rfl\n");
            } else {
                let mut hyp_names = Vec::with_capacity(alt_hyps.len());
                for (hyp_name, lhs, rhs, equiv_thm) in &alt_hyps {
                    let _ = writeln!(
                        out,
                        "  have {hyp_name} : {lhs} = {rhs} := funext {equiv_thm}"
                    );
                    hyp_names.push(hyp_name.as_str());
                }
                let _ = writeln!(out, "  rw [{}]", hyp_names.join(", "));
            }
            rust_alts.push(format!("rust_{name}_alt{alt_idx}_valid bytes"));
            nickel_alts.push(format!("nickel_{name}_alt{alt_idx}_valid bytes"));
            top_rewrites.push(format!("equiv_{name}_alt{alt_idx}_valid"));
        }
        rust_clauses.push(format!("({})", rust_alts.join(" || ")));
        nickel_clauses.push(format!("({})", nickel_alts.join(" || ")));
    }

    let rust_val_expr = if rust_clauses.is_empty() {
        "true".to_string()
    } else {
        rust_clauses.join(" && ")
    };
    let nickel_val_expr = if nickel_clauses.is_empty() {
        "true".to_string()
    } else {
        nickel_clauses.join(" && ")
    };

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
    if inline_funext_hyps.is_empty() && top_rewrites.is_empty() {
        out.push_str("  rfl\n");
    } else {
        let mut all_rewrites: Vec<String> =
            Vec::with_capacity(inline_funext_hyps.len() + top_rewrites.len());
        for (hyp_name, lhs, rhs, equiv_thm) in &inline_funext_hyps {
            let _ = writeln!(
                out,
                "  have {hyp_name} : {lhs} = {rhs} := funext {equiv_thm}"
            );
            all_rewrites.push(hyp_name.clone());
        }
        all_rewrites.extend(top_rewrites);
        let _ = writeln!(out, "  rw [{}]", all_rewrites.join(", "));
    }

    if spec.nullable {
        let _ = writeln!(
            out,
            "\ndef rust_{name}_opt_valid (opt : Option (List UInt8)) : Bool :="
        );
        out.push_str("  match opt with\n");
        out.push_str("  | none => true\n");
        let _ = writeln!(out, "  | some bytes => rust_{name}_valid bytes\n");
        let _ = writeln!(
            out,
            "def nickel_{name}_opt_valid (opt : Option (List UInt8)) : Bool :="
        );
        out.push_str("  match opt with\n");
        out.push_str("  | none => true\n");
        let _ = writeln!(out, "  | some bytes => nickel_{name}_valid bytes\n");
        let _ = writeln!(
            out,
            "theorem equiv_{name}_opt_valid (opt : Option (List UInt8)) :"
        );
        let _ = writeln!(
            out,
            "    rust_{name}_opt_valid opt = nickel_{name}_opt_valid opt := by"
        );
        out.push_str("  cases opt with\n");
        out.push_str("  | none => rfl\n");
        let _ = writeln!(out, "  | some bytes => exact equiv_{name}_valid bytes");
    }
}

#[cfg(feature = "std")]
struct LeanSegmentsRenderCtx<'a> {
    name: &'a str,
    side: &'a str,
    prefix: &'a str,
    use_simple: bool,
    var_prefix: &'a str,
}

#[cfg(feature = "std")]
fn render_lean_segments_expr(
    segments: &[RegexSegment],
    ctx: &LeanSegmentsRenderCtx<'_>,
    seg_idx: usize,
    cur_var: &str,
) -> String {
    let Some(segment) = segments.get(seg_idx) else {
        return format!("{cur_var}.isEmpty");
    };
    let is_last = seg_idx + 1 == segments.len();
    let next_var = format!("{}{}", ctx.var_prefix, seg_idx + 1);
    let suffix = lean_seg_suffix(ctx.prefix, seg_idx, ctx.use_simple);
    let byte_fn = format!("{}_{}{suffix}_byte", ctx.side, ctx.name);
    let len_fn = format!("{}_{}{suffix}_len_ok", ctx.side, ctx.name);

    match segment {
        RegexSegment::Literal(lit) => {
            let pfx_bytes = format_lean_byte_list(lit.as_bytes());
            let cont = render_lean_segments_expr(segments, ctx, seg_idx + 1, &next_var);
            format!(
                "(match listStripPrefix {pfx_bytes} {cur_var} with | none => false | some {next_var} => {cont})"
            )
        }
        RegexSegment::CharClass { quantifier, .. } => {
            if is_last {
                format!("({len_fn} {cur_var}.length && {cur_var}.all {byte_fn})")
            } else if let Quantifier::Exact(len) = quantifier {
                let cont = render_lean_segments_expr(segments, ctx, seg_idx + 1, &next_var);
                format!(
                    "(if decide ({len} <= {cur_var}.length) && ({cur_var}.take {len}).all {byte_fn} then let {next_var} := {cur_var}.drop {len}; {cont} else false)"
                )
            } else {
                let len_var = format!("{}_k{seg_idx}", ctx.var_prefix);
                let cont = render_lean_segments_expr(segments, ctx, seg_idx + 1, &next_var);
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
                let len_var = format!("{}_k{seg_idx}", ctx.var_prefix);
                let cont = render_lean_segments_expr(segments, ctx, seg_idx + 1, &next_var);
                format!(
                    "(let {len_var} := takeWhileLen (fun b => b == ({delimiter} : UInt8) || {byte_fn} b) {cur_var}; if matchDelimited ({delimiter} : UInt8) {byte_fn} {len_fn} {min_groups} ({cur_var}.take {len_var}) then let {next_var} := {cur_var}.drop {len_var}; {cont} else false)"
                )
            }
        }
        RegexSegment::OptionalGroup(inner) => {
            let sub_prefix = if ctx.prefix.is_empty() {
                format!("opt{seg_idx}")
            } else {
                format!("{}_opt{seg_idx}", ctx.prefix)
            };
            let sub_var_prefix = format!("{}_opt{seg_idx}_", ctx.var_prefix);
            let sub_ctx = LeanSegmentsRenderCtx {
                name: ctx.name,
                side: ctx.side,
                prefix: &sub_prefix,
                use_simple: false,
                var_prefix: &sub_var_prefix,
            };
            let inner_expr = render_lean_segments_expr(inner, &sub_ctx, 0, cur_var);
            format!("(if {cur_var}.isEmpty then true else {inner_expr})")
        }
    }
}

#[cfg(feature = "std")]
fn render_lean_u8_predicate(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => {
            "(b <= (127 : UInt8) && b != (10 : UInt8) && b != (13 : UInt8))".to_string()
        }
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

#[cfg(feature = "std")]
fn render_lean_nat_predicate(class: &CharClass) -> String {
    match class {
        CharClass::AnyNonNewline => "(n <= 127 && n != 10 && n != 13)".to_string(),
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

#[cfg(feature = "std")]
fn render_lean_len_expr(quantifier: &Quantifier) -> String {
    match quantifier {
        Quantifier::Exact(len) => format!("decide (n = {len})"),
        Quantifier::Range { min, max } => format!("decide ({min} <= n && n <= {max})"),
        Quantifier::AtLeast(min) => format!("decide ({min} <= n)"),
        Quantifier::ZeroOrMore => "true".to_string(),
    }
}

#[cfg(feature = "std")]
fn format_lean_byte_list(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(|b| format!("({b} : UInt8)")).collect();
    format!("[{}]", items.join(", "))
}

#[cfg(feature = "std")]
const fn segment_char_class(segment: &RegexSegment) -> Option<&CharClass> {
    match segment {
        RegexSegment::Literal(_) | RegexSegment::OptionalGroup(_) => None,
        RegexSegment::CharClass { class, .. } | RegexSegment::DelimitedRepeat { class, .. } => {
            Some(class)
        }
    }
}

#[cfg(feature = "std")]
const fn segment_class_and_quantifier(segment: &RegexSegment) -> Option<(&CharClass, &Quantifier)> {
    match segment {
        RegexSegment::Literal(_) | RegexSegment::OptionalGroup(_) => None,
        RegexSegment::CharClass { class, quantifier } => Some((class, quantifier)),
        RegexSegment::DelimitedRepeat {
            class,
            elem_quantifier,
            ..
        } => Some((class, elem_quantifier)),
    }
}

// ---------------------------------------------------------------------------
// 4. Structured record schema codegen (`#![no_std]` Rust + TypeScript)
// ---------------------------------------------------------------------------

/// Field type admitted in structured record schema codegen.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum RecordFieldType {
    /// Validated string domain newtype name (e.g. `Blake3Hex`, `SafeAbsolutePath`).
    DomainType(String),
    /// Declared policy bitmask type name (e.g. `RescueGuardPolicy`, `MantleSealPolicy`).
    BitmaskRef(String),
    /// Declared closed enum type name (e.g. `SymlinkClass`, `RisingTideProvenanceClass`).
    EnumRef(String),
    /// Declared bounded integer type name (e.g. `QuorumThreshold`).
    BoundedIntRef(String),
    /// Declared nested structured record type name.
    RecordRef(String),
    /// Plain string field (`String` / `string`).
    String,
    /// Boolean field (`bool` / `boolean`).
    Bool,
    /// Unsigned 8-bit integer (`u8` / `number`).
    U8,
    /// Unsigned 16-bit integer (`u16` / `number`).
    U16,
    /// Unsigned 32-bit integer (`u32` / `number`).
    U32,
    /// Unsigned 64-bit integer (`u64` / `number`).
    U64,
    /// Signed 32-bit integer (`i32` / `number`).
    I32,
    /// Inline bounded unsigned 8-bit integer (`min..=max`).
    BoundedU8 { min: u8, max: u8 },
    /// Inline bounded unsigned 16-bit integer (`min..=max`).
    BoundedU16 { min: u16, max: u16 },
    /// Inline bounded unsigned 32-bit integer (`min..=max`).
    BoundedU32 { min: u32, max: u32 },
    /// Inline bounded unsigned 64-bit integer (`min..=max`).
    BoundedU64 { min: u64, max: u64 },
    /// Optional field (`Option<T>` / `T | undefined`).
    Optional(Box<RecordFieldType>),
    /// Ordered list (`Vec<T>` / `readonly T[]`).
    List(Box<RecordFieldType>),
    /// Sorted string-keyed map (`BTreeMap<String, V>` / `Record<string, V>`).
    StringMap(Box<RecordFieldType>),
}

/// Single field entry in a [`RecordSchemaSpec`].
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct RecordFieldSpec {
    pub name: String,
    pub field_type: RecordFieldType,
    pub doc: Option<String>,
}

/// Structured record schema specification for `#![no_std]` Rust + TypeScript codegen.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct RecordSchemaSpec {
    pub type_name: String,
    pub schema_version: Option<String>,
    pub doc: Option<String>,
    pub fields: Vec<RecordFieldSpec>,
}

/// Deterministic Rust + TypeScript artifacts generated by [`generate_record_schema`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordSchemaCodegenOutput {
    pub type_name: String,
    pub rust_source: String,
    pub ts_source: String,
}

/// Generates a `#![no_std]` + `alloc` Rust struct with `#[serde(deny_unknown_fields)]`
/// and a matching TypeScript `interface` + strict runtime validator (rejecting unknown
/// fields and prototype-chain spoofing) from a [`RecordSchemaSpec`].
pub fn generate_record_schema(
    spec: &RecordSchemaSpec,
) -> Result<RecordSchemaCodegenOutput, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let type_name = match normalize_type_name(&spec.type_name) {
        Ok(name) => name,
        Err(diag) => {
            diagnostics.push(diag);
            String::new()
        }
    };
    if !type_name.is_empty() && type_name != spec.type_name {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::NonCanonicalInput,
                REQUIREMENT_CODEGEN_NAME,
                "vein.codegen.record.type_name",
                "record schema type_name must already be canonical PascalCase",
            )
            .with_detail("type_name", spec.type_name.clone())
            .with_detail("expected", type_name.clone()),
        );
    }
    if spec.fields.is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingInput,
            REQUIREMENT_CODEGEN_INPUT,
            "vein.codegen.record.fields",
            "record schema must declare at least one field",
        ));
    }

    let mut seen_fields: BTreeSet<String> = BTreeSet::new();
    for field in &spec.fields {
        if !is_valid_snake_field_name(&field.name) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.field_name",
                    "record field name must be a non-empty lowercase ASCII snake_case identifier",
                )
                .with_detail("field", field.name.clone()),
            );
        } else if !seen_fields.insert(field.name.clone()) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.field_name",
                    "duplicate field name in record schema",
                )
                .with_detail("field", field.name.clone()),
            );
        }
        validate_record_field_type(&field.name, &field.field_type, &mut diagnostics);
    }

    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }

    let rust_source = render_record_rust(spec);
    let ts_source = render_record_typescript(spec);
    Ok(RecordSchemaCodegenOutput {
        type_name,
        rust_source,
        ts_source,
    })
}

fn is_valid_snake_field_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return false;
    }
    !matches!(
        name,
        "type"
            | "match"
            | "fn"
            | "let"
            | "struct"
            | "enum"
            | "impl"
            | "mod"
            | "pub"
            | "use"
            | "ref"
            | "self"
            | "super"
            | "crate"
            | "async"
            | "await"
            | "in"
            | "for"
            | "if"
            | "else"
            | "loop"
            | "while"
            | "return"
            | "const"
            | "static"
            | "constructor"
            | "prototype"
            | "__proto__"
    )
}

fn validate_record_field_type(
    field_name: &str,
    field_type: &RecordFieldType,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match field_type {
        RecordFieldType::DomainType(name)
        | RecordFieldType::BitmaskRef(name)
        | RecordFieldType::EnumRef(name)
        | RecordFieldType::BoundedIntRef(name)
        | RecordFieldType::RecordRef(name) => match normalize_type_name(name) {
            Ok(normalized) => {
                if normalized != *name {
                    diagnostics.push(
                        Diagnostic::new(
                            DiagnosticCode::NonCanonicalInput,
                            REQUIREMENT_CODEGEN_NAME,
                            "vein.codegen.record.domain_type",
                            "record DomainType field must already be canonical PascalCase",
                        )
                        .with_detail("field", field_name.to_string())
                        .with_detail("domain_type", name.clone())
                        .with_detail("expected", normalized),
                    );
                }
            }
            Err(diag) => {
                diagnostics.push(diag.with_detail("field", field_name.to_string()));
            }
        },
        RecordFieldType::BoundedU8 { min, max } if min > max => {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.bounded_int",
                    format!("bounded u8 field `{field_name}` min ({min}) must be <= max ({max})"),
                )
                .with_detail("field", field_name.to_string()),
            );
        }
        RecordFieldType::BoundedU16 { min, max } if min > max => {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.bounded_int",
                    format!("bounded u16 field `{field_name}` min ({min}) must be <= max ({max})"),
                )
                .with_detail("field", field_name.to_string()),
            );
        }
        RecordFieldType::BoundedU32 { min, max } if min > max => {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.bounded_int",
                    format!("bounded u32 field `{field_name}` min ({min}) must be <= max ({max})"),
                )
                .with_detail("field", field_name.to_string()),
            );
        }
        RecordFieldType::BoundedU64 { min, max } if min > max => {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.bounded_int",
                    format!("bounded u64 field `{field_name}` min ({min}) must be <= max ({max})"),
                )
                .with_detail("field", field_name.to_string()),
            );
        }
        RecordFieldType::Optional(inner)
        | RecordFieldType::List(inner)
        | RecordFieldType::StringMap(inner) => {
            validate_record_field_type(field_name, inner, diagnostics);
        }
        RecordFieldType::String
        | RecordFieldType::Bool
        | RecordFieldType::U8
        | RecordFieldType::U16
        | RecordFieldType::U32
        | RecordFieldType::U64
        | RecordFieldType::I32
        | RecordFieldType::BoundedU8 { .. }
        | RecordFieldType::BoundedU16 { .. }
        | RecordFieldType::BoundedU32 { .. }
        | RecordFieldType::BoundedU64 { .. } => {}
    }
}

fn field_type_needs(field_type: &RecordFieldType) -> (bool, bool, bool) {
    match field_type {
        RecordFieldType::String => (true, false, false),
        RecordFieldType::List(inner) => {
            let (s, _, m) = field_type_needs(inner);
            (s, true, m)
        }
        RecordFieldType::StringMap(inner) => {
            let (_, v, _) = field_type_needs(inner);
            (true, v, true)
        }
        RecordFieldType::Optional(inner) => field_type_needs(inner),
        RecordFieldType::DomainType(_)
        | RecordFieldType::BitmaskRef(_)
        | RecordFieldType::EnumRef(_)
        | RecordFieldType::BoundedIntRef(_)
        | RecordFieldType::RecordRef(_)
        | RecordFieldType::Bool
        | RecordFieldType::U8
        | RecordFieldType::U16
        | RecordFieldType::U32
        | RecordFieldType::U64
        | RecordFieldType::I32
        | RecordFieldType::BoundedU8 { .. }
        | RecordFieldType::BoundedU16 { .. }
        | RecordFieldType::BoundedU32 { .. }
        | RecordFieldType::BoundedU64 { .. } => (false, false, false),
    }
}

fn render_record_rust_type(field_type: &RecordFieldType) -> String {
    match field_type {
        RecordFieldType::DomainType(name)
        | RecordFieldType::BitmaskRef(name)
        | RecordFieldType::EnumRef(name)
        | RecordFieldType::BoundedIntRef(name)
        | RecordFieldType::RecordRef(name) => name.clone(),
        RecordFieldType::String => "String".to_string(),
        RecordFieldType::Bool => "bool".to_string(),
        RecordFieldType::U8 | RecordFieldType::BoundedU8 { .. } => "u8".to_string(),
        RecordFieldType::U16 | RecordFieldType::BoundedU16 { .. } => "u16".to_string(),
        RecordFieldType::U32 | RecordFieldType::BoundedU32 { .. } => "u32".to_string(),
        RecordFieldType::U64 | RecordFieldType::BoundedU64 { .. } => "u64".to_string(),
        RecordFieldType::I32 => "i32".to_string(),
        RecordFieldType::Optional(inner) => format!("Option<{}>", render_record_rust_type(inner)),
        RecordFieldType::List(inner) => format!("Vec<{}>", render_record_rust_type(inner)),
        RecordFieldType::StringMap(inner) => {
            format!("BTreeMap<String, {}>", render_record_rust_type(inner))
        }
    }
}

fn render_record_rust(spec: &RecordSchemaSpec) -> String {
    let mut needs_string = false;
    let mut needs_vec = false;
    let mut needs_map = false;
    for field in &spec.fields {
        let (s, v, m) = field_type_needs(&field.field_type);
        needs_string |= s;
        needs_vec |= v;
        needs_map |= m;
    }

    let mut out = String::new();
    out.push_str("#![no_std]\n");
    out.push_str("#![forbid(unsafe_code)]\n\n");
    out.push_str("//! Generated structured record schema (`kamacite.domain-types-codegen.v1`).\n");
    out.push_str("//! Do not edit by hand.\n\n");
    out.push_str("extern crate alloc;\n\n");
    if needs_map {
        out.push_str("use alloc::collections::BTreeMap;\n");
    }
    if needs_string {
        out.push_str("use alloc::string::String;\n");
    }
    if needs_vec {
        out.push_str("use alloc::vec::Vec;\n");
    }
    if needs_map || needs_string || needs_vec {
        out.push('\n');
    }

    if let Some(doc) = spec.doc.as_deref() {
        push_rust_doc_comment(&mut out, "", doc);
    }
    out.push_str("#[derive(Clone, Debug, Eq, PartialEq)]\n");
    out.push_str(
        "#[cfg_attr(feature = \"serde\", derive(serde::Serialize, serde::Deserialize))]\n",
    );
    out.push_str("#[cfg_attr(feature = \"serde\", serde(deny_unknown_fields))]\n");
    let _ = writeln!(out, "pub struct {} {{", spec.type_name);
    for field in &spec.fields {
        if let Some(doc) = field.doc.as_deref() {
            push_rust_doc_comment(&mut out, "    ", doc);
        }
        if matches!(field.field_type, RecordFieldType::Optional(_)) {
            out.push_str(
                "    #[cfg_attr(feature = \"serde\", serde(default, skip_serializing_if = \"Option::is_none\"))]\n",
            );
        }
        let rust_ty = render_record_rust_type(&field.field_type);
        let _ = writeln!(out, "    pub {}: {rust_ty},", field.name);
    }
    out.push_str("}\n");

    if let Some(schema_version) = spec.schema_version.as_deref() {
        let lit = escape_rust_string(schema_version);
        let _ = writeln!(out, "\nimpl {} {{", spec.type_name);
        let _ = writeln!(out, "    pub const SCHEMA_VERSION: &'static str = {lit};");
        out.push_str("}\n");
    }

    out
}

fn push_rust_doc_comment(out: &mut String, indent: &str, doc: &str) {
    for line in doc.lines() {
        if line.is_empty() {
            let _ = writeln!(out, "{indent}///");
        } else {
            let _ = writeln!(out, "{indent}/// {line}");
        }
    }
}

fn render_record_ts_type(field_type: &RecordFieldType) -> String {
    match field_type {
        RecordFieldType::DomainType(name)
        | RecordFieldType::BitmaskRef(name)
        | RecordFieldType::EnumRef(name)
        | RecordFieldType::BoundedIntRef(name)
        | RecordFieldType::RecordRef(name) => name.clone(),
        RecordFieldType::String => "string".to_string(),
        RecordFieldType::Bool => "boolean".to_string(),
        RecordFieldType::U8
        | RecordFieldType::U16
        | RecordFieldType::U32
        | RecordFieldType::U64
        | RecordFieldType::I32
        | RecordFieldType::BoundedU8 { .. }
        | RecordFieldType::BoundedU16 { .. }
        | RecordFieldType::BoundedU32 { .. }
        | RecordFieldType::BoundedU64 { .. } => "number".to_string(),
        RecordFieldType::Optional(inner) => format!("{} | undefined", render_record_ts_type(inner)),
        RecordFieldType::List(inner) => format!("readonly ({})[]", render_record_ts_type(inner)),
        RecordFieldType::StringMap(inner) => {
            format!("Record<string, {}>", render_record_ts_type(inner))
        }
    }
}

fn render_record_ts_check(expr: &str, field_type: &RecordFieldType) -> String {
    match field_type {
        RecordFieldType::DomainType(name) => {
            format!("(typeof {expr} === \"string\" && is{name}({expr}))")
        }
        RecordFieldType::BitmaskRef(name)
        | RecordFieldType::EnumRef(name)
        | RecordFieldType::BoundedIntRef(name)
        | RecordFieldType::RecordRef(name) => {
            format!("is{name}({expr})")
        }
        RecordFieldType::String => format!("typeof {expr} === \"string\""),
        RecordFieldType::Bool => format!("typeof {expr} === \"boolean\""),
        RecordFieldType::U8 => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= 0 && {expr} <= 255)"
            )
        }
        RecordFieldType::U16 => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= 0 && {expr} <= 65535)"
            )
        }
        RecordFieldType::U32 => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= 0 && {expr} <= 4294967295)"
            )
        }
        RecordFieldType::I32 => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= -2147483648 && {expr} <= 2147483647)"
            )
        }
        RecordFieldType::U64 => {
            format!("(typeof {expr} === \"number\" && Number.isSafeInteger({expr}) && {expr} >= 0)")
        }
        RecordFieldType::BoundedU8 { min, max } => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= {min} && {expr} <= {max})"
            )
        }
        RecordFieldType::BoundedU16 { min, max } => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= {min} && {expr} <= {max})"
            )
        }
        RecordFieldType::BoundedU32 { min, max } => {
            format!(
                "(typeof {expr} === \"number\" && Number.isInteger({expr}) && {expr} >= {min} && {expr} <= {max})"
            )
        }
        RecordFieldType::BoundedU64 { min, max } => {
            format!(
                "(typeof {expr} === \"number\" && Number.isSafeInteger({expr}) && {expr} >= {min} && {expr} <= {max})"
            )
        }
        RecordFieldType::Optional(inner) => {
            format!(
                "({expr} === undefined || {})",
                render_record_ts_check(expr, inner)
            )
        }
        RecordFieldType::List(inner) => {
            format!(
                "(Array.isArray({expr}) && {expr}.every((item) => {}))",
                render_record_ts_check("item", inner)
            )
        }
        RecordFieldType::StringMap(inner) => {
            format!(
                "(typeof {expr} === \"object\" && {expr} !== null && !Array.isArray({expr}) && Object.values({expr} as Record<string, unknown>).every((val) => {}))",
                render_record_ts_check("val", inner)
            )
        }
    }
}

fn render_record_typescript(spec: &RecordSchemaSpec) -> String {
    let name = &spec.type_name;
    let const_prefix = to_screaming_snake_case(name);
    let mut out = String::new();
    out.push_str("// Generated structured record schema (kamacite.domain-types-codegen.v1).\n");
    out.push_str("// Do not edit by hand.\n\n");

    if let Some(schema_version) = spec.schema_version.as_deref() {
        let lit = escape_rust_string(schema_version);
        let _ = writeln!(
            out,
            "export const {const_prefix}_SCHEMA_VERSION = {lit} as const;\n"
        );
    }

    let _ = writeln!(out, "export interface {name} {{");
    for field in &spec.fields {
        match &field.field_type {
            RecordFieldType::Optional(inner) => {
                let ts_ty = render_record_ts_type(inner);
                let _ = writeln!(out, "  readonly {}?: {ts_ty};", field.name);
            }
            other => {
                let ts_ty = render_record_ts_type(other);
                let _ = writeln!(out, "  readonly {}: {ts_ty};", field.name);
            }
        }
    }
    out.push_str("}\n\n");

    let key_lits: Vec<String> = spec
        .fields
        .iter()
        .map(|f| escape_rust_string(&f.name))
        .collect();
    let _ = writeln!(
        out,
        "const {const_prefix}_KNOWN_KEYS = new Set<string>([{}]);\n",
        key_lits.join(", ")
    );

    let _ = writeln!(
        out,
        "export function is{name}(value: unknown): value is {name} {{"
    );
    out.push_str(
        "  if (typeof value !== \"object\" || value === null || Array.isArray(value)) {\n",
    );
    out.push_str("    return false;\n");
    out.push_str("  }\n");
    out.push_str("  const obj = value as Record<string, unknown>;\n");
    out.push_str("  for (const key of Object.keys(obj)) {\n");
    let _ = writeln!(out, "    if (!{const_prefix}_KNOWN_KEYS.has(key)) {{");
    out.push_str("      return false;\n");
    out.push_str("    }\n");
    out.push_str("  }\n");
    for field in &spec.fields {
        let key_lit = escape_rust_string(&field.name);
        let expr = format!("obj[{key_lit}]");
        let has_own = format!("Object.prototype.hasOwnProperty.call(obj, {key_lit})");
        if field.name == "schema"
            && let Some(_ver) = spec.schema_version.as_deref()
        {
            let _ = writeln!(
                out,
                "  if (!{has_own} || {expr} !== {const_prefix}_SCHEMA_VERSION) {{ return false; }}"
            );
            continue;
        }
        if let RecordFieldType::Optional(inner) = &field.field_type {
            let inner_check = render_record_ts_check(&expr, inner);
            let _ = writeln!(
                out,
                "  if ({has_own} && !({expr} === undefined || {inner_check})) {{ return false; }}"
            );
            continue;
        }
        let check = render_record_ts_check(&expr, &field.field_type);
        let _ = writeln!(out, "  if (!{has_own} || !({check})) {{ return false; }}");
    }
    out.push_str("  return true;\n");
    out.push_str("}\n\n");

    let _ = writeln!(
        out,
        "export function parse{name}(value: unknown): {name} {{"
    );
    let _ = writeln!(out, "  if (!is{name}(value)) {{");
    let _ = writeln!(
        out,
        "    throw new Error(\"invalid {name}: payload failed schema validation\");"
    );
    out.push_str("  }\n");
    out.push_str("  return value;\n");
    out.push_str("}\n");

    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn generates_structured_record_schema_for_fleet_contracts() -> Result<(), String> {
        let flake_replay = RecordSchemaSpec {
            type_name: "FlakeReplayRecord".to_string(),
            schema_version: Some("mantle.flake-replay.v1".to_string()),
            doc: Some(
                "Canonical Mantle flake-replay metadata bundle.\nSecond doc line must stay commented."
                    .to_string(),
            ),
            fields: vec![
                RecordFieldSpec {
                    name: "schema".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "target".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "test_name".to_string(),
                    field_type: RecordFieldType::Optional(Box::new(RecordFieldType::String)),
                    doc: Some("Optional test name.\nLine two.".to_string()),
                },
                RecordFieldSpec {
                    name: "bundle_blake3".to_string(),
                    field_type: RecordFieldType::DomainType("Blake3Hex".to_string()),
                    doc: Some("64-character lowercase BLAKE3 hex digest.".to_string()),
                },
                RecordFieldSpec {
                    name: "replay_bundle_path".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "attempts".to_string(),
                    field_type: RecordFieldType::U8,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "flaked_then_passed".to_string(),
                    field_type: RecordFieldType::Bool,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "exit_code".to_string(),
                    field_type: RecordFieldType::Optional(Box::new(RecordFieldType::I32)),
                    doc: None,
                },
                RecordFieldSpec {
                    name: "seed".to_string(),
                    field_type: RecordFieldType::Optional(Box::new(RecordFieldType::U64)),
                    doc: None,
                },
                RecordFieldSpec {
                    name: "cockpit_index_key".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
            ],
        };
        let out = generate_record_schema(&flake_replay).map_err(|diags| format!("{diags:?}"))?;
        assert!(out.rust_source.starts_with("#![no_std]\n"));
        assert!(out.rust_source.contains("extern crate alloc;"));
        assert!(out.rust_source.contains(
            "/// Canonical Mantle flake-replay metadata bundle.\n/// Second doc line must stay commented.\n"
        ));
        assert!(
            out.rust_source
                .contains("    /// Optional test name.\n    /// Line two.\n")
        );
        assert!(
            out.rust_source
                .contains("#[cfg_attr(feature = \"serde\", serde(deny_unknown_fields))]")
        );
        assert!(out.rust_source.contains("pub struct FlakeReplayRecord {"));
        assert!(out.rust_source.contains("pub bundle_blake3: Blake3Hex,"));
        assert!(
            out.rust_source
                .contains("pub const SCHEMA_VERSION: &'static str = \"mantle.flake-replay.v1\";")
        );
        assert!(out.ts_source.contains(
            "export const FLAKE_REPLAY_RECORD_SCHEMA_VERSION = \"mantle.flake-replay.v1\" as const;"
        ));
        assert!(
            out.ts_source
                .contains("export interface FlakeReplayRecord {")
        );
        assert!(out.ts_source.contains("readonly bundle_blake3: Blake3Hex;"));
        assert!(
            out.ts_source
                .contains("if (!FLAKE_REPLAY_RECORD_KNOWN_KEYS.has(key))")
        );
        assert!(out.ts_source.contains(
            "if (!Object.prototype.hasOwnProperty.call(obj, \"schema\") || obj[\"schema\"] !== FLAKE_REPLAY_RECORD_SCHEMA_VERSION)"
        ));
        assert!(out.ts_source.contains(
            "if (!Object.prototype.hasOwnProperty.call(obj, \"bundle_blake3\") || !((typeof obj[\"bundle_blake3\"] === \"string\" && isBlake3Hex(obj[\"bundle_blake3\"]))))"
        ));
        assert!(out.ts_source.contains(
            "if (Object.prototype.hasOwnProperty.call(obj, \"test_name\") && !(obj[\"test_name\"] === undefined || typeof obj[\"test_name\"] === \"string\"))"
        ));

        let pubkeys = RecordSchemaSpec {
            type_name: "TrustedSourceGatePubkeysFile".to_string(),
            schema_version: Some("onix.source-gate-pubkeys.v1".to_string()),
            doc: None,
            fields: vec![
                RecordFieldSpec {
                    name: "schema".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "pubkeys".to_string(),
                    field_type: RecordFieldType::StringMap(Box::new(RecordFieldType::String)),
                    doc: None,
                },
                RecordFieldSpec {
                    name: "revoked_keys".to_string(),
                    field_type: RecordFieldType::List(Box::new(RecordFieldType::String)),
                    doc: None,
                },
            ],
        };
        let pubkeys_out = generate_record_schema(&pubkeys).map_err(|diags| format!("{diags:?}"))?;
        assert!(
            pubkeys_out
                .rust_source
                .contains("use alloc::collections::BTreeMap;")
        );
        assert!(
            pubkeys_out
                .rust_source
                .contains("pub pubkeys: BTreeMap<String, String>,")
        );
        assert!(
            pubkeys_out
                .ts_source
                .contains("readonly pubkeys: Record<string, string>;")
        );

        let bad = RecordSchemaSpec {
            type_name: "BTreeMap".to_string(),
            schema_version: None,
            doc: None,
            fields: vec![
                RecordFieldSpec {
                    name: "id".to_string(),
                    field_type: RecordFieldType::DomainType("foo-bar".to_string()),
                    doc: None,
                },
                RecordFieldSpec {
                    name: "id".to_string(),
                    field_type: RecordFieldType::DomainType("blake3_hex".to_string()),
                    doc: None,
                },
                RecordFieldSpec {
                    name: "constructor".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "prototype".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
                RecordFieldSpec {
                    name: "__proto__".to_string(),
                    field_type: RecordFieldType::String,
                    doc: None,
                },
            ],
        };
        let Err(diags) = generate_record_schema(&bad) else {
            return Err("expected invalid record schema to fail closed".to_string());
        };
        assert!(
            diags.iter().any(|d| d.field == "vein.codegen.type_name"
                && d.code == DiagnosticCode::NonCanonicalInput),
            "expected reserved BTreeMap type_name diagnostic: {diags:?}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d.field == "vein.codegen.record.domain_type"
                    && d.details.get("domain_type").map(String::as_str) == Some("foo-bar")),
            "expected non-PascalCase DomainType(foo-bar) diagnostic: {diags:?}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d.field == "vein.codegen.record.domain_type"
                    && d.details.get("domain_type").map(String::as_str) == Some("blake3_hex")),
            "expected non-PascalCase DomainType(blake3_hex) diagnostic: {diags:?}"
        );
        for forbidden_field in ["constructor", "prototype", "__proto__"] {
            assert!(
                diags
                    .iter()
                    .any(|d| d.field == "vein.codegen.record.field_name"
                        && d.details.get("field").map(String::as_str) == Some(forbidden_field)),
                "expected forbidden field `{forbidden_field}` to be rejected: {diags:?}"
            );
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "std"))]
mod std_tests {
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
            ..DomainTypesCodegenOptions::default()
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
                ..DomainTypesCodegenOptions::default()
            };
            assert!(
                generate_domain_types_with_options(&manifest, &bad_opts).is_err(),
                "expected invalid crate name `{bad_name}` to fail closed"
            );
        }
        Ok(())
    }

    #[test]
    fn parses_and_evaluates_optional_groups_and_rejects_invalid_ones() -> Result<(), String> {
        let cairn_path =
            parse_anchored_ascii_regex("CairnPath", r"^\.cairn(/[A-Za-z0-9][A-Za-z0-9._/-]*)?$")
                .map_err(|diag| diag.message)?;
        assert!(cairn_path.matches(".cairn"));
        assert!(cairn_path.matches(".cairn/a"));
        assert!(cairn_path.matches(".cairn/changes/w44/proposal.md"));
        assert!(!cairn_path.matches(""));
        assert!(!cairn_path.matches(".cairn/"));
        assert!(!cairn_path.matches(".cairn/.hidden"));
        assert!(!cairn_path.matches(".cairn-other"));
        assert!(!cairn_path.matches("cairn/a"));

        let opt_ext = parse_anchored_ascii_regex("OptExt", r"^[a-z]+(\.[a-z]+)?$")
            .map_err(|diag| diag.message)?;
        assert!(opt_ext.matches("foo"));
        assert!(opt_ext.matches("foo.bar"));
        assert!(!opt_ext.matches("foo."));
        assert!(!opt_ext.matches("foo.bar.baz"));
        assert!(!opt_ext.matches(".bar"));

        for bad in [
            r"^a(b)?c$",
            r"^[a-z]+([a-z]+)?$",
            r"^\.cairn((/[a-z]+)?)?$",
            r"^\.cairn()?",
            r"^\.cairn(/[a-z]+)??$",
        ] {
            assert!(
                parse_anchored_ascii_regex("BadOpt", bad).is_err(),
                "expected invalid optional group `{bad}` to fail closed"
            );
        }
        Ok(())
    }

    #[test]
    fn generates_all_five_fleet_predicate_idioms_and_fails_closed_on_unsupported()
    -> Result<(), String> {
        let source_envelope =
            VeinSourceEnvelope::from_bytes("fleet.ncl", VEIN_NICKEL_LANGUAGE, b"{}\n")
                .map_err(|error| error.to_string())?;
        let make_binding = |name: &str, json: serde_json::Value| -> NickelContractBinding {
            let value_json = json.to_string();
            NickelContractBinding {
                name: name.to_string(),
                value_identity: compute_identity(
                    IdentityDomain::CanonicalValue,
                    value_json.as_bytes(),
                ),
                value_json,
                regex_patterns: Vec::new(),
            }
        };
        let manifest = NickelContractsManifest {
            schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION.to_string(),
            canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
            evaluator_id: "nickel-reference-cli:1.11.0".to_string(),
            passed: true,
            manifest_identity: compute_identity(IdentityDomain::Receipt, b"fleet-5-idioms"),
            preserves_bytes: Vec::new(),
            files: vec![EvaluatedNickelContractFile {
                source_envelope: source_envelope.clone(),
                value_identity: Some(compute_identity(IdentityDomain::CanonicalValue, b"{}")),
                evaluated_value: Some(serde_json::json!({})),
                bindings: vec![
                    make_binding(
                        "OptionalBlake3Hex",
                        serde_json::json!({
                            "__kamacite_predicate": "v1",
                            "nullable": true,
                            "length_guards": [],
                            "match_any": ["^[0-9a-f]{64}$"],
                            "not_match": []
                        }),
                    ),
                    make_binding(
                        "SafePolicyPath",
                        serde_json::json!({
                            "__kamacite_predicate": "v1",
                            "nullable": false,
                            "length_guards": [
                                { "op": "gt", "value": 0 },
                                { "op": "le", "value": 256 }
                            ],
                            "match_any": ["^[.A-Za-z0-9][A-Za-z0-9._/-]*$"],
                            "not_match": []
                        }),
                    ),
                    make_binding(
                        "SafeRelativePath",
                        serde_json::json!({
                            "__kamacite_predicate": "v1",
                            "nullable": false,
                            "length_guards": [{ "op": "gt", "value": 0 }],
                            "match_any": [
                                "^[A-Za-z0-9][A-Za-z0-9._/-]*$",
                                "^\\.cairn(/[A-Za-z0-9][A-Za-z0-9._/-]*)?$"
                            ],
                            "not_match": []
                        }),
                    ),
                    make_binding(
                        "RootRelativePath",
                        serde_json::json!({
                            "__kamacite_predicate": "v1",
                            "nullable": false,
                            "length_guards": [{ "op": "gt", "value": 0 }],
                            "match_any": [],
                            "not_match": ["^/", "(^|/)\\.\\.(/|$)"]
                        }),
                    ),
                ],
                error: None,
            }],
            non_claims: vec!["test".to_string()],
        };

        let output = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        assert!(
            output
                .rust_source
                .contains("pub fn parse_optional(opt: Option<&str>)")
        );
        assert!(output.rust_source.contains("if s.is_empty()"));
        assert!(output.rust_source.contains("if s.len() > 256"));
        assert!(
            output
                .rust_source
                .contains("Self::is_valid_alt_0(s) || Self::is_valid_alt_1(s)")
        );
        assert!(
            output
                .rust_source
                .contains("s.as_bytes().starts_with(b\"/\")")
        );
        assert!(output.rust_source.contains("any(|part| part == b\"..\")"));

        assert!(
            output
                .ts_source
                .contains("export type OptionalBlake3HexOption = OptionalBlake3Hex | null;")
        );
        assert!(
            output
                .ts_source
                .contains("export function isOptionalBlake3HexOption(")
        );
        assert!(output.ts_source.contains("s.length > 0 && s.length <= 256"));
        assert!(
            output
                .ts_source
                .contains("!s.startsWith(\"/\") && !s.split(\"/\").includes(\"..\")")
        );

        assert!(
            output
                .lean_source
                .contains("theorem equiv_OptionalBlake3Hex_opt_valid")
        );
        assert!(
            output
                .lean_source
                .contains("theorem equiv_SafePolicyPath_guard_len")
        );
        assert!(
            output
                .lean_source
                .contains("theorem equiv_SafeRelativePath_alt0_valid")
        );
        assert!(
            output
                .lean_source
                .contains("theorem equiv_SafeRelativePath_alt1_valid")
        );
        assert!(
            output
                .lean_source
                .contains("theorem equiv_RootRelativePath_valid")
        );
        let audit = audit_lean_proof_source(&output.lean_source);
        assert_eq!(audit.sorry_count, 0);
        assert_eq!(audit.custom_axiom_count, 0);

        // Fail closed on unknown negated regex guard and unsupported clauses.
        for bad_payload in [
            serde_json::json!({
                "__kamacite_predicate": "v1",
                "nullable": false,
                "length_guards": [],
                "match_any": [],
                "not_match": ["^foo$"]
            }),
            serde_json::json!({
                "__kamacite_predicate": "v1",
                "unsupported": true,
                "detail": "value != \"admin\""
            }),
            serde_json::json!({
                "__kamacite_predicate": "v1",
                "nullable": false,
                "length_guards": [{ "op": "neq", "value": 3 }],
                "match_any": ["^[a-z]+$"],
                "not_match": []
            }),
        ] {
            let bad_manifest = NickelContractsManifest {
                files: vec![EvaluatedNickelContractFile {
                    source_envelope: source_envelope.clone(),
                    value_identity: Some(compute_identity(IdentityDomain::CanonicalValue, b"{}")),
                    evaluated_value: Some(serde_json::json!({})),
                    bindings: vec![make_binding("BadContract", bad_payload)],
                    error: None,
                }],
                ..manifest.clone()
            };
            assert!(
                generate_domain_types(&bad_manifest).is_err(),
                "expected unsupported structured predicate to fail closed"
            );
        }
        Ok(())
    }

    #[test]
    fn any_non_newline_aligns_rust_utf8_ts_utf16_and_lean_strictly_on_ascii() -> Result<(), String>
    {
        let manifest = sample_manifest(vec![("ShortLine", "^.{1,4}$")])?;
        let output = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;

        assert!(
            output
                .rust_source
                .contains("b.is_ascii() && b != b'\\n' && b != b'\\r'"),
            "Rust predicate must restrict AnyNonNewline to ASCII:\n{}",
            output.rust_source
        );
        assert!(
            output
                .ts_source
                .contains("const SHORT_LINE_RE = /^[\\x00-\\x09\\x0b\\x0c\\x0e-\\x7f]{1,4}$/;"),
            "TS regex must emit ASCII non-newline class:\n{}",
            output.ts_source
        );
        assert!(
            output
                .lean_source
                .contains("(b <= (127 : UInt8) && b != (10 : UInt8) && b != (13 : UInt8))"),
            "Lean UInt8 predicate must bound <= 127:\n{}",
            output.lean_source
        );
        assert!(
            output
                .lean_source
                .contains("(n <= 127 && n != 10 && n != 13)"),
            "Lean Nat predicate must bound <= 127:\n{}",
            output.lean_source
        );

        let spec =
            parse_anchored_ascii_regex("ShortLine", "^.{1,4}$").map_err(|diag| diag.message)?;
        let ts_accepts = |s: &str| {
            let units: Vec<u16> = s.encode_utf16().collect();
            (1..=4).contains(&units.len())
                && units
                    .iter()
                    .all(|&u| u <= 0x007F && u != 0x000A && u != 0x000D)
        };
        for rejected in ["", "é", "😀", "aé", "a😀", "hello", "a\nb", "a\rb"] {
            assert!(!spec.matches(rejected), "Rust must reject {rejected:?}");
            assert!(!ts_accepts(rejected), "TS must reject {rejected:?}");
        }
        for accepted in ["a", "abcd", "x y", "\t!~"] {
            assert!(spec.matches(accepted), "Rust must accept {accepted:?}");
            assert!(ts_accepts(accepted), "TS must accept {accepted:?}");
        }
        Ok(())
    }

    #[test]
    fn rejects_typescript_screaming_snake_constant_collisions() -> Result<(), String> {
        let manifest = sample_manifest(vec![("foo_bar", "^[a-z]+$"), ("FOOBar", "^[0-9]+$")])?;
        let Err(diagnostics) = generate_domain_types(&manifest) else {
            return Err("expected foo_bar + FOOBar TS constant collision to fail".to_string());
        };
        assert!(
            diagnostics.iter().any(|diag| {
                diag.code == DiagnosticCode::DuplicateArtifactIdentity
                    && diag.field == "vein.codegen.const_name"
            }),
            "expected DuplicateArtifactIdentity on vein.codegen.const_name, got: {diagnostics:?}"
        );
        Ok(())
    }

    #[test]
    fn rejects_reserved_rust_ts_and_lean_identifiers() -> Result<(), String> {
        for reserved in [
            "deref",
            "try_from",
            "as_ref",
            "from",
            "clone",
            "eq",
            "ord",
            "hash",
            "debug",
            "display",
            "vec",
            "box",
            "BTreeMap",
            "copy",
            "send",
            "sync",
            "symbol",
            "array",
            "record",
            "map",
            "set",
            "function",
            "type",
            "prop",
            "sort",
            "byte_array",
        ] {
            let manifest = sample_manifest(vec![(reserved, "^[a-z]+$")])?;
            let Err(diagnostics) = generate_domain_types(&manifest) else {
                return Err(format!(
                    "expected reserved identifier `{reserved}` to be rejected"
                ));
            };
            assert!(
                diagnostics
                    .iter()
                    .any(|diag| diag.code == DiagnosticCode::NonCanonicalInput
                        && diag.field == "vein.codegen.type_name"),
                "expected NonCanonicalInput for reserved `{reserved}`, got: {diagnostics:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn validates_policy_bitmasks_enums_and_bounded_ints_and_rejects_invalid_layouts()
    -> Result<(), String> {
        let valid_u32 = PolicyBitmaskSpec {
            type_name: "SamplePolicy".to_string(),
            width: BitmaskWidth::U32,
            endianness: BitmaskEndianness::Little,
            flags: vec![
                BitmaskFlagSpec {
                    name: "ALLOW_A".to_string(),
                    bit: 0,
                    doc: None,
                },
                BitmaskFlagSpec {
                    name: "ALLOW_B".to_string(),
                    bit: 4,
                    doc: None,
                },
            ],
            reserved_zero_mask: Some(0xffff_fffe ^ (1u64 << 4)),
            doc: None,
        };
        let validated =
            validate_policy_bitmask(&valid_u32).map_err(|diags| format!("{diags:?}"))?;
        assert_eq!(validated.defined_mask, 0x0000_0011);
        assert_eq!(validated.reserved_zero_mask, 0xffff_ffee);

        // Overlapping bit position 4 fails closed.
        let mut overlap = valid_u32.clone();
        overlap.flags.push(BitmaskFlagSpec {
            name: "COLLIDING_FLAG".to_string(),
            bit: 4,
            doc: None,
        });
        let Err(overlap_diags) = validate_policy_bitmask(&overlap) else {
            return Err("expected overlapping bitmask bit 4 to fail closed".to_string());
        };
        assert!(
            overlap_diags
                .iter()
                .any(|d| d.field == "vein.codegen.bitmask.bit_overlap"
                    && d.code == DiagnosticCode::DuplicateArtifactIdentity),
            "expected bit_overlap diagnostic, got: {overlap_diags:?}"
        );

        // Out-of-range bit shift (bit 32 on u32, bit 64 on u64) fails closed.
        let mut oob_u32 = valid_u32.clone();
        oob_u32.flags[1].bit = 32;
        assert!(validate_policy_bitmask(&oob_u32).is_err());

        let oob_u64 = PolicyBitmaskSpec {
            type_name: "WidePolicy".to_string(),
            width: BitmaskWidth::U64,
            endianness: BitmaskEndianness::Little,
            flags: vec![BitmaskFlagSpec {
                name: "BAD_BIT".to_string(),
                bit: 64,
                doc: None,
            }],
            reserved_zero_mask: Some(u64::MAX),
            doc: None,
        };
        assert!(validate_policy_bitmask(&oob_u64).is_err());

        // Omitted reserved_zero_mask fails closed.
        let mut omitted_reserved = valid_u32.clone();
        omitted_reserved.reserved_zero_mask = None;
        let Err(omitted_diags) = validate_policy_bitmask(&omitted_reserved) else {
            return Err("expected omitted reserved_zero_mask to fail closed".to_string());
        };
        assert!(
            omitted_diags
                .iter()
                .any(|d| d.field == "vein.codegen.bitmask.reserved_zero_mask"
                    && d.code == DiagnosticCode::MissingInput),
            "expected MissingInput for omitted reserved_zero_mask, got: {omitted_diags:?}"
        );

        // Unmasked upper unused bits fail closed.
        let mut partial_reserved = valid_u32.clone();
        partial_reserved.reserved_zero_mask = Some(0x0000_ffee);
        let Err(partial_diags) = validate_policy_bitmask(&partial_reserved) else {
            return Err("expected incomplete reserved_zero_mask to fail closed".to_string());
        };
        assert!(
            partial_diags
                .iter()
                .any(|d| d.field == "vein.codegen.bitmask.reserved_zero_mask"
                    && d.code == DiagnosticCode::NonCanonicalInput),
            "expected NonCanonicalInput for incomplete reserved_zero_mask, got: {partial_diags:?}"
        );

        // reserved_zero_mask overlapping defined bit fails closed.
        let mut overlapping_reserved = valid_u32;
        overlapping_reserved.reserved_zero_mask = Some(0xffff_ffff);
        assert!(validate_policy_bitmask(&overlapping_reserved).is_err());

        // Closed enum duplicate discriminant & out-of-range discriminant fail closed.
        let bad_enum = ClosedEnumSpec {
            type_name: "BadEnum".to_string(),
            repr_width: EnumReprWidth::U8,
            variants: vec![
                EnumVariantSpec {
                    name: "Alpha".to_string(),
                    wire_name: "alpha".to_string(),
                    discriminant: 1,
                    doc: None,
                },
                EnumVariantSpec {
                    name: "Beta".to_string(),
                    wire_name: "beta".to_string(),
                    discriminant: 1,
                    doc: None,
                },
                EnumVariantSpec {
                    name: "Gamma".to_string(),
                    wire_name: "gamma".to_string(),
                    discriminant: 300,
                    doc: None,
                },
            ],
            doc: None,
        };
        assert!(validate_closed_enum(&bad_enum).is_err());

        // Bounded integer inverted bounds & exceeding width max fail closed.
        assert!(
            validate_bounded_int(&BoundedIntSpec {
                type_name: "Inverted".to_string(),
                width: BoundedIntWidth::U8,
                min: 10,
                max: 5,
                doc: None,
            })
            .is_err()
        );
        assert!(
            validate_bounded_int(&BoundedIntSpec {
                type_name: "TooWide".to_string(),
                width: BoundedIntWidth::U8,
                min: 0,
                max: 256,
                doc: None,
            })
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn embeds_schema_blake3_and_rejects_missing_required_types_or_schema_drift()
    -> Result<(), String> {
        let source_envelope =
            VeinSourceEnvelope::from_bytes("fleet.ncl", VEIN_NICKEL_LANGUAGE, b"{}\n")
                .map_err(|error| error.to_string())?;
        let make_binding = |name: &str, json: serde_json::Value| -> NickelContractBinding {
            let value_json = json.to_string();
            NickelContractBinding {
                name: name.to_string(),
                value_identity: compute_identity(
                    IdentityDomain::CanonicalValue,
                    value_json.as_bytes(),
                ),
                value_json,
                regex_patterns: Vec::new(),
            }
        };

        let manifest = NickelContractsManifest {
            schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION.to_string(),
            canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
            evaluator_id: "nickel-reference-cli:1.17.0".to_string(),
            passed: true,
            manifest_identity: compute_identity(IdentityDomain::Receipt, b"structured-test"),
            preserves_bytes: Vec::new(),
            files: vec![EvaluatedNickelContractFile {
                source_envelope: source_envelope.clone(),
                value_identity: Some(compute_identity(IdentityDomain::CanonicalValue, b"{}")),
                evaluated_value: Some(serde_json::json!({})),
                bindings: vec![
                    NickelContractBinding {
                        name: "Blake3Hex".to_string(),
                        value_json: "\"^[0-9a-f]{64}$\"".to_string(),
                        value_identity: compute_identity(
                            IdentityDomain::CanonicalValue,
                            b"^[0-9a-f]{64}$",
                        ),
                        regex_patterns: vec!["^[0-9a-f]{64}$".to_string()],
                    },
                    make_binding(
                        "RescueGuardPolicy",
                        serde_json::json!({
                            "__kamacite_type": "v1",
                            "kind": "bitmask",
                            "width": "u64",
                            "flags": [
                                { "name": "PROTECTED_RESCUE_ALLOWLIST", "bit": 0 }
                            ],
                            "reserved_zero_mask": "0xfffffffffffffffe"
                        }),
                    ),
                    make_binding(
                        "SymlinkClass",
                        serde_json::json!({
                            "__kamacite_type": "v1",
                            "kind": "enum",
                            "repr": "u8",
                            "variants": [
                                { "name": "RegularFile", "wire_name": "regular_file", "discriminant": 0 }
                            ]
                        }),
                    ),
                    make_binding(
                        "QuorumThreshold",
                        serde_json::json!({
                            "__kamacite_type": "v1",
                            "kind": "bounded_int",
                            "width": "u8",
                            "min": 1,
                            "max": 16
                        }),
                    ),
                ],
                error: None,
            }],
            non_claims: vec!["test".to_string()],
        };

        let first = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        let second = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        assert_eq!(first, second);
        let schema_hex = first.receipt.schema_blake3.as_str();
        assert!(first.rust_source.contains(&format!(
            "pub const SCHEMA_BLAKE3: &str = \"{schema_hex}\";"
        )));
        assert!(first.ts_source.contains(&format!(
            "export const SCHEMA_BLAKE3 = \"{schema_hex}\" as const;"
        )));
        assert!(
            first
                .lean_source
                .contains(&format!("def SCHEMA_BLAKE3 : String := \"{schema_hex}\""))
        );
        assert!(
            first
                .lean_source
                .contains("theorem equiv_RescueGuardPolicy_valid")
        );
        assert!(
            first
                .lean_source
                .contains("theorem RescueGuardPolicy_reserved_rejects")
        );
        assert!(
            first
                .lean_source
                .contains("theorem equiv_SymlinkClass_discriminant_valid")
        );
        assert!(
            first
                .lean_source
                .contains("theorem equiv_QuorumThreshold_valid")
        );

        // Matching schema pin succeeds.
        let pinned_opts = DomainTypesCodegenOptions {
            expected_schema_blake3: Some(first.receipt.schema_blake3.clone()),
            required_types: vec!["RescueGuardPolicy".to_string()],
            ..DomainTypesCodegenOptions::default()
        };
        assert!(generate_domain_types_with_options(&manifest, &pinned_opts).is_ok());

        // Mismatched schema pin fails closed with StaleIdentity.
        let drifted_pin = Blake3Hex::parse("f".repeat(64)).map_err(|e| e.to_string())?;
        let drift_opts = DomainTypesCodegenOptions {
            expected_schema_blake3: Some(drifted_pin),
            ..DomainTypesCodegenOptions::default()
        };
        let Err(drift_diags) = generate_domain_types_with_options(&manifest, &drift_opts) else {
            return Err("expected schema digest drift to fail closed".to_string());
        };
        assert!(
            drift_diags
                .iter()
                .any(|d| d.code == DiagnosticCode::StaleIdentity
                    && d.field == "vein.codegen.schema_digest_drift"),
            "expected schema_digest_drift diagnostic, got: {drift_diags:?}"
        );

        // Missing required fleet type fails closed.
        let missing_opts = DomainTypesCodegenOptions {
            required_types: CANONICAL_FLEET_DOMAIN_TYPES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            ..DomainTypesCodegenOptions::default()
        };
        let Err(missing_diags) = generate_domain_types_with_options(&manifest, &missing_opts)
        else {
            return Err("expected missing canonical fleet types to fail closed".to_string());
        };
        assert!(
            missing_diags
                .iter()
                .any(|d| d.code == DiagnosticCode::MissingInput
                    && d.field == "vein.codegen.required_type"),
            "expected required_type diagnostic, got: {missing_diags:?}"
        );

        // Dangling record reference fails closed.
        let dangling_manifest = NickelContractsManifest {
            files: vec![EvaluatedNickelContractFile {
                source_envelope,
                value_identity: Some(compute_identity(IdentityDomain::CanonicalValue, b"{}")),
                evaluated_value: Some(serde_json::json!({})),
                bindings: vec![make_binding(
                    "BrokenRecord",
                    serde_json::json!({
                        "__kamacite_type": "v1",
                        "kind": "record",
                        "fields": [
                            { "name": "policy", "type": { "bitmask": "MissingPolicy" } }
                        ]
                    }),
                )],
                error: None,
            }],
            ..manifest
        };
        let Err(dangling_diags) = generate_domain_types(&dangling_manifest) else {
            return Err("expected dangling bitmask ref to fail closed".to_string());
        };
        assert!(
            dangling_diags
                .iter()
                .any(|d| d.field == "vein.codegen.record.reference"),
            "expected record.reference diagnostic, got: {dangling_diags:?}"
        );
        Ok(())
    }

    #[test]
    fn exported_nostd_fleet_domain_types_enforce_bitmasks_enums_bounds_and_serde()
    -> Result<(), String> {
        use crate::fleet_domain_types::{
            Blake3Hex as FleetBlake3Hex, FlakeReplayRecord, FleetTcbPins, MantleGcLease,
            MantleRemoteBuilders, MantleSealPolicy, QuorumAuthPolicy, QuorumThreshold,
            RescueGuardPolicy, RisingTidePolicy, RisingTideProvenanceClass, SCHEMA_BLAKE3,
            SourceGateTrust, SymlinkClass,
        };

        assert_eq!(SCHEMA_BLAKE3.len(), 64);

        // Policy bitmasks: accept valid flags, reject every reserved bit fail-closed.
        let rescue = RescueGuardPolicy::from_bits(
            RescueGuardPolicy::PROTECTED_RESCUE_ALLOWLIST
                | RescueGuardPolicy::DENY_SYMLINK_TRAVERSAL,
        )
        .map_err(|e| e.to_string())?;
        assert!(rescue.contains(RescueGuardPolicy::PROTECTED_RESCUE_ALLOWLIST));
        assert!(!rescue.contains(RescueGuardPolicy::AUDIT_ALL_OPERATIONS));
        assert_eq!(
            RescueGuardPolicy::from_wire_bytes(rescue.to_wire_bytes()).map_err(|e| e.to_string())?,
            rescue
        );
        for reserved_bit in 6u32..64u32 {
            assert!(
                RescueGuardPolicy::from_bits(1u64 << reserved_bit).is_err(),
                "expected RescueGuardPolicy reserved bit {reserved_bit} to fail closed"
            );
        }
        assert!(serde_json::from_str::<RescueGuardPolicy>(&format!("{}", 1u64 << 6)).is_err());

        let seal = MantleSealPolicy::from_bits(
            MantleSealPolicy::REQUIRE_BLAKE3_DIGEST | MantleSealPolicy::REQUIRE_SIGNATURE_VERIFY,
        )
        .map_err(|e| e.to_string())?;
        for reserved_bit in 6u32..32u32 {
            assert!(MantleSealPolicy::from_bits(1u32 << reserved_bit).is_err());
        }
        assert!(serde_json::from_str::<MantleSealPolicy>(&format!("{}", 1u32 << 31)).is_err());

        let rt = RisingTidePolicy::from_bits(
            RisingTidePolicy::REQUIRE_LOOPBACK_UNIT | RisingTidePolicy::DENY_CLASS_SUBSTITUTION,
        )
        .map_err(|e| e.to_string())?;
        assert!(rt.contains(RisingTidePolicy::DENY_CLASS_SUBSTITUTION));
        assert!(RisingTidePolicy::from_bits(1u32 << 8).is_err());

        let quorum = QuorumAuthPolicy::from_bits(
            QuorumAuthPolicy::REQUIRE_THRESHOLD_QUORUM
                | QuorumAuthPolicy::REQUIRE_DISTINCT_CUSTODY_DOMAINS,
        )
        .map_err(|e| e.to_string())?;
        assert!(quorum.contains(QuorumAuthPolicy::REQUIRE_THRESHOLD_QUORUM));
        assert!(QuorumAuthPolicy::from_bits(1u32 << 6).is_err());

        // Closed enums and bounded int.
        assert_eq!(
            SymlinkClass::from_discriminant(4).map_err(|e| e.to_string())?,
            SymlinkClass::DanglingSymlink
        );
        assert!(SymlinkClass::from_discriminant(5).is_err());
        assert_eq!(
            RisingTideProvenanceClass::parse_str("cross_host_live").map_err(|e| e.to_string())?,
            RisingTideProvenanceClass::CrossHostLive
        );
        assert!(RisingTideProvenanceClass::parse_str("forged").is_err());

        assert_eq!(QuorumThreshold::new(2).map_err(|e| e.to_string())?.get(), 2);
        assert!(QuorumThreshold::new(0).is_err());
        assert!(QuorumThreshold::new(17).is_err());

        // All 5 structured fleet records round-trip via serde and deny unknown fields.
        let digest = FleetBlake3Hex::new("a".repeat(64)).map_err(|e| e.to_string())?;
        let tcb = FleetTcbPins {
            schema: FleetTcbPins::SCHEMA_VERSION.to_string(),
            bundle_blake3: digest.clone(),
            meaning_closure_blake3: digest.clone(),
            lms_root_pin: digest.clone(),
            rescue_guard_policy: rescue,
            mantle_seal_policy: seal,
            non_claims: vec!["schema structure only".to_string()],
        };
        let tcb_json = serde_json::to_string(&tcb).map_err(|e| e.to_string())?;
        assert_eq!(
            serde_json::from_str::<FleetTcbPins>(&tcb_json).map_err(|e| e.to_string())?,
            tcb
        );

        let sgt = SourceGateTrust {
            schema: SourceGateTrust::SCHEMA_VERSION.to_string(),
            host: "builder-01".to_string(),
            molten_bin_path: "/run/current-system/sw/bin/molten".to_string(),
            molten_bin_blake3: digest.clone(),
            fleet_tcb_ca_dir: "/etc/onix/tcb-ca".to_string(),
            fleet_tcb_pins_blake3: digest.clone(),
            claimed_signer_pubkey_hex: digest.clone(),
            quorum_auth_policy: quorum,
            non_claims: vec!["not signature verification".to_string()],
        };
        let sgt_json = serde_json::to_string(&sgt).map_err(|e| e.to_string())?;
        assert_eq!(
            serde_json::from_str::<SourceGateTrust>(&sgt_json).map_err(|e| e.to_string())?,
            sgt
        );

        let lease = MantleGcLease {
            schema: MantleGcLease::SCHEMA_VERSION.to_string(),
            lease_id: "lease-01".to_string(),
            host: "builder-01".to_string(),
            pinned_store_paths: vec!["/nix/store/abc".to_string()],
            created_at_ms: 1000,
            expires_at_ms: 2000,
        };
        let lease_json = serde_json::to_string(&lease).map_err(|e| e.to_string())?;
        assert_eq!(
            serde_json::from_str::<MantleGcLease>(&lease_json).map_err(|e| e.to_string())?,
            lease
        );
        assert!(
            serde_json::from_str::<MantleGcLease>(
                r#"{"schema":"aspen.mantle.gc-lease.v1","lease_id":"l","host":"h","pinned_store_paths":[],"created_at_ms":1,"expires_at_ms":2,"extra":true}"#
            )
            .is_err()
        );

        let replay = FlakeReplayRecord {
            replay_id: "replay-01".to_string(),
            schema: FlakeReplayRecord::SCHEMA_VERSION.to_string(),
            host: "builder-01".to_string(),
            repo: "OnixResearch/aspen".to_string(),
            rev: "deadbeef".to_string(),
            target: "cargo-test".to_string(),
            bundle_blake3: digest.clone(),
            iroh_blob_ticket: "blobaaaa".to_string(),
            fabric_time_ms: 42,
            non_claims: vec!["not flake root cause".to_string()],
        };
        let replay_json = serde_json::to_string(&replay).map_err(|e| e.to_string())?;
        assert_eq!(
            serde_json::from_str::<FlakeReplayRecord>(&replay_json).map_err(|e| e.to_string())?,
            replay
        );

        let mut builder = MantleRemoteBuilders {
            schema: MantleRemoteBuilders::SCHEMA_VERSION.to_string(),
            host: "builder-01".to_string(),
            supported_systems: vec!["x86_64-linux".to_string()],
            max_jobs: 16,
            speed_factor: 10,
            mandatory_features: vec!["kvm".to_string()],
            seal_policy: seal,
            ssh_host_key_blake3: digest,
            non_claims: vec!["not builder liveness".to_string()],
        };
        assert!(builder.validate_bounds().is_ok());
        builder.max_jobs = 0;
        assert!(builder.validate_bounds().is_err());
        builder.max_jobs = 16;
        builder.speed_factor = 1001;
        assert!(builder.validate_bounds().is_err());
        Ok(())
    }
}
