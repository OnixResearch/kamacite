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

#[path = "nickel_hybrid.rs"]
mod nickel_hybrid;
#[path = "quantities.rs"]
mod quantities;
#[path = "receipts.rs"]
mod receipts;

pub use quantities::{
    GenerateQuantitiesArgs, parse_generate_quantities_args, run_generate_quantities,
};
pub use receipts::{ProofCertArgs, parse_proof_cert_args, run_validate_proof_cert};

use super::{
    CliError, CliResult, DEFAULT_NICKEL_LIMIT_COMMAND, DEFAULT_NICKEL_SANDBOX_COMMAND,
    EXIT_FAILURE, EXIT_SUCCESS, NICKEL_COMMAND_EXPORT, NICKEL_FORMAT_JSON, NICKEL_OPTION_FORMAT,
    next_path, next_value, nickel_evaluator_descriptor, read_ambient_path, run_nickel_version,
};
use kamacite_cli::nickel_sandbox::{
    NickelSandboxFile, NickelSandboxRequest, inheritable_sandbox_data_file, resolve_command,
    resolve_nickel_evaluator, run_nickel_sandbox, runtime_closure_paths,
    validate_enforcement_command_paths,
};
use kamacite_core::{
    Blake3Hex, CANONICAL_FLEET_DOMAIN_TYPES, DOMAIN_TYPES_CRATE_LEAN_FILE,
    DOMAIN_TYPES_CRATE_LIB_FILE, DOMAIN_TYPES_CRATE_MANIFEST_FILE, DOMAIN_TYPES_CRATE_TS_FILE,
    DOMAIN_TYPES_LEAN_FILE, DOMAIN_TYPES_RUST_FILE, DOMAIN_TYPES_TS_FILE, Diagnostic,
    DomainTypesCodegenOptions, DomainTypesCodegenReceipt, IdentityDomain,
    NICKEL_SANDBOX_SOURCE_PATH, NickelContractFileInput, NickelEquivalenceInput,
    NickelSandboxOutcome, NickelSandboxProfile, PRESERVES_CANONICAL_CODEC, ProjectionIdentity,
    SourceIdentity, VEIN_NICKEL_LANGUAGE, VeinAuditInput, VeinAuditValidation, VeinSourceEnvelope,
    build_nickel_contracts_manifest, compute_identity, generate_domain_types_with_options,
    nickel_json_to_preserves, nickel_sandbox_profile, validate_nickel_equivalence,
    validate_nickel_sandbox, validate_vein_audit,
};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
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
    evaluator_command: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ExportNickelContractsArgs {
    files: Vec<PathBuf>,
    output: Option<PathBuf>,
    preserves_output: Option<PathBuf>,
    evaluator_command: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct GenerateDomainTypesArgs {
    files: Vec<PathBuf>,
    out_dir: PathBuf,
    emit_crate: Option<String>,
    emit_module: bool,
    expected_schema_blake3: Option<Blake3Hex>,
    required_types: Vec<String>,
    evaluator_command: Option<PathBuf>,
    receipt_output: Option<PathBuf>,
    preserves_output: Option<PathBuf>,
}

#[derive(Serialize)]
struct GenerateDomainTypesReport {
    passed: bool,
    receipt: Option<DomainTypesCodegenReceipt>,
    diagnostics: Vec<Diagnostic>,
}

struct SandboxedNickelContext {
    evaluator_command: PathBuf,
    evaluator_id: String,
    evaluator_identity: kamacite_core::WireIdentity,
    sandbox_command: PathBuf,
    limit_command: PathBuf,
    runtime_closure_paths: Vec<PathBuf>,
    profile: NickelSandboxProfile,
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
    let mut evaluator_command = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--before" => before = Some(next_path(&mut args, "--before")?),
            "--after" => after = Some(next_path(&mut args, "--after")?),
            "--output" => output = Some(next_path(&mut args, "--output")?),
            "--evaluator-command" => {
                evaluator_command = Some(next_path(&mut args, "--evaluator-command")?);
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

pub fn parse_nickel_contracts_args(
    mut args: impl Iterator<Item = String>,
) -> CliResult<ExportNickelContractsArgs> {
    let mut files = Vec::new();
    let mut output = None;
    let mut preserves_output = None;
    let mut evaluator_command = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--file" => files.push(next_path(&mut args, "--file")?),
            "--out" | "--output" => output = Some(next_path(&mut args, flag.as_str())?),
            "--preserves-out" => {
                preserves_output = Some(next_path(&mut args, "--preserves-out")?);
            }
            "--evaluator-command" => {
                evaluator_command = Some(next_path(&mut args, "--evaluator-command")?);
            }
            unknown => {
                return Err(CliError(format!(
                    "unknown export-nickel-contracts argument: {unknown}"
                )));
            }
        }
    }
    if files.is_empty() {
        return Err(CliError(
            "export-nickel-contracts requires at least one --file PATH".to_string(),
        ));
    }
    Ok(ExportNickelContractsArgs {
        files,
        output,
        preserves_output,
        evaluator_command,
    })
}

pub fn parse_generate_domain_types_args(
    mut args: impl Iterator<Item = String>,
) -> CliResult<GenerateDomainTypesArgs> {
    let mut files = Vec::new();
    let mut out_dir = None;
    let mut emit_crate = None;
    let mut emit_module = false;
    let mut expected_schema_blake3 = None;
    let mut required_types = Vec::new();
    let mut evaluator_command = None;
    let mut receipt_output = None;
    let mut preserves_output = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--file" => files.push(next_path(&mut args, "--file")?),
            "--out-dir" => out_dir = Some(next_path(&mut args, "--out-dir")?),
            "--emit-crate" => emit_crate = Some(next_value(&mut args, "--emit-crate")?),
            "--emit-module" => emit_module = true,
            "--require-fleet-types" => {
                for fleet_type in CANONICAL_FLEET_DOMAIN_TYPES {
                    let name = (*fleet_type).to_string();
                    if !required_types.contains(&name) {
                        required_types.push(name);
                    }
                }
            }
            "--require-type" => {
                let name = next_value(&mut args, "--require-type")?;
                if !required_types.contains(&name) {
                    required_types.push(name);
                }
            }
            "--expected-schema-blake3" => {
                let raw = next_value(&mut args, "--expected-schema-blake3")?;
                let parsed = Blake3Hex::parse(&raw).map_err(|error| {
                    CliError(format!("invalid --expected-schema-blake3 value: {error}"))
                })?;
                expected_schema_blake3 = Some(parsed);
            }
            "--evaluator-command" => {
                evaluator_command = Some(next_path(&mut args, "--evaluator-command")?);
            }
            "--receipt-out" | "--out" | "--output" => {
                receipt_output = Some(next_path(&mut args, flag.as_str())?);
            }
            "--preserves-out" => {
                preserves_output = Some(next_path(&mut args, "--preserves-out")?);
            }
            unknown => {
                return Err(CliError(format!(
                    "unknown generate-domain-types argument: {unknown}"
                )));
            }
        }
    }
    if files.is_empty() {
        return Err(CliError(
            "generate-domain-types requires at least one --file PATH".to_string(),
        ));
    }
    let out_dir = out_dir
        .ok_or_else(|| CliError("generate-domain-types requires --out-dir DIR".to_string()))?;
    Ok(GenerateDomainTypesArgs {
        files,
        out_dir,
        emit_crate,
        emit_module,
        expected_schema_blake3,
        required_types,
        evaluator_command,
        receipt_output,
        preserves_output,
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
    let evaluator_command =
        resolve_nickel_evaluator(args.evaluator_command.as_deref()).map_err(CliError)?;
    let evaluator_id = nickel_evaluator_descriptor(&run_nickel_version(&evaluator_command)?)?;
    let (before_envelope, before_preserves_bytes) =
        evaluate_nickel_source(&evaluator_command, &args.before)?;
    let (after_envelope, after_preserves_bytes) =
        evaluate_nickel_source(&evaluator_command, &args.after)?;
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

const MAX_CONTRACT_IMPORTS: usize = 64;
const CONTRACTS_SOURCE_MEMFD: &str = "kamacite-vein-nickel-contract-source";
const CONTRACTS_IMPORT_MEMFD: &str = "kamacite-vein-nickel-contract-import";

/// Evaluates one or more Nickel contract files inside Kamacite's `nickel_sandbox`,
/// projecting evaluated JSON values through `nickel_preserves` while binding each
/// file's source BLAKE3 envelope into a deterministic manifest.
pub fn run_export_nickel_contracts(args: &ExportNickelContractsArgs) -> CliResult<i32> {
    let context = prepare_sandboxed_nickel_context(args.evaluator_command.as_deref())?;
    let mut file_inputs = Vec::with_capacity(args.files.len());
    for path in &args.files {
        file_inputs.push(evaluate_contract_file_in_sandbox(&context, path)?);
    }
    let manifest = build_nickel_contracts_manifest(&context.evaluator_id, file_inputs).map_err(
        |diagnostics| {
            let rendered = serde_json::to_string_pretty(&diagnostics)
                .unwrap_or_else(|error| format!("diagnostic rendering failed: {error}"));
            CliError(format!("Nickel contracts manifest failed: {rendered}"))
        },
    )?;
    if manifest.passed
        && let Some(preserves_path) = args.preserves_output.as_deref()
    {
        std::fs::write(preserves_path, &manifest.preserves_bytes).map_err(|error| {
            CliError(format!(
                "Nickel contracts Preserves write failed for {}: {error}",
                preserves_path.display()
            ))
        })?;
    }
    write_json(
        &manifest,
        args.output.as_deref(),
        "Nickel contracts manifest",
    )?;
    Ok(if manifest.passed {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    })
}

/// Evaluates Nickel contract files via the zero-config sandboxed hybrid evaluator,
/// generates `#![no_std]` Rust newtypes, TypeScript branded guards, Lean 4
/// equivalence certificates, and writes the canonical Preserves + JSON receipt.
pub fn run_generate_domain_types(args: &GenerateDomainTypesArgs) -> CliResult<i32> {
    let context = prepare_sandboxed_nickel_context(args.evaluator_command.as_deref())?;
    let mut file_inputs = Vec::with_capacity(args.files.len());
    for path in &args.files {
        file_inputs.push(evaluate_contract_file_in_sandbox(&context, path)?);
    }
    let manifest = build_nickel_contracts_manifest(&context.evaluator_id, file_inputs).map_err(
        |diagnostics| {
            let rendered = serde_json::to_string_pretty(&diagnostics)
                .unwrap_or_else(|error| format!("diagnostic rendering failed: {error}"));
            CliError(format!("Nickel contracts manifest failed: {rendered}"))
        },
    )?;

    let options = DomainTypesCodegenOptions {
        emit_crate: args.emit_crate.clone(),
        emit_module: args.emit_module,
        expected_schema_blake3: args.expected_schema_blake3.clone(),
        required_types: args.required_types.clone(),
    };
    let report = match generate_domain_types_with_options(&manifest, &options) {
        Ok(output) => {
            std::fs::create_dir_all(&args.out_dir).map_err(|error| {
                CliError(format!(
                    "create domain-types output directory {} failed: {error}",
                    args.out_dir.display()
                ))
            })?;
            if let Some(cargo_toml) = output.cargo_toml.as_deref() {
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_CRATE_MANIFEST_FILE),
                    cargo_toml.as_bytes(),
                    DOMAIN_TYPES_CRATE_MANIFEST_FILE,
                )?;
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_CRATE_LIB_FILE),
                    output.rust_source.as_bytes(),
                    DOMAIN_TYPES_CRATE_LIB_FILE,
                )?;
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_CRATE_TS_FILE),
                    output.ts_source.as_bytes(),
                    DOMAIN_TYPES_CRATE_TS_FILE,
                )?;
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_CRATE_LEAN_FILE),
                    output.lean_source.as_bytes(),
                    DOMAIN_TYPES_CRATE_LEAN_FILE,
                )?;
            } else {
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_RUST_FILE),
                    output.rust_source.as_bytes(),
                    DOMAIN_TYPES_RUST_FILE,
                )?;
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_TS_FILE),
                    output.ts_source.as_bytes(),
                    DOMAIN_TYPES_TS_FILE,
                )?;
                write_generated_file(
                    &args.out_dir.join(DOMAIN_TYPES_LEAN_FILE),
                    output.lean_source.as_bytes(),
                    DOMAIN_TYPES_LEAN_FILE,
                )?;
            }
            if let Some(preserves_path) = args.preserves_output.as_deref() {
                write_generated_file(
                    preserves_path,
                    &output.receipt.preserves_bytes,
                    "domain-types Preserves receipt",
                )?;
            }
            GenerateDomainTypesReport {
                passed: true,
                receipt: Some(output.receipt),
                diagnostics: Vec::new(),
            }
        }
        Err(diagnostics) => GenerateDomainTypesReport {
            passed: false,
            receipt: None,
            diagnostics,
        },
    };
    write_json(
        &report,
        args.receipt_output.as_deref(),
        "domain-types codegen receipt",
    )?;
    Ok(if report.passed {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    })
}

