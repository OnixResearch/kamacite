#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::assertion_density,
        tigerstyle::bool_naming,
        tigerstyle::compound_condition,
        tigerstyle::excessive_file_length,
        tigerstyle::function_length,
        tigerstyle::non_trait_imports,
        tigerstyle::path_segment_repetition,
        tigerstyle::unbounded_collection_growth,
        reason = "The Wave 11 semantic cutoff interchange module mirrors the Vein audit DTO profile."
    )
)]

//! Proof-carrying semantic early-cutoff certificate interchange
//! (`semantic-cutoff-cert-v1`) for Derive-the-World Wave 11.
//!
//! Binds:
//! 1. `NobleRecipeV1` (`noble-recipe/v1`) and 4-layer `SemanticCutoffDecision`
//!    (`alpha_normalize_nssa_source`, `NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1`),
//! 2. `NobleRewriteTraceSem` Lean 4 proof & separate constant-time (CT)
//!    separation gate receipts (`CtGateViolation`),
//! 3. `vermilion` 100% zero-Z3 Lean 4 kernel-checked obligation receipts
//!    strictly enforcing `axioms <= [propext, Classical.choice, Quot.sound]`,
//! 4. mandatory pre-cutoff `cargo octet --diff-base --rust-nickel-drift
//!    --algo-equiv --fleet-index` drift gate receipts, and
//! 5. optional `VeinProofCertReceipt` identity chaining
//!
//! into a single canonical Preserves-encoded `SemanticCutoffCertV1` emitting
//! `SEMANTIC_CUTOFF_PROOF=PASS` or `SEMANTIC_CUTOFF_PROOF=FAIL`.

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::identity::{Blake3Hex, IdentityDomain, WireIdentity, compute_identity};
use crate::preserves_codec::{
    PRESERVES_CANONICAL_CODEC, PreservesLimits, PreservesSchema, encode_typed_preserves,
};
use crate::vein::audit::{VEIN_PROOF_CERT_REQUIRED_NON_CLAIMS, VeinProofCertReceipt};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter};

/// Canonical schema identifier for Wave 11 semantic early-cutoff certificates.
pub const SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION: &str = "semantic-cutoff-cert-v1";
/// Canonical Preserves root record label for `SemanticCutoffCertV1`.
pub const SEMANTIC_CUTOFF_CERT_ROOT_LABEL: &str = "semantic-cutoff-cert-v1";
/// Canonical schema identifier for `NobleRecipeV1` (mirrors `noble-verify-core`).
pub const NOBLE_RECIPE_SCHEMA_V1: &str = "noble-recipe/v1";
/// Domain separator for canonical BLAKE3 digest over all fields of `NobleRecipeV1`.
pub const NOBLE_RECIPE_DIGEST_DOMAIN_V1: &str = "noble-recipe-digest/v1";
/// Domain separator for alpha-normalized `.nssa` canonical source BLAKE3 hashing.
pub const NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1: &str = "noble-nssa-alpha-canon/v1";

/// Machine-readable status line emitted when all Wave 11 proof and cutoff gates pass.
pub const SEMANTIC_CUTOFF_PROOF_PASS: &str = "SEMANTIC_CUTOFF_PROOF=PASS";
/// Machine-readable status line emitted when any Wave 11 proof or cutoff gate fails closed.
pub const SEMANTIC_CUTOFF_PROOF_FAIL: &str = "SEMANTIC_CUTOFF_PROOF=FAIL";

/// Closed zero-Z3 Lean 4 axiom ceiling enforced on all Vermilion and Noble proof receipts.
pub const VERMILION_ALLOWED_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];

/// Explicitly flagged forbidden axioms / oracle markers rejected alongside any
/// axiom outside [`VERMILION_ALLOWED_AXIOMS`].
pub const VERMILION_FORBIDDEN_AXIOM_MARKERS: &[&str] = &[
    "sorryAx",
    "sorry",
    "admit",
    "Lean.ofReduceBool",
    "Lean.trustCompiler",
    "bv_decide",
    "z3",
    "smt",
];

/// Hard upper bound on Lean-proved rewrite `rule_hashes` per `NobleRecipeV1`.
pub const MAX_RECIPE_RULE_HASHES: usize = 128;
/// Hard upper bound on `params_canonical_json` byte length (16 KiB).
pub const MAX_RECIPE_PARAMS_JSON_BYTES: usize = 16_384;
/// Hard upper bound on Vermilion obligation receipts bound into one certificate.
pub const MAX_VERMILION_OBLIGATIONS: usize = 4_096;
/// Hard upper bound on observed axioms per proof receipt.
pub const MAX_AXIOMS_PER_RECEIPT: usize = 64;

/// Denial code: rewrite trace references an unproved or unauthorized rule hash.
pub const E_RECIPE_UNPROVED_RULE: &str = "E_RECIPE_UNPROVED_RULE";
/// Denial code: caller expects a stale `contract_id` incompatible with updated callee.
pub const E_RECIPE_STALE_CALLER_CONTRACT: &str = "E_RECIPE_STALE_CALLER_CONTRACT";
/// Denial code: `NobleRecipeV1` declared `recipe_blake3` disagrees with canonical recomputation.
pub const E_RECIPE_DIGEST_MISMATCH: &str = "E_RECIPE_DIGEST_MISMATCH";
/// Denial code: unsupported `NobleRecipeV1` schema version.
pub const E_RECIPE_UNSUPPORTED_SCHEMA: &str = "E_RECIPE_UNSUPPORTED_SCHEMA";
/// Denial code: `NobleRecipeV1` bounds or payload validation failed.
pub const E_RECIPE_INVALID_PAYLOAD: &str = "E_RECIPE_INVALID_PAYLOAD";
/// Denial code: constant-time separation gate (`checkProgramCT_sound`) failed.
pub const E_CT_GATE_VIOLATION: &str = "E_CT_GATE_VIOLATION";
/// Denial code: Lean 4 proof receipt breached the Vermilion zero-Z3 axiom ceiling.
pub const E_VERMILION_AXIOM_CEILING: &str = "E_VERMILION_AXIOM_CEILING";
/// Denial code: Vermilion zero-Z3 obligation receipt missing or not kernel-checked.
pub const E_VERMILION_OBLIGATION_INVALID: &str = "E_VERMILION_OBLIGATION_INVALID";
/// Denial code: mandatory pre-cutoff `cargo octet --diff-base --rust-nickel-drift --algo-equiv --fleet-index` gate missing or failed.
pub const E_OCTET_DIFF_GATE_FAILED: &str = "E_OCTET_DIFF_GATE_FAILED";
/// Denial code: 4-layer semantic cutoff decision or `.nssa` alpha-canonical digest disagrees with recipe.
pub const E_SEMANTIC_CUTOFF_MISMATCH: &str = "E_SEMANTIC_CUTOFF_MISMATCH";
/// Denial code: Mantle CAS reuse binding invalid or requested on a non-reusable cutoff layer.
pub const E_MANTLE_CAS_REUSE_INVALID: &str = "E_MANTLE_CAS_REUSE_INVALID";
/// Denial code: chained `VeinProofCertReceipt` identity domain or non-claims invalid.
pub const E_CERT_METADATA_INVALID: &str = "E_CERT_METADATA_INVALID";

/// Mandatory non-claims carried by every `semantic-cutoff-cert-v1` certificate.
pub const SEMANTIC_CUTOFF_CERT_NON_CLAIMS: &[&str] = &[
    "not verifier soundness",
    "not release eligibility",
    "not downstream correctness",
    "semantic early cutoff reuses Mantle CAS outputs only under verified zero-Z3 Lean 4 receipts and pre-cutoff Octet drift gates",
];

const REQUIREMENT_CUTOFF_PROFILE: &str = "kamacite.semantic_cutoff.profile";
const REQUIREMENT_CUTOFF_RECIPE: &str = "kamacite.semantic_cutoff.noble_recipe";
const REQUIREMENT_CUTOFF_DECISION: &str = "kamacite.semantic_cutoff.decision";
const REQUIREMENT_CUTOFF_REWRITE_SEM: &str = "kamacite.semantic_cutoff.rewrite_trace_sem";
const REQUIREMENT_CUTOFF_CT_GATE: &str = "kamacite.semantic_cutoff.ct_gate";
const REQUIREMENT_CUTOFF_VERMILION: &str = "kamacite.semantic_cutoff.vermilion_zero_z3";
const REQUIREMENT_CUTOFF_OCTET_GATE: &str = "kamacite.semantic_cutoff.octet_diff_gate";
const REQUIREMENT_CUTOFF_MANTLE_CAS: &str = "kamacite.semantic_cutoff.mantle_cas_reuse";
const REQUIREMENT_CUTOFF_IDENTITY: &str = "kamacite.semantic_cutoff.identity";

/// Binary proof-gate status serialized into `semantic-cutoff-cert-v1`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SemanticCutoffProofStatus {
    Pass,
    Fail,
}

impl SemanticCutoffProofStatus {
    /// Short uppercase status token (`"PASS"` or `"FAIL"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
        }
    }

    /// Canonical Wave 11 status line (`"SEMANTIC_CUTOFF_PROOF=PASS"` or `"SEMANTIC_CUTOFF_PROOF=FAIL"`).
    #[must_use]
    pub const fn status_line(self) -> &'static str {
        match self {
            Self::Pass => SEMANTIC_CUTOFF_PROOF_PASS,
            Self::Fail => SEMANTIC_CUTOFF_PROOF_FAIL,
        }
    }
}

impl Display for SemanticCutoffProofStatus {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.status_line())
    }
}

/// Closed enumeration of deterministic Noble derivation transform kinds
/// mirroring `noble-verify-core::recipe::RecipeTransformKind`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipeTransformKind {
    AstAlphaRefactor,
    AstContractRefactor,
    PeepholeRewriteTrace,
    LowerX86Regalloc,
    LowerAarch64Lap,
    SpecializePolicy,
    PackFatNpkgV2,
    GenerateWordTable,
}

