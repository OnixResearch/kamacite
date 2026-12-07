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
        reason = "This bounded integration suite validates Vein commands through exit status and exact receipts."
    )
)]

use kamacite_core::{
    IdentityDomain, VEIN_AUDIT_SCHEMA_VERSION, VEIN_BOUNDARY_ROLE, VeinAuditInput,
    VeinExtractionArtifact, VeinSeamFinding, VeinSourceEnvelope, compute_identity,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const INLINE_SOURCE: &str = "{ name = \"svc\", port = 8080, tags = [\"a\", \"b\"] }\n";
const SHARED_SOURCE: &str = "{ port = 8080, tags = [\"a\", \"b\"] }\n";
const IMPORTING_SOURCE: &str = "let shared = import \"./shared.ncl\" in\n{ name = \"svc\", port = shared.port, tags = shared.tags }\n";
const CHANGED_SOURCE: &str = "{ name = \"svc\", port = 9090, tags = [\"a\", \"b\"] }\n";
const JACCARD_INVALID: u32 = 1001;

static TEST_DIRECTORY_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn create(label: &str) -> Result<Self, std::io::Error> {
        let sequence = TEST_DIRECTORY_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kamacite-vein-{label}-{}-{sequence}",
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

fn run(cwd: &Path, arguments: &[&str]) -> Result<Output, std::io::Error> {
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

fn envelope(path: &str, bytes: &[u8]) -> Result<VeinSourceEnvelope, std::num::TryFromIntError> {
    VeinSourceEnvelope::from_bytes(path, "rust", bytes)
}

fn audit_input() -> Result<VeinAuditInput, std::num::TryFromIntError> {
    let a = envelope("src/a.rs", b"fn a() -> u32 { 3 }\n")?;
    let b = envelope("src/b.rs", b"fn b() -> u32 { 3 }\n")?;
    let shared = envelope("src/shared.rs", b"pub fn three() -> u32 { 3 }\n")?;
    Ok(VeinAuditInput {
        schema_version: VEIN_AUDIT_SCHEMA_VERSION.to_string(),
        profile_id: "vein-default".to_string(),
        vein_version: "vein 0.1.0".to_string(),
        verification_role: VEIN_BOUNDARY_ROLE.to_string(),
        source_envelopes: vec![a.clone(), b.clone()],
        findings: vec![VeinSeamFinding {
            rule_id: "near-clone".to_string(),
            language: "rust".to_string(),
            kind: "function".to_string(),
            left_path: "src/a.rs".to_string(),
            left_symbol: "a".to_string(),
            left_start_line: 1,
            right_path: "src/b.rs".to_string(),
            right_symbol: "b".to_string(),
            right_start_line: 1,
            jaccard_millis: 900,
        }],
        extractions: vec![VeinExtractionArtifact {
            action_id: "extract-three".to_string(),
            kind: "extract-function".to_string(),
            before_envelopes: vec![a.clone(), b.clone()],
            after_envelopes: vec![a, b, shared],
            verify_command: Some("cargo test --workspace".to_string()),
            verified: true,
        }],
        non_claims: vec!["syntax-shape similarity only".to_string()],
    })
}

#[test]
fn validate_vein_audit_accepts_valid_input_and_rejects_invalid_jaccard()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("audit")?;
    let mut input = audit_input()?;
    let valid_path = directory.write("valid.json", serde_json::to_string(&input)?.as_bytes())?;
    let receipt_path = directory.path.join("receipt.json");
    let valid = run(
        &directory.path,
        &[
            "validate-vein-audit",
            "--input",
            &valid_path.to_string_lossy(),
            "--output",
            &receipt_path.to_string_lossy(),
        ],
    )?;
    assert!(valid.status.success(), "{}", output_text(&valid));
    let report: serde_json::Value = serde_json::from_slice(&fs::read(&receipt_path)?)?;
    assert_eq!(report["passed"], true);
    let preserves_bytes: Vec<u8> =
        serde_json::from_value(report["validation"]["preserves_bytes"].clone())?;
    let receipt_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    assert_eq!(
        report["validation"]["receipt_identity"]["hex"],
        receipt_identity.hex.as_str()
    );
    assert_eq!(
        report["validation"]["valence_projection"]["audit_receipt_identity"]["hex"],
        receipt_identity.hex.as_str()
    );

    input.findings[0].jaccard_millis = JACCARD_INVALID;
    let invalid_path =
        directory.write("invalid.json", serde_json::to_string(&input)?.as_bytes())?;
    let invalid = run(
        &directory.path,
        &[
            "validate-vein-audit",
            "--input",
            &invalid_path.to_string_lossy(),
        ],
    )?;
    assert!(!invalid.status.success(), "{}", output_text(&invalid));
    let report: serde_json::Value = serde_json::from_slice(&invalid.stdout)?;
    assert_eq!(report["passed"], false);
    assert!(report["validation"].is_null());
    assert!(
        report["diagnostics"]
            .as_array()
            .is_some_and(|diagnostics| !diagnostics.is_empty())
    );
    Ok(())
}

#[test]
fn verify_nickel_equivalence_accepts_imported_refactor_and_rejects_changed_value()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("nickel")?;
    directory.write("inline.ncl", INLINE_SOURCE.as_bytes())?;
    directory.write("shared.ncl", SHARED_SOURCE.as_bytes())?;
    directory.write("importing.ncl", IMPORTING_SOURCE.as_bytes())?;
    directory.write("changed.ncl", CHANGED_SOURCE.as_bytes())?;
    let receipt_path = directory.path.join("receipt.json");

    let equivalent = run(
        &directory.path,
        &[
            "verify-nickel-equivalence",
            "--before",
            "inline.ncl",
            "--after",
            "importing.ncl",
            "--output",
            &receipt_path.to_string_lossy(),
        ],
    )?;
    assert!(equivalent.status.success(), "{}", output_text(&equivalent));
    let receipt: serde_json::Value = serde_json::from_slice(&fs::read(&receipt_path)?)?;
    assert_eq!(receipt["equivalent"], true);
    assert_ne!(
        receipt["before_source_identity"],
        receipt["after_source_identity"]
    );
    assert_eq!(
        receipt["before_value_identity"],
        receipt["after_value_identity"]
    );
    assert_eq!(
        receipt["before_source_identity"]["hex"],
        compute_identity(IdentityDomain::Source, INLINE_SOURCE.as_bytes())
            .hex
            .as_str()
    );

    let divergent = run(
        &directory.path,
        &[
            "verify-nickel-equivalence",
            "--before",
            "inline.ncl",
            "--after",
            "changed.ncl",
        ],
    )?;
    assert!(!divergent.status.success(), "{}", output_text(&divergent));
    let receipt: serde_json::Value = serde_json::from_slice(&divergent.stdout)?;
    assert_eq!(receipt["equivalent"], false);
    assert_ne!(
        receipt["before_value_identity"],
        receipt["after_value_identity"]
    );
    Ok(())
}
