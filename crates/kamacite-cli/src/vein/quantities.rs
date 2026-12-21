#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::ambient_env,
        tigerstyle::non_trait_imports,
        reason = "The quantity codegen shell reads operator-named contract files and writes generated Rust/TS/Lean/receipt outputs."
    )
)]

//! Effect shell for `kamacite-validate generate-quantities`.
//! All parsing, validation, code generation, and receipt hashing live in
//! `kamacite_core::quantity_codegen`.

use super::super::{CliError, CliResult, EXIT_SUCCESS, next_path, next_value, read_ambient_path};
use super::{write_generated_file, write_json};
use kamacite_core::{
    QUANTITY_CRATE_LIB_FILE, QUANTITY_CRATE_MANIFEST_FILE, build_quantity_receipt_with_nssa,
    emit_quantity_lean, emit_quantity_nssa, emit_quantity_rust, emit_quantity_typescript,
    parse_quantity_specs, render_quantity_crate_manifest,
};
use std::path::{Path, PathBuf};

const DEFAULT_QUANTITY_CRATE_NAME: &str = "kamacite-quantities";

#[derive(Clone, Debug)]
pub struct GenerateQuantitiesArgs {
    input: PathBuf,
    rust_out: Option<PathBuf>,
    ts_out: Option<PathBuf>,
    lean_out: Option<PathBuf>,
    nssa_out: Option<PathBuf>,
    receipt_out: Option<PathBuf>,
    emit_crate: Option<PathBuf>,
    crate_name: Option<String>,
    json: bool,
}

pub fn parse_generate_quantities_args(
    mut args: impl Iterator<Item = String>,
) -> CliResult<GenerateQuantitiesArgs> {
    let mut input = None;
    let mut rust_out = None;
    let mut ts_out = None;
    let mut lean_out = None;
    let mut nssa_out = None;
    let mut receipt_out = None;
    let mut emit_crate = None;
    let mut crate_name = None;
    let mut json = false;

    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--input" => input = Some(next_path(&mut args, "--input")?),
            "--rust-out" => rust_out = Some(next_path(&mut args, "--rust-out")?),
            "--ts-out" => ts_out = Some(next_path(&mut args, "--ts-out")?),
            "--lean-out" => lean_out = Some(next_path(&mut args, "--lean-out")?),
            "--nssa-out" => nssa_out = Some(next_path(&mut args, "--nssa-out")?),
            "--receipt-out" => receipt_out = Some(next_path(&mut args, "--receipt-out")?),
            "--emit-crate" => emit_crate = Some(next_path(&mut args, "--emit-crate")?),
            "--crate-name" => crate_name = Some(next_value(&mut args, "--crate-name")?),
            "--json" => json = true,
            unknown => {
                return Err(CliError(format!(
                    "unknown generate-quantities argument: {unknown}"
                )));
            }
        }
    }

    let input =
        input.ok_or_else(|| CliError("generate-quantities requires --input PATH".to_string()))?;

    Ok(GenerateQuantitiesArgs {
        input,
        rust_out,
        ts_out,
        lean_out,
        nssa_out,
        receipt_out,
        emit_crate,
        crate_name,
        json,
    })
}

pub fn run_generate_quantities(args: &GenerateQuantitiesArgs) -> CliResult<i32> {
    let input_bytes = read_ambient_path(&args.input)?;
    let input_text = String::from_utf8(input_bytes).map_err(|error| {
        CliError(format!(
            "quantity contract {} is not valid UTF-8: {error}",
            args.input.display()
        ))
    })?;

    let specs = parse_quantity_specs(&input_text).map_err(|error| {
        CliError(format!(
            "failed to parse quantity contracts from {}: {error}",
            args.input.display()
        ))
    })?;

    let rust_code = emit_quantity_rust(&specs)
        .map_err(|error| CliError(format!("Rust quantity codegen failed: {error}")))?;
    let ts_code = emit_quantity_typescript(&specs)
        .map_err(|error| CliError(format!("TypeScript quantity codegen failed: {error}")))?;
    let lean_code = emit_quantity_lean(&specs)
        .map_err(|error| CliError(format!("Lean quantity codegen failed: {error}")))?;
    let nssa_code = emit_quantity_nssa(&specs)
        .map_err(|error| CliError(format!("Noble SSA quantity codegen failed: {error}")))?;
    let receipt = build_quantity_receipt_with_nssa(&specs, &rust_code, &lean_code, &nssa_code);

    if let Some(rust_path) = args.rust_out.as_deref() {
        write_generated_file(rust_path, rust_code.as_bytes(), "Rust quantity module")?;
    }
    if let Some(ts_path) = args.ts_out.as_deref() {
        write_generated_file(ts_path, ts_code.as_bytes(), "TypeScript quantity module")?;
    }
    if let Some(lean_path) = args.lean_out.as_deref() {
        write_generated_file(
            lean_path,
            lean_code.as_bytes(),
            "Lean quantity proof module",
        )?;
    }
    if let Some(nssa_path) = args.nssa_out.as_deref() {
        write_generated_file(nssa_path, nssa_code.as_bytes(), "Noble SSA quantity module")?;
    }
    if let Some(crate_dir) = args.emit_crate.as_deref() {
        let crate_name = match args.crate_name.as_deref() {
            Some(explicit) => explicit.to_string(),
            None => derive_crate_name_from_dir(crate_dir),
        };
        let cargo_toml = render_quantity_crate_manifest(&crate_name)
            .map_err(|error| CliError(format!("quantity crate manifest failed: {error}")))?;
        write_generated_file(
            &crate_dir.join(QUANTITY_CRATE_MANIFEST_FILE),
            cargo_toml.as_bytes(),
            QUANTITY_CRATE_MANIFEST_FILE,
        )?;
        write_generated_file(
            &crate_dir.join(QUANTITY_CRATE_LIB_FILE),
            rust_code.as_bytes(),
            QUANTITY_CRATE_LIB_FILE,
        )?;
    }

    if let Some(receipt_path) = args.receipt_out.as_deref() {
        let mut receipt_bytes = serde_json::to_vec_pretty(&receipt).map_err(|error| {
            CliError(format!(
                "quantity codegen receipt serialization failed: {error}"
            ))
        })?;
        receipt_bytes.push(b'\n');
        write_generated_file(receipt_path, &receipt_bytes, "quantity codegen receipt")?;
    }

    if args.json {
        write_json(&receipt, None, "quantity codegen receipt")?;
    } else {
        println!(
            "generated {} quantities (schema={}, spec_blake3={}, rust_blake3={}, lean_blake3={})",
            receipt.quantities.len(),
            receipt.schema,
            receipt.spec_blake3.as_str(),
            receipt.rust_blake3.as_str(),
            receipt.lean_blake3.as_str()
        );
    }

    Ok(EXIT_SUCCESS)
}

fn derive_crate_name_from_dir(dir: &Path) -> String {
    let Some(raw) = dir.file_name().and_then(|name| name.to_str()) else {
        return DEFAULT_QUANTITY_CRATE_NAME.to_string();
    };
    let mut sanitized = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            sanitized.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == '_' || ch == '.' || ch == ' ' {
            sanitized.push('-');
        }
    }
    let trimmed = sanitized.trim_matches(['-', '_']);
    if trimmed.is_empty() || !trimmed.as_bytes()[0].is_ascii_lowercase() {
        DEFAULT_QUANTITY_CRATE_NAME.to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}
