#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::ambient_env,
        tigerstyle::non_trait_imports,
        reason = "The Vein proof-cert command shell reads operator-named paths and writes validated outputs."
    )
)]

//! Effect shell for Vein proof-carrying consolidation certificate receipts.
//! Pure validation lives in `kamacite_core::validate_vein_proof_cert`.

use super::super::{
    CliError, CliResult, EXIT_FAILURE, EXIT_SUCCESS, next_path, next_value, read_ambient_path,
};
use super::write_json;
use kamacite_core::{
    Blake3Hex, CompilerLabAuditInput, Diagnostic, VEIN_LEAN_LANGUAGE,
    VEIN_PROOF_CERT_SCHEMA_VERSION, VeinProofCertInput, VeinProofCertJsonProjection,
    VeinProofCertReceipt, VeinSourceEnvelope, audit_lean_proof_source,
    default_vein_proof_cert_non_claims, validate_vein_proof_cert, vein_proof_cert_json_projection,
};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ProofCertArgs {
    source: ProofCertSource,
    compiler_lab_audit: Option<PathBuf>,
    output: Option<PathBuf>,
    preserves_output: Option<PathBuf>,
}

#[derive(Clone, Debug)]
enum ProofCertSource {
    InputJson(PathBuf),
    CertAndSummary {
        cert: PathBuf,
        cert_logical_path: Option<String>,
        summary: PathBuf,
        lean_version: String,
    },
}

#[derive(Serialize)]
struct ProofCertReport {
    passed: bool,
    receipt: Option<VeinProofCertReceipt>,
    json_projection: Option<VeinProofCertJsonProjection>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Deserialize)]
struct ConsolidationSummary {
    shared_crate_name: String,
    #[serde(default)]
    consolidated_classes: u64,
    #[serde(default)]
    lean_verified_members: u64,
    #[serde(default)]
    rewritten_functions: u64,
    #[serde(default)]
    inlined_wrappers: u64,
    #[serde(default)]
    adopted_drift_functions: u64,
    #[serde(default)]
    emitted_witness_tests: u64,
    #[serde(default)]
    drift_findings: Vec<SummaryDriftFinding>,
    #[serde(default)]
    drift_witnesses: Vec<String>,
    #[serde(default)]
    drift_witness_digests: Vec<Blake3Hex>,
    #[serde(default)]
    rust_nickel_verified: Option<u64>,
    #[serde(default)]
    rust_nickel_drifted: Option<u64>,
    #[serde(default)]
    non_claims: Option<Vec<String>>,
    #[serde(default)]
    semantic_claims: Vec<String>,
}

#[derive(Deserialize)]
struct SummaryDriftFinding {
    #[serde(default)]
    full_input_witness: Option<String>,
}

#[derive(Deserialize)]
struct CompilerLabAuditReport {
    passed: bool,
    axiom_audit_passed: bool,
    #[serde(default)]
    cert_blake3: Option<Blake3Hex>,
    #[serde(default)]
    lean_version: Option<String>,
    #[serde(default)]
    theorem_count: u64,
    #[serde(default)]
    allowed_axioms: Vec<String>,
    #[serde(default)]
    kani_status: String,
}

struct RawProofCertFlags {
    input: Option<PathBuf>,
    cert: Option<PathBuf>,
    cert_logical_path: Option<String>,
    summary: Option<PathBuf>,
    lean_version: Option<String>,
}

struct CertSummaryPaths<'a> {
    cert_path: &'a Path,
    cert_logical_path: Option<&'a str>,
    summary_path: &'a Path,
    lean_version: &'a str,
}

