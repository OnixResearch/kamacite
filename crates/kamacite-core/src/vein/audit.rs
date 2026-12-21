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
        reason = "The Vein audit profile mirrors the fixture-covered ast-grep audit DTO layout."
    )
)]

//! Vein seam/extraction audit receipts and Nickel Preserves equivalence
//! receipts. Structural similarity and mechanical extraction never prove
//! general semantic equivalence; Nickel equivalence compares only canonical
//! Preserves projections of evaluated JSON-compatible export values.

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::identity::{Blake3Hex, IdentityDomain, WireIdentity, compute_identity};
use crate::nickel_preserves::{
    NICKEL_PRESERVES_MAPPING_PROFILE, NICKEL_PRESERVES_ROOT_LABEL, NICKEL_PRESERVES_SCHEMA_VERSION,
};
use crate::preserves_codec::{
    PRESERVES_CANONICAL_CODEC, PreservesLimits, PreservesSchema, PreservesSyntax,
    canonicalize_preserves, encode_typed_preserves,
};
use preserves::ValueImpl;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const VEIN_AUDIT_SCHEMA_VERSION: &str = "kamacite.vein-audit.v1";
pub const VEIN_VALENCE_SCHEMA_VERSION: &str = "kamacite.vein-valence.v1";
pub const VEIN_NICKEL_EQUIVALENCE_SCHEMA_VERSION: &str = "kamacite.vein-nickel-equivalence.v1";
pub const VEIN_PROOF_CERT_SCHEMA_VERSION: &str = "kamacite.vein-proof-cert-receipt.v1";
pub const VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION: &str = "kamacite.vein-proof-cert-valence.v1";
pub const VEIN_PROOF_CERT_JSON_PROJECTION: &str = "kamacite.vein-proof-cert-receipt.v1.compat-json";
pub const VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION: &str = "kamacite.vein-nickel-contracts.v1";
pub const VEIN_RECORDED_ONLY_ROLE: &str = "recorded-only";
pub const VEIN_BOUNDARY_ROLE: &str = "boundary";
pub const VEIN_NICKEL_LANGUAGE: &str = "nickel";
pub const VEIN_LEAN_LANGUAGE: &str = "lean4";
const VEIN_LEAN_LANGUAGE_ALIAS: &str = "lean";
pub const VEIN_STRUCTURAL_NON_CLAIM: &str =
    "structural similarity or mechanical extraction does not prove general semantic equivalence";
pub const VEIN_NICKEL_EQUIVALENCE_NON_CLAIMS: &[&str] = &[
    "equal canonical Preserves values cover only the JSON-compatible Nickel export value",
    "not equivalence of Nickel contracts, metadata, laziness, or unevaluated source",
    "source envelopes bind only the named top-level files, not their import closure",
    "not Nickel evaluator correctness",
];
pub const VEIN_NICKEL_CONTRACTS_NON_CLAIMS: &[&str] = &[
    "evaluated bindings cover only JSON-compatible Nickel export values",
    "source envelopes bind the named top-level files, not Nickel evaluator correctness",
];
pub const VEIN_PROOF_CERT_REQUIRED_NON_CLAIMS: &[&str] = &[
    "not verifier soundness",
    "not release eligibility",
    "not downstream correctness",
];
pub const VEIN_PROOF_CERT_NON_CLAIMS: &[&str] = &[
    "not verifier soundness",
    "not release eligibility",
    "not downstream correctness",
    "Lean 4 equivalence covers only the modeled pure slice in EquivCerts.lean",
];

const VEIN_PROOF_CERT_FORBIDDEN_CLAIM_FRAGMENTS: &[&str] = &[
    "proves verifier soundness",
    "proves release eligibility",
    "proves downstream correctness",
    "proves octet acceptance",
    "proves mantle release",
    "proves cairn readiness",
    "proves general semantic equivalence",
];

const VEIN_AUDIT_ROOT_LABEL: &str = "kamacite-vein-audit-v1";
const VEIN_VALENCE_ROOT_LABEL: &str = "kamacite-vein-valence-v1";
const VEIN_SOURCE_SCOPE_ROOT_LABEL: &str = "kamacite-vein-source-scope-v1";
const VEIN_FINDINGS_ROOT_LABEL: &str = "kamacite-vein-findings-v1";
const VEIN_NICKEL_EQUIVALENCE_ROOT_LABEL: &str = "kamacite-vein-nickel-equivalence-v1";
const VEIN_NICKEL_CONTRACTS_ROOT_LABEL: &str = "kamacite-vein-nickel-contracts-v1";
const VEIN_PROOF_CERT_ROOT_LABEL: &str = "kamacite-vein-proof-cert-receipt-v1";
const VEIN_PROOF_CERT_VALENCE_ROOT_LABEL: &str = "kamacite-vein-proof-cert-valence-v1";
const MAX_JACCARD_MILLIS: u32 = 1000;
const NICKEL_ROOT_ARITY: usize = 2;

const REQUIREMENT_PROFILE: &str = "kamacite.vein_audit.profile";
const REQUIREMENT_IDENTITY: &str = "kamacite.vein_audit.identity";
const REQUIREMENT_FINDINGS: &str = "kamacite.vein_audit.findings";
const REQUIREMENT_EXTRACTIONS: &str = "kamacite.vein_audit.extractions";
const REQUIREMENT_VALENCE: &str = "kamacite.vein_audit.valence_export";
const REQUIREMENT_NICKEL_EQUIVALENCE: &str = "kamacite.vein_audit.nickel_equivalence";
const REQUIREMENT_NICKEL_CONTRACTS: &str = "kamacite.vein_audit.nickel_contracts";
const REQUIREMENT_PROOF_CERT_PROFILE: &str = "kamacite.vein_proof_cert.profile";
const REQUIREMENT_PROOF_CERT_SOUNDNESS: &str = "kamacite.vein_proof_cert.soundness";
const REQUIREMENT_PROOF_CERT_IDENTITY: &str = "kamacite.vein_proof_cert.identity";
const REQUIREMENT_PROOF_CERT_VALENCE: &str = "kamacite.vein_proof_cert.valence_export";
const REQUIREMENT_PROOF_CERT_NON_CLAIMS: &str = "kamacite.vein_proof_cert.non_claims";
const REQUIREMENT_PROOF_CERT_COMPILER_LAB: &str = "kamacite.vein_proof_cert.compiler_lab_audit";

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VeinSourceEnvelope {
    pub path: String,
    pub language: String,
    pub source_identity: WireIdentity,
    pub byte_len: u64,
}