impl RecipeTransformKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AstAlphaRefactor => "ast_alpha_refactor",
            Self::AstContractRefactor => "ast_contract_refactor",
            Self::PeepholeRewriteTrace => "peephole_rewrite_trace",
            Self::LowerX86Regalloc => "lower_x86_regalloc",
            Self::LowerAarch64Lap => "lower_aarch64_lap",
            Self::SpecializePolicy => "specialize_policy",
            Self::PackFatNpkgV2 => "pack_fat_npkg_v2",
            Self::GenerateWordTable => "generate_word_table",
        }
    }
}

/// Typed 4-layer semantic identity projection for early-cutoff evaluation.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeLayerIdentity {
    pub canonical_ssa_blake3: Blake3Hex,
    pub contract_id: Blake3Hex,
    pub abi_id: Blake3Hex,
}

/// Named parameters for constructing a canonical [`NobleRecipeV1`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NobleRecipeV1Params {
    pub parent_blake3: Blake3Hex,
    pub parent_canonical_ssa_blake3: Blake3Hex,
    pub parent_contract_id: Blake3Hex,
    pub parent_abi_id: Blake3Hex,
    pub pinned_toolchain_blake3: Blake3Hex,
    pub transform: RecipeTransformKind,
    pub rule_hashes: Vec<Blake3Hex>,
    pub params_canonical_json: String,
    pub expected_output_blake3: Blake3Hex,
    pub expected_canonical_ssa_blake3: Blake3Hex,
    pub expected_contract_id: Blake3Hex,
    pub expected_abi_id: Blake3Hex,
}

/// Proof-carrying Noble derivation recipe (`noble-recipe/v1`), wire-compatible
/// with `noble-verify-core::recipe::NobleRecipeV1`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NobleRecipeV1 {
    pub schema: String,
    pub parent_blake3: Blake3Hex,
    pub parent_canonical_ssa_blake3: Blake3Hex,
    pub parent_contract_id: Blake3Hex,
    pub parent_abi_id: Blake3Hex,
    pub pinned_toolchain_blake3: Blake3Hex,
    pub transform: RecipeTransformKind,
    pub rule_hashes: Vec<Blake3Hex>,
    pub params_canonical_json: String,
    pub expected_output_blake3: Blake3Hex,
    pub expected_canonical_ssa_blake3: Blake3Hex,
    pub expected_contract_id: Blake3Hex,
    pub expected_abi_id: Blake3Hex,
    pub recipe_blake3: Blake3Hex,
}

impl NobleRecipeV1 {
    /// Construct a canonical `noble-recipe/v1` with its recomputed `recipe_blake3`.
    pub fn build(params: NobleRecipeV1Params) -> Result<Self, Diagnostic> {
        if params.rule_hashes.len() > MAX_RECIPE_RULE_HASHES {
            return Err(Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.rule_hashes",
                "NobleRecipeV1 rule_hashes exceeds maximum bound",
            )
            .with_detail("error_code", E_RECIPE_INVALID_PAYLOAD)
            .with_detail("count", params.rule_hashes.len().to_string()));
        }
        if params.params_canonical_json.len() > MAX_RECIPE_PARAMS_JSON_BYTES {
            return Err(Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.params_canonical_json",
                "NobleRecipeV1 params_canonical_json exceeds maximum bound",
            )
            .with_detail("error_code", E_RECIPE_INVALID_PAYLOAD)
            .with_detail("bytes", params.params_canonical_json.len().to_string()));
        }
        if serde_json::from_str::<serde_json::Value>(&params.params_canonical_json).is_err() {
            return Err(Diagnostic::new(
                DiagnosticCode::NonCanonicalInput,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.params_canonical_json",
                "NobleRecipeV1 params_canonical_json must be valid JSON",
            )
            .with_detail("error_code", E_RECIPE_INVALID_PAYLOAD));
        }

        let mut recipe = Self {
            schema: NOBLE_RECIPE_SCHEMA_V1.to_string(),
            parent_blake3: params.parent_blake3,
            parent_canonical_ssa_blake3: params.parent_canonical_ssa_blake3,
            parent_contract_id: params.parent_contract_id,
            parent_abi_id: params.parent_abi_id,
            pinned_toolchain_blake3: params.pinned_toolchain_blake3,
            transform: params.transform,
            rule_hashes: params.rule_hashes,
            params_canonical_json: params.params_canonical_json,
            expected_output_blake3: params.expected_output_blake3,
            expected_canonical_ssa_blake3: params.expected_canonical_ssa_blake3,
            expected_contract_id: params.expected_contract_id,
            expected_abi_id: params.expected_abi_id,
            recipe_blake3: Blake3Hex::from_bytes(b""),
        };
        recipe.recipe_blake3 = recipe.recompute_recipe_blake3();
        Ok(recipe)
    }

    /// Recompute the domain-separated BLAKE3 digest over all recipe fields
    /// matching `noble-verify-core::recipe::NobleRecipeV1::recompute_recipe_blake3`.
    #[must_use]
    pub fn recompute_recipe_blake3(&self) -> Blake3Hex {
        let mut hasher = blake3::Hasher::new();
        hasher.update(NOBLE_RECIPE_DIGEST_DOMAIN_V1.as_bytes());
        hasher.update(&[0u8]);
        hash_len_prefixed_str(&mut hasher, &self.schema);
        hash_len_prefixed_str(&mut hasher, self.parent_blake3.as_str());
        hash_len_prefixed_str(&mut hasher, self.parent_canonical_ssa_blake3.as_str());
        hash_len_prefixed_str(&mut hasher, self.parent_contract_id.as_str());
        hash_len_prefixed_str(&mut hasher, self.parent_abi_id.as_str());
        hash_len_prefixed_str(&mut hasher, self.pinned_toolchain_blake3.as_str());
        hash_len_prefixed_str(&mut hasher, self.transform.as_str());

        let rules_len = u64::try_from(self.rule_hashes.len()).unwrap_or(u64::MAX);
        hasher.update(&rules_len.to_le_bytes());
        for rule in &self.rule_hashes {
            hash_len_prefixed_str(&mut hasher, rule.as_str());
        }

        hash_len_prefixed_str(&mut hasher, &self.params_canonical_json);
        hash_len_prefixed_str(&mut hasher, self.expected_output_blake3.as_str());
        hash_len_prefixed_str(&mut hasher, self.expected_canonical_ssa_blake3.as_str());
        hash_len_prefixed_str(&mut hasher, self.expected_contract_id.as_str());
        hash_len_prefixed_str(&mut hasher, self.expected_abi_id.as_str());

        let digest_bytes = hasher.finalize();
        Blake3Hex::parse(digest_bytes.to_hex().to_string())
            .unwrap_or_else(|_| Blake3Hex::from_bytes(digest_bytes.as_bytes()))
    }

    /// Project the parent 4-layer semantic identity.
    #[must_use]
    pub fn parent_layer_identity(&self) -> RecipeLayerIdentity {
        RecipeLayerIdentity {
            canonical_ssa_blake3: self.parent_canonical_ssa_blake3.clone(),
            contract_id: self.parent_contract_id.clone(),
            abi_id: self.parent_abi_id.clone(),
        }
    }

    /// Project the expected output 4-layer semantic identity.
    #[must_use]
    pub fn expected_layer_identity(&self) -> RecipeLayerIdentity {
        RecipeLayerIdentity {
            canonical_ssa_blake3: self.expected_canonical_ssa_blake3.clone(),
            contract_id: self.expected_contract_id.clone(),
            abi_id: self.expected_abi_id.clone(),
        }
    }
}

/// Closed 4-layer semantic early-cutoff decision mirroring
/// `noble-verify-core::recipe::SemanticCutoffDecision`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SemanticCutoffDecision {
    /// `canonical_ssa_blake3`, `contract_id`, and `abi_id` are identical:
    /// reuse Mantle CAS outputs and skip all downstream audits.
    AstAlphaIdenticalSkipAll { canonical_ssa_blake3: Blake3Hex },
    /// SSA changed under proved rewrite rules, while `contract_id` and `abi_id`
    /// are preserved: reuse caller proofs & downstream Mantle CAS outputs.
    ContractPreservedReuseCallers {
        contract_id: Blake3Hex,
        abi_id: Blake3Hex,
    },
    /// Portable `contract_id` preserved across an `abi_id` change:
    /// reuse source/spec proofs, re-verify target ABI & linking.
    ContractPreservedNewAbi {
        contract_id: Blake3Hex,
        old_abi_id: Blake3Hex,
        new_abi_id: Blake3Hex,
    },
    /// `contract_id` changed: full re-verification required.
    FullReverifyRequired { reason: String },
}

impl SemanticCutoffDecision {
    /// Returns `true` iff this cutoff hit permits reusing Mantle CAS outputs
    /// without re-executing downstream audits.
    #[must_use]
    pub const fn allows_mantle_cas_reuse(&self) -> bool {
        matches!(
            self,
            Self::AstAlphaIdenticalSkipAll { .. } | Self::ContractPreservedReuseCallers { .. }
        )
    }
}

/// Pure deterministic `.nssa` alpha-normalizer matching
/// `noble-verify-core::recipe::alpha_normalize_nssa_source`:
/// renames every `%var` SSA variable to `%v0`, `%v1`, ... in order of first
/// appearance and strips `//` line comments and blank lines.
#[must_use]
pub fn alpha_normalize_nssa_source(src: &str) -> String {
    let mut var_map: BTreeMap<String, String> = BTreeMap::new();
    let mut next_idx: usize = 0;
    let mut normalized_lines: Vec<String> = Vec::new();

    for raw_line in src.lines() {
        let code_only = match raw_line.find("//") {
            Some(idx) => raw_line.get(..idx).unwrap_or(raw_line),
            None => raw_line,
        };
        let trimmed = code_only.trim();
        if trimmed.is_empty() {
            continue;
        }
        let bytes = trimmed.as_bytes();
        let mut line_out = String::with_capacity(trimmed.len());
        let mut pos: usize = 0;
        while let Some(&byte) = bytes.get(pos) {
            if byte == b'%' {
                let start = pos;
                pos = pos.saturating_add(1);
                while let Some(&next) = bytes.get(pos) {
                    if next.is_ascii_alphanumeric() || next == b'_' || next == b'.' {
                        pos = pos.saturating_add(1);
                    } else {
                        break;
                    }
                }
                let tok = trimmed.get(start..pos).unwrap_or("");
                if let Some(canon) = var_map.get(tok) {
                    line_out.push_str(canon);
                } else {
                    let canon = format!("%v{next_idx}");
                    next_idx = next_idx.saturating_add(1);
                    line_out.push_str(&canon);
                    var_map.insert(tok.to_string(), canon);
                }
            } else if byte.is_ascii() {
                line_out.push(char::from(byte));
                pos = pos.saturating_add(1);
            } else {
                let start = pos;
                pos = pos.saturating_add(1);
                while let Some(&cont) = bytes.get(pos) {
                    if (cont & 0xC0) == 0x80 {
                        pos = pos.saturating_add(1);
                    } else {
                        break;
                    }
                }
                if let Some(ch_slice) = trimmed.get(start..pos) {
                    line_out.push_str(ch_slice);
                }
            }
        }
        normalized_lines.push(line_out);
    }

    normalized_lines.join("\n")
}