pub(super) fn write_generated_file(path: &Path, bytes: &[u8], label: &str) -> CliResult<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            CliError(format!(
                "create parent directory for {label} ({}) failed: {error}",
                path.display()
            ))
        })?;
    }
    std::fs::write(path, bytes).map_err(|error| {
        CliError(format!(
            "{label} write failed for {}: {error}",
            path.display()
        ))
    })
}

fn prepare_sandboxed_nickel_context(
    evaluator_arg: Option<&Path>,
) -> CliResult<SandboxedNickelContext> {
    let evaluator_command = resolve_nickel_evaluator(evaluator_arg).map_err(CliError)?;
    let sandbox_command =
        resolve_command(Path::new(DEFAULT_NICKEL_SANDBOX_COMMAND)).map_err(CliError)?;
    let limit_command =
        resolve_command(Path::new(DEFAULT_NICKEL_LIMIT_COMMAND)).map_err(CliError)?;
    validate_enforcement_command_paths(&sandbox_command, &limit_command).map_err(CliError)?;
    let runtime_closure_paths = runtime_closure_paths(&evaluator_command).map_err(CliError)?;
    let profile = nickel_sandbox_profile()
        .map_err(|error| CliError(format!("construct Nickel sandbox profile: {error}")))?;
    let capabilities = profile.admitted_capabilities.clone();
    let bootstrap_identity = compute_identity(
        IdentityDomain::Evaluator,
        evaluator_command.to_string_lossy().as_bytes(),
    );
    let version_run = run_nickel_sandbox(NickelSandboxRequest {
        evaluator_command: evaluator_command.clone(),
        evaluator_arguments: vec!["--version".to_string()],
        evaluator_identity: bootstrap_identity,
        sandbox_command: sandbox_command.clone(),
        limit_command: limit_command.clone(),
        runtime_closure_paths: runtime_closure_paths.clone(),
        source_file: inheritable_sandbox_data_file(CONTRACTS_SOURCE_MEMFD, b"{}\n")
            .map_err(CliError)?,
        source_identity: SourceIdentity::compute(b"{}\n").to_wire(),
        imports: Vec::new(),
        requested_capabilities: capabilities.clone(),
        expected_effects: capabilities,
        profile: profile.clone(),
    })
    .map_err(CliError)?;
    if version_run.evidence.outcome != NickelSandboxOutcome::Success {
        return Err(CliError(format!(
            "sandboxed Nickel --version failed with {:?}: {}",
            version_run.evidence.outcome,
            String::from_utf8_lossy(&version_run.stderr).trim()
        )));
    }
    let evaluator_id = nickel_evaluator_descriptor(&version_run.stdout)?;
    let evaluator_identity = compute_identity(IdentityDomain::Evaluator, evaluator_id.as_bytes());
    Ok(SandboxedNickelContext {
        evaluator_command,
        evaluator_id,
        evaluator_identity,
        sandbox_command,
        limit_command,
        runtime_closure_paths,
        profile,
    })
}

