#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::ambient_env,
        tigerstyle::non_trait_imports,
        reason = "The Vein command shell reads operator-named paths and launches the declared Nickel reference evaluator."
    )
)]

//! Effect shell for Vein audit receipts, proof-certificate receipts, and the
//! Nickel equivalence oracle. Pure validation lives in `kamacite_core`.

#[path = "receipts.rs"]
mod receipts;

pub use receipts::{ProofCertArgs, parse_proof_cert_args, run_validate_proof_cert};

use super::{
    CliError, CliResult, DEFAULT_NICKEL_EVALUATOR_COMMAND, EXIT_FAILURE, EXIT_SUCCESS,
    NICKEL_COMMAND_EXPORT, NICKEL_FORMAT_JSON, NICKEL_OPTION_FORMAT, next_path,
    nickel_evaluator_descriptor, read_ambient_path, run_nickel_version,
};
use kamacite_core::{
    Diagnostic, NickelEquivalenceInput, PRESERVES_CANONICAL_CODEC, VEIN_NICKEL_LANGUAGE,
    VeinAuditInput, VeinAuditValidation, VeinSourceEnvelope, nickel_json_to_preserves,
    validate_nickel_equivalence, validate_vein_audit,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

/// The admitted Nickel JSON-to-Preserves mapping profile, embedded so the
/// equivalence oracle runs from any working directory.
const NICKEL_PRESERVES_PROFILE_BYTES: &[u8] =
    include_bytes!("../../../../adapters/nickel-preserves/generated/profile.json");
const EQUIVALENCE_NON_CLAIM: &str =
    "verify-nickel-equivalence compares evaluated export values, not source text";

#[derive(Clone, Debug)]
pub struct AuditArgs {
    input: PathBuf,
    output: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct NickelEquivalenceArgs {
    before: PathBuf,
    after: PathBuf,
    output: Option<PathBuf>,
    evaluator_command: PathBuf,
}

#[derive(Serialize)]
struct AuditReport {
    passed: bool,
    validation: Option<VeinAuditValidation>,
    diagnostics: Vec<Diagnostic>,
}

pub fn parse_audit_args(mut args: impl Iterator<Item = String>) -> CliResult<AuditArgs> {
    let mut input = None;
    let mut output = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--input" => input = Some(next_path(&mut args, "--input")?),
            "--output" => output = Some(next_path(&mut args, "--output")?),
            unknown => {
                return Err(CliError(format!(
                    "unknown validate-vein-audit argument: {unknown}"
                )));
            }
        }
    }
    let input =
        input.ok_or_else(|| CliError("validate-vein-audit requires --input".to_string()))?;
    Ok(AuditArgs { input, output })
}

pub fn parse_nickel_equivalence_args(
    mut args: impl Iterator<Item = String>,
) -> CliResult<NickelEquivalenceArgs> {
    let mut before = None;
    let mut after = None;
    let mut output = None;
    let mut evaluator_command = PathBuf::from(DEFAULT_NICKEL_EVALUATOR_COMMAND);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--before" => before = Some(next_path(&mut args, "--before")?),
            "--after" => after = Some(next_path(&mut args, "--after")?),
            "--output" => output = Some(next_path(&mut args, "--output")?),
            "--evaluator-command" => {
                evaluator_command = next_path(&mut args, "--evaluator-command")?;
            }
            unknown => {
                return Err(CliError(format!(
                    "unknown verify-nickel-equivalence argument: {unknown}"
                )));
            }
        }
    }
    let before = before
        .ok_or_else(|| CliError("verify-nickel-equivalence requires --before".to_string()))?;
    let after =
        after.ok_or_else(|| CliError("verify-nickel-equivalence requires --after".to_string()))?;
    Ok(NickelEquivalenceArgs {
        before,
        after,
        output,
        evaluator_command,
    })
}