/// Compute the deterministic alpha-normalized `canonical_ssa_blake3` digest for
/// `.nssa` source under [`NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1`].
#[must_use]
pub fn compute_alpha_canonical_ssa_blake3(src: &str) -> Blake3Hex {
    let canon = alpha_normalize_nssa_source(src);
    let mut hasher = blake3::Hasher::new();
    hasher.update(NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1.as_bytes());
    hasher.update(&[0u8]);
    hash_len_prefixed_str(&mut hasher, &canon);
    let digest = hasher.finalize();
    Blake3Hex::parse(digest.to_hex().to_string())
        .unwrap_or_else(|_| Blake3Hex::from_bytes(digest.as_bytes()))
}

/// Evaluate Noble's 4-layer semantic early cutoff between `old` and `new`
/// layer identities.
#[must_use]
pub fn evaluate_semantic_early_cutoff(
    old: &RecipeLayerIdentity,
    new: &RecipeLayerIdentity,
) -> SemanticCutoffDecision {
    if old.contract_id != new.contract_id {
        return SemanticCutoffDecision::FullReverifyRequired {
            reason: format!(
                "contract_id changed from `{}` to `{}`: caller & callee proofs invalidated",
                old.contract_id.as_str(),
                new.contract_id.as_str(),
            ),
        };
    }
    if old.abi_id != new.abi_id {
        return SemanticCutoffDecision::ContractPreservedNewAbi {
            contract_id: new.contract_id.clone(),
            old_abi_id: old.abi_id.clone(),
            new_abi_id: new.abi_id.clone(),
        };
    }
    if old.canonical_ssa_blake3 == new.canonical_ssa_blake3 {
        return SemanticCutoffDecision::AstAlphaIdenticalSkipAll {
            canonical_ssa_blake3: new.canonical_ssa_blake3.clone(),
        };
    }
    SemanticCutoffDecision::ContractPreservedReuseCallers {
        contract_id: new.contract_id.clone(),
        abi_id: new.abi_id.clone(),
    }
}

/// Witness of a constant-time (CT) separation gate violation from
/// `NobleRewriteTraceSem.lean` (`checkProgramCT`).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CtGateViolation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_hash: Option<Blake3Hex>,
    pub leak_kind: String,
    pub witness_summary: String,
}

/// Lean 4 proof receipt for `NobleRewriteTraceSem` (proved rewrite-trace replay
/// soundness + separate 2-run constant-time non-interference gate).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NobleRewriteTraceSemReceipt {
    pub lean_version: String,
    pub proof_module: String,
    pub trace_sound_proved: bool,
    pub ct_gate_passed: bool,
    #[serde(default)]
    pub ct_violations: Vec<CtGateViolation>,
    #[serde(default)]
    pub proved_rule_hashes: Vec<Blake3Hex>,
    #[serde(default)]
    pub axioms_used: Vec<String>,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    pub receipt_blake3: Blake3Hex,
}

/// Zero-Z3 Lean 4 kernel-checked obligation receipt from `brittonr/vermilion`
/// (e.g., `pvh_pt_audit`).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VermilionObligationReceipt {
    pub obligation_name: String,
    pub lean_version: String,
    pub kernel_checked: bool,
    pub zero_z3: bool,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    #[serde(default)]
    pub axioms_used: Vec<String>,
    pub statement_blake3: Blake3Hex,
    pub receipt_blake3: Blake3Hex,
}

/// Mandatory pre-cutoff `cargo octet --diff-base --rust-nickel-drift
/// --algo-equiv --fleet-index` drift gate receipt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OctetDiffGateReceipt {
    pub diff_base_checked: bool,
    pub rust_nickel_drift_checked: bool,
    pub algo_equiv_checked: bool,
    pub fleet_index_checked: bool,
    pub rust_nickel_drift_count: u64,
    pub algo_equiv_drift_count: u64,
    pub passed: bool,
    pub gate_receipt_blake3: Blake3Hex,
}

/// Mantle CAS output reuse binding verified on semantic early-cutoff hits.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MantleCasReuseBinding {
    pub cached_output_root: Blake3Hex,
    pub downstream_audits_skipped: bool,
    #[serde(default)]
    pub reused_artifact_identities: Vec<Blake3Hex>,
}

/// Full input bundle ingested into a canonical `semantic-cutoff-cert-v1`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticCutoffCertInput {
    pub schema_version: String,
    pub noble_recipe: NobleRecipeV1,
    pub cutoff_decision: SemanticCutoffDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_nssa_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_nssa_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_expected_contract_id: Option<Blake3Hex>,
    pub rewrite_trace_sem: NobleRewriteTraceSemReceipt,
    pub vermilion_obligations: Vec<VermilionObligationReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vein_proof_cert_identity: Option<WireIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub octet_diff_gate: Option<OctetDiffGateReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mantle_cas_reuse: Option<MantleCasReuseBinding>,
    pub non_claims: Vec<String>,
}

impl SemanticCutoffCertInput {
    /// Chain a validated [`VeinProofCertReceipt`] into this input bundle.
    pub fn with_vein_proof_cert(mut self, receipt: &VeinProofCertReceipt) -> Self {
        self.vein_proof_cert_identity = Some(receipt.receipt_identity.clone());
        self
    }
}

/// Canonical Preserves-encoded `semantic-cutoff-cert-v1` receipt carrying
/// `SEMANTIC_CUTOFF_PROOF=PASS` or `SEMANTIC_CUTOFF_PROOF=FAIL`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SemanticCutoffCertV1 {
    pub schema_version: String,
    pub canonical_codec: String,
    pub status: SemanticCutoffProofStatus,
    pub status_line: String,
    pub cert_identity: WireIdentity,
    /// Canonical packed Preserves bytes; `cert_identity` hashes these exact bytes.
    pub preserves_bytes: Vec<u8>,
    pub recipe_blake3: Blake3Hex,
    pub parent_canonical_ssa_blake3: Blake3Hex,
    pub expected_canonical_ssa_blake3: Blake3Hex,
    pub cutoff_decision: SemanticCutoffDecision,
    pub reuse_mantle_cas_outputs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mantle_cas_output_root: Option<Blake3Hex>,
    pub ct_gate_passed: bool,
    pub vermilion_axiom_ceiling_passed: bool,
    pub vermilion_obligation_count: u64,
    pub vermilion_axioms_observed: Vec<String>,
    pub octet_diff_gate_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub octet_diff_gate_blake3: Option<Blake3Hex>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vein_proof_cert_identity: Option<WireIdentity>,
    pub failure_codes: Vec<String>,
    pub non_claims: Vec<String>,
}

/// Fail-closed rejection returned by [`admit_semantic_cutoff_cert`], preserving
/// both the `SEMANTIC_CUTOFF_PROOF=FAIL` certificate and all sorted diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticCutoffRejection {
    pub cert: Box<SemanticCutoffCertV1>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize)]
#[serde(rename = "semantic-cutoff-cert-v1")]
struct SemanticCutoffCertBody<'a> {
    schema_version: &'a str,
    status: SemanticCutoffProofStatus,
    status_line: &'a str,
    recipe_blake3: &'a Blake3Hex,
    parent_canonical_ssa_blake3: &'a Blake3Hex,
    expected_canonical_ssa_blake3: &'a Blake3Hex,
    cutoff_decision: &'a SemanticCutoffDecision,
    reuse_mantle_cas_outputs: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    mantle_cas_output_root: Option<&'a Blake3Hex>,
    ct_gate_passed: bool,
    vermilion_axiom_ceiling_passed: bool,
    vermilion_obligation_count: u64,
    vermilion_axioms_observed: &'a [String],
    octet_diff_gate_passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    octet_diff_gate_blake3: Option<&'a Blake3Hex>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vein_proof_cert_identity: Option<&'a WireIdentity>,
    failure_codes: &'a [String],
    non_claims: &'a [String],
}

/// Returns the default mandatory non-claims for `semantic-cutoff-cert-v1`.
#[must_use]
pub fn default_semantic_cutoff_non_claims() -> Vec<String> {
    SEMANTIC_CUTOFF_CERT_NON_CLAIMS
        .iter()
        .map(|claim| (*claim).to_string())
        .collect()
}

/// Strictly check that every axiom in `axioms` belongs to the closed Vermilion
/// zero-Z3 axiom ceiling `{propext, Classical.choice, Quot.sound}`.
///
/// Rejects `sorryAx`, `Lean.ofReduceBool`, `Lean.trustCompiler`, `bv_decide`,
/// any SMT/Z3 oracle axiom, empty/blank names, or any custom axiom.
pub fn check_vermilion_axiom_ceiling(axioms: &[String]) -> Result<Vec<String>, Vec<String>> {
    let mut allowed = BTreeSet::new();
    let mut rejected = BTreeSet::new();

    for raw in axioms {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            rejected.insert("<empty-axiom>".to_string());
            continue;
        }
        if VERMILION_ALLOWED_AXIOMS.contains(&trimmed) {
            allowed.insert(trimmed.to_string());
        } else {
            rejected.insert(trimmed.to_string());
        }
    }

    if !rejected.is_empty() {
        return Err(rejected.into_iter().collect());
    }
    Ok(allowed.into_iter().collect())
}

