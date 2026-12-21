#![forbid(unsafe_code)]
#![allow(
    unexpected_cfgs,
    reason = "The pinned Dylint driver injects cfg(dylint_lib = \"octet\") only during Octet checks."
)]
#![cfg_attr(dylint_lib = "octet", feature(register_tool))]
#![cfg_attr(dylint_lib = "octet", register_tool(tigerstyle))]
#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::ambient_env,
        tigerstyle::assertion_density,
        tigerstyle::non_trait_imports,
        reason = "Integration test invokes kamacite-validate, rustc, and lean on generated quantity crates."
    )
)]

use kamacite_core::{
    Blake3Hex, QUANTITY_CODEGEN_SCHEMA_VERSION, QUANTITY_CRATE_LIB_FILE,
    QUANTITY_CRATE_MANIFEST_FILE, QuantityCharacter, QuantityCodegenReceipt,
    audit_lean_proof_source,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_DIRECTORY_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn create(label: &str) -> Result<Self, std::io::Error> {
        let sequence = TEST_DIRECTORY_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kamacite-quantities-{label}-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path)?;
        Ok(Self { path })
    }

    fn write(&self, name: &str, contents: &[u8]) -> Result<PathBuf, std::io::Error> {
        let path = self.path.join(name);
        fs::write(&path, contents)?;
        Ok(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_cli(cwd: &Path, arguments: &[&str]) -> Result<Output, std::io::Error> {
    Command::new(env!("CARGO_BIN_EXE_kamacite-validate"))
        .current_dir(cwd)
        .args(arguments)
        .output()
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn resolve_lean_binary() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HOME") {
        let elan_lean = PathBuf::from(home).join(".elan/bin/lean");
        if elan_lean.is_file() {
            return Some(elan_lean);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("lean");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn generate_quantities_emits_no_std_crate_enforces_compile_time_algebra_and_proves_with_lean()
-> Result<(), Box<dyn std::error::Error>> {
    const SPEC_JSON: &str = r#"{
  "schema": "kamacite.quantity-spec.v1",
  "quantities": [
    {
      "type_name": "TimeoutMs",
      "meaning": "rpc_timeout",
      "dimension": "time",
      "unit": "ms",
      "character": "absolute",
      "non_negative": true,
      "min": 1,
      "max": 300000,
      "field_stems": ["timeout_ms", "rpc_timeout_ms"],
      "conversions": [
        { "target_type": "TimeoutSec", "target_unit": "s", "scale_num": 1, "scale_den": 1000 }
      ]
    },
    {
      "type_name": "TimeoutSec",
      "meaning": "rpc_timeout",
      "dimension": "time",
      "unit": "s",
      "character": "absolute",
      "non_negative": true,
      "min": 0,
      "max": 300,
      "conversions": [
        { "target_type": "TimeoutMs", "target_unit": "ms", "scale_num": 1000, "scale_den": 1 }
      ]
    },
    {
      "type_name": "TimestampMs",
      "meaning": "event_timestamp",
      "dimension": "time",
      "unit": "ms",
      "character": "point",
      "non_negative": true,
      "field_stems": ["timestamp_ms"]
    },
    {
      "type_name": "ClockSkewMs",
      "meaning": "clock_skew",
      "dimension": "time",
      "unit": "ms",
      "character": "difference",
      "non_negative": false,
      "min": -60000,
      "max": 60000,
      "field_stems": ["clock_skew_ms"]
    }
  ]
}
"#;

    let directory = TestDirectory::create("json-e2e")?;
    let spec_path = directory.write("quantities.json", SPEC_JSON.as_bytes())?;
    let rust_out = directory.path.join("out/quantities.rs");
    let ts_out = directory.path.join("out/quantities.ts");
    let lean_out = directory.path.join("out/Quantities.lean");
    let nssa_out = directory.path.join("out/quantities.nssa");
    let receipt_out = directory.path.join("out/receipt.json");
    let crate_dir = directory.path.join("fleet-quantities");

    let output = run_cli(
        &directory.path,
        &[
            "generate-quantities",
            "--input",
            &spec_path.to_string_lossy(),
            "--rust-out",
            &rust_out.to_string_lossy(),
            "--ts-out",
            &ts_out.to_string_lossy(),
            "--lean-out",
            &lean_out.to_string_lossy(),
            "--nssa-out",
            &nssa_out.to_string_lossy(),
            "--receipt-out",
            &receipt_out.to_string_lossy(),
            "--emit-crate",
            &crate_dir.to_string_lossy(),
            "--json",
        ],
    )?;
    assert!(output.status.success(), "{}", output_text(&output));

    let stdout_receipt: QuantityCodegenReceipt = serde_json::from_slice(&output.stdout)?;
    let file_receipt: QuantityCodegenReceipt = serde_json::from_slice(&fs::read(&receipt_out)?)?;
    assert_eq!(stdout_receipt, file_receipt);
    assert_eq!(stdout_receipt.schema, QUANTITY_CODEGEN_SCHEMA_VERSION);
    assert_eq!(stdout_receipt.quantities.len(), 4);

    let rust_bytes = fs::read(&rust_out)?;
    let lean_bytes = fs::read(&lean_out)?;
    let nssa_bytes = fs::read(&nssa_out)?;
    assert_eq!(
        stdout_receipt.rust_blake3,
        Blake3Hex::from_bytes(&rust_bytes)
    );
    assert_eq!(
        stdout_receipt.lean_blake3,
        Blake3Hex::from_bytes(&lean_bytes)
    );
    assert_eq!(
        stdout_receipt.nssa_blake3,
        Some(Blake3Hex::from_bytes(&nssa_bytes))
    );
    let nssa_text = String::from_utf8(nssa_bytes)?;
    assert!(nssa_text.contains("fn timeout_ms_validate(%v: i64) -> i64 {"));
    assert!(nssa_text.contains("fn timeout_ms_checked_add(%a: i64, %b: i64) -> i64 {"));
    assert!(nssa_text.contains("fn timeout_ms_to_s(%v: i64) -> i64 {"));
    assert!(!nssa_text.contains("fn timeout_ms_checked_neg("));
    assert!(!nssa_text.contains("fn timestamp_ms_checked_add("));
    assert!(nssa_text.contains("fn timestamp_ms_checked_sub(%a: i64, %b: i64) -> i64 {"));
    assert!(nssa_text.contains("fn timestamp_ms_checked_add_diff(%p: i64, %delta: i64) -> i64 {"));
    assert!(nssa_text.contains("fn clock_skew_ms_checked_neg(%v: i64) -> i64 {"));

    let crate_manifest = crate_dir.join(QUANTITY_CRATE_MANIFEST_FILE);
    let crate_lib = crate_dir.join(QUANTITY_CRATE_LIB_FILE);
    assert!(crate_manifest.is_file());
    assert!(crate_lib.is_file());
    assert_eq!(fs::read(&crate_lib)?, rust_bytes);
    let manifest_text = fs::read_to_string(&crate_manifest)?;
    assert!(manifest_text.contains("name = \"fleet-quantities\""));

    // Compile the emitted #![no_std] crate with real rustc -D warnings.
    let rlib_path = directory.path.join("libfleet_quantities.rlib");
    let rustc_lib = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "fleet_quantities",
            "-D",
            "warnings",
            "-o",
        ])
        .arg(&rlib_path)
        .arg(&crate_lib)
        .output()?;
    assert!(
        rustc_lib.status.success(),
        "rustc failed on generated #![no_std] quantity crate:\n{}",
        output_text(&rustc_lib)
    );

    // Execute a runtime verification harness against the compiled crate.
    const HARNESS_RS: &str = r#"
use fleet_quantities::{ClockSkewMs, QuantityError, TimeoutMs, TimeoutSec, TimestampMs, TimestampMsDiff};

fn main() {
    assert_eq!(TimeoutMs::try_new(-1), Err(QuantityError::NegativeValue { value: -1 }));
    assert_eq!(TimeoutMs::try_new(0), Err(QuantityError::BelowMin { value: 0, min: 1 }));
    assert_eq!(TimeoutMs::try_new(300_001), Err(QuantityError::AboveMax { value: 300_001, max: 300_000 }));

    let t1 = TimeoutMs::try_new(2500).unwrap();
    let t2 = TimeoutMs::try_new(500).unwrap();
    assert_eq!(t1.checked_add(t2).unwrap().value(), 3000);
    assert_eq!(t1.checked_sub(t2).unwrap().value(), 2000);
    assert_eq!(t2.checked_sub(t1), None);
    assert_eq!(t1.to_s().unwrap(), TimeoutSec::try_new(2).unwrap());
    assert_eq!(TimeoutSec::try_new(3).unwrap().to_ms().unwrap().value(), 3000);

    let p1 = TimestampMs::try_new(10_000).unwrap();
    let p2 = TimestampMs::try_new(4_250).unwrap();
    let delta: TimestampMsDiff = p1.checked_sub(p2).unwrap();
    assert_eq!(delta.value(), 5_750);
    assert_eq!(p2.checked_add_diff(delta).unwrap(), p1);

    let skew = ClockSkewMs::try_new(-120).unwrap();
    assert_eq!(skew.checked_neg().unwrap().value(), 120);
}
"#;
    let harness_path = directory.write("harness.rs", HARNESS_RS.as_bytes())?;
    let harness_bin = directory.path.join("harness");
    let rustc_harness = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args(["--edition", "2024", "--extern"])
        .arg(format!("fleet_quantities={}", rlib_path.display()))
        .arg("-o")
        .arg(&harness_bin)
        .arg(&harness_path)
        .output()?;
    assert!(
        rustc_harness.status.success(),
        "harness compile failed:\n{}",
        output_text(&rustc_harness)
    );
    let harness_run = Command::new(&harness_bin).output()?;
    assert!(
        harness_run.status.success(),
        "harness execution failed:\n{}",
        output_text(&harness_run)
    );

    // Compile-time unrepresentability checks: Point + Point, NonNegative Absolute neg, raw From<i64>.
    for (label, bad_src) in [
        (
            "point_add",
            "use fleet_quantities::TimestampMs; fn f(a: TimestampMs, b: TimestampMs) { let _ = a.checked_add(b); }\n",
        ),
        (
            "abs_neg",
            "use fleet_quantities::TimeoutMs; fn f(a: TimeoutMs) { let _ = a.checked_neg(); }\n",
        ),
        (
            "raw_from",
            "use fleet_quantities::TimeoutMs; fn f() { let _ = TimeoutMs::from(42_i64); }\n",
        ),
    ] {
        let bad_path = directory.write(&format!("bad_{label}.rs"), bad_src.as_bytes())?;
        let bad_out = directory.path.join(format!("bad_{label}.rmeta"));
        let res = Command::new("rustc")
            .env("RUSTC_WRAPPER", "")
            .args([
                "--edition",
                "2024",
                "--crate-type",
                "lib",
                "--emit=metadata",
                "--extern",
            ])
            .arg(format!("fleet_quantities={}", rlib_path.display()))
            .arg("-o")
            .arg(&bad_out)
            .arg(&bad_path)
            .output()?;
        assert!(
            !res.status.success(),
            "expected `{label}` to fail compilation, but rustc succeeded"
        );
    }

    // Verify TypeScript output.
    let ts_text = fs::read_to_string(&ts_out)?;
    assert!(ts_text.contains(
        "export type TimeoutMs = number & { readonly __brand: \"TimeoutMs\"; readonly __dimension: \"time\"; readonly __unit: \"ms\" };"
    ));
    assert!(ts_text.contains("export function parseTimeoutMs(value: number): TimeoutMs"));

    // Verify Lean 4.37.1 proof module (0 sorry, 0 custom axiom) + real Lean check if present.
    let lean_text = String::from_utf8(lean_bytes)?;
    let lean_audit = audit_lean_proof_source(&lean_text);
    assert_eq!(lean_audit.sorry_count, 0);
    assert_eq!(lean_audit.custom_axiom_count, 0);
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_check = Command::new(&lean_bin).arg(&lean_out).output()?;
        assert!(
            lean_check.status.success(),
            "real lean ({}) failed on generated Quantities.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_check)
        );
    }

    Ok(())
}