impl VeinSourceEnvelope {
    /// Binds exact source bytes to a source-domain BLAKE3 envelope.
    pub fn from_bytes(
        path: impl Into<String>,
        language: impl Into<String>,
        bytes: &[u8],
    ) -> Result<Self, std::num::TryFromIntError> {
        Ok(Self {
            path: path.into(),
            language: language.into(),
            source_identity: compute_identity(IdentityDomain::Source, bytes),
            byte_len: u64::try_from(bytes.len())?,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VeinSeamFinding {
    pub rule_id: String,
    pub language: String,
    pub kind: String,
    pub left_path: String,
    pub left_symbol: String,
    pub left_start_line: u32,
    pub right_path: String,
    pub right_symbol: String,
    pub right_start_line: u32,
    /// Jaccard similarity as exact integer thousandths (`0..=1000`).
    pub jaccard_millis: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VeinExtractionArtifact {
    pub action_id: String,
    pub kind: String,
    pub before_envelopes: Vec<VeinSourceEnvelope>,
    pub after_envelopes: Vec<VeinSourceEnvelope>,
    pub verify_command: Option<String>,
    pub verified: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VeinAuditInput {
    pub schema_version: String,
    pub profile_id: String,
    pub vein_version: String,
    pub verification_role: String,
    pub source_envelopes: Vec<VeinSourceEnvelope>,
    pub findings: Vec<VeinSeamFinding>,
    pub extractions: Vec<VeinExtractionArtifact>,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename = "kamacite-vein-valence-v1")]
pub struct VeinValenceProjection {
    pub schema_version: String,
    pub audit_receipt_identity: WireIdentity,
    pub profile_id: String,
    pub vein_version: String,
    pub verification_role: String,
    pub source_scope_identity: WireIdentity,
    pub findings_identity: WireIdentity,
    pub finding_count: u64,
    pub extraction_count: u64,
    pub verified_extraction_count: u64,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct VeinAuditValidation {
    pub schema_version: String,
    pub receipt_identity: WireIdentity,
    /// Canonical packed Preserves receipt bytes; `receipt_identity` hashes them.
    pub preserves_bytes: Vec<u8>,
    pub source_scope_identity: WireIdentity,
    pub findings_identity: WireIdentity,
    pub non_claims: Vec<String>,
    pub valence_projection: VeinValenceProjection,
    pub valence_projection_identity: WireIdentity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NickelEquivalenceInput {
    pub before_envelope: VeinSourceEnvelope,
    pub after_envelope: VeinSourceEnvelope,
    pub before_preserves_bytes: Vec<u8>,
    pub after_preserves_bytes: Vec<u8>,
    pub evaluator_id: String,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NickelEquivalenceReceipt {
    pub schema_version: String,
    pub equivalent: bool,
    pub evaluator_id: String,
    pub before_source_identity: WireIdentity,
    pub after_source_identity: WireIdentity,
    pub before_value_identity: WireIdentity,
    pub after_value_identity: WireIdentity,
    pub receipt_identity: WireIdentity,
    /// Canonical packed Preserves receipt bytes; `receipt_identity` hashes them.
    pub preserves_bytes: Vec<u8>,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct LeanProofSoundnessAudit {
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompilerLabAuditInput {
    pub passed: bool,
    pub axiom_audit_passed: bool,
    pub audit_blake3: Blake3Hex,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_blake3: Option<Blake3Hex>,
    pub lean_version: String,
    pub theorem_count: u64,
    #[serde(default)]
    pub allowed_axioms: Vec<String>,
    pub kani_status: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompilerLabAuditEvidence {
    pub audit_blake3: Blake3Hex,
    pub cert_blake3: Blake3Hex,
    pub lean_version: String,
    pub theorem_count: u64,
    pub allowed_axioms: Vec<String>,
    pub kani_status: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VeinProofCertInput {
    pub schema_version: String,
    pub shared_crate_name: String,
    pub cert_envelope: VeinSourceEnvelope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_source: Option<String>,
    pub lean_version: String,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    pub consolidated_classes: u64,
    pub lean_verified_members: u64,
    pub rewritten_functions: u64,
    pub inlined_wrappers: u64,
    pub adopted_drift_functions: u64,
    pub emitted_witness_tests: u64,
    #[serde(default)]
    pub drift_witness_digests: Vec<Blake3Hex>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rust_nickel_verified: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rust_nickel_drifted: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_lab_audit: Option<CompilerLabAuditInput>,
    pub non_claims: Vec<String>,
    #[serde(default)]
    pub semantic_claims: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename = "kamacite-vein-proof-cert-valence-v1")]
pub struct VeinProofCertValenceProjection {
    pub schema_version: String,
    pub receipt_identity: WireIdentity,
    pub shared_crate_name: String,
    pub verification_role: String,
    pub cert_source_identity: WireIdentity,
    pub cert_byte_len: u64,
    pub lean_version: String,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    pub consolidated_classes: u64,
    pub lean_verified_members: u64,
    pub rewritten_functions: u64,
    pub inlined_wrappers: u64,
    pub adopted_drift_functions: u64,
    pub emitted_witness_tests: u64,
    pub drift_witness_count: u64,
    pub rust_nickel_verified: Option<u64>,
    pub rust_nickel_drifted: Option<u64>,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct VeinProofCertJsonProjection {
    pub schema_version: String,
    pub compatibility_projection: String,
    pub canonical_identity_owner: String,
    pub receipt_identity: WireIdentity,
    pub shared_crate_name: String,
    pub cert_envelope: VeinSourceEnvelope,
    pub lean_version: String,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    pub consolidated_classes: u64,
    pub lean_verified_members: u64,
    pub rewritten_functions: u64,
    pub inlined_wrappers: u64,
    pub adopted_drift_functions: u64,
    pub emitted_witness_tests: u64,
    pub drift_witness_digests: Vec<Blake3Hex>,
    pub rust_nickel_verified: Option<u64>,
    pub rust_nickel_drifted: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_lab_audit: Option<CompilerLabAuditEvidence>,
    pub non_claims: Vec<String>,
    pub valence_projection: VeinProofCertValenceProjection,
    pub valence_projection_identity: WireIdentity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct VeinProofCertReceipt {
    pub schema_version: String,
    pub canonical_codec: String,
    pub receipt_identity: WireIdentity,
    /// Canonical packed Preserves receipt bytes; `receipt_identity` hashes them.
    pub preserves_bytes: Vec<u8>,
    pub shared_crate_name: String,
    pub cert_envelope: VeinSourceEnvelope,
    pub lean_version: String,
    pub sorry_count: u64,
    pub custom_axiom_count: u64,
    pub consolidated_classes: u64,
    pub lean_verified_members: u64,
    pub rewritten_functions: u64,
    pub inlined_wrappers: u64,
    pub adopted_drift_functions: u64,
    pub emitted_witness_tests: u64,
    pub drift_witness_digests: Vec<Blake3Hex>,
    pub rust_nickel_verified: Option<u64>,
    pub rust_nickel_drifted: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_lab_audit: Option<CompilerLabAuditEvidence>,
    pub non_claims: Vec<String>,
    pub valence_projection: VeinProofCertValenceProjection,
    pub valence_projection_identity: WireIdentity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NickelContractBinding {
    pub name: String,
    pub value_json: String,
    pub value_identity: WireIdentity,
    pub regex_patterns: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NickelContractFileInput {
    pub source_envelope: VeinSourceEnvelope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_json_bytes: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_preserves_bytes: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EvaluatedNickelContractFile {
    pub source_envelope: VeinSourceEnvelope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_identity: Option<WireIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_value: Option<serde_json::Value>,
    pub bindings: Vec<NickelContractBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NickelContractsManifest {
    pub schema_version: String,
    pub canonical_codec: String,
    pub evaluator_id: String,
    pub passed: bool,
    pub manifest_identity: WireIdentity,
    /// Canonical packed Preserves manifest bytes; `manifest_identity` hashes them.
    pub preserves_bytes: Vec<u8>,
    pub files: Vec<EvaluatedNickelContractFile>,
    pub non_claims: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-source-scope-v1")]
struct VeinSourceScope<'a> {
    envelopes: &'a [VeinSourceEnvelope],
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-findings-v1")]
struct VeinFindingSet<'a> {
    findings: &'a [VeinSeamFinding],
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-audit-v1")]
struct VeinAuditReceiptBody<'a> {
    schema_version: &'a str,
    profile_id: &'a str,
    vein_version: &'a str,
    verification_role: &'a str,
    source_scope_identity: &'a WireIdentity,
    findings_identity: &'a WireIdentity,
    source_envelopes: &'a [VeinSourceEnvelope],
    findings: &'a [VeinSeamFinding],
    extractions: &'a [VeinExtractionArtifact],
    non_claims: &'a [String],
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-nickel-equivalence-v1")]
struct NickelEquivalenceReceiptBody<'a> {
    schema_version: &'a str,
    equivalent: bool,
    evaluator_id: &'a str,
    before_envelope: &'a VeinSourceEnvelope,
    after_envelope: &'a VeinSourceEnvelope,
    before_value_identity: &'a WireIdentity,
    after_value_identity: &'a WireIdentity,
    non_claims: &'a [String],
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-proof-cert-receipt-v1")]
struct VeinProofCertReceiptBody<'a> {
    schema_version: &'a str,
    shared_crate_name: &'a str,
    cert_envelope: &'a VeinSourceEnvelope,
    lean_version: &'a str,
    sorry_count: u64,
    custom_axiom_count: u64,
    consolidated_classes: u64,
    lean_verified_members: u64,
    rewritten_functions: u64,
    inlined_wrappers: u64,
    adopted_drift_functions: u64,
    emitted_witness_tests: u64,
    drift_witness_digests: &'a [Blake3Hex],
    rust_nickel_verified: Option<u64>,
    rust_nickel_drifted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compiler_lab_audit: Option<&'a CompilerLabAuditEvidence>,
    non_claims: &'a [String],
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-nickel-contract-file-v1")]
struct NickelContractFileBody<'a> {
    source_envelope: &'a VeinSourceEnvelope,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_identity: Option<&'a WireIdentity>,
    bindings: &'a [NickelContractBinding],
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename = "kamacite-vein-nickel-contracts-v1")]
struct NickelContractsManifestBody<'a> {
    schema_version: &'a str,
    evaluator_id: &'a str,
    passed: bool,
    files: Vec<NickelContractFileBody<'a>>,
    non_claims: &'a [String],
}

#[derive(Default)]
struct DiagnosticSink(Vec<Diagnostic>);

impl DiagnosticSink {
    fn push(&mut self, diagnostic: Diagnostic) {
        self.0.push(diagnostic);
    }

    fn extend(&mut self, diagnostic: Option<Diagnostic>) {
        self.0.extend(diagnostic);
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn into_sorted(mut self) -> Vec<Diagnostic> {
        self.0.sort();
        self.0.dedup();
        self.0
    }
}

struct PreservesEncodeSpec<'a> {
    schema_version: &'a str,
    root_label: &'a str,
    requirement: &'a str,
}

/// Validates a Vein seam/extraction audit and binds it into a canonical
/// Preserves receipt plus a Valence projection. Findings are canonicalized
/// into sorted order; extractions keep their declared application order.
pub fn validate_vein_audit(input: &VeinAuditInput) -> Result<VeinAuditValidation, Vec<Diagnostic>> {
    let mut diagnostics = DiagnosticSink::default();
    if input.schema_version != VEIN_AUDIT_SCHEMA_VERSION {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_PROFILE,
            "vein.schema_version",
            "Vein audit schema version is unsupported",
        ));
    }
    if [&input.profile_id, &input.vein_version]
        .iter()
        .any(|value| value.trim().is_empty())
    {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_PROFILE,
            "vein.profile",
            "Vein audit must name its profile and Vein producer version",
        ));
    }
    if !matches!(
        input.verification_role.as_str(),
        VEIN_RECORDED_ONLY_ROLE | VEIN_BOUNDARY_ROLE
    ) {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_VALENCE,
            "vein.verification_role",
            "Vein evidence may use only recorded-only or boundary verification roles",
        ));
    }
    diagnostics.validate_non_claims(&input.non_claims, "vein.non_claims");
    diagnostics.validate_envelopes(&input.source_envelopes, "vein.source_envelopes");
    diagnostics.validate_findings(input);
    diagnostics.validate_extractions(&input.extractions);
    if !diagnostics.is_empty() {
        return Err(diagnostics.into_sorted());
    }
    build_audit_validation(input).map_err(|diagnostic| vec![diagnostic])
}

/// Compares two canonical Nickel Preserves values and binds both source
/// envelopes and value identities into a canonical Preserves receipt.
pub fn validate_nickel_equivalence(
    input: &NickelEquivalenceInput,
) -> Result<NickelEquivalenceReceipt, Vec<Diagnostic>> {
    let mut diagnostics = DiagnosticSink::default();
    for (envelope, field) in [
        (
            &input.before_envelope,
            "vein.nickel_equivalence.before_envelope",
        ),
        (
            &input.after_envelope,
            "vein.nickel_equivalence.after_envelope",
        ),
    ] {
        diagnostics.validate_envelope(envelope, field);
        if envelope.language != VEIN_NICKEL_LANGUAGE {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::UnsupportedArtifactClass,
                REQUIREMENT_NICKEL_EQUIVALENCE,
                field,
                "Nickel equivalence envelopes must declare the nickel language",
            ));
        }
    }
    if input.evaluator_id.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedEvaluatorIdentity,
            REQUIREMENT_NICKEL_EQUIVALENCE,
            "vein.nickel_equivalence.evaluator_id",
            "Nickel equivalence must name the reference evaluator that produced both values",
        ));
    }
    diagnostics.validate_non_claims(&input.non_claims, "vein.nickel_equivalence.non_claims");
    let before = canonical_nickel_value_identity(
        &input.before_preserves_bytes,
        "vein.nickel_equivalence.before_preserves_bytes",
    );
    let after = canonical_nickel_value_identity(
        &input.after_preserves_bytes,
        "vein.nickel_equivalence.after_preserves_bytes",
    );
    let (before_value_identity, after_value_identity) = match (before, after) {
        (Ok(before), Ok(after)) if diagnostics.is_empty() => (before, after),
        (before, after) => {
            diagnostics.extend(before.err());
            diagnostics.extend(after.err());
            return Err(diagnostics.into_sorted());
        }
    };
    let equivalent = before_value_identity == after_value_identity;
    let non_claims = canonical_non_claims(&input.non_claims, VEIN_NICKEL_EQUIVALENCE_NON_CLAIMS);
    let body = NickelEquivalenceReceiptBody {
        schema_version: VEIN_NICKEL_EQUIVALENCE_SCHEMA_VERSION,
        equivalent,
        evaluator_id: &input.evaluator_id,
        before_envelope: &input.before_envelope,
        after_envelope: &input.after_envelope,
        before_value_identity: &before_value_identity,
        after_value_identity: &after_value_identity,
        non_claims: &non_claims,
    };
    let preserves_bytes = encode_preserves(
        &body,
        PreservesEncodeSpec {
            schema_version: VEIN_NICKEL_EQUIVALENCE_SCHEMA_VERSION,
            root_label: VEIN_NICKEL_EQUIVALENCE_ROOT_LABEL,
            requirement: REQUIREMENT_NICKEL_EQUIVALENCE,
        },
    )
    .map_err(|diagnostic| vec![diagnostic])?;
    Ok(NickelEquivalenceReceipt {
        schema_version: VEIN_NICKEL_EQUIVALENCE_SCHEMA_VERSION.to_string(),
        equivalent,
        evaluator_id: input.evaluator_id.clone(),
        before_source_identity: input.before_envelope.source_identity.clone(),
        after_source_identity: input.after_envelope.source_identity.clone(),
        before_value_identity,
        after_value_identity,
        receipt_identity: compute_identity(IdentityDomain::Receipt, &preserves_bytes),
        preserves_bytes,
        non_claims,
    })
}

fn build_audit_validation(input: &VeinAuditInput) -> Result<VeinAuditValidation, Diagnostic> {
    let mut findings = input.findings.clone();
    findings.sort();
    let non_claims = canonical_non_claims(&input.non_claims, &[VEIN_STRUCTURAL_NON_CLAIM]);
    let source_scope_identity = compute_identity(
        IdentityDomain::Adapter,
        &encode_preserves(
            &VeinSourceScope {
                envelopes: &input.source_envelopes,
            },
            PreservesEncodeSpec {
                schema_version: VEIN_AUDIT_SCHEMA_VERSION,
                root_label: VEIN_SOURCE_SCOPE_ROOT_LABEL,
                requirement: REQUIREMENT_IDENTITY,
            },
        )?,
    );
    let findings_identity = compute_identity(
        IdentityDomain::Adapter,
        &encode_preserves(
            &VeinFindingSet {
                findings: &findings,
            },
            PreservesEncodeSpec {
                schema_version: VEIN_AUDIT_SCHEMA_VERSION,
                root_label: VEIN_FINDINGS_ROOT_LABEL,
                requirement: REQUIREMENT_IDENTITY,
            },
        )?,
    );
    let body = VeinAuditReceiptBody {
        schema_version: VEIN_AUDIT_SCHEMA_VERSION,
        profile_id: &input.profile_id,
        vein_version: &input.vein_version,
        verification_role: &input.verification_role,
        source_scope_identity: &source_scope_identity,
        findings_identity: &findings_identity,
        source_envelopes: &input.source_envelopes,
        findings: &findings,
        extractions: &input.extractions,
        non_claims: &non_claims,
    };
    let preserves_bytes = encode_preserves(
        &body,
        PreservesEncodeSpec {
            schema_version: VEIN_AUDIT_SCHEMA_VERSION,
            root_label: VEIN_AUDIT_ROOT_LABEL,
            requirement: REQUIREMENT_IDENTITY,
        },
    )?;
    let receipt_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    let verified_extractions = input
        .extractions
        .iter()
        .filter(|extraction| extraction.verified)
        .count();
    let valence_projection = VeinValenceProjection {
        schema_version: VEIN_VALENCE_SCHEMA_VERSION.to_string(),
        audit_receipt_identity: receipt_identity.clone(),
        profile_id: input.profile_id.clone(),
        vein_version: input.vein_version.clone(),
        verification_role: input.verification_role.clone(),
        source_scope_identity: source_scope_identity.clone(),
        findings_identity: findings_identity.clone(),
        finding_count: to_u64_count(findings.len())?,
        extraction_count: to_u64_count(input.extractions.len())?,
        verified_extraction_count: to_u64_count(verified_extractions)?,
        non_claims: non_claims.clone(),
    };
    let valence_projection_identity = compute_identity(
        IdentityDomain::Projection,
        &encode_preserves(
            &valence_projection,
            PreservesEncodeSpec {
                schema_version: VEIN_VALENCE_SCHEMA_VERSION,
                root_label: VEIN_VALENCE_ROOT_LABEL,
                requirement: REQUIREMENT_VALENCE,
            },
        )?,
    );
    Ok(VeinAuditValidation {
        schema_version: VEIN_AUDIT_SCHEMA_VERSION.to_string(),
        receipt_identity,
        preserves_bytes,
        source_scope_identity,
        findings_identity,
        non_claims,
        valence_projection,
        valence_projection_identity,
    })
}

impl DiagnosticSink {
    fn validate_non_claims(&mut self, non_claims: &[String], field: &str) {
        if non_claims.is_empty() || non_claims.iter().any(|claim| claim.trim().is_empty()) {
            self.push(Diagnostic::new(
                DiagnosticCode::MissingNonClaim,
                REQUIREMENT_PROFILE,
                field,
                "Vein evidence must carry explicit non-empty non-claims",
            ));
        }
    }

    fn validate_envelope(&mut self, envelope: &VeinSourceEnvelope, field: &str) {
        if envelope.path.is_empty() || envelope.language.is_empty() {
            self.push(
                Diagnostic::new(
                    DiagnosticCode::IncompleteMetadata,
                    REQUIREMENT_IDENTITY,
                    field,
                    "Vein source envelopes must name a path and language",
                )
                .with_detail("path", envelope.path.clone()),
            );
        }
        if envelope
            .source_identity
            .validate_domain(IdentityDomain::Source)
            .is_err()
        {
            self.push(
                Diagnostic::new(
                    DiagnosticCode::IdentityDomainMismatch,
                    REQUIREMENT_IDENTITY,
                    field,
                    "Vein source envelopes must bind a source-domain BLAKE3 identity",
                )
                .with_detail("path", envelope.path.clone()),
            );
        }
    }

    fn validate_envelopes(&mut self, envelopes: &[VeinSourceEnvelope], field: &str) {
        for envelope in envelopes {
            self.validate_envelope(envelope, field);
        }
        if envelopes
            .windows(2)
            .any(|pair| matches!(pair, [left, right] if left.path >= right.path))
        {
            self.push(Diagnostic::new(
                DiagnosticCode::NonCanonicalInput,
                REQUIREMENT_IDENTITY,
                field,
                "Vein source envelopes must be unique and sorted by path",
            ));
        }
    }

    fn validate_findings(&mut self, input: &VeinAuditInput) {
        let declared_paths = input
            .source_envelopes
            .iter()
            .map(|envelope| envelope.path.as_str())
            .collect::<BTreeSet<_>>();
        let mut seen = BTreeSet::new();
        for (index, finding) in input.findings.iter().enumerate() {
            let finding_diagnostic = |code, message: &str| {
                Diagnostic::new(code, REQUIREMENT_FINDINGS, "vein.findings", message)
                    .with_detail("index", index.to_string())
            };
            if [
                &finding.rule_id,
                &finding.language,
                &finding.kind,
                &finding.left_path,
                &finding.left_symbol,
                &finding.right_path,
                &finding.right_symbol,
            ]
            .iter()
            .any(|value| value.is_empty())
            {
                self.push(finding_diagnostic(
                    DiagnosticCode::IncompleteMetadata,
                    "Vein findings must name rule, language, kind, paths, and symbols",
                ));
            }
            if finding.jaccard_millis > MAX_JACCARD_MILLIS {
                self.push(finding_diagnostic(
                    DiagnosticCode::UnsupportedClaim,
                    "Vein jaccard_millis must be an integer in 0..=1000",
                ));
            }
            if finding.left_start_line == 0 || finding.right_start_line == 0 {
                self.push(finding_diagnostic(
                    DiagnosticCode::SourceSpanFabrication,
                    "Vein finding start lines are 1-based and must be nonzero",
                ));
            }
            if !declared_paths.contains(finding.left_path.as_str())
                || !declared_paths.contains(finding.right_path.as_str())
            {
                self.push(finding_diagnostic(
                    DiagnosticCode::MissingSourceBytes,
                    "Vein findings must reference declared source envelopes",
                ));
            }
            if finding.left_path == finding.right_path
                && finding.left_symbol == finding.right_symbol
                && finding.left_start_line == finding.right_start_line
            {
                self.push(finding_diagnostic(
                    DiagnosticCode::SourceSpanFabrication,
                    "Vein findings must pair two distinct source sites",
                ));
            }
            if !seen.insert(finding) {
                self.push(finding_diagnostic(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    "Vein findings must be unique",
                ));
            }
        }
    }

    fn validate_extractions(&mut self, extractions: &[VeinExtractionArtifact]) {
        let mut action_ids = BTreeSet::new();
        for (index, extraction) in extractions.iter().enumerate() {
            let extraction_diagnostic = |code, message: &str| {
                Diagnostic::new(code, REQUIREMENT_EXTRACTIONS, "vein.extractions", message)
                    .with_detail("index", index.to_string())
            };
            if extraction.action_id.is_empty() || extraction.kind.is_empty() {
                self.push(extraction_diagnostic(
                    DiagnosticCode::IncompleteMetadata,
                    "Vein extractions must name an action ID and kind",
                ));
            }
            if !action_ids.insert(extraction.action_id.as_str()) {
                self.push(extraction_diagnostic(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    "Vein extraction action IDs must be unique",
                ));
            }
            if extraction.before_envelopes.is_empty() || extraction.after_envelopes.is_empty() {
                self.push(extraction_diagnostic(
                    DiagnosticCode::MissingSourceBytes,
                    "Vein extractions must bind before and after source envelopes",
                ));
            }
            if extraction
                .verify_command
                .as_ref()
                .is_some_and(|command| command.trim().is_empty())
                || (extraction.verified && extraction.verify_command.is_none())
            {
                self.push(extraction_diagnostic(
                    DiagnosticCode::UnsupportedClaim,
                    "verified Vein extractions must name the non-empty command that verified them",
                ));
            }
            self.validate_envelopes(
                &extraction.before_envelopes,
                "vein.extractions.before_envelopes",
            );
            self.validate_envelopes(
                &extraction.after_envelopes,
                "vein.extractions.after_envelopes",
            );
        }
    }
}

fn canonical_nickel_value_identity(bytes: &[u8], field: &str) -> Result<WireIdentity, Diagnostic> {
    let malformed = |message: String| {
        Diagnostic::new(
            DiagnosticCode::NonCanonicalInput,
            REQUIREMENT_NICKEL_EQUIVALENCE,
            field,
            message,
        )
    };
    let artifact = canonicalize_preserves(
        bytes,
        PreservesSyntax::Packed,
        PreservesSchema {
            schema_version: NICKEL_PRESERVES_SCHEMA_VERSION,
            root_label: NICKEL_PRESERVES_ROOT_LABEL,
        },
        PreservesLimits::default(),
    )
    .map_err(|error| malformed(format!("Nickel Preserves value is not admitted: {error}")))?;
    // The root record is `<label mapping_profile value>`; the profile string
    // pins the closed JSON-value alternatives used by the Nickel mapping.
    let mapping_profile = artifact
        .value
        .collect_simple_record(NICKEL_PRESERVES_ROOT_LABEL, Some(NICKEL_ROOT_ARITY))
        .and_then(|record| {
            record
                .fields_iter()
                .next()
                .and_then(|field| field.as_string().map(|text| text.into_owned()))
        });
    if mapping_profile.as_deref() != Some(NICKEL_PRESERVES_MAPPING_PROFILE) {
        return Err(malformed(
            "Nickel Preserves value does not use the supported mapping profile".to_string(),
        ));
    }
    Ok(compute_identity(
        IdentityDomain::CanonicalValue,
        &artifact.packed_bytes,
    ))
}

fn canonical_non_claims(supplied: &[String], mandatory: &[&str]) -> Vec<String> {
    supplied
        .iter()
        .map(String::as_str)
        .chain(mandatory.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn encode_preserves<T: Serialize>(
    value: &T,
    spec: PreservesEncodeSpec<'_>,
) -> Result<Vec<u8>, Diagnostic> {
    encode_typed_preserves(
        value,
        PreservesSchema {
            schema_version: spec.schema_version,
            root_label: spec.root_label,
        },
        PreservesLimits::default(),
    )
    .map(|artifact| artifact.packed_bytes)
    .map_err(|error| {
        Diagnostic::new(
            DiagnosticCode::MalformedProjectionOutput,
            spec.requirement,
            spec.root_label,
            format!("Vein canonical Preserves encoding failed: {error}"),
        )
    })
}

/// Returns the canonical set of mandatory non-claims for a Vein proof
/// certificate receipt.
#[must_use]
pub fn default_vein_proof_cert_non_claims() -> Vec<String> {
    VEIN_PROOF_CERT_NON_CLAIMS
        .iter()
        .map(|claim| (*claim).to_string())
        .collect()
}

/// Pure Lean 4 soundness scanner for `EquivCerts.lean` bundles.
/// Counts `sorry`/`admit`/`sorryAx` placeholders, custom `axiom` declarations,
/// soundness bypass primitives (`native_decide`, `Lean.ofReduceBool`,
/// `implemented_by`, `extern`, `unsafe`, `opaque`, `partial`), and
/// guillemet-escaped identifiers (`«...»`) outside line comments (`--`),
/// nested block comments (`/- ... -/`), string literals, and character literals.
#[must_use]
pub fn audit_lean_proof_source(source: &str) -> LeanProofSoundnessAudit {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut index = 0usize;
    let mut block_comment_depth = 0usize;
    let mut audit = LeanProofSoundnessAudit::default();

    for _ in 0..len {
        if index >= len {
            break;
        }
        let next_index = index.saturating_add(1);
        let current = bytes.get(index).copied();
        let peek = bytes.get(next_index).copied();

        if block_comment_depth > 0 {
            if current == Some(b'/') && peek == Some(b'-') {
                block_comment_depth = block_comment_depth.saturating_add(1);
                index = index.saturating_add(2);
            } else if current == Some(b'-') && peek == Some(b'/') {
                block_comment_depth = block_comment_depth.saturating_sub(1);
                index = index.saturating_add(2);
            } else {
                index = next_index;
            }
            continue;
        }

        if current == Some(b'-') && peek == Some(b'-') {
            index = skip_line_comment(bytes, index);
            continue;
        }
        if current == Some(b'/') && peek == Some(b'-') {
            block_comment_depth = 1;
            index = index.saturating_add(2);
            continue;
        }
        if current == Some(b'r')
            && let Some((closed, next_pos)) = try_skip_lean_raw_string(bytes, index)
        {
            if !closed {
                audit.custom_axiom_count = audit.custom_axiom_count.saturating_add(1);
            }
            index = next_pos;
            continue;
        }
        if current == Some(b'!') && peek == Some(b'"') {
            audit.custom_axiom_count = audit.custom_axiom_count.saturating_add(1);
            index = audit_lean_interpolated_string(source, bytes, next_index, &mut audit);
            continue;
        }
        if current == Some(b'"') {
            index = skip_string_literal(bytes, index);
            continue;
        }
        if current == Some(b'\'') {
            index = skip_char_literal(bytes, index);
            continue;
        }
        if is_lean_guillemet_open(bytes, index) {
            let (inner_range, after_close) = scan_lean_escaped_ident(bytes, index);
            match inner_range.and_then(|(start, end)| source.get(start..end)) {
                Some("sorry" | "sorryAx" | "admit") => {
                    audit.sorry_count = audit.sorry_count.saturating_add(1);
                }
                _ => {
                    // Any escaped identifier (`«axiom»`, `«native_decide»`, or
                    // arbitrary guillemet-obfuscated identifier / unclosed `«`)
                    // is rejected fail-closed as a soundness bypass.
                    audit.custom_axiom_count = audit.custom_axiom_count.saturating_add(1);
                }
            }
            index = after_close;
            continue;
        }
        let Some(byte) = current else {
            break;
        };
        if is_lean_ident_start(byte) {
            let end = scan_lean_ident_end(bytes, index);
            if let Some(token) = source.get(index..end) {
                classify_lean_soundness_token(token, &mut audit);
            }
            index = end;
            continue;
        }
        index = next_index;
    }

    audit
}

fn classify_lean_soundness_token(token: &str, audit: &mut LeanProofSoundnessAudit) {
    match token {
        "sorry" | "sorryAx" | "admit" => {
            audit.sorry_count = audit.sorry_count.saturating_add(1);
        }
        "axiom" | "native_decide" | "ofReduceBool" | "Lean.ofReduceBool" | "ofReduceNat"
        | "Lean.ofReduceNat" | "trustCompiler" | "Lean.trustCompiler" | "csimp"
        | "implemented_by" | "extern" | "unsafe" | "opaque" | "partial" => {
            audit.custom_axiom_count = audit.custom_axiom_count.saturating_add(1);
        }
        _ => {}
    }
}

/// Validates a Vein proof-carrying consolidation certificate and binds its
/// `EquivCerts.lean` envelope, Lean 4 toolchain version, consolidation counts,
/// drift witness digests, optional Rust <-> Nickel verdicts, and mandatory
/// non-claims into a canonical Preserves receipt plus a boundary-role Valence
/// Evidence IR projection. Fails closed if `sorry_count != 0`,
/// `custom_axiom_count != 0`, source bytes mismatch, mandatory non-claims are
/// missing, or forbidden overclaim fragments appear.
pub fn validate_vein_proof_cert(
    input: &VeinProofCertInput,
) -> Result<VeinProofCertReceipt, Vec<Diagnostic>> {
    let mut diagnostics = DiagnosticSink::default();
    if input.schema_version != VEIN_PROOF_CERT_SCHEMA_VERSION {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_PROOF_CERT_PROFILE,
            "vein.proof_cert.schema_version",
            "Vein proof certificate schema version is unsupported",
        ));
    }
    if input.shared_crate_name.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_PROOF_CERT_PROFILE,
            "vein.proof_cert.shared_crate_name",
            "Vein proof certificate must name its shared crate",
        ));
    }
    if input.lean_version.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_PROOF_CERT_PROFILE,
            "vein.proof_cert.lean_version",
            "Vein proof certificate must name the Lean 4 toolchain version",
        ));
    }
    diagnostics.validate_envelope(&input.cert_envelope, "vein.proof_cert.cert_envelope");
    if !matches!(
        input.cert_envelope.language.as_str(),
        VEIN_LEAN_LANGUAGE | VEIN_LEAN_LANGUAGE_ALIAS
    ) {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedArtifactClass,
            REQUIREMENT_PROOF_CERT_IDENTITY,
            "vein.proof_cert.cert_envelope",
            "Vein proof certificate source envelope must declare lean4 or lean language",
        ));
    }
    validate_proof_cert_soundness(&mut diagnostics, input);
    validate_proof_cert_compiler_lab_audit(&mut diagnostics, input);
    validate_proof_cert_non_claims(&mut diagnostics, input);
    if !diagnostics.is_empty() {
        return Err(diagnostics.into_sorted());
    }
    build_proof_cert_receipt(input).map_err(|diagnostic| vec![diagnostic])
}