/// Evaluate a [`SemanticCutoffCertInput`] bundle and emit a canonical
/// Preserves-encoded [`SemanticCutoffCertV1`] with `status: Pass`
/// (`SEMANTIC_CUTOFF_PROOF=PASS`) or `status: Fail` (`SEMANTIC_CUTOFF_PROOF=FAIL`),
/// together with all sorted diagnostics.
pub fn evaluate_semantic_cutoff_cert(
    input: &SemanticCutoffCertInput,
) -> Result<(SemanticCutoffCertV1, Vec<Diagnostic>), Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut failure_codes: BTreeSet<String> = BTreeSet::new();

    validate_schema_and_non_claims(input, &mut diagnostics, &mut failure_codes);
    validate_noble_recipe(input, &mut diagnostics, &mut failure_codes);
    validate_cutoff_and_nssa(input, &mut diagnostics, &mut failure_codes);

    let (ct_gate_passed, rewrite_axioms, rewrite_axiom_ok) =
        validate_rewrite_trace_sem(input, &mut diagnostics, &mut failure_codes);

    let (vermilion_axioms, vermilion_axiom_ok) =
        validate_vermilion_obligations(input, &mut diagnostics, &mut failure_codes);

    let vermilion_axiom_ceiling_passed = rewrite_axiom_ok && vermilion_axiom_ok;

    let (octet_diff_gate_passed, octet_diff_gate_blake3) =
        validate_octet_diff_gate(input, &mut diagnostics, &mut failure_codes);

    let (reuse_mantle_cas_outputs, mantle_cas_output_root) =
        validate_mantle_cas_reuse(input, &mut diagnostics, &mut failure_codes);

    diagnostics.sort();
    diagnostics.dedup();

    let mut all_axioms = BTreeSet::new();
    all_axioms.extend(rewrite_axioms);
    all_axioms.extend(vermilion_axioms);
    let vermilion_axioms_observed: Vec<String> = all_axioms.into_iter().collect();

    let failure_codes_vec: Vec<String> = failure_codes.into_iter().collect();
    let status = if diagnostics.is_empty() && failure_codes_vec.is_empty() {
        SemanticCutoffProofStatus::Pass
    } else {
        SemanticCutoffProofStatus::Fail
    };
    let status_line = status.status_line().to_string();

    // Never advertise Mantle CAS reuse if the certificate itself failed closed.
    let effective_reuse = status == SemanticCutoffProofStatus::Pass && reuse_mantle_cas_outputs;
    let effective_cas_root = if effective_reuse {
        mantle_cas_output_root
    } else {
        None
    };

    let non_claims = canonical_non_claims(&input.non_claims);
    let vermilion_obligation_count =
        u64::try_from(input.vermilion_obligations.len()).map_err(|_| {
            Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_VERMILION,
                "semantic_cutoff.vermilion_obligations",
                "Vermilion obligation count does not fit in u64",
            )
        })?;

    let body = SemanticCutoffCertBody {
        schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION,
        status,
        status_line: &status_line,
        recipe_blake3: &input.noble_recipe.recipe_blake3,
        parent_canonical_ssa_blake3: &input.noble_recipe.parent_canonical_ssa_blake3,
        expected_canonical_ssa_blake3: &input.noble_recipe.expected_canonical_ssa_blake3,
        cutoff_decision: &input.cutoff_decision,
        reuse_mantle_cas_outputs: effective_reuse,
        mantle_cas_output_root: effective_cas_root.as_ref(),
        ct_gate_passed,
        vermilion_axiom_ceiling_passed,
        vermilion_obligation_count,
        vermilion_axioms_observed: &vermilion_axioms_observed,
        octet_diff_gate_passed,
        octet_diff_gate_blake3: octet_diff_gate_blake3.as_ref(),
        vein_proof_cert_identity: input.vein_proof_cert_identity.as_ref(),
        failure_codes: &failure_codes_vec,
        non_claims: &non_claims,
    };

    let preserves_bytes = encode_typed_preserves(
        &body,
        PreservesSchema {
            schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION,
            root_label: SEMANTIC_CUTOFF_CERT_ROOT_LABEL,
        },
        PreservesLimits::default(),
    )
    .map(|artifact| artifact.packed_bytes)
    .map_err(|error| {
        Diagnostic::new(
            DiagnosticCode::MalformedProjectionOutput,
            REQUIREMENT_CUTOFF_IDENTITY,
            SEMANTIC_CUTOFF_CERT_ROOT_LABEL,
            format!("semantic-cutoff-cert-v1 Preserves encoding failed: {error}"),
        )
    })?;

    let cert_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);

    let cert = SemanticCutoffCertV1 {
        schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION.to_string(),
        canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
        status,
        status_line,
        cert_identity,
        preserves_bytes,
        recipe_blake3: input.noble_recipe.recipe_blake3.clone(),
        parent_canonical_ssa_blake3: input.noble_recipe.parent_canonical_ssa_blake3.clone(),
        expected_canonical_ssa_blake3: input.noble_recipe.expected_canonical_ssa_blake3.clone(),
        cutoff_decision: input.cutoff_decision.clone(),
        reuse_mantle_cas_outputs: effective_reuse,
        mantle_cas_output_root: effective_cas_root,
        ct_gate_passed,
        vermilion_axiom_ceiling_passed,
        vermilion_obligation_count,
        vermilion_axioms_observed,
        octet_diff_gate_passed,
        octet_diff_gate_blake3,
        vein_proof_cert_identity: input.vein_proof_cert_identity.clone(),
        failure_codes: failure_codes_vec,
        non_claims,
    };

    Ok((cert, diagnostics))
}

/// Fail-closed admission entry point: returns `Ok(cert)` ONLY when
/// `cert.status == SemanticCutoffProofStatus::Pass` (`SEMANTIC_CUTOFF_PROOF=PASS`).
/// Any gate violation returns `Err(SemanticCutoffRejection { cert, diagnostics })`
/// with `cert.status == SemanticCutoffProofStatus::Fail` (`SEMANTIC_CUTOFF_PROOF=FAIL`).
pub fn admit_semantic_cutoff_cert(
    input: &SemanticCutoffCertInput,
) -> Result<SemanticCutoffCertV1, SemanticCutoffRejection> {
    match evaluate_semantic_cutoff_cert(input) {
        Ok((cert, _diagnostics)) if cert.status == SemanticCutoffProofStatus::Pass => Ok(cert),
        Ok((cert, diagnostics)) => Err(SemanticCutoffRejection {
            cert: Box::new(cert),
            diagnostics,
        }),
        Err(encoding_diag) => {
            let failure_codes = vec![E_CERT_METADATA_INVALID.to_string()];
            let cert = SemanticCutoffCertV1 {
                schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION.to_string(),
                canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
                status: SemanticCutoffProofStatus::Fail,
                status_line: SEMANTIC_CUTOFF_PROOF_FAIL.to_string(),
                cert_identity: compute_identity(IdentityDomain::Receipt, b""),
                preserves_bytes: Vec::new(),
                recipe_blake3: input.noble_recipe.recipe_blake3.clone(),
                parent_canonical_ssa_blake3: input.noble_recipe.parent_canonical_ssa_blake3.clone(),
                expected_canonical_ssa_blake3: input
                    .noble_recipe
                    .expected_canonical_ssa_blake3
                    .clone(),
                cutoff_decision: input.cutoff_decision.clone(),
                reuse_mantle_cas_outputs: false,
                mantle_cas_output_root: None,
                ct_gate_passed: false,
                vermilion_axiom_ceiling_passed: false,
                vermilion_obligation_count: 0,
                vermilion_axioms_observed: Vec::new(),
                octet_diff_gate_passed: false,
                octet_diff_gate_blake3: None,
                vein_proof_cert_identity: input.vein_proof_cert_identity.clone(),
                failure_codes,
                non_claims: default_semantic_cutoff_non_claims(),
            };
            Err(SemanticCutoffRejection {
                cert: Box::new(cert),
                diagnostics: vec![encoding_diag],
            })
        }
    }
}

