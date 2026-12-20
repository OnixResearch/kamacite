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

/// Admitted ASCII character-class predicate inside an anchored regex.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CharClass {
    /// Sorted, merged inclusive ASCII byte ranges (e.g. `[('0','9'), ('a','f')]`).
    Ranges(Vec<(u8, u8)>),
    /// `.` matching any non-newline ASCII/UTF-8 byte (`b != b'\n' && b != b'\r'`).
    AnyNonNewline,
}

/// Admitted quantifier/body shape between an optional literal prefix and suffix.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RegexBody {
    /// Exact repetition `{N}` (`len >= 1`).
    Exact { class: CharClass, len: usize },
    /// Bounded range `{min,max}` (`min <= max`, `max >= 1`).
    Range {
        class: CharClass,
        min: usize,
        max: usize,
    },
    /// Minimum repetition `{min,}` (`min >= 1`) or `+` (`min == 1`).
    AtLeast { class: CharClass, min: usize },
    /// Zero or more `*`.
    ZeroOrMore { class: CharClass },
    /// Empty body (exact literal match only).
    Empty,
}

/// Parsed, canonicalized anchored ASCII regex specification.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AnchoredRegexSpec {
    pub raw_pattern: String,
    pub prefix: String,
    pub body: RegexBody,
    pub suffix: String,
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

/// Complete pure output of `generate_domain_types`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DomainTypesCodegenOutput {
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

/// Parses an anchored ASCII regex pattern into an admitted [`AnchoredRegexSpec`].
///
/// Fails closed with a descriptive [`Diagnostic`] on unanchored patterns,
/// non-ASCII bytes, alternation, groups, lookaround, backreferences, negated
/// classes, or multiple quantified atoms.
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
    let mut prefix = String::new();
    let mut body: Option<RegexBody> = None;
    let mut suffix = String::new();

    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'^' | b'$' | b'|' | b'(' | b')' => {
                return Err(regex_err(format!(
                    "unsupported regex construct `{}` in domain-type pattern",
                    char::from(byte)
                )));
            }
            b'[' | b'.' => {
                if body.is_some() {
                    return Err(regex_err(
                        "domain-type regex supports at most one character-class body segment"
                            .to_string(),
                    ));
                }
                let (class, after_atom) = if byte == b'.' {
                    (CharClass::AnyNonNewline, index + 1)
                } else {
                    parse_char_class(bytes, index, &regex_err)?
                };
                let (parsed_body, after_quant) =
                    parse_quantifier(bytes, after_atom, class, &regex_err)?;
                body = Some(parsed_body);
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
                let target = if body.is_none() {
                    &mut prefix
                } else {
                    &mut suffix
                };
                target.push(char::from(escaped));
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
                let target = if body.is_none() {
                    &mut prefix
                } else {
                    &mut suffix
                };
                target.push(char::from(literal));
                index += 1;
            }
        }
    }

    Ok(AnchoredRegexSpec {
        raw_pattern: pattern.to_string(),
        prefix,
        body: body.unwrap_or(RegexBody::Empty),
        suffix,
    })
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
    class: CharClass,
    regex_err: &dyn Fn(String) -> Diagnostic,
) -> Result<(RegexBody, usize), Diagnostic> {
    match bytes.get(index).copied() {
        Some(b'+') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((RegexBody::AtLeast { class, min: 1 }, index + 1))
        }
        Some(b'*') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((RegexBody::ZeroOrMore { class }, index + 1))
        }
        Some(b'?') => {
            reject_lazy_modifier(bytes, index + 1, regex_err)?;
            Ok((
                RegexBody::Range {
                    class,
                    min: 0,
                    max: 1,
                },
                index + 1,
            ))
        }
        Some(b'{') => {
            let Some(close_rel) = bytes[index + 1..].iter().position(|&b| b == b'}') else {
                return Err(regex_err("unterminated `{...}` quantifier".to_string()));
            };
            let close_idx = index + 1 + close_rel;
            let content = std::str::from_utf8(&bytes[index + 1..close_idx])
                .map_err(|_| regex_err("non-UTF-8 quantifier".to_string()))?;
            reject_lazy_modifier(bytes, close_idx + 1, regex_err)?;
            let body = if let Some((min_str, max_str)) = content.split_once(',') {
                let min = parse_quantifier_number(min_str, regex_err)?;
                if max_str.is_empty() {
                    if min == 0 {
                        RegexBody::ZeroOrMore { class }
                    } else {
                        RegexBody::AtLeast { class, min }
                    }
                } else {
                    let max = parse_quantifier_number(max_str, regex_err)?;
                    if max == 0 || min > max {
                        return Err(regex_err(format!(
                            "invalid quantifier bounds `{{{content}}}`"
                        )));
                    }
                    if min == max {
                        RegexBody::Exact { class, len: min }
                    } else {
                        RegexBody::Range { class, min, max }
                    }
                }
            } else {
                let len = parse_quantifier_number(content, regex_err)?;
                if len == 0 {
                    return Err(regex_err(
                        "exact quantifier `{0}` is not supported".to_string(),
                    ));
                }
                RegexBody::Exact { class, len }
            };
            Ok((body, close_idx + 1))
        }
        _ => Ok((RegexBody::Exact { class, len: 1 }, index)),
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
    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }

    let resolved = resolve_contracts(manifest)?;
    let rust_source = render_rust_module(&resolved);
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

    let mut artifacts = vec![
        build_artifact_digest(DOMAIN_TYPES_RUST_FILE, "rust", rust_source.as_bytes())?,
        build_artifact_digest(DOMAIN_TYPES_TS_FILE, "typescript", ts_source.as_bytes())?,
        build_artifact_digest(
            DOMAIN_TYPES_LEAN_FILE,
            VEIN_LEAN_LANGUAGE,
            lean_source.as_bytes(),
        )?,
    ];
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
        rust_source,
        ts_source,
        lean_source,
        receipt,
    })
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