/// Projects a validated Vein proof certificate receipt into its explicit
/// JSON compatibility projection referencing the canonical Preserves codec.
#[must_use]
pub fn vein_proof_cert_json_projection(
    receipt: &VeinProofCertReceipt,
) -> VeinProofCertJsonProjection {
    VeinProofCertJsonProjection {
        schema_version: receipt.schema_version.clone(),
        compatibility_projection: VEIN_PROOF_CERT_JSON_PROJECTION.to_string(),
        canonical_identity_owner: PRESERVES_CANONICAL_CODEC.to_string(),
        receipt_identity: receipt.receipt_identity.clone(),
        shared_crate_name: receipt.shared_crate_name.clone(),
        cert_envelope: receipt.cert_envelope.clone(),
        lean_version: receipt.lean_version.clone(),
        sorry_count: receipt.sorry_count,
        custom_axiom_count: receipt.custom_axiom_count,
        consolidated_classes: receipt.consolidated_classes,
        lean_verified_members: receipt.lean_verified_members,
        rewritten_functions: receipt.rewritten_functions,
        inlined_wrappers: receipt.inlined_wrappers,
        adopted_drift_functions: receipt.adopted_drift_functions,
        emitted_witness_tests: receipt.emitted_witness_tests,
        drift_witness_digests: receipt.drift_witness_digests.clone(),
        rust_nickel_verified: receipt.rust_nickel_verified,
        rust_nickel_drifted: receipt.rust_nickel_drifted,
        compiler_lab_audit: receipt.compiler_lab_audit.clone(),
        non_claims: receipt.non_claims.clone(),
        valence_projection: receipt.valence_projection.clone(),
        valence_projection_identity: receipt.valence_projection_identity.clone(),
    }
}