/// Re-verify a serialized [`SemanticCutoffCertV1`]'s Preserves bytes, receipt
/// identity, status line, and zero-Z3 axiom ceiling fail-closed.
pub fn verify_semantic_cutoff_cert_integrity(
    cert: &SemanticCutoffCertV1,
) -> Result<(), Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    if cert.schema_version != SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_CUTOFF_PROFILE,
            "semantic_cutoff.schema_version",
            "semantic-cutoff-cert-v1 schema_version mismatch",
        ));
    }
    if cert.canonical_codec != PRESERVES_CANONICAL_CODEC {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedCanonicalCodec,
            REQUIREMENT_CUTOFF_IDENTITY,
            "semantic_cutoff.canonical_codec",
            "semantic-cutoff-cert-v1 must use the canonical Preserves codec",
        ));
    }
    if cert.status_line != cert.status.status_line() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::CanonicalContentMismatch,
            REQUIREMENT_CUTOFF_PROFILE,
            "semantic_cutoff.status_line",
            "semantic-cutoff-cert-v1 status_line disagrees with status enum",
        ));
    }
    if cert.status == SemanticCutoffProofStatus::Pass {
        if !cert.ct_gate_passed
            || !cert.vermilion_axiom_ceiling_passed
            || !cert.octet_diff_gate_passed
            || cert.vermilion_obligation_count == 0
            || !cert.failure_codes.is_empty()
        {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::CanonicalContentMismatch,
                REQUIREMENT_CUTOFF_PROFILE,
                "semantic_cutoff.status",
                "PASS certificate carries failed gate flags or non-empty failure_codes",
            ));
        }
        if let Err(rejected) = check_vermilion_axiom_ceiling(&cert.vermilion_axioms_observed) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_axioms_observed",
                    "PASS certificate contains axioms outside the zero-Z3 ceiling",
                )
                .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                .with_detail("rejected_axioms", rejected.join(",")),
            );
        }
    }

    let body = SemanticCutoffCertBody {
        schema_version: &cert.schema_version,
        status: cert.status,
        status_line: &cert.status_line,
        recipe_blake3: &cert.recipe_blake3,
        parent_canonical_ssa_blake3: &cert.parent_canonical_ssa_blake3,
        expected_canonical_ssa_blake3: &cert.expected_canonical_ssa_blake3,
        cutoff_decision: &cert.cutoff_decision,
        reuse_mantle_cas_outputs: cert.reuse_mantle_cas_outputs,
        mantle_cas_output_root: cert.mantle_cas_output_root.as_ref(),
        ct_gate_passed: cert.ct_gate_passed,
        vermilion_axiom_ceiling_passed: cert.vermilion_axiom_ceiling_passed,
        vermilion_obligation_count: cert.vermilion_obligation_count,
        vermilion_axioms_observed: &cert.vermilion_axioms_observed,
        octet_diff_gate_passed: cert.octet_diff_gate_passed,
        octet_diff_gate_blake3: cert.octet_diff_gate_blake3.as_ref(),
        vein_proof_cert_identity: cert.vein_proof_cert_identity.as_ref(),
        failure_codes: &cert.failure_codes,
        non_claims: &cert.non_claims,
    };

    match encode_typed_preserves(
        &body,
        PreservesSchema {
            schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION,
            root_label: SEMANTIC_CUTOFF_CERT_ROOT_LABEL,
        },
        PreservesLimits::default(),
    ) {
        Ok(artifact) => {
            if artifact.packed_bytes != cert.preserves_bytes {
                diagnostics.push(Diagnostic::new(
                    DiagnosticCode::CanonicalContentMismatch,
                    REQUIREMENT_CUTOFF_IDENTITY,
                    "semantic_cutoff.preserves_bytes",
                    "semantic-cutoff-cert-v1 preserves_bytes do not match canonical encoding",
                ));
            }
            let expected_id = compute_identity(IdentityDomain::Receipt, &artifact.packed_bytes);
            if expected_id != cert.cert_identity {
                diagnostics.push(Diagnostic::new(
                    DiagnosticCode::CanonicalContentMismatch,
                    REQUIREMENT_CUTOFF_IDENTITY,
                    "semantic_cutoff.cert_identity",
                    "semantic-cutoff-cert-v1 cert_identity does not match canonical Preserves bytes",
                ));
            }
        }
        Err(error) => {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::MalformedProjectionOutput,
                REQUIREMENT_CUTOFF_IDENTITY,
                "semantic_cutoff.preserves_bytes",
                format!("semantic-cutoff-cert-v1 canonical re-encode failed: {error}"),
            ));
        }
    }

    if diagnostics.is_empty() {
        Ok(())
    } else {
        diagnostics.sort();
        diagnostics.dedup();
        Err(diagnostics)
    }
}

fn validate_schema_and_non_claims(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) {
    if input.schema_version != SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION {
        failure_codes.insert(E_CERT_METADATA_INVALID.to_string());
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_CUTOFF_PROFILE,
            "semantic_cutoff.schema_version",
            "semantic cutoff certificate schema version must be semantic-cutoff-cert-v1",
        ));
    }
    if let Some(vein_id) = &input.vein_proof_cert_identity
        && vein_id.validate_domain(IdentityDomain::Receipt).is_err()
    {
        failure_codes.insert(E_CERT_METADATA_INVALID.to_string());
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IdentityDomainMismatch,
            REQUIREMENT_CUTOFF_IDENTITY,
            "semantic_cutoff.vein_proof_cert_identity",
            "chained Vein proof certificate identity must use the receipt domain",
        ));
    }
    if input.non_claims.is_empty() || input.non_claims.iter().any(|c| c.trim().is_empty()) {
        failure_codes.insert(E_CERT_METADATA_INVALID.to_string());
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingNonClaim,
            REQUIREMENT_CUTOFF_PROFILE,
            "semantic_cutoff.non_claims",
            "semantic-cutoff-cert-v1 must declare explicit non-empty non-claims",
        ));
    }
    for required in VEIN_PROOF_CERT_REQUIRED_NON_CLAIMS {
        if !input.non_claims.iter().any(|claim| claim == required) {
            failure_codes.insert(E_CERT_METADATA_INVALID.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingNonClaim,
                    REQUIREMENT_CUTOFF_PROFILE,
                    "semantic_cutoff.non_claims",
                    "semantic-cutoff-cert-v1 must preserve mandatory proof-evidence non-claims",
                )
                .with_detail("missing", *required),
            );
        }
    }
}

fn validate_noble_recipe(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) {
    let recipe = &input.noble_recipe;
    if recipe.schema != NOBLE_RECIPE_SCHEMA_V1 {
        failure_codes.insert(E_RECIPE_UNSUPPORTED_SCHEMA.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedSchemaVersion,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.schema",
                "NobleRecipeV1 schema must be noble-recipe/v1",
            )
            .with_detail("error_code", E_RECIPE_UNSUPPORTED_SCHEMA),
        );
    }
    if recipe.rule_hashes.len() > MAX_RECIPE_RULE_HASHES {
        failure_codes.insert(E_RECIPE_INVALID_PAYLOAD.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.rule_hashes",
                "NobleRecipeV1 rule_hashes exceeds MAX_RECIPE_RULE_HASHES",
            )
            .with_detail("error_code", E_RECIPE_INVALID_PAYLOAD),
        );
    }
    if recipe.params_canonical_json.len() > MAX_RECIPE_PARAMS_JSON_BYTES
        || serde_json::from_str::<serde_json::Value>(&recipe.params_canonical_json).is_err()
    {
        failure_codes.insert(E_RECIPE_INVALID_PAYLOAD.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::NonCanonicalInput,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.params_canonical_json",
                "NobleRecipeV1 params_canonical_json must be bounded valid JSON",
            )
            .with_detail("error_code", E_RECIPE_INVALID_PAYLOAD),
        );
    }
    let recomputed = recipe.recompute_recipe_blake3();
    if recomputed != recipe.recipe_blake3 {
        failure_codes.insert(E_RECIPE_DIGEST_MISMATCH.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::CanonicalContentMismatch,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.noble_recipe.recipe_blake3",
                "NobleRecipeV1 declared recipe_blake3 disagrees with canonical digest",
            )
            .with_detail("error_code", E_RECIPE_DIGEST_MISMATCH)
            .with_detail("expected", recomputed.as_str())
            .with_detail("actual", recipe.recipe_blake3.as_str()),
        );
    }
    if let Some(caller_contract) = &input.caller_expected_contract_id
        && caller_contract != &recipe.expected_contract_id
    {
        failure_codes.insert(E_RECIPE_STALE_CALLER_CONTRACT.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::StaleIdentity,
                REQUIREMENT_CUTOFF_RECIPE,
                "semantic_cutoff.caller_expected_contract_id",
                "caller expected contract_id disagrees with updated callee contract_id",
            )
            .with_detail("error_code", E_RECIPE_STALE_CALLER_CONTRACT)
            .with_detail("caller_expected_contract_id", caller_contract.as_str())
            .with_detail(
                "recipe_expected_contract_id",
                recipe.expected_contract_id.as_str(),
            ),
        );
    }
}

fn validate_cutoff_and_nssa(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) {
    let recipe = &input.noble_recipe;
    if let Some(before_src) = input.before_nssa_source.as_deref() {
        let computed = compute_alpha_canonical_ssa_blake3(before_src);
        if computed != recipe.parent_canonical_ssa_blake3 {
            failure_codes.insert(E_SEMANTIC_CUTOFF_MISMATCH.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::SourceHashMismatch,
                    REQUIREMENT_CUTOFF_DECISION,
                    "semantic_cutoff.before_nssa_source",
                    "alpha-normalized before .nssa digest does not match parent_canonical_ssa_blake3",
                )
                .with_detail("error_code", E_SEMANTIC_CUTOFF_MISMATCH)
                .with_detail("computed", computed.as_str())
                .with_detail("declared", recipe.parent_canonical_ssa_blake3.as_str()),
            );
        }
    }
    if let Some(after_src) = input.after_nssa_source.as_deref() {
        let computed = compute_alpha_canonical_ssa_blake3(after_src);
        if computed != recipe.expected_canonical_ssa_blake3 {
            failure_codes.insert(E_SEMANTIC_CUTOFF_MISMATCH.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::SourceHashMismatch,
                    REQUIREMENT_CUTOFF_DECISION,
                    "semantic_cutoff.after_nssa_source",
                    "alpha-normalized after .nssa digest does not match expected_canonical_ssa_blake3",
                )
                .with_detail("error_code", E_SEMANTIC_CUTOFF_MISMATCH)
                .with_detail("computed", computed.as_str())
                .with_detail("declared", recipe.expected_canonical_ssa_blake3.as_str()),
            );
        }
    }

    let expected_decision = evaluate_semantic_early_cutoff(
        &recipe.parent_layer_identity(),
        &recipe.expected_layer_identity(),
    );
    let matches_decision = match (&expected_decision, &input.cutoff_decision) {
        (
            SemanticCutoffDecision::FullReverifyRequired { .. },
            SemanticCutoffDecision::FullReverifyRequired { reason },
        ) => !reason.trim().is_empty(),
        (expected, actual) => expected == actual,
    };
    if !matches_decision {
        failure_codes.insert(E_SEMANTIC_CUTOFF_MISMATCH.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::CanonicalContentMismatch,
                REQUIREMENT_CUTOFF_DECISION,
                "semantic_cutoff.cutoff_decision",
                "declared SemanticCutoffDecision disagrees with 4-layer recipe identities",
            )
            .with_detail("error_code", E_SEMANTIC_CUTOFF_MISMATCH),
        );
    }
}

