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
use crate::identity::{IdentityDomain, WireIdentity, compute_identity};
use crate::nickel_preserves::{
    NICKEL_PRESERVES_MAPPING_PROFILE, NICKEL_PRESERVES_ROOT_LABEL, NICKEL_PRESERVES_SCHEMA_VERSION,
};
use crate::preserves_codec::{
    PreservesLimits, PreservesSchema, PreservesSyntax, canonicalize_preserves,
    encode_typed_preserves,
};
use preserves::ValueImpl;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const VEIN_AUDIT_SCHEMA_VERSION: &str = "kamacite.vein-audit.v1";
pub const VEIN_VALENCE_SCHEMA_VERSION: &str = "kamacite.vein-valence.v1";
pub const VEIN_NICKEL_EQUIVALENCE_SCHEMA_VERSION: &str = "kamacite.vein-nickel-equivalence.v1";
pub const VEIN_RECORDED_ONLY_ROLE: &str = "recorded-only";
pub const VEIN_BOUNDARY_ROLE: &str = "boundary";
pub const VEIN_NICKEL_LANGUAGE: &str = "nickel";
pub const VEIN_STRUCTURAL_NON_CLAIM: &str =
    "structural similarity or mechanical extraction does not prove general semantic equivalence";
pub const VEIN_NICKEL_EQUIVALENCE_NON_CLAIMS: &[&str] = &[
    "equal canonical Preserves values cover only the JSON-compatible Nickel export value",
    "not equivalence of Nickel contracts, metadata, laziness, or unevaluated source",
    "source envelopes bind only the named top-level files, not their import closure",
    "not Nickel evaluator correctness",
];

const VEIN_AUDIT_ROOT_LABEL: &str = "kamacite-vein-audit-v1";
const VEIN_VALENCE_ROOT_LABEL: &str = "kamacite-vein-valence-v1";
const VEIN_SOURCE_SCOPE_ROOT_LABEL: &str = "kamacite-vein-source-scope-v1";
const VEIN_FINDINGS_ROOT_LABEL: &str = "kamacite-vein-findings-v1";
const VEIN_NICKEL_EQUIVALENCE_ROOT_LABEL: &str = "kamacite-vein-nickel-equivalence-v1";
const MAX_JACCARD_MILLIS: u32 = 1000;
const NICKEL_ROOT_ARITY: usize = 2;

const REQUIREMENT_PROFILE: &str = "kamacite.vein_audit.profile";
const REQUIREMENT_IDENTITY: &str = "kamacite.vein_audit.identity";
const REQUIREMENT_FINDINGS: &str = "kamacite.vein_audit.findings";
const REQUIREMENT_EXTRACTIONS: &str = "kamacite.vein_audit.extractions";
const REQUIREMENT_VALENCE: &str = "kamacite.vein_audit.valence_export";
const REQUIREMENT_NICKEL_EQUIVALENCE: &str = "kamacite.vein_audit.nickel_equivalence";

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
    use crate::PRESERVES_CANONICAL_CODEC;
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
}