pub fn parse_proof_cert_args(mut args: impl Iterator<Item = String>) -> CliResult<ProofCertArgs> {
    let mut raw = RawProofCertFlags {
        input: None,
        cert: None,
        cert_logical_path: None,
        summary: None,
        lean_version: None,
    };
    let mut compiler_lab_audit = None;
    let mut output = None;
    let mut preserves_output = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--input" => raw.input = Some(next_path(&mut args, "--input")?),
            "--cert" => raw.cert = Some(next_path(&mut args, "--cert")?),
            "--cert-logical-path" => {
                raw.cert_logical_path = Some(validate_cert_logical_path(next_value(
                    &mut args,
                    "--cert-logical-path",
                )?)?);
            }
            "--summary" => raw.summary = Some(next_path(&mut args, "--summary")?),
            "--lean-version" => raw.lean_version = Some(next_value(&mut args, "--lean-version")?),
            "--compiler-lab-audit" => {
                compiler_lab_audit = Some(next_path(&mut args, "--compiler-lab-audit")?);
            }
            "--out" | "--output" => output = Some(next_path(&mut args, flag.as_str())?),
            "--preserves-out" => {
                preserves_output = Some(next_path(&mut args, "--preserves-out")?);
            }
            unknown => {
                return Err(CliError(format!(
                    "unknown validate-vein-proof-cert argument: {unknown}"
                )));
            }
        }
    }
    let source = resolve_proof_cert_source(raw)?;
    Ok(ProofCertArgs {
        source,
        compiler_lab_audit,
        output,
        preserves_output,
    })
}

fn validate_cert_logical_path(raw: String) -> CliResult<String> {
    if raw.trim().is_empty() {
        return Err(CliError(
            "validate-vein-proof-cert --cert-logical-path must not be empty".to_string(),
        ));
    }
    if raw.contains('\0') {
        return Err(CliError(
            "validate-vein-proof-cert --cert-logical-path must not contain NUL bytes".to_string(),
        ));
    }
    let has_parent_traversal = Path::new(&raw)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
        || raw.split(['/', '\\']).any(|segment| segment == "..");
    if has_parent_traversal {
        return Err(CliError(format!(
            "validate-vein-proof-cert --cert-logical-path must not contain parent traversal segments: {raw}"
        )));
    }
    Ok(raw)
}

fn resolve_proof_cert_source(raw: RawProofCertFlags) -> CliResult<ProofCertSource> {
    let has_cert_flags = [
        raw.cert.is_some(),
        raw.cert_logical_path.is_some(),
        raw.summary.is_some(),
        raw.lean_version.is_some(),
    ]
    .into_iter()
    .any(std::convert::identity);
    match (raw.input, has_cert_flags) {
        (Some(_), true) => Err(CliError(
            "validate-vein-proof-cert cannot combine --input with --cert/--cert-logical-path/--summary/--lean-version"
                .to_string(),
        )),
        (Some(input_path), false) => Ok(ProofCertSource::InputJson(input_path)),
        (None, _) => {
            let cert = raw.cert.ok_or_else(|| {
                CliError(
                    "validate-vein-proof-cert requires either --input or --cert/--summary/--lean-version"
                        .to_string(),
                )
            })?;
            let summary = raw.summary.ok_or_else(|| {
                CliError("validate-vein-proof-cert with --cert requires --summary".to_string())
            })?;
            let lean_version = raw.lean_version.ok_or_else(|| {
                CliError("validate-vein-proof-cert with --cert requires --lean-version".to_string())
            })?;
            Ok(ProofCertSource::CertAndSummary {
                cert,
                cert_logical_path: raw.cert_logical_path,
                summary,
                lean_version,
            })
        }
    }
}

pub fn run_validate_proof_cert(args: &ProofCertArgs) -> CliResult<i32> {
    let mut input = load_proof_cert_input(&args.source)?;
    if let Some(audit_path) = args.compiler_lab_audit.as_deref() {
        input.compiler_lab_audit = Some(load_compiler_lab_audit(audit_path)?);
    }
    let report = match validate_vein_proof_cert(&input) {
        Ok(receipt) => {
            write_optional_preserves(args.preserves_output.as_deref(), &receipt.preserves_bytes)?;
            let json_projection = vein_proof_cert_json_projection(&receipt);
            ProofCertReport {
                passed: true,
                receipt: Some(receipt),
                json_projection: Some(json_projection),
                diagnostics: Vec::new(),
            }
        }
        Err(diagnostics) => ProofCertReport {
            passed: false,
            receipt: None,
            json_projection: None,
            diagnostics,
        },
    };
    write_json(&report, args.output.as_deref(), "Vein proof cert report")?;
    Ok(if report.passed {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    })
}