fn validate_rewrite_trace_sem(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) -> (bool, Vec<String>, bool) {
    let sem = &input.rewrite_trace_sem;
    let recipe = &input.noble_recipe;

    if sem.lean_version.trim().is_empty() || sem.proof_module.trim().is_empty() {
        failure_codes.insert(E_CERT_METADATA_INVALID.to_string());
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_CUTOFF_REWRITE_SEM,
            "semantic_cutoff.rewrite_trace_sem",
            "NobleRewriteTraceSem receipt must record lean_version and proof_module",
        ));
    }

    if !sem.trace_sound_proved {
        failure_codes.insert(E_RECIPE_UNPROVED_RULE.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CUTOFF_REWRITE_SEM,
                "semantic_cutoff.rewrite_trace_sem.trace_sound_proved",
                "NobleRewriteTraceSem replayRewriteTrace_sound must be proved",
            )
            .with_detail("error_code", E_RECIPE_UNPROVED_RULE),
        );
    }

    // Verify rewrite rule provenance: PeepholeRewriteTrace must declare non-empty rules,
    // and every declared recipe rule hash MUST appear in `sem.proved_rule_hashes`.
    let proved_set: BTreeSet<&str> = sem
        .proved_rule_hashes
        .iter()
        .map(Blake3Hex::as_str)
        .collect();
    if recipe.transform == RecipeTransformKind::PeepholeRewriteTrace
        && recipe.rule_hashes.is_empty()
    {
        failure_codes.insert(E_RECIPE_UNPROVED_RULE.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::MissingCheckedLaw,
                REQUIREMENT_CUTOFF_REWRITE_SEM,
                "semantic_cutoff.noble_recipe.rule_hashes",
                "PeepholeRewriteTrace recipe must declare at least one Lean-proved rule hash",
            )
            .with_detail("error_code", E_RECIPE_UNPROVED_RULE),
        );
    }
    for rule_hash in &recipe.rule_hashes {
        if !proved_set.contains(rule_hash.as_str()) {
            failure_codes.insert(E_RECIPE_UNPROVED_RULE.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingCheckedLaw,
                    REQUIREMENT_CUTOFF_REWRITE_SEM,
                    "semantic_cutoff.noble_recipe.rule_hashes",
                    "rewrite trace references an unproved rule hash absent from NobleRewriteTraceSem",
                )
                .with_detail("error_code", E_RECIPE_UNPROVED_RULE)
                .with_detail("rule_hash", rule_hash.as_str()),
            );
        }
    }

    // Separate Constant-Time (CT) gate: fails closed on `ct_gate_passed == false` OR any witness.
    let ct_gate_passed = sem.ct_gate_passed && sem.ct_violations.is_empty();
    if !sem.ct_gate_passed {
        failure_codes.insert(E_CT_GATE_VIOLATION.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CUTOFF_CT_GATE,
                "semantic_cutoff.rewrite_trace_sem.ct_gate_passed",
                "separate constant-time verification gate (checkProgramCT_sound) failed",
            )
            .with_detail("error_code", E_CT_GATE_VIOLATION),
        );
    }
    for violation in &sem.ct_violations {
        failure_codes.insert(E_CT_GATE_VIOLATION.to_string());
        let mut diag = Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_CUTOFF_CT_GATE,
            "semantic_cutoff.rewrite_trace_sem.ct_violations",
            "constant-time separation gate reported observable leakage witness",
        )
        .with_detail("error_code", E_CT_GATE_VIOLATION)
        .with_detail("leak_kind", violation.leak_kind.clone())
        .with_detail("witness_summary", violation.witness_summary.clone());
        if let Some(rule_hash) = &violation.rule_hash {
            diag = diag.with_detail("rule_hash", rule_hash.as_str());
        }
        diagnostics.push(diag);
    }

    // Zero-Z3 axiom ceiling & zero sorry/custom axioms on NobleRewriteTraceSem too.
    let mut axiom_ok = true;
    if sem.sorry_count > 0 || sem.custom_axiom_count > 0 {
        axiom_ok = false;
        failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CUTOFF_REWRITE_SEM,
                "semantic_cutoff.rewrite_trace_sem.soundness",
                "NobleRewriteTraceSem must have zero sorry placeholders and zero custom axioms",
            )
            .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
            .with_detail("sorry_count", sem.sorry_count.to_string())
            .with_detail("custom_axiom_count", sem.custom_axiom_count.to_string()),
        );
    }
    if sem.axioms_used.len() > MAX_AXIOMS_PER_RECEIPT {
        axiom_ok = false;
        failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_REWRITE_SEM,
                "semantic_cutoff.rewrite_trace_sem.axioms_used",
                "NobleRewriteTraceSem axiom list exceeds MAX_AXIOMS_PER_RECEIPT",
            )
            .with_detail("error_code", E_VERMILION_AXIOM_CEILING),
        );
    }
    let observed_axioms = match check_vermilion_axiom_ceiling(&sem.axioms_used) {
        Ok(allowed) => allowed,
        Err(rejected) => {
            axiom_ok = false;
            failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CUTOFF_REWRITE_SEM,
                    "semantic_cutoff.rewrite_trace_sem.axioms_used",
                    "NobleRewriteTraceSem breached the zero-Z3 axiom ceiling",
                )
                .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                .with_detail("rejected_axioms", rejected.join(",")),
            );
            sem.axioms_used.clone()
        }
    };

    (ct_gate_passed, observed_axioms, axiom_ok)
}

fn validate_vermilion_obligations(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) -> (Vec<String>, bool) {
    let obligations = &input.vermilion_obligations;
    if obligations.is_empty() {
        failure_codes.insert(E_VERMILION_OBLIGATION_INVALID.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::MissingInput,
                REQUIREMENT_CUTOFF_VERMILION,
                "semantic_cutoff.vermilion_obligations",
                "semantic-cutoff-cert-v1 requires at least one zero-Z3 Vermilion obligation receipt",
            )
            .with_detail("error_code", E_VERMILION_OBLIGATION_INVALID),
        );
        return (Vec::new(), false);
    }
    if obligations.len() > MAX_VERMILION_OBLIGATIONS {
        failure_codes.insert(E_VERMILION_OBLIGATION_INVALID.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::ResourceLimitExceeded,
                REQUIREMENT_CUTOFF_VERMILION,
                "semantic_cutoff.vermilion_obligations",
                "Vermilion obligation count exceeds MAX_VERMILION_OBLIGATIONS",
            )
            .with_detail("error_code", E_VERMILION_OBLIGATION_INVALID),
        );
        return (Vec::new(), false);
    }

    let mut observed = BTreeSet::new();
    let mut ceiling_passed = true;
    let mut seen_names = BTreeSet::new();

    for (index, obligation) in obligations.iter().enumerate() {
        if obligation.obligation_name.trim().is_empty() || obligation.lean_version.trim().is_empty()
        {
            failure_codes.insert(E_VERMILION_OBLIGATION_INVALID.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::IncompleteMetadata,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations",
                    "Vermilion obligation receipt must record obligation_name and lean_version",
                )
                .with_detail("error_code", E_VERMILION_OBLIGATION_INVALID)
                .with_detail("index", index.to_string()),
            );
        }
        if !seen_names.insert(obligation.obligation_name.as_str()) {
            failure_codes.insert(E_VERMILION_OBLIGATION_INVALID.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations",
                    "Vermilion obligation names must be unique within a semantic cutoff cert",
                )
                .with_detail("error_code", E_VERMILION_OBLIGATION_INVALID)
                .with_detail("obligation_name", obligation.obligation_name.clone()),
            );
        }
        if !obligation.kernel_checked {
            failure_codes.insert(E_VERMILION_OBLIGATION_INVALID.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations.kernel_checked",
                    "Vermilion obligation must be kernel_checked == true",
                )
                .with_detail("error_code", E_VERMILION_OBLIGATION_INVALID)
                .with_detail("obligation_name", obligation.obligation_name.clone()),
            );
        }
        if !obligation.zero_z3 {
            ceiling_passed = false;
            failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations.zero_z3",
                    "Vermilion obligation must be 100% zero-Z3 (zero_z3 == true)",
                )
                .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                .with_detail("obligation_name", obligation.obligation_name.clone()),
            );
        }
        if obligation.sorry_count > 0 || obligation.custom_axiom_count > 0 {
            ceiling_passed = false;
            failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations.soundness",
                    "Vermilion obligation must have zero sorry placeholders and zero custom axioms",
                )
                .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                .with_detail("obligation_name", obligation.obligation_name.clone())
                .with_detail("sorry_count", obligation.sorry_count.to_string())
                .with_detail(
                    "custom_axiom_count",
                    obligation.custom_axiom_count.to_string(),
                ),
            );
        }
        if obligation.axioms_used.len() > MAX_AXIOMS_PER_RECEIPT {
            ceiling_passed = false;
            failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::ResourceLimitExceeded,
                    REQUIREMENT_CUTOFF_VERMILION,
                    "semantic_cutoff.vermilion_obligations.axioms_used",
                    "Vermilion obligation axiom list exceeds MAX_AXIOMS_PER_RECEIPT",
                )
                .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                .with_detail("obligation_name", obligation.obligation_name.clone()),
            );
            continue;
        }
        match check_vermilion_axiom_ceiling(&obligation.axioms_used) {
            Ok(allowed) => {
                observed.extend(allowed);
            }
            Err(rejected) => {
                ceiling_passed = false;
                failure_codes.insert(E_VERMILION_AXIOM_CEILING.to_string());
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::UnsupportedClaim,
                        REQUIREMENT_CUTOFF_VERMILION,
                        "semantic_cutoff.vermilion_obligations.axioms_used",
                        "Vermilion obligation depends on forbidden axiom(s) outside {propext, Classical.choice, Quot.sound}",
                    )
                    .with_detail("error_code", E_VERMILION_AXIOM_CEILING)
                    .with_detail("obligation_name", obligation.obligation_name.clone())
                    .with_detail("rejected_axioms", rejected.join(",")),
                );
                observed.extend(obligation.axioms_used.iter().cloned());
            }
        }
    }

    (observed.into_iter().collect(), ceiling_passed)
}