fn validate_proof_cert_compiler_lab_audit(
    diagnostics: &mut DiagnosticSink,
    input: &VeinProofCertInput,
) {
    let Some(audit) = input.compiler_lab_audit.as_ref() else {
        return;
    };
    if !audit.passed {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_PROOF_CERT_COMPILER_LAB,
            "vein.proof_cert.compiler_lab_audit.passed",
            "compiler-lab vein-equiv audit must report passed == true",
        ));
    }
    if !audit.axiom_audit_passed {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_PROOF_CERT_COMPILER_LAB,
            "vein.proof_cert.compiler_lab_audit.axiom_audit_passed",
            "compiler-lab vein-equiv audit must report axiom_audit_passed == true",
        ));
    }
    match (&audit.cert_blake3, input.cert_source.as_deref()) {
        (None, _) => {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::SourceHashMismatch,
                REQUIREMENT_PROOF_CERT_COMPILER_LAB,
                "vein.proof_cert.compiler_lab_audit.cert_blake3",
                "compiler-lab vein-equiv audit must bind cert_blake3",
            ));
        }
        (Some(audit_cert_blake3), Some(cert_source)) => {
            let expected = Blake3Hex::from_bytes(cert_source.as_bytes());
            if audit_cert_blake3 != &expected {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::SourceHashMismatch,
                        REQUIREMENT_PROOF_CERT_COMPILER_LAB,
                        "vein.proof_cert.compiler_lab_audit.cert_blake3",
                        "compiler-lab vein-equiv cert_blake3 does not match EquivCerts.lean bytes",
                    )
                    .with_detail("expected_cert_blake3", expected.as_str())
                    .with_detail("audit_cert_blake3", audit_cert_blake3.as_str()),
                );
            }
        }
        (Some(_), None) => {}
    }
    if audit.lean_version.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_PROOF_CERT_COMPILER_LAB,
            "vein.proof_cert.compiler_lab_audit.lean_version",
            "compiler-lab vein-equiv audit must record lean_version",
        ));
    }
    if audit.kani_status.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_PROOF_CERT_COMPILER_LAB,
            "vein.proof_cert.compiler_lab_audit.kani_status",
            "compiler-lab vein-equiv audit must record kani_status",
        ));
    }
}

fn validate_proof_cert_soundness(diagnostics: &mut DiagnosticSink, input: &VeinProofCertInput) {
    if input.sorry_count > 0 {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_PROOF_CERT_SOUNDNESS,
                "vein.proof_cert.soundness.sorry_count",
                "Vein proof certificate must have zero sorry placeholders",
            )
            .with_detail("sorry_count", input.sorry_count.to_string()),
        );
    }
    if input.custom_axiom_count > 0 {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_PROOF_CERT_SOUNDNESS,
                "vein.proof_cert.soundness.custom_axiom_count",
                "Vein proof certificate must have zero custom axioms",
            )
            .with_detail("custom_axiom_count", input.custom_axiom_count.to_string()),
        );
    }
    let Some(source) = input.cert_source.as_deref() else {
        return;
    };
    let expected_identity = compute_identity(IdentityDomain::Source, source.as_bytes());
    let expected_len = u64::try_from(source.len());
    if input.cert_envelope.source_identity != expected_identity
        || expected_len != Ok(input.cert_envelope.byte_len)
    {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::SourceHashMismatch,
            REQUIREMENT_PROOF_CERT_IDENTITY,
            "vein.proof_cert.cert_envelope",
            "EquivCerts.lean source envelope does not match supplied certificate bytes",
        ));
    }
    let audited = audit_lean_proof_source(source);
    if audited.sorry_count > 0 {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_PROOF_CERT_SOUNDNESS,
                "vein.proof_cert.soundness.sorry_count",
                "EquivCerts.lean contains sorry/admit and cannot be admitted as a sound proof certificate",
            )
            .with_detail("observed_sorry_count", audited.sorry_count.to_string()),
        );
    }
    if audited.custom_axiom_count > 0 {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_PROOF_CERT_SOUNDNESS,
                "vein.proof_cert.soundness.custom_axiom_count",
                "EquivCerts.lean declares custom axiom(s) and cannot be admitted as a sound proof certificate",
            )
            .with_detail(
                "observed_custom_axiom_count",
                audited.custom_axiom_count.to_string(),
            ),
        );
    }
}

fn validate_proof_cert_non_claims(diagnostics: &mut DiagnosticSink, input: &VeinProofCertInput) {
    let non_claims = input.non_claims.as_slice();
    if non_claims.is_empty() || non_claims.iter().any(|claim| claim.trim().is_empty()) {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::MissingNonClaim,
            REQUIREMENT_PROOF_CERT_NON_CLAIMS,
            "vein.proof_cert.non_claims",
            "Vein proof certificate must carry explicit non-empty non-claims",
        ));
    }
    for required in VEIN_PROOF_CERT_REQUIRED_NON_CLAIMS {
        if !non_claims.iter().any(|claim| claim == required) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingNonClaim,
                    REQUIREMENT_PROOF_CERT_NON_CLAIMS,
                    "vein.proof_cert.non_claims",
                    "Vein proof certificate must preserve mandatory proof-evidence non-claims",
                )
                .with_detail("missing", *required),
            );
        }
    }
    validate_proof_cert_forbidden_claims(
        diagnostics,
        &input.semantic_claims,
        "vein.proof_cert.semantic_claims",
    );
    validate_proof_cert_forbidden_claims(
        diagnostics,
        &input.non_claims,
        "vein.proof_cert.non_claims",
    );
}

fn validate_proof_cert_forbidden_claims(
    diagnostics: &mut DiagnosticSink,
    claims: &[String],
    field: &str,
) {
    let joined = claims.join(" ").to_ascii_lowercase();
    for forbidden in VEIN_PROOF_CERT_FORBIDDEN_CLAIM_FRAGMENTS {
        if joined.contains(forbidden) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::SemanticOverclaim,
                    REQUIREMENT_PROOF_CERT_NON_CLAIMS,
                    field,
                    "Vein proof certificate contains a forbidden downstream or soundness overclaim",
                )
                .with_detail("claim", *forbidden),
            );
        }
    }
}