fn evaluate_contract_file_in_sandbox(
    context: &SandboxedNickelContext,
    path: &Path,
) -> CliResult<NickelContractFileInput> {
    let source_bytes = read_ambient_path(path)?;
    let source_envelope = VeinSourceEnvelope::from_bytes(
        path.display().to_string(),
        VEIN_NICKEL_LANGUAGE,
        &source_bytes,
    )
    .map_err(|error| CliError(format!("source length for {}: {error}", path.display())))?;
    let evaluated =
        match eval_contract_bytes_in_sandbox(context, path, &source_bytes, &source_bytes) {
            Ok(result) => Ok(result),
            Err(direct_error) => match std::str::from_utf8(&source_bytes)
                .ok()
                .and_then(nickel_hybrid::build_from_predicate_wrapper)
            {
                Some(wrapper_source) => eval_contract_bytes_in_sandbox(
                    context,
                    path,
                    wrapper_source.as_bytes(),
                    &source_bytes,
                ),
                None => Err(direct_error),
            },
        };
    match evaluated {
        Ok((json_bytes, preserves_bytes)) => Ok(NickelContractFileInput {
            source_envelope,
            evaluated_json_bytes: Some(json_bytes),
            evaluated_preserves_bytes: Some(preserves_bytes),
            error: None,
        }),
        Err(error) => Ok(NickelContractFileInput {
            source_envelope,
            evaluated_json_bytes: None,
            evaluated_preserves_bytes: None,
            error: Some(error),
        }),
    }
}