fn validate_octet_diff_gate(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) -> (bool, Option<Blake3Hex>) {
    let Some(gate) = input.octet_diff_gate.as_ref() else {
        failure_codes.insert(E_OCTET_DIFF_GATE_FAILED.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::MissingInput,
                REQUIREMENT_CUTOFF_OCTET_GATE,
                "semantic_cutoff.octet_diff_gate",
                "missing mandatory pre-cutoff `cargo octet --diff-base --rust-nickel-drift --algo-equiv --fleet-index` gate receipt",
            )
            .with_detail("error_code", E_OCTET_DIFF_GATE_FAILED),
        );
        return (false, None);
    };

    let all_flags_checked = gate.diff_base_checked
        && gate.rust_nickel_drift_checked
        && gate.algo_equiv_checked
        && gate.fleet_index_checked;
    let zero_drift = gate.rust_nickel_drift_count == 0 && gate.algo_equiv_drift_count == 0;
    let gate_ok = gate.passed && all_flags_checked && zero_drift;

    if !all_flags_checked {
        failure_codes.insert(E_OCTET_DIFF_GATE_FAILED.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::IncompleteMetadata,
                REQUIREMENT_CUTOFF_OCTET_GATE,
                "semantic_cutoff.octet_diff_gate",
                "Octet pre-cutoff gate must verify all four flags: --diff-base, --rust-nickel-drift, --algo-equiv, --fleet-index",
            )
            .with_detail("error_code", E_OCTET_DIFF_GATE_FAILED),
        );
    }
    if !zero_drift {
        failure_codes.insert(E_OCTET_DIFF_GATE_FAILED.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CUTOFF_OCTET_GATE,
                "semantic_cutoff.octet_diff_gate.drift",
                "Octet diff-time gate detected Rust<->Nickel or algorithmic drift",
            )
            .with_detail("error_code", E_OCTET_DIFF_GATE_FAILED)
            .with_detail(
                "rust_nickel_drift_count",
                gate.rust_nickel_drift_count.to_string(),
            )
            .with_detail(
                "algo_equiv_drift_count",
                gate.algo_equiv_drift_count.to_string(),
            ),
        );
    }
    if !gate.passed {
        failure_codes.insert(E_OCTET_DIFF_GATE_FAILED.to_string());
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CUTOFF_OCTET_GATE,
                "semantic_cutoff.octet_diff_gate.passed",
                "Octet pre-cutoff diff gate reported passed == false",
            )
            .with_detail("error_code", E_OCTET_DIFF_GATE_FAILED),
        );
    }

    (gate_ok, Some(gate.gate_receipt_blake3.clone()))
}

fn validate_mantle_cas_reuse(
    input: &SemanticCutoffCertInput,
    diagnostics: &mut Vec<Diagnostic>,
    failure_codes: &mut BTreeSet<String>,
) -> (bool, Option<Blake3Hex>) {
    let allows_reuse = input.cutoff_decision.allows_mantle_cas_reuse();
    match (&input.mantle_cas_reuse, allows_reuse) {
        (Some(binding), true) => {
            if !binding.downstream_audits_skipped {
                return (false, Some(binding.cached_output_root.clone()));
            }
            (true, Some(binding.cached_output_root.clone()))
        }
        (Some(binding), false) => {
            if binding.downstream_audits_skipped {
                failure_codes.insert(E_MANTLE_CAS_REUSE_INVALID.to_string());
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::UnsupportedClaim,
                        REQUIREMENT_CUTOFF_MANTLE_CAS,
                        "semantic_cutoff.mantle_cas_reuse.downstream_audits_skipped",
                        "downstream audits cannot be skipped when SemanticCutoffDecision requires re-verification",
                    )
                    .with_detail("error_code", E_MANTLE_CAS_REUSE_INVALID),
                );
            }
            (false, None)
        }
        (None, true) => {
            failure_codes.insert(E_MANTLE_CAS_REUSE_INVALID.to_string());
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingInput,
                    REQUIREMENT_CUTOFF_MANTLE_CAS,
                    "semantic_cutoff.mantle_cas_reuse",
                    "semantic early-cutoff hit must bind a verified Mantle CAS output root",
                )
                .with_detail("error_code", E_MANTLE_CAS_REUSE_INVALID),
            );
            (false, None)
        }
        (None, false) => (false, None),
    }
}