fn write_optional_preserves(output: Option<&Path>, bytes: &[u8]) -> CliResult<()> {
    let Some(path) = output else {
        return Ok(());
    };
    std::fs::write(path, bytes).map_err(|error| {
        CliError(format!(
            "Vein proof certificate Preserves write failed for {}: {error}",
            path.display()
        ))
    })
}

fn load_proof_cert_input(source: &ProofCertSource) -> CliResult<VeinProofCertInput> {
    match source {
        ProofCertSource::InputJson(path) => {
            let bytes = read_ambient_path(path)?;
            serde_json::from_slice(&bytes).map_err(|error| {
                CliError(format!(
                    "Vein proof certificate input parse failed for {}: {error}",
                    path.display()
                ))
            })
        }
        ProofCertSource::CertAndSummary {
            cert,
            cert_logical_path,
            summary,
            lean_version,
        } => build_input_from_cert_and_summary(CertSummaryPaths {
            cert_path: cert,
            cert_logical_path: cert_logical_path.as_deref(),
            summary_path: summary,
            lean_version,
        }),
    }
}

fn build_input_from_cert_and_summary(paths: CertSummaryPaths<'_>) -> CliResult<VeinProofCertInput> {
    let cert_bytes = read_ambient_path(paths.cert_path)?;
    let cert_text = String::from_utf8(cert_bytes.clone()).map_err(|error| {
        CliError(format!(
            "EquivCerts.lean UTF-8 decode failed for {}: {error}",
            paths.cert_path.display()
        ))
    })?;
    let envelope_path = paths
        .cert_logical_path
        .map(str::to_string)
        .unwrap_or_else(|| paths.cert_path.display().to_string());
    let cert_envelope =
        VeinSourceEnvelope::from_bytes(envelope_path, VEIN_LEAN_LANGUAGE, &cert_bytes).map_err(
            |error| {
                CliError(format!(
                    "cert length for {}: {error}",
                    paths.cert_path.display()
                ))
            },
        )?;
    let audit = audit_lean_proof_source(&cert_text);
    let summary_bytes = read_ambient_path(paths.summary_path)?;
    let summary: ConsolidationSummary =
        serde_json::from_slice(&summary_bytes).map_err(|error| {
            CliError(format!(
                "Vein consolidation summary parse failed for {}: {error}",
                paths.summary_path.display()
            ))
        })?;
    let drift_witness_digests = collect_witness_digests(&summary);
    let non_claims = summary
        .non_claims
        .unwrap_or_else(default_vein_proof_cert_non_claims);
    Ok(VeinProofCertInput {
        schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION.to_string(),
        shared_crate_name: summary.shared_crate_name,
        cert_envelope,
        cert_source: Some(cert_text),
        lean_version: paths.lean_version.to_string(),
        sorry_count: audit.sorry_count,
        custom_axiom_count: audit.custom_axiom_count,
        consolidated_classes: summary.consolidated_classes,
        lean_verified_members: summary.lean_verified_members,
        rewritten_functions: summary.rewritten_functions,
        inlined_wrappers: summary.inlined_wrappers,
        adopted_drift_functions: summary.adopted_drift_functions,
        emitted_witness_tests: summary.emitted_witness_tests,
        drift_witness_digests,
        rust_nickel_verified: summary.rust_nickel_verified,
        rust_nickel_drifted: summary.rust_nickel_drifted,
        compiler_lab_audit: None,
        non_claims,
        semantic_claims: summary.semantic_claims,
    })
}