fn eval_contract_bytes_in_sandbox(
    context: &SandboxedNickelContext,
    path: &Path,
    eval_bytes: &[u8],
    import_scan_bytes: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let imports = collect_relative_nickel_imports(path, import_scan_bytes)?;
    let capabilities = context.profile.admitted_capabilities.clone();
    let run = run_nickel_sandbox(NickelSandboxRequest {
        evaluator_command: context.evaluator_command.clone(),
        evaluator_arguments: vec![
            NICKEL_COMMAND_EXPORT.to_string(),
            NICKEL_SANDBOX_SOURCE_PATH.to_string(),
            NICKEL_OPTION_FORMAT.to_string(),
            NICKEL_FORMAT_JSON.to_string(),
        ],
        evaluator_identity: context.evaluator_identity.clone(),
        sandbox_command: context.sandbox_command.clone(),
        limit_command: context.limit_command.clone(),
        runtime_closure_paths: context.runtime_closure_paths.clone(),
        source_file: inheritable_sandbox_data_file(CONTRACTS_SOURCE_MEMFD, eval_bytes)?,
        source_identity: SourceIdentity::compute(eval_bytes).to_wire(),
        imports,
        requested_capabilities: capabilities.clone(),
        expected_effects: capabilities.clone(),
        profile: context.profile.clone(),
    })?;
    if run.evidence.outcome != NickelSandboxOutcome::Success {
        return Err(format!(
            "sandboxed Nickel export failed for {} ({:?}): {}",
            path.display(),
            run.evidence.outcome,
            String::from_utf8_lossy(&run.stderr).trim()
        ));
    }
    let projection_wire = ProjectionIdentity::compute(&run.stdout).to_wire();
    let diagnostics = validate_nickel_sandbox(
        &context.profile,
        &run.evidence,
        &capabilities,
        Some(&projection_wire),
        Some(&context.evaluator_identity),
    );
    if !diagnostics.is_empty() {
        return Err(format!(
            "Nickel sandbox evidence validation failed for {}: {diagnostics:?}",
            path.display()
        ));
    }
    let artifact = nickel_json_to_preserves(
        &run.stdout,
        NICKEL_PRESERVES_PROFILE_BYTES,
        PRESERVES_CANONICAL_CODEC,
    )
    .map_err(|error| {
        format!(
            "Nickel Preserves projection failed for {}: {error}",
            path.display()
        )
    })?;
    Ok((run.stdout, artifact.packed_bytes))
}