fn canonical_non_claims(supplied: &[String]) -> Vec<String> {
    supplied
        .iter()
        .map(String::as_str)
        .chain(SEMANTIC_CUTOFF_CERT_NON_CLAIMS.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn hash_len_prefixed_str(hasher: &mut blake3::Hasher, value: &str) {
    let len = u64::try_from(value.len()).unwrap_or(u64::MAX);
    hasher.update(&len.to_le_bytes());
    hasher.update(value.as_bytes());
    hasher.update(&[0u8]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(label: &[u8]) -> Blake3Hex {
        Blake3Hex::from_bytes(label)
    }

    fn valid_vermilion_receipt() -> VermilionObligationReceipt {
        VermilionObligationReceipt {
            obligation_name: "pvh_pt_audit".to_string(),
            lean_version: "4.35.0".to_string(),
            kernel_checked: true,
            zero_z3: true,
            sorry_count: 0,
            custom_axiom_count: 0,
            axioms_used: vec![
                "propext".to_string(),
                "Classical.choice".to_string(),
                "Quot.sound".to_string(),
            ],
            statement_blake3: h(b"vermilion-pvh-pt-audit-stmt"),
            receipt_blake3: h(b"vermilion-pvh-pt-audit-receipt"),
        }
    }

    fn valid_octet_gate() -> OctetDiffGateReceipt {
        OctetDiffGateReceipt {
            diff_base_checked: true,
            rust_nickel_drift_checked: true,
            algo_equiv_checked: true,
            fleet_index_checked: true,
            rust_nickel_drift_count: 0,
            algo_equiv_drift_count: 0,
            passed: true,
            gate_receipt_blake3: h(b"octet-diff-base-gate-receipt"),
        }
    }

    fn alpha_cutoff_input() -> Result<SemanticCutoffCertInput, Diagnostic> {
        let before_src = "// original comment\nfn add_one(%a: u64) -> u64 {\n  %r = i64.add %a, 1\n  ret %r\n}\n";
        let after_src = "// renamed variable\nfn add_one(%x: u64) -> u64 {\n  %out = i64.add %x, 1\n  ret %out\n}\n";
        let before_ssa = compute_alpha_canonical_ssa_blake3(before_src);
        let after_ssa = compute_alpha_canonical_ssa_blake3(after_src);
        assert_eq!(before_ssa, after_ssa);

        let contract_id = h(b"contract-v1");
        let abi_id = h(b"abi-x86-64-sysv");
        let rule_alpha = h(b"rule-alpha-refactor");

        let recipe = NobleRecipeV1::build(NobleRecipeV1Params {
            parent_blake3: h(before_src.as_bytes()),
            parent_canonical_ssa_blake3: before_ssa.clone(),
            parent_contract_id: contract_id.clone(),
            parent_abi_id: abi_id.clone(),
            pinned_toolchain_blake3: h(b"noble-toolchain-4.35.0"),
            transform: RecipeTransformKind::AstAlphaRefactor,
            rule_hashes: vec![rule_alpha.clone()],
            params_canonical_json: "{\"from\":\"%a\",\"to\":\"%x\"}".to_string(),
            expected_output_blake3: h(after_src.as_bytes()),
            expected_canonical_ssa_blake3: after_ssa.clone(),
            expected_contract_id: contract_id,
            expected_abi_id: abi_id,
        })?;

        let decision = evaluate_semantic_early_cutoff(
            &recipe.parent_layer_identity(),
            &recipe.expected_layer_identity(),
        );
        assert_eq!(
            decision,
            SemanticCutoffDecision::AstAlphaIdenticalSkipAll {
                canonical_ssa_blake3: after_ssa,
            }
        );

        Ok(SemanticCutoffCertInput {
            schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION.to_string(),
            noble_recipe: recipe,
            cutoff_decision: decision,
            before_nssa_source: Some(before_src.to_string()),
            after_nssa_source: Some(after_src.to_string()),
            caller_expected_contract_id: Some(h(b"contract-v1")),
            rewrite_trace_sem: NobleRewriteTraceSemReceipt {
                lean_version: "4.35.0".to_string(),
                proof_module: "NobleRewriteTraceSem".to_string(),
                trace_sound_proved: true,
                ct_gate_passed: true,
                ct_violations: Vec::new(),
                proved_rule_hashes: vec![rule_alpha],
                axioms_used: vec!["propext".to_string(), "Quot.sound".to_string()],
                sorry_count: 0,
                custom_axiom_count: 0,
                receipt_blake3: h(b"noble-rewrite-trace-sem-receipt"),
            },
            vermilion_obligations: vec![valid_vermilion_receipt()],
            vein_proof_cert_identity: Some(compute_identity(
                IdentityDomain::Receipt,
                b"vein-proof-cert-bytes",
            )),
            octet_diff_gate: Some(valid_octet_gate()),
            mantle_cas_reuse: Some(MantleCasReuseBinding {
                cached_output_root: h(b"mantle-cas-verified-root"),
                downstream_audits_skipped: true,
                reused_artifact_identities: vec![h(b"mantle-cas-artifact-1")],
            }),
            non_claims: default_semantic_cutoff_non_claims(),
        })
    }

    #[test]
    fn alpha_rename_cutoff_hit_emits_pass_and_reuses_mantle_cas() -> Result<(), String> {
        let input = alpha_cutoff_input().map_err(|d| d.message)?;
        let cert = admit_semantic_cutoff_cert(&input).map_err(|rej| {
            format!(
                "valid alpha cutoff cert must be admitted: {:?}",
                rej.cert.failure_codes
            )
        })?;
        assert_eq!(cert.schema_version, SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION);
        assert_eq!(cert.status, SemanticCutoffProofStatus::Pass);
        assert_eq!(cert.status_line, SEMANTIC_CUTOFF_PROOF_PASS);
        assert!(cert.reuse_mantle_cas_outputs);
        assert_eq!(
            cert.mantle_cas_output_root,
            Some(h(b"mantle-cas-verified-root"))
        );
        assert!(cert.ct_gate_passed);
        assert!(cert.vermilion_axiom_ceiling_passed);
        assert!(cert.octet_diff_gate_passed);
        assert!(cert.failure_codes.is_empty());
        assert_eq!(
            cert.vermilion_axioms_observed,
            vec![
                "Classical.choice".to_string(),
                "Quot.sound".to_string(),
                "propext".to_string(),
            ]
        );
        assert_eq!(verify_semantic_cutoff_cert_integrity(&cert), Ok(()));
        Ok(())
    }

    #[test]
    fn proved_peephole_rewrite_trace_preserves_contract_and_reuses_callers() -> Result<(), String> {
        let rule1 = h(b"rule1_compact_shift_one");
        let rule4 = h(b"rule4_rotate64_fuse");
        let recipe = NobleRecipeV1::build(NobleRecipeV1Params {
            parent_blake3: h(b"parent-bin"),
            parent_canonical_ssa_blake3: h(b"parent-ssa-before-rewrite"),
            parent_contract_id: h(b"contract-v1"),
            parent_abi_id: h(b"abi-x86-64"),
            pinned_toolchain_blake3: h(b"toolchain-4.35"),
            transform: RecipeTransformKind::PeepholeRewriteTrace,
            rule_hashes: vec![rule1.clone(), rule4.clone()],
            params_canonical_json: "{\"shrink_bytes\":11}".to_string(),
            expected_output_blake3: h(b"child-bin"),
            expected_canonical_ssa_blake3: h(b"child-ssa-after-rewrite"),
            expected_contract_id: h(b"contract-v1"),
            expected_abi_id: h(b"abi-x86-64"),
        })
        .map_err(|d| d.message)?;

        let decision = evaluate_semantic_early_cutoff(
            &recipe.parent_layer_identity(),
            &recipe.expected_layer_identity(),
        );
        assert_eq!(
            decision,
            SemanticCutoffDecision::ContractPreservedReuseCallers {
                contract_id: h(b"contract-v1"),
                abi_id: h(b"abi-x86-64"),
            }
        );

        let input = SemanticCutoffCertInput {
            schema_version: SEMANTIC_CUTOFF_CERT_SCHEMA_VERSION.to_string(),
            noble_recipe: recipe,
            cutoff_decision: decision,
            before_nssa_source: None,
            after_nssa_source: None,
            caller_expected_contract_id: Some(h(b"contract-v1")),
            rewrite_trace_sem: NobleRewriteTraceSemReceipt {
                lean_version: "4.35.0".to_string(),
                proof_module: "NobleRewriteTraceSem".to_string(),
                trace_sound_proved: true,
                ct_gate_passed: true,
                ct_violations: Vec::new(),
                proved_rule_hashes: vec![rule1, rule4],
                axioms_used: vec!["propext".to_string()],
                sorry_count: 0,
                custom_axiom_count: 0,
                receipt_blake3: h(b"rewrite-sem-receipt"),
            },
            vermilion_obligations: vec![valid_vermilion_receipt()],
            vein_proof_cert_identity: None,
            octet_diff_gate: Some(valid_octet_gate()),
            mantle_cas_reuse: Some(MantleCasReuseBinding {
                cached_output_root: h(b"mantle-cas-caller-root"),
                downstream_audits_skipped: true,
                reused_artifact_identities: vec![h(b"caller-proof-1")],
            }),
            non_claims: default_semantic_cutoff_non_claims(),
        };

        let cert = admit_semantic_cutoff_cert(&input).map_err(|rej| {
            format!(
                "proved rewrite trace must pass: {:?}",
                rej.cert.failure_codes
            )
        })?;
        assert_eq!(cert.status, SemanticCutoffProofStatus::Pass);
        assert!(cert.reuse_mantle_cas_outputs);
        Ok(())
    }

    #[test]
    fn unproved_rewrite_rule_fails_closed_with_e_recipe_unproved_rule() -> Result<(), String> {
        let mut input = alpha_cutoff_input().map_err(|d| d.message)?;
        let unproved_rule = h(b"unproved-evil-rewrite-rule");
        let recipe = NobleRecipeV1::build(NobleRecipeV1Params {
            parent_blake3: input.noble_recipe.parent_blake3.clone(),
            parent_canonical_ssa_blake3: input.noble_recipe.parent_canonical_ssa_blake3.clone(),
            parent_contract_id: input.noble_recipe.parent_contract_id.clone(),
            parent_abi_id: input.noble_recipe.parent_abi_id.clone(),
            pinned_toolchain_blake3: input.noble_recipe.pinned_toolchain_blake3.clone(),
            transform: RecipeTransformKind::PeepholeRewriteTrace,
            rule_hashes: vec![unproved_rule],
            params_canonical_json: "{}".to_string(),
            expected_output_blake3: input.noble_recipe.expected_output_blake3.clone(),
            expected_canonical_ssa_blake3: input.noble_recipe.expected_canonical_ssa_blake3.clone(),
            expected_contract_id: input.noble_recipe.expected_contract_id.clone(),
            expected_abi_id: input.noble_recipe.expected_abi_id.clone(),
        })
        .map_err(|d| d.message)?;
        input.noble_recipe = recipe;

        let Err(rejection) = admit_semantic_cutoff_cert(&input) else {
            return Err("unproved rewrite rule must fail closed".to_string());
        };
        assert_eq!(rejection.cert.status, SemanticCutoffProofStatus::Fail);
        assert_eq!(rejection.cert.status_line, SEMANTIC_CUTOFF_PROOF_FAIL);
        assert!(!rejection.cert.reuse_mantle_cas_outputs);
        assert!(
            rejection
                .cert
                .failure_codes
                .contains(&E_RECIPE_UNPROVED_RULE.to_string())
        );
        Ok(())
    }

    #[test]
    fn vermilion_axiom_ceiling_rejects_sorry_reduce_bool_trust_compiler_and_z3()
    -> Result<(), String> {
        for forbidden in [
            "sorryAx",
            "Lean.ofReduceBool",
            "Lean.trustCompiler",
            "Z3.smtOracle",
            "bv_decide",
        ] {
            let mut input = alpha_cutoff_input().map_err(|d| d.message)?;
            if let Some(first) = input.vermilion_obligations.first_mut() {
                first.axioms_used.push(forbidden.to_string());
            }
            let Err(rejection) = admit_semantic_cutoff_cert(&input) else {
                return Err(format!("forbidden axiom {forbidden} must fail closed"));
            };
            assert_eq!(rejection.cert.status, SemanticCutoffProofStatus::Fail);
            assert!(!rejection.cert.vermilion_axiom_ceiling_passed);
            assert!(!rejection.cert.reuse_mantle_cas_outputs);
            assert!(
                rejection
                    .cert
                    .failure_codes
                    .contains(&E_VERMILION_AXIOM_CEILING.to_string())
            );
        }
        Ok(())
    }

    #[test]
    fn ct_gate_violation_fails_closed() -> Result<(), String> {
        let mut input = alpha_cutoff_input().map_err(|d| d.message)?;
        input.rewrite_trace_sem.ct_gate_passed = false;
        input.rewrite_trace_sem.ct_violations.push(CtGateViolation {
            rule_hash: Some(h(b"rule-secret-branch")),
            leak_kind: "secret_branch".to_string(),
            witness_summary: "diverging LeakEvent.branchTaken on secret bit 0 vs 1".to_string(),
        });

        let Err(rejection) = admit_semantic_cutoff_cert(&input) else {
            return Err("CT gate violation must fail closed".to_string());
        };
        assert_eq!(rejection.cert.status, SemanticCutoffProofStatus::Fail);
        assert!(!rejection.cert.ct_gate_passed);
        assert!(!rejection.cert.reuse_mantle_cas_outputs);
        assert!(
            rejection
                .cert
                .failure_codes
                .contains(&E_CT_GATE_VIOLATION.to_string())
        );
        Ok(())
    }

    #[test]
    fn missing_or_drifted_octet_diff_gate_fails_closed() -> Result<(), String> {
        let mut missing_input = alpha_cutoff_input().map_err(|d| d.message)?;
        missing_input.octet_diff_gate = None;
        let Err(missing_rej) = admit_semantic_cutoff_cert(&missing_input) else {
            return Err("missing Octet gate must fail closed".to_string());
        };
        assert_eq!(missing_rej.cert.status, SemanticCutoffProofStatus::Fail);
        assert!(!missing_rej.cert.octet_diff_gate_passed);
        assert!(
            missing_rej
                .cert
                .failure_codes
                .contains(&E_OCTET_DIFF_GATE_FAILED.to_string())
        );

        let mut drifted_input = alpha_cutoff_input().map_err(|d| d.message)?;
        if let Some(gate) = drifted_input.octet_diff_gate.as_mut() {
            gate.rust_nickel_drift_count = 1;
        }
        let Err(drifted_rej) = admit_semantic_cutoff_cert(&drifted_input) else {
            return Err("Rust<->Nickel drift must fail closed".to_string());
        };
        assert!(!drifted_rej.cert.octet_diff_gate_passed);
        assert!(
            drifted_rej
                .cert
                .failure_codes
                .contains(&E_OCTET_DIFF_GATE_FAILED.to_string())
        );
        Ok(())
    }

    #[test]
    fn tampered_cert_preserves_bytes_fail_integrity_verification() -> Result<(), String> {
        let input = alpha_cutoff_input().map_err(|d| d.message)?;
        let mut cert = admit_semantic_cutoff_cert(&input)
            .map_err(|rej| format!("valid cert must be admitted: {:?}", rej.cert.failure_codes))?;
        cert.reuse_mantle_cas_outputs = false;
        let result = verify_semantic_cutoff_cert_integrity(&cert);
        assert!(result.is_err());
        Ok(())
    }

    #[test]
    fn stale_caller_contract_fails_closed() -> Result<(), String> {
        let mut input = alpha_cutoff_input().map_err(|d| d.message)?;
        input.caller_expected_contract_id = Some(h(b"stale-caller-contract-v0"));
        let Err(rejection) = admit_semantic_cutoff_cert(&input) else {
            return Err("stale caller contract must fail closed".to_string());
        };
        assert!(
            rejection
                .cert
                .failure_codes
                .contains(&E_RECIPE_STALE_CALLER_CONTRACT.to_string())
        );
        Ok(())
    }
}