fn build_proof_cert_receipt(
    input: &VeinProofCertInput,
) -> Result<VeinProofCertReceipt, Diagnostic> {
    let drift_witness_digests = input
        .drift_witness_digests
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let non_claims = canonical_non_claims(&input.non_claims, VEIN_PROOF_CERT_NON_CLAIMS);
    let compiler_lab_audit = input.compiler_lab_audit.as_ref().and_then(|audit| {
        audit
            .cert_blake3
            .as_ref()
            .map(|cert_blake3| CompilerLabAuditEvidence {
                audit_blake3: audit.audit_blake3.clone(),
                cert_blake3: cert_blake3.clone(),
                lean_version: audit.lean_version.clone(),
                theorem_count: audit.theorem_count,
                allowed_axioms: audit.allowed_axioms.clone(),
                kani_status: audit.kani_status.clone(),
            })
    });
    let body = VeinProofCertReceiptBody {
        schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION,
        shared_crate_name: &input.shared_crate_name,
        cert_envelope: &input.cert_envelope,
        lean_version: &input.lean_version,
        sorry_count: input.sorry_count,
        custom_axiom_count: input.custom_axiom_count,
        consolidated_classes: input.consolidated_classes,
        lean_verified_members: input.lean_verified_members,
        rewritten_functions: input.rewritten_functions,
        inlined_wrappers: input.inlined_wrappers,
        adopted_drift_functions: input.adopted_drift_functions,
        emitted_witness_tests: input.emitted_witness_tests,
        drift_witness_digests: &drift_witness_digests,
        rust_nickel_verified: input.rust_nickel_verified,
        rust_nickel_drifted: input.rust_nickel_drifted,
        compiler_lab_audit: compiler_lab_audit.as_ref(),
        non_claims: &non_claims,
    };
    let preserves_bytes = encode_preserves(
        &body,
        PreservesEncodeSpec {
            schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION,
            root_label: VEIN_PROOF_CERT_ROOT_LABEL,
            requirement: REQUIREMENT_PROOF_CERT_IDENTITY,
        },
    )?;
    let receipt_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    let valence_projection = VeinProofCertValenceProjection {
        schema_version: VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION.to_string(),
        receipt_identity: receipt_identity.clone(),
        shared_crate_name: input.shared_crate_name.clone(),
        verification_role: VEIN_BOUNDARY_ROLE.to_string(),
        cert_source_identity: input.cert_envelope.source_identity.clone(),
        cert_byte_len: input.cert_envelope.byte_len,
        lean_version: input.lean_version.clone(),
        sorry_count: input.sorry_count,
        custom_axiom_count: input.custom_axiom_count,
        consolidated_classes: input.consolidated_classes,
        lean_verified_members: input.lean_verified_members,
        rewritten_functions: input.rewritten_functions,
        inlined_wrappers: input.inlined_wrappers,
        adopted_drift_functions: input.adopted_drift_functions,
        emitted_witness_tests: input.emitted_witness_tests,
        drift_witness_count: to_u64_count(drift_witness_digests.len())?,
        rust_nickel_verified: input.rust_nickel_verified,
        rust_nickel_drifted: input.rust_nickel_drifted,
        non_claims: non_claims.clone(),
    };
    let valence_projection_identity = compute_identity(
        IdentityDomain::Projection,
        &encode_preserves(
            &valence_projection,
            PreservesEncodeSpec {
                schema_version: VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION,
                root_label: VEIN_PROOF_CERT_VALENCE_ROOT_LABEL,
                requirement: REQUIREMENT_PROOF_CERT_VALENCE,
            },
        )?,
    );
    Ok(VeinProofCertReceipt {
        schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION.to_string(),
        canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
        receipt_identity,
        preserves_bytes,
        shared_crate_name: input.shared_crate_name.clone(),
        cert_envelope: input.cert_envelope.clone(),
        lean_version: input.lean_version.clone(),
        sorry_count: input.sorry_count,
        custom_axiom_count: input.custom_axiom_count,
        consolidated_classes: input.consolidated_classes,
        lean_verified_members: input.lean_verified_members,
        rewritten_functions: input.rewritten_functions,
        inlined_wrappers: input.inlined_wrappers,
        adopted_drift_functions: input.adopted_drift_functions,
        emitted_witness_tests: input.emitted_witness_tests,
        drift_witness_digests,
        rust_nickel_verified: input.rust_nickel_verified,
        rust_nickel_drifted: input.rust_nickel_drifted,
        compiler_lab_audit,
        non_claims,
        valence_projection,
        valence_projection_identity,
    })
}

/// Builds a deterministic, Preserves-bound manifest of evaluated Nickel
/// contract files, preserving each file's source BLAKE3 envelope and
/// extracting sorted bindings and resolved regex patterns.
pub fn build_nickel_contracts_manifest(
    evaluator_id: &str,
    mut file_inputs: Vec<NickelContractFileInput>,
) -> Result<NickelContractsManifest, Vec<Diagnostic>> {
    let mut diagnostics = DiagnosticSink::default();
    if evaluator_id.trim().is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::UnsupportedEvaluatorIdentity,
            REQUIREMENT_NICKEL_CONTRACTS,
            "vein.nickel_contracts.evaluator_id",
            "Nickel contracts manifest must name the reference evaluator",
        ));
    }
    if file_inputs.is_empty() {
        diagnostics.push(Diagnostic::new(
            DiagnosticCode::IncompleteMetadata,
            REQUIREMENT_NICKEL_CONTRACTS,
            "vein.nickel_contracts.files",
            "Nickel contracts manifest requires at least one file",
        ));
    }
    file_inputs.sort_by(|left, right| left.source_envelope.path.cmp(&right.source_envelope.path));
    for file in &file_inputs {
        diagnostics.validate_envelope(&file.source_envelope, "vein.nickel_contracts.files");
        if file.source_envelope.language != VEIN_NICKEL_LANGUAGE {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::UnsupportedArtifactClass,
                REQUIREMENT_NICKEL_CONTRACTS,
                "vein.nickel_contracts.files",
                "Nickel contract source envelopes must declare the nickel language",
            ));
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics.into_sorted());
    }

    let mut evaluated_files = Vec::with_capacity(file_inputs.len());
    let mut all_passed = true;
    for file in file_inputs {
        if let Some(error) = file.error {
            all_passed = false;
            evaluated_files.push(EvaluatedNickelContractFile {
                source_envelope: file.source_envelope,
                value_identity: None,
                evaluated_value: None,
                bindings: Vec::new(),
                error: Some(error),
            });
            continue;
        }
        let Some(preserves_bytes) = file.evaluated_preserves_bytes.as_deref() else {
            all_passed = false;
            evaluated_files.push(EvaluatedNickelContractFile {
                source_envelope: file.source_envelope,
                value_identity: None,
                evaluated_value: None,
                bindings: Vec::new(),
                error: Some("missing evaluated Preserves payload".to_string()),
            });
            continue;
        };
        let value_identity = match canonical_nickel_value_identity(
            preserves_bytes,
            "vein.nickel_contracts.evaluated_preserves_bytes",
        ) {
            Ok(identity) => identity,
            Err(diagnostic) => {
                all_passed = false;
                evaluated_files.push(EvaluatedNickelContractFile {
                    source_envelope: file.source_envelope,
                    value_identity: None,
                    evaluated_value: None,
                    bindings: Vec::new(),
                    error: Some(diagnostic.message),
                });
                continue;
            }
        };
        let Some(json_bytes) = file.evaluated_json_bytes.as_deref() else {
            all_passed = false;
            evaluated_files.push(EvaluatedNickelContractFile {
                source_envelope: file.source_envelope,
                value_identity: Some(value_identity),
                evaluated_value: None,
                bindings: Vec::new(),
                error: Some("missing evaluated JSON payload".to_string()),
            });
            continue;
        };
        let evaluated_value: serde_json::Value = match serde_json::from_slice(json_bytes) {
            Ok(value) => value,
            Err(error) => {
                all_passed = false;
                evaluated_files.push(EvaluatedNickelContractFile {
                    source_envelope: file.source_envelope,
                    value_identity: Some(value_identity),
                    evaluated_value: None,
                    bindings: Vec::new(),
                    error: Some(format!("evaluated JSON parse failed: {error}")),
                });
                continue;
            }
        };
        let bindings = extract_nickel_contract_bindings(&evaluated_value);
        evaluated_files.push(EvaluatedNickelContractFile {
            source_envelope: file.source_envelope,
            value_identity: Some(value_identity),
            evaluated_value: Some(evaluated_value),
            bindings,
            error: None,
        });
    }

    let non_claims = canonical_non_claims(&[], VEIN_NICKEL_CONTRACTS_NON_CLAIMS);
    let file_bodies = evaluated_files
        .iter()
        .map(|file| NickelContractFileBody {
            source_envelope: &file.source_envelope,
            value_identity: file.value_identity.as_ref(),
            bindings: &file.bindings,
            error: file.error.as_deref(),
        })
        .collect::<Vec<_>>();
    let body = NickelContractsManifestBody {
        schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION,
        evaluator_id,
        passed: all_passed,
        files: file_bodies,
        non_claims: &non_claims,
    };
    let preserves_bytes = encode_preserves(
        &body,
        PreservesEncodeSpec {
            schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION,
            root_label: VEIN_NICKEL_CONTRACTS_ROOT_LABEL,
            requirement: REQUIREMENT_NICKEL_CONTRACTS,
        },
    )
    .map_err(|diagnostic| vec![diagnostic])?;
    let manifest_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    Ok(NickelContractsManifest {
        schema_version: VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION.to_string(),
        canonical_codec: PRESERVES_CANONICAL_CODEC.to_string(),
        evaluator_id: evaluator_id.to_string(),
        passed: all_passed,
        manifest_identity,
        preserves_bytes,
        files: evaluated_files,
        non_claims,
    })
}

fn extract_nickel_contract_bindings(value: &serde_json::Value) -> Vec<NickelContractBinding> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    let mut keys = map.keys().collect::<Vec<_>>();
    keys.sort();
    let mut bindings = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(entry) = map.get(key) else {
            continue;
        };
        let value_json = serde_json::to_string(entry).unwrap_or_default();
        let value_identity =
            compute_identity(IdentityDomain::CanonicalValue, value_json.as_bytes());
        let mut patterns = BTreeSet::new();
        collect_regex_patterns(key, entry, &mut patterns);
        bindings.push(NickelContractBinding {
            name: key.clone(),
            value_json,
            value_identity,
            regex_patterns: patterns.into_iter().collect(),
        });
    }
    bindings
}