fn collect_relative_nickel_imports(
    source_path: &Path,
    source_bytes: &[u8],
) -> Result<Vec<NickelSandboxFile>, String> {
    let base_dir = source_path.parent().unwrap_or_else(|| Path::new("."));
    let mut collected: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut queue: VecDeque<(PathBuf, String)> = VecDeque::new();
    if let Ok(text) = std::str::from_utf8(source_bytes) {
        queue.push_back((PathBuf::new(), text.to_string()));
    }
    while let Some((current_dir, text)) = queue.pop_front() {
        for raw_import in scan_nickel_import_literals(&text) {
            let normalized = normalize_relative_import(&current_dir, &raw_import)?;
            if collected.contains_key(&normalized) {
                continue;
            }
            if collected.len() >= MAX_CONTRACT_IMPORTS {
                return Err(format!(
                    "Nickel import closure for {} exceeds {MAX_CONTRACT_IMPORTS} files",
                    source_path.display()
                ));
            }
            let disk_path = base_dir.join(&normalized);
            let bytes = std::fs::read(&disk_path).map_err(|error| {
                format!(
                    "Nickel import read failed for {}: {error}",
                    disk_path.display()
                )
            })?;
            if let Ok(nested_text) = std::str::from_utf8(&bytes) {
                let nested_dir = Path::new(&normalized)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                queue.push_back((nested_dir, nested_text.to_string()));
            }
            collected.insert(normalized, bytes);
        }
    }
    collected
        .into_iter()
        .map(|(sandbox_path, bytes)| {
            Ok(NickelSandboxFile {
                sandbox_path,
                file: inheritable_sandbox_data_file(CONTRACTS_IMPORT_MEMFD, &bytes)?,
                identity: SourceIdentity::compute(&bytes).to_wire(),
            })
        })
        .collect()
}