fn load_compiler_lab_audit(path: &Path) -> CliResult<CompilerLabAuditInput> {
    let bytes = read_ambient_path(path)?;
    let audit_blake3 = Blake3Hex::from_bytes(&bytes);
    let report: CompilerLabAuditReport = serde_json::from_slice(&bytes).map_err(|error| {
        CliError(format!(
            "compiler-lab audit report parse failed for {}: {error}",
            path.display()
        ))
    })?;
    Ok(CompilerLabAuditInput {
        passed: report.passed,
        axiom_audit_passed: report.axiom_audit_passed,
        audit_blake3,
        cert_blake3: report.cert_blake3,
        lean_version: report.lean_version.unwrap_or_default(),
        theorem_count: report.theorem_count,
        allowed_axioms: report.allowed_axioms,
        kani_status: report.kani_status,
    })
}

fn collect_witness_digests(summary: &ConsolidationSummary) -> Vec<Blake3Hex> {
    let mut digests = summary.drift_witness_digests.clone();
    digests.extend(
        summary
            .drift_witnesses
            .iter()
            .filter(|witness| !witness.is_empty())
            .map(|witness| Blake3Hex::from_bytes(witness.as_bytes())),
    );
    digests.extend(
        summary
            .drift_findings
            .iter()
            .filter_map(|finding| finding.full_input_witness.as_deref())
            .filter(|witness| !witness.is_empty())
            .map(|witness| Blake3Hex::from_bytes(witness.as_bytes())),
    );
    digests
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> std::vec::IntoIter<String> {
        values
            .iter()
            .map(|value| (*value).to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn parse_proof_cert_args_supports_optional_cert_logical_path() -> Result<(), String> {
        let with_logical = parse_proof_cert_args(args(&[
            "--cert",
            "/tmp/worktree-a/EquivCerts.lean",
            "--cert-logical-path",
            "crates/crunch-digest-core/proofs/EquivCerts.lean",
            "--summary",
            "/tmp/worktree-a/summary.json",
            "--lean-version",
            "Lean 4.16.0",
        ]))
        .map_err(|error| error.0)?;
        match with_logical.source {
            ProofCertSource::CertAndSummary {
                cert,
                cert_logical_path,
                ..
            } => {
                assert_eq!(cert, PathBuf::from("/tmp/worktree-a/EquivCerts.lean"));
                assert_eq!(
                    cert_logical_path.as_deref(),
                    Some("crates/crunch-digest-core/proofs/EquivCerts.lean")
                );
            }
            ProofCertSource::InputJson(_) => {
                return Err("expected CertAndSummary source".to_string());
            }
        }

        let without_logical = parse_proof_cert_args(args(&[
            "--cert",
            "/tmp/worktree-a/EquivCerts.lean",
            "--summary",
            "/tmp/worktree-a/summary.json",
            "--lean-version",
            "Lean 4.16.0",
        ]))
        .map_err(|error| error.0)?;
        match without_logical.source {
            ProofCertSource::CertAndSummary {
                cert_logical_path, ..
            } => assert!(cert_logical_path.is_none()),
            ProofCertSource::InputJson(_) => {
                return Err("expected CertAndSummary source".to_string());
            }
        }
        Ok(())
    }

    #[test]
    fn parse_proof_cert_args_rejects_empty_nul_traversal_and_input_mix() {
        let invalid_paths = [
            "",
            "   ",
            "crates/crunch\0/EquivCerts.lean",
            "..",
            "../EquivCerts.lean",
            "crates/../EquivCerts.lean",
            "crates/crunch-digest-core/..",
            "crates\\..\\EquivCerts.lean",
        ];
        for invalid in invalid_paths {
            let result = parse_proof_cert_args(args(&[
                "--cert",
                "/tmp/worktree-a/EquivCerts.lean",
                "--cert-logical-path",
                invalid,
                "--summary",
                "/tmp/worktree-a/summary.json",
                "--lean-version",
                "Lean 4.16.0",
            ]));
            assert!(
                result.is_err(),
                "expected --cert-logical-path {invalid:?} to fail closed"
            );
        }

        let mixed = parse_proof_cert_args(args(&[
            "--input",
            "/tmp/input.json",
            "--cert-logical-path",
            "crates/crunch-digest-core/proofs/EquivCerts.lean",
        ]));
        assert!(mixed.is_err());
    }
}