fn collect_regex_patterns(key: &str, value: &serde_json::Value, patterns: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            let key_lower = key.to_ascii_lowercase();
            let looks_like_regex_key = matches!(
                key_lower.as_str(),
                "regex" | "pattern" | "match" | "match_any" | "not_match" | "re" | "expr"
            ) || key_lower.ends_with("_regex")
                || key_lower.ends_with("_pattern")
                || key_lower.ends_with("_re");
            let looks_like_anchored_regex =
                text.len() >= 2 && (text.starts_with('^') || text.ends_with('$'));
            if looks_like_regex_key || looks_like_anchored_regex {
                patterns.insert(text.clone());
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_regex_patterns(key, item, patterns);
            }
        }
        serde_json::Value::Object(map) => {
            for (nested_key, nested_value) in map {
                collect_regex_patterns(nested_key, nested_value, patterns);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

const fn is_lean_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

const fn is_lean_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'\'' || byte >= 0x80
}

fn skip_line_comment(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start.saturating_add(2);
    for _ in start..bytes.len() {
        let Some(&byte) = bytes.get(cursor) else {
            return bytes.len();
        };
        cursor = cursor.saturating_add(1);
        if byte == b'\n' {
            return cursor;
        }
    }
    cursor
}

fn try_skip_lean_raw_string(bytes: &[u8], start: usize) -> Option<(bool, usize)> {
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let mut hashes = 0usize;
    let mut cursor = start.saturating_add(1);
    while bytes.get(cursor) == Some(&b'#') {
        hashes = hashes.saturating_add(1);
        cursor = cursor.saturating_add(1);
    }
    if bytes.get(cursor) != Some(&b'"') {
        return None;
    }
    // Lean 4 raw string literal `r#*"..."#*`: no backslash escaping inside.
    cursor = cursor.saturating_add(1);
    while cursor < bytes.len() {
        if bytes.get(cursor) == Some(&b'"') {
            let mut matched = 0usize;
            while matched < hashes
                && bytes.get(cursor.saturating_add(1).saturating_add(matched)) == Some(&b'#')
            {
                matched = matched.saturating_add(1);
            }
            if matched == hashes {
                return Some((true, cursor.saturating_add(1).saturating_add(hashes)));
            }
        }
        cursor = cursor.saturating_add(1);
    }
    Some((false, bytes.len()))
}

fn audit_lean_interpolated_string(
    source: &str,
    bytes: &[u8],
    quote_start: usize,
    audit: &mut LeanProofSoundnessAudit,
) -> usize {
    let mut cursor = quote_start.saturating_add(1);
    let mut escaped = false;
    while cursor < bytes.len() {
        let Some(&byte) = bytes.get(cursor) else {
            return bytes.len();
        };
        if escaped {
            escaped = false;
            cursor = cursor.saturating_add(1);
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            cursor = cursor.saturating_add(1);
            continue;
        }
        if byte == b'"' {
            return cursor.saturating_add(1);
        }
        if byte == b'{' {
            let expr_start = cursor.saturating_add(1);
            let mut depth = 1usize;
            cursor = expr_start;
            while cursor < bytes.len() && depth > 0 {
                let inner_b = bytes.get(cursor).copied();
                if inner_b == Some(b'"') {
                    cursor = skip_string_literal(bytes, cursor);
                    continue;
                }
                if inner_b == Some(b'{') {
                    depth = depth.saturating_add(1);
                } else if inner_b == Some(b'}') {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        if let Some(expr_src) = source.get(expr_start..cursor) {
                            let nested = audit_lean_proof_source(expr_src);
                            audit.sorry_count =
                                audit.sorry_count.saturating_add(nested.sorry_count);
                            audit.custom_axiom_count = audit
                                .custom_axiom_count
                                .saturating_add(nested.custom_axiom_count);
                        }
                        cursor = cursor.saturating_add(1);
                        break;
                    }
                }
                cursor = cursor.saturating_add(1);
            }
            if depth > 0 {
                if let Some(expr_src) = source.get(expr_start..bytes.len()) {
                    let nested = audit_lean_proof_source(expr_src);
                    audit.sorry_count = audit.sorry_count.saturating_add(nested.sorry_count);
                    audit.custom_axiom_count = audit
                        .custom_axiom_count
                        .saturating_add(nested.custom_axiom_count);
                }
                return bytes.len();
            }
            continue;
        }
        cursor = cursor.saturating_add(1);
    }
    bytes.len()
}

fn skip_string_literal(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start.saturating_add(1);
    let mut escaped = false;
    for _ in start..bytes.len() {
        let Some(&byte) = bytes.get(cursor) else {
            return bytes.len();
        };
        cursor = cursor.saturating_add(1);
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            return cursor;
        }
    }
    cursor
}

fn skip_char_literal(bytes: &[u8], start: usize) -> usize {
    let next = start.saturating_add(1);
    if bytes.get(next) == Some(&b'\\') && bytes.get(start.saturating_add(3)) == Some(&b'\'') {
        return start.saturating_add(4);
    }
    if bytes.get(start.saturating_add(2)) == Some(&b'\'') {
        return start.saturating_add(3);
    }
    next
}

fn is_lean_guillemet_open(bytes: &[u8], index: usize) -> bool {
    bytes.get(index) == Some(&0xC2) && bytes.get(index.saturating_add(1)) == Some(&0xAB)
}

fn is_lean_guillemet_close(bytes: &[u8], index: usize) -> bool {
    bytes.get(index) == Some(&0xC2) && bytes.get(index.saturating_add(1)) == Some(&0xBB)
}

fn scan_lean_escaped_ident(bytes: &[u8], start: usize) -> (Option<(usize, usize)>, usize) {
    let inner_start = start.saturating_add(2);
    let mut cursor = inner_start;
    for _ in inner_start..bytes.len() {
        if cursor >= bytes.len() {
            break;
        }
        if is_lean_guillemet_close(bytes, cursor) {
            return (Some((inner_start, cursor)), cursor.saturating_add(2));
        }
        cursor = cursor.saturating_add(1);
    }
    (None, bytes.len())
}

fn scan_lean_ident_end(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start.saturating_add(1);
    for _ in start..bytes.len() {
        let Some(&byte) = bytes.get(cursor) else {
            return bytes.len();
        };
        if is_lean_guillemet_open(bytes, cursor)
            || is_lean_guillemet_close(bytes, cursor)
            || !is_lean_ident_continue(byte)
        {
            return cursor;
        }
        cursor = cursor.saturating_add(1);
    }
    cursor
}

fn to_u64_count(entry_count: usize) -> Result<u64, Diagnostic> {
    u64::try_from(entry_count).map_err(|_| {
        Diagnostic::new(
            DiagnosticCode::ResourceLimitExceeded,
            REQUIREMENT_VALENCE,
            "vein.valence_projection",
            "Vein evidence count cannot be represented as u64",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nickel_preserves::nickel_json_to_preserves;

    const PROFILE_BYTES: &[u8] =
        include_bytes!("../../../../adapters/nickel-preserves/generated/profile.json");
    const SOURCE_A: &[u8] = b"fn a() -> u32 { 1 + 2 }\n";
    const SOURCE_B: &[u8] = b"fn b() -> u32 { 1 + 2 }\n";
    const SOURCE_SHARED: &[u8] = b"pub fn three() -> u32 { 1 + 2 }\n";
    const JACCARD_SIMILAR: u32 = 875;
    const JACCARD_INVALID: u32 = 1001;

    struct EnvelopeFixture<'a> {
        path: &'a str,
        language: &'a str,
        bytes: &'a [u8],
    }

    fn envelope(fixture: EnvelopeFixture<'_>) -> VeinSourceEnvelope {
        VeinSourceEnvelope {
            path: fixture.path.to_string(),
            language: fixture.language.to_string(),
            source_identity: compute_identity(IdentityDomain::Source, fixture.bytes),
            byte_len: u64::try_from(fixture.bytes.len()).unwrap_or(u64::MAX),
        }
    }

    struct FindingLines {
        left: u32,
        right: u32,
    }

    fn finding(lines: FindingLines) -> VeinSeamFinding {
        VeinSeamFinding {
            rule_id: "near-clone".to_string(),
            language: "rust".to_string(),
            kind: "function".to_string(),
            left_path: "src/a.rs".to_string(),
            left_symbol: "a".to_string(),
            left_start_line: lines.left,
            right_path: "src/b.rs".to_string(),
            right_symbol: "b".to_string(),
            right_start_line: lines.right,
            jaccard_millis: JACCARD_SIMILAR,
        }
    }

    fn valid_input() -> VeinAuditInput {
        let a = envelope(EnvelopeFixture {
            path: "src/a.rs",
            language: "rust",
            bytes: SOURCE_A,
        });
        let b = envelope(EnvelopeFixture {
            path: "src/b.rs",
            language: "rust",
            bytes: SOURCE_B,
        });
        let shared = envelope(EnvelopeFixture {
            path: "src/shared.rs",
            language: "rust",
            bytes: SOURCE_SHARED,
        });
        VeinAuditInput {
            schema_version: VEIN_AUDIT_SCHEMA_VERSION.to_string(),
            profile_id: "vein-default".to_string(),
            vein_version: "vein 0.1.0".to_string(),
            verification_role: VEIN_BOUNDARY_ROLE.to_string(),
            source_envelopes: vec![a.clone(), b.clone()],
            findings: vec![
                finding(FindingLines { left: 1, right: 1 }),
                finding(FindingLines { left: 1, right: 7 }),
            ],
            extractions: vec![VeinExtractionArtifact {
                action_id: "extract-three".to_string(),
                kind: "extract-function".to_string(),
                before_envelopes: vec![a.clone(), b.clone()],
                after_envelopes: vec![a, b, shared],
                verify_command: Some("cargo test --workspace".to_string()),
                verified: true,
            }],
            non_claims: vec!["syntax-shape similarity only".to_string()],
        }
    }

    fn assert_rejected(input: &VeinAuditInput, code: DiagnosticCode, requirement: &str) {
        let result = validate_vein_audit(input);
        assert!(result.is_err());
        let diagnostics = result.err().unwrap_or_default();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code
                    && diagnostic.requirement_id == requirement),
            "{diagnostics:?}"
        );
    }

    fn nickel_value(json: &[u8]) -> Vec<u8> {
        nickel_json_to_preserves(json, PROFILE_BYTES, PRESERVES_CANONICAL_CODEC)
            .map(|artifact| artifact.packed_bytes)
            .unwrap_or_default()
    }

    fn equivalence_input(before_json: &[u8], after_json: &[u8]) -> NickelEquivalenceInput {
        NickelEquivalenceInput {
            before_envelope: envelope(EnvelopeFixture {
                path: "before.ncl",
                language: VEIN_NICKEL_LANGUAGE,
                bytes: b"{ port = 8080, name = \"svc\" }",
            }),
            after_envelope: envelope(EnvelopeFixture {
                path: "after.ncl",
                language: VEIN_NICKEL_LANGUAGE,
                bytes: b"let shared = import \"./shared.ncl\" in { name = \"svc\", port = shared.port }",
            }),
            before_preserves_bytes: nickel_value(before_json),
            after_preserves_bytes: nickel_value(after_json),
            evaluator_id: "nickel-reference-cli:test".to_string(),
            non_claims: vec!["evaluated export value only".to_string()],
        }
    }

    #[test]
    fn accepts_audit_with_deterministic_preserves_receipt_and_valence_projection() {
        let input = valid_input();
        let first = validate_vein_audit(&input);
        assert!(first.is_ok(), "{first:?}");
        let Ok(first) = first else {
            return;
        };
        assert_eq!(first.receipt_identity.domain, IdentityDomain::Receipt);
        assert_eq!(
            first.receipt_identity,
            compute_identity(IdentityDomain::Receipt, &first.preserves_bytes)
        );
        assert!(
            first
                .non_claims
                .contains(&VEIN_STRUCTURAL_NON_CLAIM.to_string())
        );
        let projection = &first.valence_projection;
        assert_eq!(projection.schema_version, VEIN_VALENCE_SCHEMA_VERSION);
        assert_eq!(projection.audit_receipt_identity, first.receipt_identity);
        assert_eq!(projection.finding_count, 2);
        assert_eq!(projection.extraction_count, 1);
        assert_eq!(projection.verified_extraction_count, 1);

        let mut reordered = input.clone();
        reordered.findings.reverse();
        assert_eq!(validate_vein_audit(&reordered), Ok(first.clone()));

        let mut changed = input;
        changed.findings[0].jaccard_millis = MAX_JACCARD_MILLIS;
        let changed = validate_vein_audit(&changed);
        assert!(changed.is_ok());
        assert!(
            changed.is_ok_and(|changed| changed.receipt_identity != first.receipt_identity
                && changed.findings_identity != first.findings_identity)
        );
    }

    #[test]
    fn rejects_missing_non_claims() {
        let mut input = valid_input();
        input.non_claims.clear();
        assert_rejected(&input, DiagnosticCode::MissingNonClaim, REQUIREMENT_PROFILE);
    }

    #[test]
    fn rejects_jaccard_millis_above_one_thousand() {
        let mut input = valid_input();
        input.findings[0].jaccard_millis = JACCARD_INVALID;
        assert_rejected(
            &input,
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_FINDINGS,
        );
    }

    #[test]
    fn rejects_verified_extraction_without_verify_command() {
        let mut input = valid_input();
        input.extractions[0].verify_command = None;
        assert_rejected(
            &input,
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_EXTRACTIONS,
        );
        input.extractions[0].verified = false;
        assert!(validate_vein_audit(&input).is_ok());
    }

    #[test]
    fn rejects_wrong_schema_version_and_semantic_role() {
        let mut input = valid_input();
        input.schema_version = "kamacite.vein-audit.v0".to_string();
        assert_rejected(
            &input,
            DiagnosticCode::UnsupportedSchemaVersion,
            REQUIREMENT_PROFILE,
        );
        input.schema_version = VEIN_AUDIT_SCHEMA_VERSION.to_string();
        input.verification_role = "verified-semantic".to_string();
        assert_rejected(
            &input,
            DiagnosticCode::UnsupportedClaim,
            REQUIREMENT_VALENCE,
        );
    }

    #[test]
    fn rejects_unsorted_envelopes_zero_lines_undeclared_paths_and_empty_extractions() {
        let mut input = valid_input();
        input.source_envelopes.reverse();
        assert_rejected(
            &input,
            DiagnosticCode::NonCanonicalInput,
            REQUIREMENT_IDENTITY,
        );
        input.source_envelopes.reverse();
        input.findings[0].left_start_line = 0;
        input.findings[1].right_path = "src/undeclared.rs".to_string();
        input.extractions[0].after_envelopes.clear();
        let diagnostics = validate_vein_audit(&input).err().unwrap_or_default();
        for code in [
            DiagnosticCode::SourceSpanFabrication,
            DiagnosticCode::MissingSourceBytes,
        ] {
            assert!(
                diagnostics.iter().any(|diagnostic| diagnostic.code == code),
                "{diagnostics:?}"
            );
        }
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.requirement_id == REQUIREMENT_EXTRACTIONS)
        );
    }

    #[test]
    fn equivalent_nickel_values_from_distinct_sources_share_value_identity() {
        let input = equivalence_input(
            br#"{"name":"svc","port":8080}"#,
            br#"{"port":8080,"name":"svc"}"#,
        );
        let receipt = validate_nickel_equivalence(&input);
        assert!(receipt.is_ok(), "{receipt:?}");
        let Ok(receipt) = receipt else {
            return;
        };
        assert!(receipt.equivalent);
        assert_ne!(
            receipt.before_source_identity,
            receipt.after_source_identity
        );
        assert_eq!(receipt.before_value_identity, receipt.after_value_identity);
        assert_eq!(
            receipt.before_value_identity.domain,
            IdentityDomain::CanonicalValue
        );
        assert_eq!(
            receipt.receipt_identity,
            compute_identity(IdentityDomain::Receipt, &receipt.preserves_bytes)
        );
        for non_claim in VEIN_NICKEL_EQUIVALENCE_NON_CLAIMS {
            assert!(receipt.non_claims.contains(&(*non_claim).to_string()));
        }
        assert_eq!(validate_nickel_equivalence(&input), Ok(receipt));
    }

    #[test]
    fn divergent_nickel_values_are_not_equivalent() {
        let input = equivalence_input(
            br#"{"name":"svc","port":8080}"#,
            br#"{"name":"svc","port":9090}"#,
        );
        let receipt = validate_nickel_equivalence(&input);
        assert!(receipt.is_ok(), "{receipt:?}");
        let Ok(receipt) = receipt else {
            return;
        };
        assert!(!receipt.equivalent);
        assert_ne!(receipt.before_value_identity, receipt.after_value_identity);
    }

    #[test]
    fn rejects_malformed_or_foreign_preserves_and_missing_non_claims() {
        let mut input = equivalence_input(br#"{"a":1}"#, br#"{"a":1}"#);
        let valid_after = input.after_preserves_bytes.clone();
        input.after_preserves_bytes = vec![0xff, 0x00, 0x13];
        let diagnostics = validate_nickel_equivalence(&input)
            .err()
            .unwrap_or_default();
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::NonCanonicalInput
                && diagnostic.field == "vein.nickel_equivalence.after_preserves_bytes"
        }));

        let foreign = validate_vein_audit(&valid_input())
            .map(|validation| validation.preserves_bytes)
            .unwrap_or_default();
        assert!(!foreign.is_empty());
        input.after_preserves_bytes = foreign;
        assert!(validate_nickel_equivalence(&input).is_err());

        input.after_preserves_bytes = valid_after;
        assert!(validate_nickel_equivalence(&input).is_ok());
        input.non_claims.clear();
        let diagnostics = validate_nickel_equivalence(&input)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == DiagnosticCode::MissingNonClaim)
        );
    }

    const VALID_EQUIV_CERTS_LEAN: &str = r#"-- Generated by vein Wave 22/23: 0 sorry, 0 axiom