pub fn run_validate_audit(args: &AuditArgs) -> CliResult<i32> {
    let input_bytes = read_ambient_path(&args.input)?;
    let input: VeinAuditInput = serde_json::from_slice(&input_bytes).map_err(|error| {
        CliError(format!(
            "Vein audit input parse failed for {}: {error}",
            args.input.display()
        ))
    })?;
    let report = match validate_vein_audit(&input) {
        Ok(validation) => AuditReport {
            passed: true,
            validation: Some(validation),
            diagnostics: Vec::new(),
        },
        Err(diagnostics) => AuditReport {
            passed: false,
            validation: None,
            diagnostics,
        },
    };
    write_json(&report, args.output.as_deref(), "Vein audit report")?;
    Ok(if report.passed {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    })
}

/// Exits 0 only when both files evaluate to the same canonical Preserves
/// value, so it can serve as a `vein --extract-nickel --verify-cmd` oracle.
pub fn run_verify_nickel_equivalence(args: &NickelEquivalenceArgs) -> CliResult<i32> {
    let evaluator_id = nickel_evaluator_descriptor(&run_nickel_version(&args.evaluator_command)?)?;
    let (before_envelope, before_preserves_bytes) =
        evaluate_nickel_source(&args.evaluator_command, &args.before)?;
    let (after_envelope, after_preserves_bytes) =
        evaluate_nickel_source(&args.evaluator_command, &args.after)?;
    let receipt = validate_nickel_equivalence(&NickelEquivalenceInput {
        before_envelope,
        after_envelope,
        before_preserves_bytes,
        after_preserves_bytes,
        evaluator_id,
        non_claims: vec![EQUIVALENCE_NON_CLAIM.to_string()],
    })
    .map_err(|diagnostics| {
        let rendered = serde_json::to_string_pretty(&diagnostics)
            .unwrap_or_else(|error| format!("diagnostic rendering failed: {error}"));
        CliError(format!("Nickel equivalence was not admitted: {rendered}"))
    })?;
    write_json(
        &receipt,
        args.output.as_deref(),
        "Nickel equivalence receipt",
    )?;
    Ok(if receipt.equivalent {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    })
}

/// Binds the exact top-level source bytes, evaluates the file in place so
/// relative imports resolve, and maps the JSON export to canonical Preserves.
fn evaluate_nickel_source(
    evaluator_command: &Path,
    path: &Path,
) -> CliResult<(VeinSourceEnvelope, Vec<u8>)> {
    let source_bytes = read_ambient_path(path)?;
    let envelope = VeinSourceEnvelope::from_bytes(
        path.display().to_string(),
        VEIN_NICKEL_LANGUAGE,
        &source_bytes,
    )
    .map_err(|error| CliError(format!("source length for {}: {error}", path.display())))?;
    let output = ProcessCommand::new(evaluator_command)
        .arg(NICKEL_COMMAND_EXPORT)
        .arg(path)
        .arg(NICKEL_OPTION_FORMAT)
        .arg(NICKEL_FORMAT_JSON)
        .output()
        .map_err(|error| {
            CliError(format!(
                "Nickel export launch failed for {}: {error}",
                path.display()
            ))
        })?;
    if !output.status.success() {
        return Err(CliError(format!(
            "Nickel export failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if read_ambient_path(path)? != source_bytes {
        return Err(CliError(format!(
            "Nickel source changed during evaluation: {}",
            path.display()
        )));
    }
    let artifact = nickel_json_to_preserves(
        &output.stdout,
        NICKEL_PRESERVES_PROFILE_BYTES,
        PRESERVES_CANONICAL_CODEC,
    )
    .map_err(|error| {
        CliError(format!(
            "Nickel Preserves projection failed for {}: {error}",
            path.display()
        ))
    })?;
    Ok((envelope, artifact.packed_bytes))
}

pub(super) fn write_json<T: Serialize>(
    value: &T,
    output: Option<&Path>,
    label: &str,
) -> CliResult<()> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| CliError(format!("{label} serialization failed: {error}")))?;
    bytes.push(b'\n');
    match output {
        Some(path) => std::fs::write(path, &bytes).map_err(|error| {
            CliError(format!(
                "{label} write failed for {}: {error}",
                path.display()
            ))
        }),
        None => {
            use std::io::Write;
            std::io::stdout()
                .write_all(&bytes)
                .map_err(|error| CliError(format!("{label} write failed: {error}")))
        }
    }
}