fn render_rust_module(contracts: &[ResolvedContract]) -> String {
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
        render_rust_newtype(&mut out, contract);
    }
    out
}

fn render_rust_newtype(out: &mut String, contract: &ResolvedContract) {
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

    if let Some(class) = body_char_class(&contract.spec.body) {
        out.push_str("\n    #[inline]\n");
        out.push_str("    pub const fn is_valid_byte(b: u8) -> bool {\n");
        let _ = writeln!(out, "        {}", render_rust_char_class_expr(class));
        out.push_str("    }\n");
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
    out.push_str("}\n");
}

fn render_rust_is_valid_body(out: &mut String, spec: &AnchoredRegexSpec) {
    let mut current_var = "s";
    if !spec.prefix.is_empty() {
        let pfx = escape_rust_string(&spec.prefix);
        let _ = writeln!(
            out,
            "        let Some(after_prefix) = {current_var}.strip_prefix({pfx}) else {{"
        );
        out.push_str("            return false;\n");
        out.push_str("        };\n");
        current_var = "after_prefix";
    }
    if !spec.suffix.is_empty() {
        let sfx = escape_rust_string(&spec.suffix);
        let _ = writeln!(
            out,
            "        let Some(middle) = {current_var}.strip_suffix({sfx}) else {{"
        );
        out.push_str("            return false;\n");
        out.push_str("        };\n");
        current_var = "middle";
    }
    match &spec.body {
        RegexBody::Empty => {
            let _ = writeln!(out, "        {current_var}.is_empty()");
        }
        RegexBody::Exact { len, .. } => {
            let _ = writeln!(out, "        let bytes = {current_var}.as_bytes();");
            let _ = writeln!(
                out,
                "        bytes.len() == {len} && bytes.iter().all(|&b| Self::is_valid_byte(b))"
            );
        }
        RegexBody::Range { min, max, .. } => {
            let _ = writeln!(out, "        let bytes = {current_var}.as_bytes();");
            if *min == 0 {
                let _ = writeln!(
                    out,
                    "        bytes.len() <= {max} && bytes.iter().all(|&b| Self::is_valid_byte(b))"
                );
            } else {
                let _ = writeln!(
                    out,
                    "        ({min}..={max}).contains(&bytes.len()) && bytes.iter().all(|&b| Self::is_valid_byte(b))"
                );
            }
        }
        RegexBody::AtLeast { min, .. } => {
            let _ = writeln!(out, "        let bytes = {current_var}.as_bytes();");
            if *min == 1 {
                out.push_str(
                    "        !bytes.is_empty() && bytes.iter().all(|&b| Self::is_valid_byte(b))\n",
                );
            } else {
                let _ = writeln!(
                    out,
                    "        bytes.len() >= {min} && bytes.iter().all(|&b| Self::is_valid_byte(b))"
                );
            }
        }
        RegexBody::ZeroOrMore { .. } => {
            let _ = writeln!(out, "        let bytes = {current_var}.as_bytes();");
            out.push_str("        bytes.iter().all(|&b| Self::is_valid_byte(b))\n");
        }
    }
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
    out.push_str("namespace KamaciteDomainTypesEquiv\n");

    for contract in contracts {
        render_lean_contract_cert(&mut out, contract);
    }

    out.push_str("\nend KamaciteDomainTypesEquiv\n");
    out
}

fn render_lean_contract_cert(out: &mut String, contract: &ResolvedContract) {
    let name = &contract.type_name;
    let _ = writeln!(
        out,
        "\n-- Contract `{}`: `{}`",
        contract.binding_name, contract.spec.raw_pattern
    );

    if let Some(class) = body_char_class(&contract.spec.body) {
        let rust_pred = render_lean_u8_predicate(class);
        let nickel_pred = render_lean_nat_predicate(class);
        let _ = writeln!(out, "def rust_{name}_byte (b : UInt8) : Bool :=");
        let _ = writeln!(out, "  {rust_pred}\n");
        let _ = writeln!(out, "def nickel_{name}_byte (b : UInt8) : Bool :=");
        let _ = writeln!(out, "  let n := b.toNat");
        let _ = writeln!(out, "  {nickel_pred}\n");
        let _ = writeln!(out, "theorem equiv_{name}_byte :");
        let _ = writeln!(
            out,
            "    ∀ b : UInt8, rust_{name}_byte b = nickel_{name}_byte b := by"
        );
        out.push_str("  intro b\n");
        let _ = writeln!(out, "  unfold rust_{name}_byte nickel_{name}_byte");
        out.push_str("  solve | with_reducible rfl | grind | decide | omega | simp | bv_decide\n");
    }

    let len_expr = render_lean_len_expr(&contract.spec.body);
    let _ = writeln!(out, "\ndef rust_{name}_len_ok (n : Nat) : Bool :=");
    let _ = writeln!(out, "  {len_expr}\n");
    let _ = writeln!(out, "def nickel_{name}_len_ok (n : Nat) : Bool :=");
    let _ = writeln!(out, "  {len_expr}\n");
    let _ = writeln!(out, "theorem equiv_{name}_len :");
    let _ = writeln!(
        out,
        "    ∀ n : Nat, rust_{name}_len_ok n = nickel_{name}_len_ok n := by"
    );
    out.push_str("  intro n\n");
    let _ = writeln!(out, "  unfold rust_{name}_len_ok nickel_{name}_len_ok");
    out.push_str("  solve | with_reducible rfl | grind | decide | omega | simp | bv_decide\n");

    let pfx_bytes = format_lean_byte_list(contract.spec.prefix.as_bytes());
    let sfx_bytes = format_lean_byte_list(contract.spec.suffix.as_bytes());
    let pfx_len = contract.spec.prefix.len();
    let sfx_len = contract.spec.suffix.len();

    let rust_val_expr = render_lean_validator_expr(
        &pfx_bytes,
        pfx_len,
        &sfx_bytes,
        sfx_len,
        &format!("rust_{name}_len_ok"),
        body_char_class(&contract.spec.body).map(|_| format!("rust_{name}_byte")),
    );
    let nickel_val_expr = render_lean_validator_expr(
        &pfx_bytes,
        pfx_len,
        &sfx_bytes,
        sfx_len,
        &format!("nickel_{name}_len_ok"),
        body_char_class(&contract.spec.body).map(|_| format!("nickel_{name}_byte")),
    );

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
    if body_char_class(&contract.spec.body).is_some() {
        let _ = writeln!(
            out,
            "  have h_byte : rust_{name}_byte = nickel_{name}_byte := funext equiv_{name}_byte"
        );
        let _ = writeln!(
            out,
            "  have h_len : rust_{name}_len_ok = nickel_{name}_len_ok := funext equiv_{name}_len"
        );
        out.push_str("  rw [h_byte, h_len]\n");
    } else {
        let _ = writeln!(
            out,
            "  have h_len : rust_{name}_len_ok = nickel_{name}_len_ok := funext equiv_{name}_len"
        );
        out.push_str("  rw [h_len]\n");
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

fn render_lean_len_expr(body: &RegexBody) -> String {
    match body {
        RegexBody::Empty => "decide (n = 0)".to_string(),
        RegexBody::Exact { len, .. } => format!("decide (n = {len})"),
        RegexBody::Range { min, max, .. } => format!("decide ({min} <= n && n <= {max})"),
        RegexBody::AtLeast { min, .. } => format!("decide ({min} <= n)"),
        RegexBody::ZeroOrMore { .. } => "true".to_string(),
    }
}

fn render_lean_validator_expr(
    pfx_bytes: &str,
    pfx_len: usize,
    sfx_bytes: &str,
    sfx_len: usize,
    len_fn: &str,
    byte_fn: Option<String>,
) -> String {
    let min_total = pfx_len.saturating_add(sfx_len);
    let mut parts = Vec::new();
    if min_total > 0 {
        parts.push(format!("decide ({min_total} <= bytes.length)"));
    }
    if pfx_len > 0 {
        parts.push(format!("(bytes.take {pfx_len} == {pfx_bytes})"));
    }
    let after_pfx = if pfx_len > 0 {
        format!("(bytes.drop {pfx_len})")
    } else {
        "bytes".to_string()
    };
    let middle_expr = if sfx_len > 0 {
        parts.push(format!(
            "({after_pfx}.drop ({after_pfx}.length - {sfx_len}) == {sfx_bytes})"
        ));
        format!("({after_pfx}.take ({after_pfx}.length - {sfx_len}))")
    } else {
        after_pfx
    };
    parts.push(format!("({len_fn} {middle_expr}.length)"));
    if let Some(byte_fn) = byte_fn {
        parts.push(format!("({middle_expr}.all {byte_fn})"));
    }
    parts.join(" && ")
}

fn format_lean_byte_list(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(|b| format!("({b} : UInt8)")).collect();
    format!("[{}]", items.join(", "))
}

const fn body_char_class(body: &RegexBody) -> Option<&CharClass> {
    match body {
        RegexBody::Exact { class, .. }
        | RegexBody::Range { class, .. }
        | RegexBody::AtLeast { class, .. }
        | RegexBody::ZeroOrMore { class } => Some(class),
        RegexBody::Empty => None,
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
        assert_eq!(hex.prefix, "");
        assert_eq!(
            hex.body,
            RegexBody::Exact {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'a', b'f')]),
                len: 64,
            }
        );

        let mixed = parse_anchored_ascii_regex("MixedHex", "^[0-9a-fA-F]{32}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(
            mixed.body,
            RegexBody::Exact {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'A', b'F'), (b'a', b'f')]),
                len: 32,
            }
        );

        let prefixed = parse_anchored_ascii_regex("B3Digest", "^b3:[0-9a-f]{64}$")
            .map_err(|diag| diag.message)?;
        assert_eq!(prefixed.prefix, "b3:");
        assert_eq!(
            prefixed.body,
            RegexBody::Exact {
                class: CharClass::Ranges(vec![(b'0', b'9'), (b'a', b'f')]),
                len: 64,
            }
        );

        let slug =
            parse_anchored_ascii_regex("Slug", "^[a-z0-9_-]+$").map_err(|diag| diag.message)?;
        assert_eq!(
            slug.body,
            RegexBody::AtLeast {
                class: CharClass::Ranges(vec![
                    (b'-', b'-'),
                    (b'0', b'9'),
                    (b'_', b'_'),
                    (b'a', b'z'),
                ]),
                min: 1,
            }
        );

        let non_empty =
            parse_anchored_ascii_regex("NonEmpty", "^.+$").map_err(|diag| diag.message)?;
        assert_eq!(
            non_empty.body,
            RegexBody::AtLeast {
                class: CharClass::AnyNonNewline,
                min: 1,
            }
        );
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
            ("StableId", "^[a-zA-Z0-9-]+$"),
            ("B3Digest", "^b3:[0-9a-f]{64}$"),
        ])?;
        let first = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        let second = generate_domain_types(&manifest).map_err(|diags| format!("{diags:?}"))?;
        assert_eq!(first, second);

        assert!(first.rust_source.starts_with("#![no_std]\n"));
        assert!(first.rust_source.contains("extern crate alloc;"));
        assert!(first.rust_source.contains("pub struct Blake3Hex(String);"));
        assert!(first.rust_source.contains("pub struct StableId(String);"));
        assert!(first.rust_source.contains("pub struct B3Digest(String);"));
        assert!(first.rust_source.contains("strip_prefix(\"b3:\")"));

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

        assert!(first.lean_source.contains("theorem equiv_Blake3Hex_byte"));
        assert!(first.lean_source.contains("theorem equiv_B3Digest_valid"));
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
}