fn normalize_relative_import(current_dir: &Path, raw: &str) -> Result<String, String> {
    let joined = current_dir.join(raw);
    let mut parts = Vec::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(segment) => {
                let Some(text) = segment.to_str() else {
                    return Err(format!("Nickel import path is not UTF-8: {raw}"));
                };
                parts.push(text.to_string());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Nickel import path escapes contract directory: {raw}"
                ));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!("Nickel import path is empty: {raw}"));
    }
    Ok(parts.join("/"))
}

fn scan_nickel_import_literals(source: &str) -> Vec<String> {
    let mut imports = Vec::new();
    for line in source.lines() {
        let code = line.split('#').next().unwrap_or("");
        let mut rest = code;
        while let Some(pos) = rest.find("import") {
            let before_ok = pos == 0
                || !rest.as_bytes()[pos.saturating_sub(1)].is_ascii_alphanumeric()
                    && rest.as_bytes()[pos.saturating_sub(1)] != b'_';
            let after = &rest[pos + "import".len()..];
            let after_ok = after
                .as_bytes()
                .first()
                .is_some_and(|byte| byte.is_ascii_whitespace());
            if before_ok && after_ok {
                let trimmed = after.trim_start();
                if let Some(quoted) = trimmed.strip_prefix('"')
                    && let Some(end) = quoted.find('"')
                {
                    let target = &quoted[..end];
                    if !target.is_empty() {
                        imports.push(target.to_string());
                    }
                    rest = &quoted[end + 1..];
                    continue;
                }
            }
            rest = after;
        }
    }
    imports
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