#[test]
fn generate_quantities_handles_real_nickel_conversion_fixture_end_to_end()
-> Result<(), Box<dyn std::error::Error>> {
    const DECLARED_CONVERSION_NCL: &str = r#"# r[verify quantity.contracts.conversion.declared]
let Contracts = import "../../contracts/quantity.ncl" in
let Source = {
  specification = {
    meaning = "request timeout",
    dimension = "time",
    unit = "second",
    character = "difference",
  },
  value = 2,
  non_negative = true,
}
in
let Target = {
  specification = Source.specification & { unit | force = "millisecond" },
  value = 2000,
  non_negative = true,
}
in
{
  source = Source,
  target = Target,
  declared = true,
  target_unit = "millisecond",
} | Contracts.Conversion
"#;

    let directory = TestDirectory::create("nickel-e2e")?;
    let ncl_path = directory.write(
        "declared-conversion.ncl",
        DECLARED_CONVERSION_NCL.as_bytes(),
    )?;
    let crate_dir = directory.path.join("timeout-quantities");
    let lean_out = directory.path.join("TimeoutQuantities.lean");

    let output = run_cli(
        &directory.path,
        &[
            "generate-quantities",
            "--input",
            &ncl_path.to_string_lossy(),
            "--emit-crate",
            &crate_dir.to_string_lossy(),
            "--lean-out",
            &lean_out.to_string_lossy(),
            "--json",
        ],
    )?;
    assert!(output.status.success(), "{}", output_text(&output));

    let receipt: QuantityCodegenReceipt = serde_json::from_slice(&output.stdout)?;
    assert_eq!(receipt.schema, QUANTITY_CODEGEN_SCHEMA_VERSION);
    assert_eq!(receipt.quantities.len(), 2);
    assert!(
        receipt
            .quantities
            .iter()
            .all(|q| q.character == QuantityCharacter::Difference && q.non_negative)
    );

    let rmeta_path = directory.path.join("libtimeout_quantities.rmeta");
    let rustc_out = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit=metadata",
            "-D",
            "warnings",
            "-o",
        ])
        .arg(&rmeta_path)
        .arg(crate_dir.join(QUANTITY_CRATE_LIB_FILE))
        .output()?;
    assert!(
        rustc_out.status.success(),
        "rustc failed on Nickel-generated crate:\n{}",
        output_text(&rustc_out)
    );

    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_check = Command::new(&lean_bin).arg(&lean_out).output()?;
        assert!(
            lean_check.status.success(),
            "real lean failed on Nickel-generated Lean proof:\n{}",
            output_text(&lean_check)
        );
    }

    Ok(())
}

#[test]
fn generate_quantities_fails_closed_on_invalid_input() -> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("fail-closed")?;
    let bad_path = directory.write("bare.ncl", b"42\n")?;
    let crate_dir = directory.path.join("should-not-exist");

    let output = run_cli(
        &directory.path,
        &[
            "generate-quantities",
            "--input",
            &bad_path.to_string_lossy(),
            "--emit-crate",
            &crate_dir.to_string_lossy(),
        ],
    )?;
    assert!(!output.status.success());
    assert!(!crate_dir.exists());
    Ok(())
}