/- Nested block comment: /- sorry axiom -/ safe -/
def banner : String := "no sorry or axiom in proofs"
def canonicalHexLen (n : Nat) : Bool := n == 64
theorem equiv_digest_core (n : Nat) : canonicalHexLen n = (n == 64) := by
  rfl
#print axioms equiv_digest_core
"#;

    const SORRY_EQUIV_CERTS_LEAN: &str = r#"theorem equiv_digest_core (n : Nat) : n = n := by
  sorry
"#;

    const AXIOM_EQUIV_CERTS_LEAN: &str = r#"axiom trust_me_equiv : ∀ n : Nat, n = n + 1
theorem equiv_digest_core (n : Nat) : n = n + 1 := trust_me_equiv n
"#;

    fn valid_proof_cert_input() -> VeinProofCertInput {
        let cert_envelope = envelope(EnvelopeFixture {
            path: "crates/digest-core/proofs/EquivCerts.lean",
            language: VEIN_LEAN_LANGUAGE,
            bytes: VALID_EQUIV_CERTS_LEAN.as_bytes(),
        });
        let witness_a = Blake3Hex::from_bytes(
            b"CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC",
        );
        let witness_b = Blake3Hex::from_bytes(b"0000000000000000000000000000000000000000");
        VeinProofCertInput {
            schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION.to_string(),
            shared_crate_name: "digest-core".to_string(),
            cert_envelope,
            cert_source: Some(VALID_EQUIV_CERTS_LEAN.to_string()),
            lean_version: "Lean (version 4.16.0, x86_64-unknown-linux-gnu)".to_string(),
            sorry_count: 0,
            custom_axiom_count: 0,
            consolidated_classes: 2,
            lean_verified_members: 4,
            rewritten_functions: 6,
            inlined_wrappers: 2,
            adopted_drift_functions: 1,
            emitted_witness_tests: 1,
            drift_witness_digests: vec![witness_a, witness_b],
            rust_nickel_verified: Some(3),
            rust_nickel_drifted: Some(0),
            compiler_lab_audit: None,
            non_claims: default_vein_proof_cert_non_claims(),
            semantic_claims: Vec::new(),
        }
    }

    #[test]
    fn accepts_valid_proof_cert_with_deterministic_preserves_json_and_valence_projection() {
        let audit = audit_lean_proof_source(VALID_EQUIV_CERTS_LEAN);
        assert_eq!(audit.sorry_count, 0);
        assert_eq!(audit.custom_axiom_count, 0);

        let input = valid_proof_cert_input();
        let first = validate_vein_proof_cert(&input);
        assert!(first.is_ok(), "{first:?}");
        let Ok(first) = first else {
            return;
        };
        assert_eq!(first.schema_version, VEIN_PROOF_CERT_SCHEMA_VERSION);
        assert_eq!(first.canonical_codec, PRESERVES_CANONICAL_CODEC);
        assert_eq!(first.receipt_identity.domain, IdentityDomain::Receipt);
        assert_eq!(
            first.receipt_identity,
            compute_identity(IdentityDomain::Receipt, &first.preserves_bytes)
        );
        assert!(
            canonicalize_preserves(
                &first.preserves_bytes,
                PreservesSyntax::Packed,
                PreservesSchema {
                    schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION,
                    root_label: VEIN_PROOF_CERT_ROOT_LABEL,
                },
                PreservesLimits::default(),
            )
            .is_ok()
        );

        assert_eq!(first.shared_crate_name, "digest-core");
        assert_eq!(first.sorry_count, 0);
        assert_eq!(first.custom_axiom_count, 0);
        assert_eq!(first.consolidated_classes, 2);
        assert_eq!(first.lean_verified_members, 4);
        assert_eq!(first.rewritten_functions, 6);
        assert_eq!(first.inlined_wrappers, 2);
        assert_eq!(first.adopted_drift_functions, 1);
        assert_eq!(first.emitted_witness_tests, 1);
        assert_eq!(first.drift_witness_digests.len(), 2);
        assert_eq!(first.rust_nickel_verified, Some(3));
        assert_eq!(first.rust_nickel_drifted, Some(0));

        for non_claim in VEIN_PROOF_CERT_NON_CLAIMS {
            assert!(first.non_claims.contains(&(*non_claim).to_string()));
        }

        let valence = &first.valence_projection;
        assert_eq!(
            valence.schema_version,
            VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION
        );
        assert_eq!(valence.verification_role, VEIN_BOUNDARY_ROLE);
        assert_eq!(valence.receipt_identity, first.receipt_identity);
        assert_eq!(
            valence.cert_source_identity,
            first.cert_envelope.source_identity
        );
        assert_eq!(valence.cert_byte_len, first.cert_envelope.byte_len);
        assert_eq!(valence.drift_witness_count, 2);
        assert_eq!(
            first.valence_projection_identity.domain,
            IdentityDomain::Projection
        );

        let json_proj = vein_proof_cert_json_projection(&first);
        assert_eq!(
            json_proj.compatibility_projection,
            VEIN_PROOF_CERT_JSON_PROJECTION
        );
        assert_eq!(
            json_proj.canonical_identity_owner,
            PRESERVES_CANONICAL_CODEC
        );
        assert_eq!(json_proj.receipt_identity, first.receipt_identity);
        assert_eq!(json_proj.valence_projection, first.valence_projection);

        let mut reordered = input;
        reordered.drift_witness_digests.reverse();
        reordered.non_claims.reverse();
        assert_eq!(validate_vein_proof_cert(&reordered), Ok(first));
    }

    #[test]
    fn rejects_sorry_in_equiv_certs_source_and_declared_count() {
        let mut from_source = valid_proof_cert_input();
        from_source.cert_envelope = envelope(EnvelopeFixture {
            path: "crates/digest-core/proofs/EquivCerts.lean",
            language: VEIN_LEAN_LANGUAGE,
            bytes: SORRY_EQUIV_CERTS_LEAN.as_bytes(),
        });
        from_source.cert_source = Some(SORRY_EQUIV_CERTS_LEAN.to_string());
        from_source.sorry_count = 0;
        let diagnostics = validate_vein_proof_cert(&from_source)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::UnsupportedClaim
                    && diagnostic.requirement_id == REQUIREMENT_PROOF_CERT_SOUNDNESS
                    && diagnostic.field == "vein.proof_cert.soundness.sorry_count"
            }),
            "{diagnostics:?}"
        );

        let mut declared = valid_proof_cert_input();
        declared.cert_source = None;
        declared.sorry_count = 1;
        let diagnostics = validate_vein_proof_cert(&declared)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::UnsupportedClaim
                    && diagnostic.field == "vein.proof_cert.soundness.sorry_count"
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn rejects_custom_axiom_in_equiv_certs_source_and_declared_count() {
        let mut from_source = valid_proof_cert_input();
        from_source.cert_envelope = envelope(EnvelopeFixture {
            path: "crates/digest-core/proofs/EquivCerts.lean",
            language: VEIN_LEAN_LANGUAGE,
            bytes: AXIOM_EQUIV_CERTS_LEAN.as_bytes(),
        });
        from_source.cert_source = Some(AXIOM_EQUIV_CERTS_LEAN.to_string());
        from_source.custom_axiom_count = 0;
        let diagnostics = validate_vein_proof_cert(&from_source)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::UnsupportedClaim
                    && diagnostic.requirement_id == REQUIREMENT_PROOF_CERT_SOUNDNESS
                    && diagnostic.field == "vein.proof_cert.soundness.custom_axiom_count"
            }),
            "{diagnostics:?}"
        );

        let mut declared = valid_proof_cert_input();
        declared.cert_source = None;
        declared.custom_axiom_count = 2;
        let diagnostics = validate_vein_proof_cert(&declared)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::UnsupportedClaim
                    && diagnostic.field == "vein.proof_cert.soundness.custom_axiom_count"
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn rejects_forbidden_overclaims_and_missing_mandatory_non_claims() {
        let mut overclaim = valid_proof_cert_input();
        overclaim.semantic_claims = vec!["this certificate proves verifier soundness".to_string()];
        let diagnostics = validate_vein_proof_cert(&overclaim)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::SemanticOverclaim
                    && diagnostic.field == "vein.proof_cert.semantic_claims"
            }),
            "{diagnostics:?}"
        );

        let mut smuggled = valid_proof_cert_input();
        smuggled
            .non_claims
            .push("proves release eligibility".to_string());
        let diagnostics = validate_vein_proof_cert(&smuggled)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::SemanticOverclaim
                    && diagnostic.field == "vein.proof_cert.non_claims"
            }),
            "{diagnostics:?}"
        );

        let mut missing_non_claim = valid_proof_cert_input();
        missing_non_claim
            .non_claims
            .retain(|claim| claim != "not downstream correctness");
        let diagnostics = validate_vein_proof_cert(&missing_non_claim)
            .err()
            .unwrap_or_default();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::MissingNonClaim
                    && diagnostic.requirement_id == REQUIREMENT_PROOF_CERT_NON_CLAIMS
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn rejects_mismatched_cert_source_envelope_and_bad_metadata() {
        let mut input = valid_proof_cert_input();
        input.cert_source = Some("theorem altered : True := trivial\n".to_string());
        input.shared_crate_name.clear();
        input.lean_version.clear();
        input.cert_envelope.language = "rust".to_string();
        let diagnostics = validate_vein_proof_cert(&input).err().unwrap_or_default();
        for code in [
            DiagnosticCode::SourceHashMismatch,
            DiagnosticCode::IncompleteMetadata,
            DiagnosticCode::UnsupportedArtifactClass,
        ] {
            assert!(
                diagnostics.iter().any(|diagnostic| diagnostic.code == code),
                "missing {code:?} in {diagnostics:?}"
            );
        }
    }

    #[test]
    fn chains_compiler_lab_audit_and_fails_closed_on_mismatch_or_failed_audit() {
        let base_input = valid_proof_cert_input();
        let base_receipt = validate_vein_proof_cert(&base_input);
        assert!(base_receipt.is_ok(), "{base_receipt:?}");
        let Ok(base_receipt) = base_receipt else {
            return;
        };
        assert!(base_receipt.compiler_lab_audit.is_none());

        let cert_blake3 = Blake3Hex::from_bytes(VALID_EQUIV_CERTS_LEAN.as_bytes());
        let audit_blake3 = Blake3Hex::from_bytes(b"{\"passed\":true,\"axiom_audit_passed\":true}");
        let mut chained = valid_proof_cert_input();
        chained.compiler_lab_audit = Some(CompilerLabAuditInput {
            passed: true,
            axiom_audit_passed: true,
            audit_blake3: audit_blake3.clone(),
            cert_blake3: Some(cert_blake3.clone()),
            lean_version: "Lean 4.16.0".to_string(),
            theorem_count: 2,
            allowed_axioms: vec![
                "propext".to_string(),
                "Classical.choice".to_string(),
                "Quot.sound".to_string(),
            ],
            kani_status: "skipped".to_string(),
        });
        let chained_receipt = validate_vein_proof_cert(&chained);
        assert!(chained_receipt.is_ok(), "{chained_receipt:?}");
        let Ok(chained_receipt) = chained_receipt else {
            return;
        };
        assert_ne!(
            chained_receipt.receipt_identity,
            base_receipt.receipt_identity
        );
        let expected_evidence = CompilerLabAuditEvidence {
            audit_blake3: audit_blake3.clone(),
            cert_blake3,
            lean_version: "Lean 4.16.0".to_string(),
            theorem_count: 2,
            allowed_axioms: vec![
                "propext".to_string(),
                "Classical.choice".to_string(),
                "Quot.sound".to_string(),
            ],
            kani_status: "skipped".to_string(),
        };
        assert_eq!(
            chained_receipt.compiler_lab_audit.as_ref(),
            Some(&expected_evidence)
        );
        let json_proj = vein_proof_cert_json_projection(&chained_receipt);
        assert_eq!(json_proj.compiler_lab_audit, Some(expected_evidence));

        let mut mismatch = chained.clone();
        if let Some(audit) = mismatch.compiler_lab_audit.as_mut() {
            audit.cert_blake3 = Some(Blake3Hex::from_bytes(b"different cert bytes"));
        }
        let mismatch_err = validate_vein_proof_cert(&mismatch)
            .err()
            .unwrap_or_default();
        assert!(
            mismatch_err.iter().any(|diagnostic| {
                diagnostic.code == DiagnosticCode::SourceHashMismatch
                    && diagnostic.field == "vein.proof_cert.compiler_lab_audit.cert_blake3"
            }),
            "{mismatch_err:?}"
        );

        let mut failed_audit = chained;
        if let Some(audit) = failed_audit.compiler_lab_audit.as_mut() {
            audit.passed = false;
            audit.axiom_audit_passed = false;
        }
        let failed_err = validate_vein_proof_cert(&failed_audit)
            .err()
            .unwrap_or_default();
        assert!(
            failed_err.iter().any(|diagnostic| {
                diagnostic.field == "vein.proof_cert.compiler_lab_audit.passed"
            }),
            "{failed_err:?}"
        );
        assert!(
            failed_err.iter().any(|diagnostic| {
                diagnostic.field == "vein.proof_cert.compiler_lab_audit.axiom_audit_passed"
            }),
            "{failed_err:?}"
        );
    }

    #[test]
    fn builds_deterministic_nickel_contracts_manifest_with_regex_bindings() {
        let json_a = br#"{"Blake3Hex":{"pattern":"^[0-9a-f]{64}$","len":64},"tag_re":"^[a-z]+$"}"#;
        let json_b = br#"{"port":8080}"#;
        let file_a = NickelContractFileInput {
            source_envelope: envelope(EnvelopeFixture {
                path: "contracts/a.ncl",
                language: VEIN_NICKEL_LANGUAGE,
                bytes:
                    b"let hex = \"^[0-9a-f]{64}$\" in { Blake3Hex = { pattern = hex, len = 64 } }",
            }),
            evaluated_json_bytes: Some(json_a.to_vec()),
            evaluated_preserves_bytes: Some(nickel_value(json_a)),
            error: None,
        };
        let file_b = NickelContractFileInput {
            source_envelope: envelope(EnvelopeFixture {
                path: "contracts/b.ncl",
                language: VEIN_NICKEL_LANGUAGE,
                bytes: b"{ port = 8080 }",
            }),
            evaluated_json_bytes: Some(json_b.to_vec()),
            evaluated_preserves_bytes: Some(nickel_value(json_b)),
            error: None,
        };
        let first = build_nickel_contracts_manifest(
            "nickel-reference-cli:test",
            vec![file_b.clone(), file_a.clone()],
        );
        let second =
            build_nickel_contracts_manifest("nickel-reference-cli:test", vec![file_a, file_b]);
        assert!(first.is_ok(), "{first:?}");
        assert_eq!(first, second);
        let Ok(manifest) = first else {
            return;
        };
        assert!(manifest.passed);
        assert_eq!(manifest.files.len(), 2);
        assert_eq!(manifest.files[0].source_envelope.path, "contracts/a.ncl");
        assert_eq!(manifest.files[0].bindings.len(), 2);
        assert_eq!(manifest.files[0].bindings[0].name, "Blake3Hex");
        assert_eq!(
            manifest.files[0].bindings[0].regex_patterns,
            vec!["^[0-9a-f]{64}$".to_string()]
        );
        assert_eq!(manifest.files[0].bindings[1].name, "tag_re");
        assert_eq!(
            manifest.files[0].bindings[1].regex_patterns,
            vec!["^[a-z]+$".to_string()]
        );
        assert_eq!(
            manifest.manifest_identity,
            compute_identity(IdentityDomain::Receipt, &manifest.preserves_bytes)
        );
    }

    #[test]
    fn audit_lean_proof_source_rejects_every_soundness_bypass_and_escaped_ident() {
        // Sorry-class tokens (direct + escaped)
        for (label, src) in [
            ("sorry", "theorem t : True := by sorry\n"),
            ("sorryAx", "theorem t : False := sorryAx False false\n"),
            ("admit", "theorem t : True := by admit\n"),
            ("escaped_sorry", "theorem t : True := by «sorry»\n"),
            ("escaped_sorryAx", "theorem t : False := «sorryAx» False\n"),
            ("escaped_admit", "theorem t : True := by «admit»\n"),
        ] {
            let audit = audit_lean_proof_source(src);
            assert!(
                audit.sorry_count >= 1,
                "expected sorry_count >= 1 for {label}: {audit:?}"
            );
        }

        // Axiom & kernel/runtime bypass tokens (direct + escaped)
        for (label, src) in [
            ("axiom", "axiom fake : False\n"),
            ("native_decide", "theorem t : 1 = 1 := by native_decide\n"),
            (
                "Lean.ofReduceBool",
                "theorem t : True := Lean.ofReduceBool true rfl\n",
            ),
            (
                "Lean.ofReduceNat",
                "theorem t : 1 = 1 := Lean.ofReduceNat 1 rfl\n",
            ),
            (
                "Lean.trustCompiler",
                "theorem t : True := Lean.trustCompiler\n",
            ),
            ("csimp", "@[csimp] theorem fast_eq : f = g := rfl\n"),
            (
                "implemented_by",
                "@[implemented_by fastImpl] def f : Nat := 0\n",
            ),
            ("extern", "@[extern \"c_fn\"] opaque g : Nat -> Nat\n"),
            ("unsafe", "unsafe def h : Nat := 0\n"),
            ("opaque", "opaque secret : Nat := 0\n"),
            ("partial", "partial def loop (n : Nat) : Nat := loop n\n"),
            ("escaped_axiom", "«axiom» fake : False\n"),
            (
                "escaped_native_decide",
                "theorem t : 1 = 1 := by «native_decide»\n",
            ),
            ("escaped_arbitrary", "def «obfuscated» : Nat := 0\n"),
            ("unclosed_guillemet", "def «unclosed : Nat := 0\n"),
            (
                "raw_string_backslash_bypass",
                "def a := r#\"\\\"#\naxiom fake : False\ndef b := \"#\"\n",
            ),
            ("unclosed_raw_string", "def a := r#\"unterminated\n"),
            ("interpolated_string_sorry", "def x := s!\"{by sorry}\"\n"),
            ("interpolated_message_string", "def y := m!\"hello\"\n"),
        ] {
            let audit = audit_lean_proof_source(src);
            assert!(
                audit.custom_axiom_count >= 1,
                "expected custom_axiom_count >= 1 for {label}: {audit:?}"
            );
        }

        // Interpolated string containing `sorry` MUST count BOTH the interpolation bypass AND `sorry`.
        let interp_sorry = audit_lean_proof_source("def x := s!\"{by sorry}\"\n");
        assert!(
            interp_sorry.sorry_count >= 1 && interp_sorry.custom_axiom_count >= 1,
            "interpolated string sorry must flag both sorry and custom_axiom: {interp_sorry:?}"
        );

        // Comments and string literals (including valid closed raw strings) must NOT produce false positives.
        let clean_with_comments = r##"
-- native_decide Lean.ofReduceBool Lean.ofReduceNat Lean.trustCompiler csimp implemented_by extern unsafe opaque partial «axiom» «sorry»
/- nested /- sorry axiom native_decide unsafe -/ opaque partial -/
def doc : String := "native_decide Lean.ofReduceBool implemented_by extern unsafe opaque partial «axiom»"
def rawDoc : String := r#"sorry axiom native_decide \"#
theorem equiv_ok (n : Nat) : n = n := by
  decide
"##;
        let clean_audit = audit_lean_proof_source(clean_with_comments);
        assert_eq!(clean_audit.sorry_count, 0);
        assert_eq!(clean_audit.custom_axiom_count, 0);
    }
}
