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
    Blake3Hex, CANONICAL_FLEET_DOMAIN_TYPES, DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION,
    DOMAIN_TYPES_CRATE_LEAN_FILE, DOMAIN_TYPES_CRATE_LIB_FILE, DOMAIN_TYPES_CRATE_MANIFEST_FILE,
    DOMAIN_TYPES_CRATE_TS_FILE, DOMAIN_TYPES_LEAN_FILE, DOMAIN_TYPES_RUST_FILE,
    DOMAIN_TYPES_TS_FILE, IdentityDomain, VEIN_AUDIT_SCHEMA_VERSION, VEIN_BOUNDARY_ROLE,
    VEIN_LEAN_LANGUAGE, VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION, VEIN_PROOF_CERT_JSON_PROJECTION,
    VEIN_PROOF_CERT_SCHEMA_VERSION, VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION, VeinAuditInput,
    VeinExtractionArtifact, VeinProofCertInput, VeinSeamFinding, VeinSourceEnvelope,
    audit_lean_proof_source, compute_identity, default_vein_proof_cert_non_claims,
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

const VALID_EQUIV_CERTS_LEAN: &str = "\
-- Generated by vein Wave 22/23: 0 sorry, 0 axiom\n\
def canonicalHexLen (n : Nat) : Bool := n == 64\n\
theorem equiv_digest_core (n : Nat) : canonicalHexLen n = (n == 64) := by\n\
  rfl\n\
";

const SORRY_EQUIV_CERTS_LEAN: &str = "\
theorem equiv_digest_core (n : Nat) : n = n := by\n\
  sorry\n\
";

const AXIOM_EQUIV_CERTS_LEAN: &str = "\
axiom forged_equiv : ∀ n : Nat, n = n + 1\n\
theorem equiv_digest_core (n : Nat) : n = n + 1 := forged_equiv n\n\
";

const DRIFT_WITNESS_SAMPLE: &str =
    "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC";

const LEAN_VERSION_SAMPLE: &str = "Lean (version 4.16.0, x86_64-unknown-linux-gnu)";

const WAVE22_SUMMARY_JSON: &str = r#"{
  "mode": "consolidate-algo-equiv",
  "shared_crate_name": "digest-core",
  "consolidated_classes": 2,
  "lean_verified_members": 4,
  "rewritten_functions": 6,
  "inlined_wrappers": 2,
  "adopted_drift_functions": 1,
  "emitted_witness_tests": 1,
  "drift_findings": [
    {
      "canonical_algo_hash": "abc",
      "full_input_witness": "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"
    }
  ],
  "rust_nickel_verified": 3,
  "rust_nickel_drifted": 0
}"#;

#[test]
fn validate_vein_proof_cert_accepts_valid_bundle_and_is_deterministic()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("proof-cert-ok")?;
    let cert_path = directory.write("EquivCerts.lean", VALID_EQUIV_CERTS_LEAN.as_bytes())?;
    let summary_path = directory.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;
    let out_first = directory.path.join("receipt-1.json");
    let out_second = directory.path.join("receipt-2.json");
    let preserves_first = directory.path.join("receipt-1.preserves");
    let preserves_second = directory.path.join("receipt-2.preserves");

    let run_first = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--out",
            &out_first.to_string_lossy(),
            "--preserves-out",
            &preserves_first.to_string_lossy(),
        ],
    )?;
    assert!(run_first.status.success(), "{}", output_text(&run_first));

    let run_second = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--out",
            &out_second.to_string_lossy(),
            "--preserves-out",
            &preserves_second.to_string_lossy(),
        ],
    )?;
    assert!(run_second.status.success(), "{}", output_text(&run_second));

    let first_json_bytes = fs::read(&out_first)?;
    let second_json_bytes = fs::read(&out_second)?;
    assert_eq!(first_json_bytes, second_json_bytes);

    let first_preserves = fs::read(&preserves_first)?;
    let second_preserves = fs::read(&preserves_second)?;
    assert_eq!(first_preserves, second_preserves);

    let report: serde_json::Value = serde_json::from_slice(&first_json_bytes)?;
    assert_eq!(report["passed"], true);
    assert_eq!(
        report["receipt"]["schema_version"],
        VEIN_PROOF_CERT_SCHEMA_VERSION
    );
    assert_eq!(
        report["json_projection"]["compatibility_projection"],
        VEIN_PROOF_CERT_JSON_PROJECTION
    );
    assert_eq!(
        report["receipt"]["valence_projection"]["schema_version"],
        VEIN_PROOF_CERT_VALENCE_SCHEMA_VERSION
    );
    assert_eq!(
        report["receipt"]["valence_projection"]["verification_role"],
        VEIN_BOUNDARY_ROLE
    );
    let receipt_identity = compute_identity(IdentityDomain::Receipt, &first_preserves);
    assert_eq!(
        report["receipt"]["receipt_identity"]["hex"],
        receipt_identity.hex.as_str()
    );
    assert_eq!(
        report["receipt"]["valence_projection"]["receipt_identity"]["hex"],
        receipt_identity.hex.as_str()
    );
    assert_eq!(
        report["receipt"]["drift_witness_digests"][0],
        Blake3Hex::from_bytes(DRIFT_WITNESS_SAMPLE.as_bytes()).as_str()
    );
    assert_eq!(report["receipt"]["consolidated_classes"], 2);
    assert_eq!(report["receipt"]["lean_verified_members"], 4);
    assert_eq!(report["receipt"]["rewritten_functions"], 6);
    assert_eq!(report["receipt"]["inlined_wrappers"], 2);
    assert_eq!(report["receipt"]["adopted_drift_functions"], 1);
    assert_eq!(report["receipt"]["emitted_witness_tests"], 1);
    assert_eq!(report["receipt"]["rust_nickel_verified"], 3);
    assert_eq!(report["receipt"]["rust_nickel_drifted"], 0);
    Ok(())
}

#[test]
fn validate_vein_proof_cert_rejects_sorry_custom_axiom_and_overclaims()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("proof-cert-neg")?;
    let summary_path = directory.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;

    let sorry_path = directory.write("SorryCerts.lean", SORRY_EQUIV_CERTS_LEAN.as_bytes())?;
    let missing_preserves = directory.path.join("must-not-exist.preserves");
    let sorry_out = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &sorry_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--preserves-out",
            &missing_preserves.to_string_lossy(),
        ],
    )?;
    assert!(!sorry_out.status.success(), "{}", output_text(&sorry_out));
    assert!(!missing_preserves.exists());
    let sorry_report: serde_json::Value = serde_json::from_slice(&sorry_out.stdout)?;
    assert_eq!(sorry_report["passed"], false);
    assert!(sorry_report["receipt"].is_null());
    assert!(sorry_report["diagnostics"].as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item["field"] == "vein.proof_cert.soundness.sorry_count")
    }));

    let axiom_path = directory.write("AxiomCerts.lean", AXIOM_EQUIV_CERTS_LEAN.as_bytes())?;
    let axiom_out = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &axiom_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
        ],
    )?;
    assert!(!axiom_out.status.success(), "{}", output_text(&axiom_out));
    let axiom_report: serde_json::Value = serde_json::from_slice(&axiom_out.stdout)?;
    assert_eq!(axiom_report["passed"], false);
    assert!(axiom_report["diagnostics"].as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item["field"] == "vein.proof_cert.soundness.custom_axiom_count")
    }));

    let overclaim_input = VeinProofCertInput {
        schema_version: VEIN_PROOF_CERT_SCHEMA_VERSION.to_string(),
        shared_crate_name: "digest-core".to_string(),
        cert_envelope: VeinSourceEnvelope::from_bytes(
            "crates/digest-core/proofs/EquivCerts.lean",
            VEIN_LEAN_LANGUAGE,
            VALID_EQUIV_CERTS_LEAN.as_bytes(),
        )?,
        cert_source: Some(VALID_EQUIV_CERTS_LEAN.to_string()),
        lean_version: LEAN_VERSION_SAMPLE.to_string(),
        sorry_count: 0,
        custom_axiom_count: 0,
        consolidated_classes: 1,
        lean_verified_members: 2,
        rewritten_functions: 2,
        inlined_wrappers: 0,
        adopted_drift_functions: 0,
        emitted_witness_tests: 0,
        drift_witness_digests: Vec::new(),
        rust_nickel_verified: None,
        rust_nickel_drifted: None,
        compiler_lab_audit: None,
        non_claims: default_vein_proof_cert_non_claims(),
        semantic_claims: vec!["proves verifier soundness".to_string()],
    };
    let overclaim_path = directory.write(
        "overclaim-input.json",
        serde_json::to_string(&overclaim_input)?.as_bytes(),
    )?;
    let overclaim_out = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--input",
            &overclaim_path.to_string_lossy(),
        ],
    )?;
    assert!(
        !overclaim_out.status.success(),
        "{}",
        output_text(&overclaim_out)
    );
    let overclaim_report: serde_json::Value = serde_json::from_slice(&overclaim_out.stdout)?;
    assert_eq!(overclaim_report["passed"], false);
    assert!(
        overclaim_report["diagnostics"]
            .as_array()
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["code"] == "semantic-overclaim")
            })
    );
    Ok(())
}

#[test]
fn validate_vein_proof_cert_logical_path_is_worktree_independent_and_backwards_compatible()
-> Result<(), Box<dyn std::error::Error>> {
    const LOGICAL_CERT_PATH: &str = "crates/crunch-digest-core/proofs/EquivCerts.lean";

    let worktree_a = TestDirectory::create("proof-cert-logical-a")?;
    let worktree_b = TestDirectory::create("proof-cert-logical-b")?;
    let cert_a = worktree_a.write("EquivCerts.lean", VALID_EQUIV_CERTS_LEAN.as_bytes())?;
    let cert_b = worktree_b.write("EquivCerts.lean", VALID_EQUIV_CERTS_LEAN.as_bytes())?;
    let summary_a = worktree_a.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;
    let summary_b = worktree_b.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;
    assert_ne!(cert_a, cert_b);

    let out_a = worktree_a.path.join("receipt.json");
    let out_b = worktree_b.path.join("receipt.json");
    let preserves_a = worktree_a.path.join("receipt.preserves");
    let preserves_b = worktree_b.path.join("receipt.preserves");

    let run_a = run(
        &worktree_a.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_a.to_string_lossy(),
            "--cert-logical-path",
            LOGICAL_CERT_PATH,
            "--summary",
            &summary_a.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--out",
            &out_a.to_string_lossy(),
            "--preserves-out",
            &preserves_a.to_string_lossy(),
        ],
    )?;
    assert!(run_a.status.success(), "{}", output_text(&run_a));

    let run_b = run(
        &worktree_b.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_b.to_string_lossy(),
            "--cert-logical-path",
            LOGICAL_CERT_PATH,
            "--summary",
            &summary_b.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--out",
            &out_b.to_string_lossy(),
            "--preserves-out",
            &preserves_b.to_string_lossy(),
        ],
    )?;
    assert!(run_b.status.success(), "{}", output_text(&run_b));

    let json_a = fs::read(&out_a)?;
    let json_b = fs::read(&out_b)?;
    assert_eq!(json_a, json_b);
    assert_eq!(fs::read(&preserves_a)?, fs::read(&preserves_b)?);

    let report_a: serde_json::Value = serde_json::from_slice(&json_a)?;
    let report_b: serde_json::Value = serde_json::from_slice(&json_b)?;
    assert_eq!(report_a["passed"], true);
    assert_eq!(
        report_a["receipt"]["cert_envelope"]["path"],
        LOGICAL_CERT_PATH
    );
    assert_eq!(
        report_a["json_projection"]["cert_envelope"]["path"],
        LOGICAL_CERT_PATH
    );
    assert_eq!(
        report_a["receipt"]["receipt_identity"],
        report_b["receipt"]["receipt_identity"]
    );
    assert_eq!(
        report_a["receipt"]["valence_projection_identity"],
        report_b["receipt"]["valence_projection_identity"]
    );

    // Backwards compatibility: omitting --cert-logical-path falls back to --cert.
    let legacy_a = run(
        &worktree_a.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_a.to_string_lossy(),
            "--summary",
            &summary_a.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
        ],
    )?;
    assert!(legacy_a.status.success(), "{}", output_text(&legacy_a));
    let legacy_b = run(
        &worktree_b.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_b.to_string_lossy(),
            "--summary",
            &summary_b.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
        ],
    )?;
    assert!(legacy_b.status.success(), "{}", output_text(&legacy_b));

    let legacy_report_a: serde_json::Value = serde_json::from_slice(&legacy_a.stdout)?;
    let legacy_report_b: serde_json::Value = serde_json::from_slice(&legacy_b.stdout)?;
    assert_eq!(
        legacy_report_a["receipt"]["cert_envelope"]["path"],
        cert_a.to_string_lossy().as_ref()
    );
    assert_eq!(
        legacy_report_b["receipt"]["cert_envelope"]["path"],
        cert_b.to_string_lossy().as_ref()
    );
    assert_ne!(
        legacy_report_a["receipt"]["receipt_identity"],
        legacy_report_b["receipt"]["receipt_identity"]
    );
    Ok(())
}

#[test]
fn validate_vein_proof_cert_rejects_empty_and_traversal_logical_paths()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("proof-cert-logical-neg")?;
    let cert_path = directory.write("EquivCerts.lean", VALID_EQUIV_CERTS_LEAN.as_bytes())?;
    let summary_path = directory.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;
    let forbidden_out = directory.path.join("must-not-exist.json");
    let forbidden_preserves = directory.path.join("must-not-exist.preserves");

    for invalid_logical_path in [
        "",
        "   ",
        "..",
        "../EquivCerts.lean",
        "crates/../EquivCerts.lean",
        "crates/crunch-digest-core/..",
        "crates\\..\\EquivCerts.lean",
    ] {
        let output = run(
            &directory.path,
            &[
                "validate-vein-proof-cert",
                "--cert",
                &cert_path.to_string_lossy(),
                "--cert-logical-path",
                invalid_logical_path,
                "--summary",
                &summary_path.to_string_lossy(),
                "--lean-version",
                LEAN_VERSION_SAMPLE,
                "--out",
                &forbidden_out.to_string_lossy(),
                "--preserves-out",
                &forbidden_preserves.to_string_lossy(),
            ],
        )?;
        assert!(
            !output.status.success(),
            "expected failure for --cert-logical-path {invalid_logical_path:?}, got: {}",
            output_text(&output)
        );
        assert!(!forbidden_out.exists());
        assert!(!forbidden_preserves.exists());
    }
    Ok(())
}

#[test]
fn validate_vein_proof_cert_chains_compiler_lab_audit_and_rejects_mismatch()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("proof-cert-clab")?;
    let cert_path = directory.write("EquivCerts.lean", VALID_EQUIV_CERTS_LEAN.as_bytes())?;
    let summary_path = directory.write("vein-consolidate.json", WAVE22_SUMMARY_JSON.as_bytes())?;
    let cert_blake3 = Blake3Hex::from_bytes(VALID_EQUIV_CERTS_LEAN.as_bytes());

    let audit_json = serde_json::json!({
        "schema": 1,
        "kind": "compiler-lab-vein-equiv-report",
        "passed": true,
        "axiom_audit_passed": true,
        "cert_path": "EquivCerts.lean",
        "cert_blake3": cert_blake3.as_str(),
        "lean_version": LEAN_VERSION_SAMPLE,
        "theorem_count": 1,
        "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
        "kani_status": "skipped"
    });
    let audit_bytes = serde_json::to_vec_pretty(&audit_json)?;
    let expected_audit_blake3 = Blake3Hex::from_bytes(&audit_bytes);
    let audit_path = directory.write("compiler-lab-audit.json", &audit_bytes)?;

    let baseline_out = directory.path.join("baseline.json");
    let baseline = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--out",
            &baseline_out.to_string_lossy(),
        ],
    )?;
    assert!(baseline.status.success(), "{}", output_text(&baseline));
    let baseline_report: serde_json::Value = serde_json::from_slice(&fs::read(&baseline_out)?)?;
    assert!(
        baseline_report["receipt"]
            .get("compiler_lab_audit")
            .is_none()
    );

    let chained_out = directory.path.join("chained.json");
    let chained_preserves = directory.path.join("chained.preserves");
    let chained = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--compiler-lab-audit",
            &audit_path.to_string_lossy(),
            "--out",
            &chained_out.to_string_lossy(),
            "--preserves-out",
            &chained_preserves.to_string_lossy(),
        ],
    )?;
    assert!(chained.status.success(), "{}", output_text(&chained));
    let chained_report: serde_json::Value = serde_json::from_slice(&fs::read(&chained_out)?)?;
    assert_eq!(chained_report["passed"], true);
    let preserves_bytes = fs::read(&chained_preserves)?;
    let receipt_identity = compute_identity(IdentityDomain::Receipt, &preserves_bytes);
    assert_eq!(
        chained_report["receipt"]["receipt_identity"]["hex"],
        receipt_identity.hex.as_str()
    );
    assert_ne!(
        chained_report["receipt"]["receipt_identity"],
        baseline_report["receipt"]["receipt_identity"]
    );
    for section in ["receipt", "json_projection"] {
        let audit_node = &chained_report[section]["compiler_lab_audit"];
        assert_eq!(audit_node["audit_blake3"], expected_audit_blake3.as_str());
        assert_eq!(audit_node["cert_blake3"], cert_blake3.as_str());
        assert_eq!(audit_node["lean_version"], LEAN_VERSION_SAMPLE);
        assert_eq!(audit_node["theorem_count"], 1);
        assert_eq!(
            audit_node["allowed_axioms"],
            serde_json::json!(["propext", "Classical.choice", "Quot.sound"])
        );
        assert_eq!(audit_node["kani_status"], "skipped");
    }

    // Negative: mismatched cert_blake3 must fail closed and not write preserves.
    let bad_cert_hash = Blake3Hex::from_bytes(b"tampered EquivCerts.lean bytes");
    let mismatch_audit = serde_json::json!({
        "passed": true,
        "axiom_audit_passed": true,
        "cert_blake3": bad_cert_hash.as_str(),
        "lean_version": LEAN_VERSION_SAMPLE,
        "theorem_count": 1,
        "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
        "kani_status": "skipped"
    });
    let mismatch_path = directory.write(
        "mismatch-audit.json",
        &serde_json::to_vec_pretty(&mismatch_audit)?,
    )?;
    let forbidden_preserves = directory.path.join("mismatch.preserves");
    let mismatch_run = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--compiler-lab-audit",
            &mismatch_path.to_string_lossy(),
            "--preserves-out",
            &forbidden_preserves.to_string_lossy(),
        ],
    )?;
    assert!(
        !mismatch_run.status.success(),
        "{}",
        output_text(&mismatch_run)
    );
    assert!(!forbidden_preserves.exists());
    let mismatch_report: serde_json::Value = serde_json::from_slice(&mismatch_run.stdout)?;
    assert_eq!(mismatch_report["passed"], false);
    assert!(
        mismatch_report["diagnostics"]
            .as_array()
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["field"] == "vein.proof_cert.compiler_lab_audit.cert_blake3")
            })
    );

    // Negative: failed axiom audit must fail closed.
    let failed_audit = serde_json::json!({
        "passed": false,
        "axiom_audit_passed": false,
        "cert_blake3": cert_blake3.as_str(),
        "lean_version": LEAN_VERSION_SAMPLE,
        "theorem_count": 1,
        "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
        "kani_status": "skipped"
    });
    let failed_path = directory.write(
        "failed-audit.json",
        &serde_json::to_vec_pretty(&failed_audit)?,
    )?;
    let failed_run = run(
        &directory.path,
        &[
            "validate-vein-proof-cert",
            "--cert",
            &cert_path.to_string_lossy(),
            "--summary",
            &summary_path.to_string_lossy(),
            "--lean-version",
            LEAN_VERSION_SAMPLE,
            "--compiler-lab-audit",
            &failed_path.to_string_lossy(),
        ],
    )?;
    assert!(!failed_run.status.success(), "{}", output_text(&failed_run));
    let failed_report: serde_json::Value = serde_json::from_slice(&failed_run.stdout)?;
    assert_eq!(failed_report["passed"], false);
    assert!(
        failed_report["diagnostics"]
            .as_array()
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item["field"] == "vein.proof_cert.compiler_lab_audit.axiom_audit_passed"
                })
            })
    );
    Ok(())
}

#[test]
fn export_nickel_contracts_resolves_imports_merges_and_let_bound_regexes()
-> Result<(), Box<dyn std::error::Error>> {
    const SHARED_PATTERNS: &str = "\
let sha_re = \"^[0-9a-f]{64}$\" in\n\
{\n\
  Sha256Hex = { pattern = sha_re, byte_len = 32 },\n\
}\n";
    const MAIN_CONTRACTS: &str = "\
let shared = import \"./shared_patterns.ncl\" in\n\
let slug_re = \"^[a-z0-9-]+$\" in\n\
{\n\
  Slug = { regex = slug_re },\n\
} & shared\n";
    const SECOND_CONTRACTS: &str = "{ port = 8080 }\n";
    const BROKEN_CONTRACTS: &str = "let x = unknown_symbol in { a = x }\n";

    let directory = TestDirectory::create("nickel-contracts")?;
    directory.write("shared_patterns.ncl", SHARED_PATTERNS.as_bytes())?;
    directory.write("main.ncl", MAIN_CONTRACTS.as_bytes())?;
    directory.write("second.ncl", SECOND_CONTRACTS.as_bytes())?;
    directory.write("broken.ncl", BROKEN_CONTRACTS.as_bytes())?;

    let out_a = directory.path.join("manifest-a.json");
    let out_b = directory.path.join("manifest-b.json");
    let preserves_a = directory.path.join("manifest-a.preserves");
    let preserves_b = directory.path.join("manifest-b.preserves");

    let run_a = run(
        &directory.path,
        &[
            "export-nickel-contracts",
            "--file",
            "main.ncl",
            "--file",
            "second.ncl",
            "--out",
            &out_a.to_string_lossy(),
            "--preserves-out",
            &preserves_a.to_string_lossy(),
        ],
    )?;
    assert!(run_a.status.success(), "{}", output_text(&run_a));

    // Reversed --file order must yield byte-identical JSON and Preserves output.
    let run_b = run(
        &directory.path,
        &[
            "export-nickel-contracts",
            "--file",
            "second.ncl",
            "--file",
            "main.ncl",
            "--out",
            &out_b.to_string_lossy(),
            "--preserves-out",
            &preserves_b.to_string_lossy(),
        ],
    )?;
    assert!(run_b.status.success(), "{}", output_text(&run_b));

    let json_a = fs::read(&out_a)?;
    let json_b = fs::read(&out_b)?;
    assert_eq!(json_a, json_b);
    let preserves_bytes = fs::read(&preserves_a)?;
    assert_eq!(preserves_bytes, fs::read(&preserves_b)?);

    let manifest: serde_json::Value = serde_json::from_slice(&json_a)?;
    assert_eq!(
        manifest["schema_version"],
        VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION
    );
    assert_eq!(manifest["passed"], true);
    assert_eq!(
        manifest["manifest_identity"]["hex"],
        compute_identity(IdentityDomain::Receipt, &preserves_bytes)
            .hex
            .as_str()
    );
    let main_entry = &manifest["files"][0];
    assert_eq!(main_entry["source_envelope"]["path"], "main.ncl");
    assert_eq!(
        main_entry["source_envelope"]["source_identity"]["hex"],
        compute_identity(IdentityDomain::Source, MAIN_CONTRACTS.as_bytes())
            .hex
            .as_str()
    );
    assert_eq!(
        main_entry["evaluated_value"]["Sha256Hex"]["pattern"],
        "^[0-9a-f]{64}$"
    );
    assert_eq!(
        main_entry["evaluated_value"]["Slug"]["regex"],
        "^[a-z0-9-]+$"
    );
    let bindings = main_entry["bindings"]
        .as_array()
        .ok_or("expected bindings array")?;
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0]["name"], "Sha256Hex");
    assert_eq!(
        bindings[0]["regex_patterns"],
        serde_json::json!(["^[0-9a-f]{64}$"])
    );
    assert_eq!(bindings[1]["name"], "Slug");
    assert_eq!(
        bindings[1]["regex_patterns"],
        serde_json::json!(["^[a-z0-9-]+$"])
    );

    // Negative: broken Nickel file returns structured error and exits non-zero.
    let forbidden_preserves = directory.path.join("broken.preserves");
    let broken_run = run(
        &directory.path,
        &[
            "export-nickel-contracts",
            "--file",
            "broken.ncl",
            "--preserves-out",
            &forbidden_preserves.to_string_lossy(),
        ],
    )?;
    assert!(!broken_run.status.success(), "{}", output_text(&broken_run));
    assert!(!forbidden_preserves.exists());
    let broken_manifest: serde_json::Value = serde_json::from_slice(&broken_run.stdout)?;
    assert_eq!(broken_manifest["passed"], false);
    assert_eq!(
        broken_manifest["files"][0]["source_envelope"]["source_identity"]["hex"],
        compute_identity(IdentityDomain::Source, BROKEN_CONTRACTS.as_bytes())
            .hex
            .as_str()
    );
    assert!(
        broken_manifest["files"][0]["error"]
            .as_str()
            .is_some_and(|message| !message.is_empty())
    );
    Ok(())
}

#[test]
fn export_nickel_contracts_hybrid_from_predicate_works_without_evaluator_command()
-> Result<(), Box<dyn std::error::Error>> {
    const BASE_NCL: &str = "\
{\n\
  hex_pat = \"^[0-9a-f]{64}$\",\n\
  slug_pat = \"^[a-z0-9-]+$\",\n\
}\n";
    const CONTRACTS_NCL: &str = "\
let base = import \"./base.ncl\" in\n\
{\n\
  Blake3Digest = std.contract.from_predicate (fun s => std.string.is_match base.hex_pat s),\n\
  PipedSlug = std.contract.from_predicate (fun s => s |> std.string.is_match base.slug_pat),\n\
  Port = 8080,\n\
}\n";

    let directory = TestDirectory::create("nickel-hybrid-predicate")?;
    directory.write("base.ncl", BASE_NCL.as_bytes())?;
    directory.write("contracts.ncl", CONTRACTS_NCL.as_bytes())?;

    let out_json = directory.path.join("manifest.json");
    let out_preserves = directory.path.join("manifest.preserves");
    let output = run(
        &directory.path,
        &[
            "export-nickel-contracts",
            "--file",
            "contracts.ncl",
            "--out",
            &out_json.to_string_lossy(),
            "--preserves-out",
            &out_preserves.to_string_lossy(),
        ],
    )?;
    assert!(output.status.success(), "{}", output_text(&output));

    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(&out_json)?)?;
    let preserves_bytes = fs::read(&out_preserves)?;
    assert_eq!(
        manifest["schema_version"],
        VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION
    );
    assert_eq!(manifest["passed"], true);
    assert_eq!(
        manifest["manifest_identity"]["hex"],
        compute_identity(IdentityDomain::Receipt, &preserves_bytes)
            .hex
            .as_str()
    );

    let file_entry = &manifest["files"][0];
    assert_eq!(file_entry["source_envelope"]["path"], "contracts.ncl");
    assert_eq!(
        file_entry["source_envelope"]["source_identity"]["hex"],
        compute_identity(IdentityDomain::Source, CONTRACTS_NCL.as_bytes())
            .hex
            .as_str()
    );
    assert_eq!(
        file_entry["evaluated_value"]["Blake3Digest"],
        "^[0-9a-f]{64}$"
    );
    assert_eq!(file_entry["evaluated_value"]["PipedSlug"], "^[a-z0-9-]+$");
    assert_eq!(file_entry["evaluated_value"]["Port"], 8080);

    let bindings = file_entry["bindings"]
        .as_array()
        .ok_or("expected bindings array")?;
    assert_eq!(bindings.len(), 3);
    assert_eq!(bindings[0]["name"], "Blake3Digest");
    assert_eq!(
        bindings[0]["regex_patterns"],
        serde_json::json!(["^[0-9a-f]{64}$"])
    );
    assert_eq!(bindings[1]["name"], "PipedSlug");
    assert_eq!(
        bindings[1]["regex_patterns"],
        serde_json::json!(["^[a-z0-9-]+$"])
    );
    assert_eq!(bindings[2]["name"], "Port");

    // Negative: explicit --evaluator-command retains highest priority and fails closed.
    let explicit_missing = run(
        &directory.path,
        &[
            "export-nickel-contracts",
            "--evaluator-command",
            "/nonexistent/kamacite-missing-nickel",
            "--file",
            "contracts.ncl",
        ],
    )?;
    assert!(
        !explicit_missing.status.success(),
        "{}",
        output_text(&explicit_missing)
    );
    Ok(())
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
fn generate_domain_types_compiles_with_real_rustc_and_typechecks_with_real_lean()
-> Result<(), Box<dyn std::error::Error>> {
    const BASE_NCL: &str = "\
{\n\
  blake3_hex_re = \"^[0-9a-f]{64}$\",\n\
  stable_id_re = \"^[a-zA-Z0-9-]+$\",\n\
  b3_prefix = \"^b3:\",\n\
  hex_tail = \"[0-9a-f]{64}$\",\n\
}\n";
    const CONTRACTS_NCL: &str = "\
let base = import \"./base.ncl\" in\n\
{\n\
  Blake3Hex = std.contract.from_predicate (fun s => std.string.is_match base.blake3_hex_re s),\n\
  StableId = std.contract.from_predicate (fun s => s |> std.string.is_match base.stable_id_re),\n\
  B3Digest = std.contract.from_predicate (fun s => std.string.is_match (base.b3_prefix ++ base.hex_tail) s),\n\
}\n";

    let directory = TestDirectory::create("domain-types-codegen")?;
    directory.write("base.ncl", BASE_NCL.as_bytes())?;
    directory.write("contracts.ncl", CONTRACTS_NCL.as_bytes())?;

    let out_dir_a = directory.path.join("gen-a");
    let out_dir_b = directory.path.join("gen-b");
    let receipt_a = directory.path.join("receipt-a.json");
    let receipt_b = directory.path.join("receipt-b.json");
    let preserves_a = directory.path.join("receipt-a.preserves");
    let preserves_b = directory.path.join("receipt-b.preserves");

    let run_a = run(
        &directory.path,
        &[
            "generate-domain-types",
            "--file",
            "contracts.ncl",
            "--out-dir",
            &out_dir_a.to_string_lossy(),
            "--receipt-out",
            &receipt_a.to_string_lossy(),
            "--preserves-out",
            &preserves_a.to_string_lossy(),
        ],
    )?;
    assert!(run_a.status.success(), "{}", output_text(&run_a));

    let run_b = run(
        &directory.path,
        &[
            "generate-domain-types",
            "--file",
            "contracts.ncl",
            "--out-dir",
            &out_dir_b.to_string_lossy(),
            "--receipt-out",
            &receipt_b.to_string_lossy(),
            "--preserves-out",
            &preserves_b.to_string_lossy(),
        ],
    )?;
    assert!(run_b.status.success(), "{}", output_text(&run_b));

    // Deterministic re-run produces bit-for-bit identical files and Preserves receipt.
    let rs_a = fs::read(out_dir_a.join(DOMAIN_TYPES_RUST_FILE))?;
    let rs_b = fs::read(out_dir_b.join(DOMAIN_TYPES_RUST_FILE))?;
    assert_eq!(rs_a, rs_b);

    let ts_a = fs::read(out_dir_a.join(DOMAIN_TYPES_TS_FILE))?;
    let ts_b = fs::read(out_dir_b.join(DOMAIN_TYPES_TS_FILE))?;
    assert_eq!(ts_a, ts_b);

    let lean_a = fs::read(out_dir_a.join(DOMAIN_TYPES_LEAN_FILE))?;
    let lean_b = fs::read(out_dir_b.join(DOMAIN_TYPES_LEAN_FILE))?;
    assert_eq!(lean_a, lean_b);

    let receipt_json_a = fs::read(&receipt_a)?;
    let receipt_json_b = fs::read(&receipt_b)?;
    assert_eq!(receipt_json_a, receipt_json_b);

    let preserves_bytes_a = fs::read(&preserves_a)?;
    let preserves_bytes_b = fs::read(&preserves_b)?;
    assert_eq!(preserves_bytes_a, preserves_bytes_b);

    // Verify receipt schema and cryptographic bindings.
    let report: serde_json::Value = serde_json::from_slice(&receipt_json_a)?;
    assert_eq!(report["passed"], true);
    let receipt = &report["receipt"];
    assert_eq!(
        receipt["schema_version"],
        DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION
    );
    assert_eq!(
        receipt["receipt_identity"]["hex"],
        compute_identity(IdentityDomain::Receipt, &preserves_bytes_a)
            .hex
            .as_str()
    );
    assert_eq!(
        receipt["source_envelopes"][0]["source_identity"]["hex"],
        compute_identity(IdentityDomain::Source, CONTRACTS_NCL.as_bytes())
            .hex
            .as_str()
    );
    let artifacts = receipt["artifacts"]
        .as_array()
        .ok_or("expected artifacts array")?;
    assert_eq!(artifacts.len(), 3);
    for (filename, bytes) in [
        (DOMAIN_TYPES_RUST_FILE, &rs_a),
        (DOMAIN_TYPES_TS_FILE, &ts_a),
        (DOMAIN_TYPES_LEAN_FILE, &lean_a),
    ] {
        let entry = artifacts
            .iter()
            .find(|item| item["filename"] == filename)
            .ok_or_else(|| format!("missing artifact entry for {filename}"))?;
        assert_eq!(
            entry["blake3"],
            Blake3Hex::from_bytes(bytes).as_str(),
            "BLAKE3 mismatch for {filename}"
        );
    }

    // Verify generated TypeScript contains branded types and type guards.
    let ts_text = String::from_utf8(ts_a)?;
    assert!(
        ts_text.contains("export type Blake3Hex = string & { readonly __brand: \"Blake3Hex\" };")
    );
    assert!(ts_text.contains("export function isBlake3Hex(s: string): s is Blake3Hex"));
    assert!(ts_text.contains("export function isStableId(s: string): s is StableId"));
    assert!(ts_text.contains("export function isB3Digest(s: string): s is B3Digest"));

    // Compile the generated domain_types.rs with REAL rustc --edition 2024 --crate-type lib --emit=metadata -D warnings.
    let rust_path = out_dir_a.join(DOMAIN_TYPES_RUST_FILE);
    let rmeta_path = directory.path.join("libdomain_types.rmeta");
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
        .arg(&rust_path)
        .output()?;
    assert!(
        rustc_out.status.success(),
        "real rustc failed on generated domain_types.rs:\n{}",
        output_text(&rustc_out)
    );
    assert!(rmeta_path.is_file());

    // Type-check the generated DomainTypesEquiv.lean with REAL lean when available.
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_path = out_dir_a.join(DOMAIN_TYPES_LEAN_FILE);
        let lean_out = Command::new(&lean_bin).arg(&lean_path).output()?;
        assert!(
            lean_out.status.success(),
            "real lean ({}) failed on generated DomainTypesEquiv.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_out)
        );
    }

    Ok(())
}

#[test]
fn generate_domain_types_fails_closed_on_unsupported_regex()
-> Result<(), Box<dyn std::error::Error>> {
    const UNSUPPORTED_NCL: &str = "\
{\n\
  BadAlternation = std.contract.from_predicate (fun s => std.string.is_match \"^(foo|bar)$\" s),\n\
}\n";

    let directory = TestDirectory::create("domain-types-neg")?;
    directory.write("bad.ncl", UNSUPPORTED_NCL.as_bytes())?;
    let out_dir = directory.path.join("must-not-write");
    let preserves = directory.path.join("must-not-exist.preserves");

    let output = run(
        &directory.path,
        &[
            "generate-domain-types",
            "--file",
            "bad.ncl",
            "--out-dir",
            &out_dir.to_string_lossy(),
            "--preserves-out",
            &preserves.to_string_lossy(),
        ],
    )?;
    assert!(!output.status.success(), "{}", output_text(&output));
    assert!(!out_dir.exists());
    assert!(!preserves.exists());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["passed"], false);
    assert!(report["receipt"].is_null());
    assert!(
        report["diagnostics"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
    Ok(())
}

#[test]
fn generate_domain_types_emit_crate_multi_segment_compiles_and_verifies_in_lean()
-> Result<(), Box<dyn std::error::Error>> {
    const FLEET_CONTRACTS_NCL: &str = "\
{\n\
  Blake3Hex = std.contract.from_predicate (fun s => std.string.is_match \"^[0-9a-f]{64}$\" s),\n\
  B3Digest = std.contract.from_predicate (fun s => std.string.is_match \"^b3:[0-9a-f]{64}$\" s),\n\
  StableId = std.contract.from_predicate (fun s => std.string.is_match \"^[a-z][a-z0-9_-]{1,63}$\" s),\n\
  ChangeSlug = std.contract.from_predicate (fun s => std.string.is_match \"^[a-z0-9]+(-[a-z0-9]+)*$\" s),\n\
  RepoSlug = std.contract.from_predicate (fun s => std.string.is_match \"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$\" s),\n\
}\n";

    let directory = TestDirectory::create("domain-types-emit-crate")?;
    directory.write("fleet.ncl", FLEET_CONTRACTS_NCL.as_bytes())?;

    let crate_dir_a = directory.path.join("crate-a");
    let crate_dir_b = directory.path.join("crate-b");
    let receipt_a = directory.path.join("receipt-a.json");
    let receipt_b = directory.path.join("receipt-b.json");
    let preserves_a = directory.path.join("receipt-a.preserves");
    let preserves_b = directory.path.join("receipt-b.preserves");

    for (out_dir, receipt_out, preserves_out) in [
        (&crate_dir_a, &receipt_a, &preserves_a),
        (&crate_dir_b, &receipt_b, &preserves_b),
    ] {
        let output = run(
            &directory.path,
            &[
                "generate-domain-types",
                "--file",
                "fleet.ncl",
                "--out-dir",
                &out_dir.to_string_lossy(),
                "--emit-crate",
                "onix-domain-types",
                "--receipt-out",
                &receipt_out.to_string_lossy(),
                "--preserves-out",
                &preserves_out.to_string_lossy(),
            ],
        )?;
        assert!(output.status.success(), "{}", output_text(&output));
    }

    // Deterministic re-run produces bit-for-bit identical crate files and Preserves receipt.
    let cargo_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_MANIFEST_FILE))?;
    assert_eq!(
        cargo_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_MANIFEST_FILE))?
    );
    let lib_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_LIB_FILE))?;
    assert_eq!(
        lib_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_LIB_FILE))?
    );
    let ts_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_TS_FILE))?;
    assert_eq!(
        ts_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_TS_FILE))?
    );
    let lean_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_LEAN_FILE))?;
    assert_eq!(
        lean_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_LEAN_FILE))?
    );
    let receipt_json_a = fs::read(&receipt_a)?;
    assert_eq!(receipt_json_a, fs::read(&receipt_b)?);
    let preserves_bytes_a = fs::read(&preserves_a)?;
    assert_eq!(preserves_bytes_a, fs::read(&preserves_b)?);

    let cargo_text = String::from_utf8(cargo_a.clone())?;
    assert!(cargo_text.contains("name = \"onix-domain-types\""));
    assert!(cargo_text.contains("edition = \"2024\""));
    assert!(cargo_text.contains("serde = [\"dep:serde\"]"));
    assert!(cargo_text.contains("default-features = false, features = [\"alloc\"]"));

    let lib_text = String::from_utf8(lib_a.clone())?;
    assert!(lib_text.starts_with("#![no_std]\n#![forbid(unsafe_code)]\n"));
    assert!(lib_text.contains("extern crate alloc;"));
    assert!(lib_text.contains("Do not edit by hand"));
    assert!(lib_text.contains("impl core::str::FromStr for StableId"));
    assert!(lib_text.contains("#[cfg(feature = \"serde\")]"));

    let report: serde_json::Value = serde_json::from_slice(&receipt_json_a)?;
    assert_eq!(report["passed"], true);
    let receipt = &report["receipt"];
    assert_eq!(
        receipt["schema_version"],
        DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION
    );
    assert_eq!(
        receipt["receipt_identity"]["hex"],
        compute_identity(IdentityDomain::Receipt, &preserves_bytes_a)
            .hex
            .as_str()
    );
    let artifacts = receipt["artifacts"]
        .as_array()
        .ok_or("expected artifacts array")?;
    assert_eq!(artifacts.len(), 4);
    for (filename, bytes) in [
        (DOMAIN_TYPES_CRATE_MANIFEST_FILE, &cargo_a),
        (DOMAIN_TYPES_CRATE_LIB_FILE, &lib_a),
        (DOMAIN_TYPES_CRATE_TS_FILE, &ts_a),
        (DOMAIN_TYPES_CRATE_LEAN_FILE, &lean_a),
    ] {
        let entry = artifacts
            .iter()
            .find(|item| item["filename"] == filename)
            .ok_or_else(|| format!("missing artifact entry for {filename}"))?;
        assert_eq!(
            entry["blake3"],
            Blake3Hex::from_bytes(bytes).as_str(),
            "BLAKE3 mismatch for {filename}"
        );
    }

    // Compile generated src/lib.rs with REAL rustc --edition 2024 --crate-type lib --emit=metadata -D warnings.
    let lib_path = crate_dir_a.join(DOMAIN_TYPES_CRATE_LIB_FILE);
    let rmeta_path = directory.path.join("libonix_domain_types.rmeta");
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
        .arg(&lib_path)
        .output()?;
    assert!(
        rustc_out.status.success(),
        "real rustc failed on generated src/lib.rs:\n{}",
        output_text(&rustc_out)
    );
    assert!(rmeta_path.is_file());

    // Audit & typecheck generated lean/DomainTypesEquiv.lean with REAL lean (0 sorry, 0 custom axiom).
    let lean_text = String::from_utf8(lean_a)?;
    let lean_audit = audit_lean_proof_source(&lean_text);
    assert_eq!(lean_audit.sorry_count, 0);
    assert_eq!(lean_audit.custom_axiom_count, 0);
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_path = crate_dir_a.join(DOMAIN_TYPES_CRATE_LEAN_FILE);
        let lean_out = Command::new(&lean_bin).arg(&lean_path).output()?;
        assert!(
            lean_out.status.success(),
            "real lean ({}) failed on generated multi-segment DomainTypesEquiv.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_out)
        );
    }

    Ok(())
}

#[test]
fn generate_domain_types_live_against_real_lifecycle_store_contracts_ncl()
-> Result<(), Box<dyn std::error::Error>> {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("expected workspace root")?
        .to_path_buf();
    let real_contracts = repo_root.join("cairn-policy/lifecycle-store-contracts.ncl");
    assert!(
        real_contracts.is_file(),
        "expected real contract file at {}",
        real_contracts.display()
    );

    let directory = TestDirectory::create("domain-types-real-lifecycle")?;
    let crate_dir_a = directory.path.join("crate-a");
    let crate_dir_b = directory.path.join("crate-b");
    let receipt_a = directory.path.join("receipt-a.json");
    let receipt_b = directory.path.join("receipt-b.json");
    let preserves_a = directory.path.join("receipt-a.preserves");
    let preserves_b = directory.path.join("receipt-b.preserves");

    for (out_dir, receipt_out, preserves_out) in [
        (&crate_dir_a, &receipt_a, &preserves_a),
        (&crate_dir_b, &receipt_b, &preserves_b),
    ] {
        let output = run(
            &repo_root,
            &[
                "generate-domain-types",
                "--file",
                "cairn-policy/lifecycle-store-contracts.ncl",
                "--out-dir",
                &out_dir.to_string_lossy(),
                "--emit-crate",
                "lifecycle-store-types",
                "--receipt-out",
                &receipt_out.to_string_lossy(),
                "--preserves-out",
                &preserves_out.to_string_lossy(),
            ],
        )?;
        assert!(output.status.success(), "{}", output_text(&output));
    }

    // Deterministic re-run is bit-for-bit identical.
    let lib_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_LIB_FILE))?;
    assert_eq!(
        lib_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_LIB_FILE))?
    );
    let ts_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_TS_FILE))?;
    assert_eq!(
        ts_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_TS_FILE))?
    );
    let lean_a = fs::read(crate_dir_a.join(DOMAIN_TYPES_CRATE_LEAN_FILE))?;
    assert_eq!(
        lean_a,
        fs::read(crate_dir_b.join(DOMAIN_TYPES_CRATE_LEAN_FILE))?
    );
    assert_eq!(fs::read(&receipt_a)?, fs::read(&receipt_b)?);
    assert_eq!(fs::read(&preserves_a)?, fs::read(&preserves_b)?);

    let report: serde_json::Value = serde_json::from_slice(&fs::read(&receipt_a)?)?;
    assert_eq!(report["passed"], true);
    let contracts = report["receipt"]["contracts"]
        .as_array()
        .ok_or("expected contracts array")?;
    let generated_names: Vec<&str> = contracts
        .iter()
        .filter_map(|item| item["type_name"].as_str())
        .collect();
    assert_eq!(
        generated_names,
        vec![
            "Blake3Hex",
            "IssueCode",
            "OptionalBlake3Hex",
            "OptionalStoreId",
            "RemoteHint",
            "SafeArgument",
            "SafeExecutable",
            "SafePolicyPath",
            "StoreId",
        ]
    );

    let lib_text = String::from_utf8(lib_a)?;
    assert!(lib_text.contains("pub struct OptionalBlake3Hex(String);"));
    assert!(lib_text.contains("pub fn parse_optional(opt: Option<&str>)"));
    assert!(lib_text.contains("pub struct RemoteHint(String);"));
    assert!(lib_text.contains("pub struct SafePolicyPath(String);"));
    assert!(lib_text.contains("pub struct IssueCode(String);"));

    let ts_text = String::from_utf8(ts_a)?;
    assert!(ts_text.contains("export type OptionalBlake3HexOption = OptionalBlake3Hex | null;"));
    assert!(ts_text.contains("export function isRemoteHintOption("));

    // Compile generated src/lib.rs with real rustc --edition 2024 --crate-type lib --emit=metadata -D warnings.
    let lib_path = crate_dir_a.join(DOMAIN_TYPES_CRATE_LIB_FILE);
    let rmeta_path = directory.path.join("liblifecycle_store_types.rmeta");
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
        .arg(&lib_path)
        .output()?;
    assert!(
        rustc_out.status.success(),
        "real rustc failed on generated lifecycle-store-contracts src/lib.rs:\n{}",
        output_text(&rustc_out)
    );
    assert!(rmeta_path.is_file());

    // Audit & type-check generated lean/DomainTypesEquiv.lean with real lean (0 sorry, 0 custom axiom).
    let lean_text = String::from_utf8(lean_a)?;
    let lean_audit = audit_lean_proof_source(&lean_text);
    assert_eq!(lean_audit.sorry_count, 0);
    assert_eq!(lean_audit.custom_axiom_count, 0);
    assert!(lean_text.contains("theorem equiv_OptionalBlake3Hex_opt_valid"));
    assert!(lean_text.contains("theorem equiv_OptionalStoreId_opt_valid"));
    assert!(lean_text.contains("theorem equiv_RemoteHint_opt_valid"));
    assert!(lean_text.contains("theorem equiv_SafePolicyPath_guard_len"));
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_path = crate_dir_a.join(DOMAIN_TYPES_CRATE_LEAN_FILE);
        let lean_out = Command::new(&lean_bin).arg(&lean_path).output()?;
        assert!(
            lean_out.status.success(),
            "real lean ({}) failed on generated lifecycle-store DomainTypesEquiv.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_out)
        );
    }

    Ok(())
}

#[test]
fn generate_domain_types_all_five_fleet_predicates_compile_prove_and_execute()
-> Result<(), Box<dyn std::error::Error>> {
    const FLEET_IDIOMS_NCL: &str = r#"
let OptionalBlake3Hex = std.contract.from_predicate (fun value =>
  value == null || (std.is_string value && std.string.is_match "^[0-9a-f]{64}$" value)
) in
let BoundedCode = std.contract.from_predicate (fun value =>
  std.is_string value
  && std.string.length value >= 2
  && std.string.length value <= 8
  && std.string.is_match "^[a-z0-9-]+$" value
) in
let ExactSixCode = std.contract.from_predicate (fun value =>
  std.is_string value
  && std.string.length value == 6
  && std.string.is_match "^[a-z0-9]+$" value
) in
let SafeRelativePath = std.contract.from_predicate (fun value =>
  std.is_string value
  && std.string.length value > 0
  && (
    std.string.is_match "^[A-Za-z0-9][A-Za-z0-9._/-]*$" value
    || std.string.is_match "^\\.cairn(/[A-Za-z0-9][A-Za-z0-9._/-]*)?$" value
  )
) in
let RootRelativePath = std.contract.from_predicate (fun value =>
  std.is_string value
  && std.string.length value > 0
  && !(std.string.is_match "^/" value)
  && !(std.string.is_match "(^|/)\\.\\.(/|$)" value)
) in
{
  Schema = {
    digest | OptionalBlake3Hex,
    code | BoundedCode,
    exact | ExactSixCode,
    rel | SafeRelativePath,
    root_rel | RootRelativePath,
  },
}
"#;

    let directory = TestDirectory::create("domain-types-five-idioms")?;
    directory.write("idioms.ncl", FLEET_IDIOMS_NCL.as_bytes())?;
    let crate_dir = directory.path.join("crate");
    let receipt_path = directory.path.join("receipt.json");

    let output = run(
        &directory.path,
        &[
            "generate-domain-types",
            "--file",
            "idioms.ncl",
            "--out-dir",
            &crate_dir.to_string_lossy(),
            "--emit-crate",
            "fleet-predicate-types",
            "--receipt-out",
            &receipt_path.to_string_lossy(),
        ],
    )?;
    assert!(output.status.success(), "{}", output_text(&output));

    // Compile generated src/lib.rs to an rlib with -D warnings.
    let lib_path = crate_dir.join(DOMAIN_TYPES_CRATE_LIB_FILE);
    let rlib_path = directory.path.join("libfleet_predicate_types.rlib");
    let rustc_lib = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "rlib",
            "--crate-name",
            "fleet_predicate_types",
            "-D",
            "warnings",
            "-o",
        ])
        .arg(&rlib_path)
        .arg(&lib_path)
        .output()?;
    assert!(
        rustc_lib.status.success(),
        "real rustc failed on 5-idiom src/lib.rs:\n{}",
        output_text(&rustc_lib)
    );

    // Compile & execute a runtime verification harness against the generated crate.
    const HARNESS_RS: &str = r#"
use fleet_predicate_types::{
    BoundedCode, ExactSixCode, OptionalBlake3Hex, RootRelativePath, SafeRelativePath,
};

fn main() {
    let valid_hex = "a".repeat(64);
    assert!(OptionalBlake3Hex::parse_optional(None).unwrap().is_none());
    assert_eq!(
        OptionalBlake3Hex::parse_optional(Some(&valid_hex)).unwrap().unwrap().as_str(),
        valid_hex
    );
    assert!(OptionalBlake3Hex::parse_optional(Some("bad")).is_err());

    assert!(BoundedCode::new("ab").is_ok());
    assert!(BoundedCode::new("abcdefgh").is_ok());
    assert!(BoundedCode::new("a").is_err());
    assert!(BoundedCode::new("abcdefghi").is_err());

    assert!(ExactSixCode::new("abc123").is_ok());
    assert!(ExactSixCode::new("abc12").is_err());
    assert!(ExactSixCode::new("abc1234").is_err());

    assert!(SafeRelativePath::new("src/main.rs").is_ok());
    assert!(SafeRelativePath::new(".cairn").is_ok());
    assert!(SafeRelativePath::new(".cairn/changes/w44/proposal.md").is_ok());
    assert!(SafeRelativePath::new(".cairn/").is_err());
    assert!(SafeRelativePath::new(".cairn/.hidden").is_err());
    assert!(SafeRelativePath::new("/abs/path").is_err());
    assert!(SafeRelativePath::new("").is_err());

    assert!(RootRelativePath::new("audits/ast-grep/rules.yaml").is_ok());
    assert!(RootRelativePath::new("a/..b/c").is_ok());
    assert!(RootRelativePath::new("").is_err());
    assert!(RootRelativePath::new("/etc/passwd").is_err());
    assert!(RootRelativePath::new("..").is_err());
    assert!(RootRelativePath::new("../escape").is_err());
    assert!(RootRelativePath::new("a/../b").is_err());
    assert!(RootRelativePath::new("a/..").is_err());
}
"#;
    let harness_path = directory.path.join("harness.rs");
    fs::write(&harness_path, HARNESS_RS)?;
    let harness_bin = directory.path.join("harness");
    let rustc_bin = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args(["--edition", "2024", "--extern"])
        .arg(format!("fleet_predicate_types={}", rlib_path.display()))
        .arg("-o")
        .arg(&harness_bin)
        .arg(&harness_path)
        .output()?;
    assert!(
        rustc_bin.status.success(),
        "harness compile failed:\n{}",
        output_text(&rustc_bin)
    );
    let harness_run = Command::new(&harness_bin).output()?;
    assert!(
        harness_run.status.success(),
        "runtime harness assertions failed:\n{}",
        output_text(&harness_run)
    );

    // Audit & type-check lean/DomainTypesEquiv.lean with real lean (0 sorry, 0 custom axiom).
    let lean_path = crate_dir.join(DOMAIN_TYPES_CRATE_LEAN_FILE);
    let lean_text = fs::read_to_string(&lean_path)?;
    let lean_audit = audit_lean_proof_source(&lean_text);
    assert_eq!(lean_audit.sorry_count, 0);
    assert_eq!(lean_audit.custom_axiom_count, 0);
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_out = Command::new(&lean_bin).arg(&lean_path).output()?;
        assert!(
            lean_out.status.success(),
            "real lean ({}) failed on 5-idiom DomainTypesEquiv.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_out)
        );
    }

    // Fail closed on unknown negated regex and unsupported mixed clauses.
    for (filename, bad_ncl) in [
        (
            "bad-neg.ncl",
            "{ BadNeg = std.contract.from_predicate (fun v => std.is_string v && !(std.string.is_match \"^foo$\" v)) }\n",
        ),
        (
            "bad-mixed.ncl",
            "{ BadMixed = std.contract.from_predicate (fun v => std.is_string v && std.string.is_match \"^[a-z]+$\" v && v != \"admin\") }\n",
        ),
    ] {
        directory.write(filename, bad_ncl.as_bytes())?;
        let bad_out_dir = directory.path.join(format!("out-{filename}"));
        let bad_run = run(
            &directory.path,
            &[
                "generate-domain-types",
                "--file",
                filename,
                "--out-dir",
                &bad_out_dir.to_string_lossy(),
            ],
        )?;
        assert!(
            !bad_run.status.success(),
            "expected {filename} to fail closed: {}",
            output_text(&bad_run)
        );
        assert!(!bad_out_dir.exists());
    }

    Ok(())
}

#[test]
fn generate_domain_types_canonical_fleet_schema_parity_compiles_proves_and_matches_committed_module()
-> Result<(), Box<dyn std::error::Error>> {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("expected workspace root")?
        .to_path_buf();
    let fleet_schema = repo_root.join("schemas/fleet-domain-types.ncl");
    assert!(
        fleet_schema.is_file(),
        "expected canonical fleet schema at {}",
        fleet_schema.display()
    );

    let directory = TestDirectory::create("fleet-domain-types")?;
    let out_a = directory.path.join("run-a");
    let out_b = directory.path.join("run-b");
    let receipt_a = directory.path.join("receipt-a.json");
    let receipt_b = directory.path.join("receipt-b.json");
    let preserves_a = directory.path.join("receipt-a.preserves");
    let preserves_b = directory.path.join("receipt-b.preserves");

    for (out_dir, receipt_out, preserves_out) in [
        (&out_a, &receipt_a, &preserves_a),
        (&out_b, &receipt_b, &preserves_b),
    ] {
        let output = run(
            &repo_root,
            &[
                "vein",
                "generate-domain-types",
                "--file",
                "schemas/fleet-domain-types.ncl",
                "--out-dir",
                &out_dir.to_string_lossy(),
                "--require-fleet-types",
                "--receipt-out",
                &receipt_out.to_string_lossy(),
                "--preserves-out",
                &preserves_out.to_string_lossy(),
            ],
        )?;
        assert!(output.status.success(), "{}", output_text(&output));
    }

    // Golden byte-for-byte reproducibility across isolated runs.
    let rs_a = fs::read(out_a.join(DOMAIN_TYPES_RUST_FILE))?;
    assert_eq!(rs_a, fs::read(out_b.join(DOMAIN_TYPES_RUST_FILE))?);
    let ts_a = fs::read(out_a.join(DOMAIN_TYPES_TS_FILE))?;
    assert_eq!(ts_a, fs::read(out_b.join(DOMAIN_TYPES_TS_FILE))?);
    let lean_a = fs::read(out_a.join(DOMAIN_TYPES_LEAN_FILE))?;
    assert_eq!(lean_a, fs::read(out_b.join(DOMAIN_TYPES_LEAN_FILE))?);
    assert_eq!(fs::read(&receipt_a)?, fs::read(&receipt_b)?);
    assert_eq!(fs::read(&preserves_a)?, fs::read(&preserves_b)?);

    let report: serde_json::Value = serde_json::from_slice(&fs::read(&receipt_a)?)?;
    assert_eq!(report["passed"], true);
    let schema_blake3 = report["receipt"]["schema_blake3"]
        .as_str()
        .ok_or("expected receipt.schema_blake3")?;
    assert_eq!(schema_blake3.len(), 64);

    let contracts = report["receipt"]["contracts"]
        .as_array()
        .ok_or("expected contracts array")?;
    let generated_names: Vec<&str> = contracts
        .iter()
        .filter_map(|item| item["type_name"].as_str())
        .collect();
    for required in CANONICAL_FLEET_DOMAIN_TYPES {
        assert!(
            generated_names.contains(required),
            "missing canonical fleet type `{required}` in {generated_names:?}"
        );
    }

    // Verify identical embedded schema BLAKE3 across Rust, TypeScript, and Lean 4.
    let rs_text = String::from_utf8(rs_a)?;
    let ts_text = String::from_utf8(ts_a)?;
    let lean_text = String::from_utf8(lean_a)?;
    assert!(rs_text.contains(&format!(
        "pub const SCHEMA_BLAKE3: &str = \"{schema_blake3}\";"
    )));
    assert!(ts_text.contains(&format!(
        "export const SCHEMA_BLAKE3 = \"{schema_blake3}\" as const;"
    )));
    assert!(lean_text.contains(&format!(
        "def SCHEMA_BLAKE3 : String := \"{schema_blake3}\""
    )));

    // Compile standalone domain_types.rs to rlib with -D warnings and execute runtime harness.
    let rlib_path = directory.path.join("libfleet_domain_types.rlib");
    let rustc_lib = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "rlib",
            "--crate-name",
            "fleet_domain_types",
            "-D",
            "warnings",
            "-o",
        ])
        .arg(&rlib_path)
        .arg(out_a.join(DOMAIN_TYPES_RUST_FILE))
        .output()?;
    assert!(
        rustc_lib.status.success(),
        "real rustc failed on fleet domain_types.rs:\n{}",
        output_text(&rustc_lib)
    );

    const FLEET_HARNESS_RS: &str = r#"
use fleet_domain_types::{
    Blake3Hex, FlakeReplayRecord, FleetTcbPins, MantleGcLease, MantleRemoteBuilders,
    MantleSealPolicy, QuorumAuthPolicy, QuorumThreshold, RescueGuardPolicy, RisingTidePolicy,
    RisingTideProvenanceClass, SymlinkClass,
};

fn main() {
    let rescue = RescueGuardPolicy::from_bits(
        RescueGuardPolicy::PROTECTED_RESCUE_ALLOWLIST | RescueGuardPolicy::REQUIRE_SIGNED_IMAGE,
    ).unwrap();
    assert!(rescue.contains(RescueGuardPolicy::PROTECTED_RESCUE_ALLOWLIST));
    assert!(RescueGuardPolicy::from_bits(1u64 << 6).is_err());
    assert!(RescueGuardPolicy::from_bits(1u64 << 63).is_err());

    let seal = MantleSealPolicy::from_bits(MantleSealPolicy::REQUIRE_BLAKE3_DIGEST).unwrap();
    assert!(MantleSealPolicy::from_bits(1u32 << 6).is_err());
    assert!(MantleSealPolicy::from_bits(1u32 << 31).is_err());

    let rt = RisingTidePolicy::from_bits(RisingTidePolicy::DENY_CLASS_SUBSTITUTION).unwrap();
    assert!(rt.contains(RisingTidePolicy::DENY_CLASS_SUBSTITUTION));
    assert!(RisingTidePolicy::from_bits(1u32 << 8).is_err());

    let quorum = QuorumAuthPolicy::from_bits(QuorumAuthPolicy::REQUIRE_THRESHOLD_QUORUM).unwrap();
    assert!(quorum.contains(QuorumAuthPolicy::REQUIRE_THRESHOLD_QUORUM));
    assert!(QuorumAuthPolicy::from_bits(1u32 << 6).is_err());

    assert_eq!(SymlinkClass::from_discriminant(3).unwrap(), SymlinkClass::ExternalSymlink);
    assert!(SymlinkClass::from_discriminant(99).is_err());
    assert_eq!(
        RisingTideProvenanceClass::from_discriminant(4).unwrap(),
        RisingTideProvenanceClass::CrossHostLive
    );
    assert_eq!(QuorumThreshold::new(4).unwrap().get(), 4);
    assert!(QuorumThreshold::new(0).is_err());
    assert!(QuorumThreshold::new(17).is_err());

    let digest = Blake3Hex::new("0".repeat(64)).unwrap();
    let _pins = FleetTcbPins {
        schema: FleetTcbPins::SCHEMA_VERSION.to_string(),
        bundle_blake3: digest.clone(),
        meaning_closure_blake3: digest.clone(),
        lms_root_pin: digest.clone(),
        rescue_guard_policy: rescue,
        mantle_seal_policy: seal,
        non_claims: vec!["test".to_string()],
    };
    let _lease = MantleGcLease {
        schema: MantleGcLease::SCHEMA_VERSION.to_string(),
        lease_id: "l1".to_string(),
        host: "h1".to_string(),
        pinned_store_paths: vec!["/nix/store/x".to_string()],
        created_at_ms: 1,
        expires_at_ms: 2,
    };
    let _replay = FlakeReplayRecord {
        replay_id: "r1".to_string(),
        schema: FlakeReplayRecord::SCHEMA_VERSION.to_string(),
        host: "h1".to_string(),
        repo: "OnixResearch/aspen".to_string(),
        rev: "abc".to_string(),
        target: "test".to_string(),
        bundle_blake3: digest.clone(),
        iroh_blob_ticket: "blob123".to_string(),
        fabric_time_ms: 9,
        non_claims: vec!["test".to_string()],
    };
    let mut remote = MantleRemoteBuilders {
        schema: MantleRemoteBuilders::SCHEMA_VERSION.to_string(),
        host: "b1".to_string(),
        supported_systems: vec!["x86_64-linux".to_string()],
        max_jobs: 8,
        speed_factor: 2,
        mandatory_features: vec!["kvm".to_string()],
        seal_policy: seal,
        ssh_host_key_blake3: digest,
        non_claims: vec!["test".to_string()],
    };
    assert!(remote.validate_bounds().is_ok());
    remote.max_jobs = 2048;
    assert!(remote.validate_bounds().is_err());
}
"#;
    let harness_path = directory.path.join("fleet_harness.rs");
    fs::write(&harness_path, FLEET_HARNESS_RS)?;
    let harness_bin = directory.path.join("fleet_harness");
    let rustc_bin = Command::new("rustc")
        .env("RUSTC_WRAPPER", "")
        .args(["--edition", "2024", "--extern"])
        .arg(format!("fleet_domain_types={}", rlib_path.display()))
        .arg("-o")
        .arg(&harness_bin)
        .arg(&harness_path)
        .output()?;
    assert!(
        rustc_bin.status.success(),
        "fleet harness compile failed:\n{}",
        output_text(&rustc_bin)
    );
    let harness_run = Command::new(&harness_bin).output()?;
    assert!(
        harness_run.status.success(),
        "fleet harness assertions failed:\n{}",
        output_text(&harness_run)
    );

    // Audit & type-check generated DomainTypesEquiv.lean with real lean (0 sorry, 0 custom axiom).
    let lean_audit = audit_lean_proof_source(&lean_text);
    assert_eq!(lean_audit.sorry_count, 0);
    assert_eq!(lean_audit.custom_axiom_count, 0);
    assert!(lean_text.contains("theorem equiv_RescueGuardPolicy_valid"));
    assert!(lean_text.contains("theorem RescueGuardPolicy_reserved_rejects"));
    assert!(lean_text.contains("theorem equiv_MantleSealPolicy_valid"));
    assert!(lean_text.contains("theorem MantleSealPolicy_reserved_rejects"));
    assert!(lean_text.contains("theorem equiv_RisingTidePolicy_valid"));
    assert!(lean_text.contains("theorem equiv_QuorumAuthPolicy_valid"));
    assert!(lean_text.contains("theorem equiv_SymlinkClass_discriminant_valid"));
    assert!(lean_text.contains("theorem equiv_QuorumThreshold_valid"));
    if let Some(lean_bin) = resolve_lean_binary() {
        let lean_out = Command::new(&lean_bin)
            .arg(out_a.join(DOMAIN_TYPES_LEAN_FILE))
            .output()?;
        assert!(
            lean_out.status.success(),
            "real lean ({}) failed on fleet DomainTypesEquiv.lean:\n{}",
            lean_bin.display(),
            output_text(&lean_out)
        );
    }

    // Regenerate module output with --emit-module and consumer schema pin, proving 0 drift against
    // committed `crates/kamacite-core/src/vein/fleet_domain_types.rs`.
    let mod_out = directory.path.join("module-out");
    let mod_run = run(
        &repo_root,
        &[
            "vein",
            "generate-domain-types",
            "--file",
            "schemas/fleet-domain-types.ncl",
            "--out-dir",
            &mod_out.to_string_lossy(),
            "--emit-module",
            "--require-fleet-types",
            "--expected-schema-blake3",
            schema_blake3,
        ],
    )?;
    assert!(mod_run.status.success(), "{}", output_text(&mod_run));
    let committed =
        fs::read(repo_root.join("crates/kamacite-core/src/vein/fleet_domain_types.rs"))?;
    let regenerated = fs::read(mod_out.join(DOMAIN_TYPES_RUST_FILE))?;
    assert_eq!(
        committed, regenerated,
        "crates/kamacite-core/src/vein/fleet_domain_types.rs drifted from schemas/fleet-domain-types.ncl"
    );

    Ok(())
}

#[test]
fn generate_domain_types_fleet_negative_controls_fail_closed_with_zero_partial_outputs()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::create("fleet-domain-types-neg")?;

    let cases: &[(&str, &str, &[&str], &str)] = &[
        (
            "overlap.ncl",
            r#"{
              OverlapPolicy = {
                __kamacite_type = "v1",
                kind = "bitmask",
                width = "u32",
                flags = [
                  { name = "FLAG_A", bit = 4 },
                  { name = "FLAG_B", bit = 4 },
                ],
                reserved_zero_mask = "0xffffffef",
              },
            }"#,
            &[],
            "vein.codegen.bitmask.bit_overlap",
        ),
        (
            "missing-reserved.ncl",
            r#"{
              UnmaskedPolicy = {
                __kamacite_type = "v1",
                kind = "bitmask",
                width = "u32",
                flags = [{ name = "FLAG_A", bit = 0 }],
              },
            }"#,
            &[],
            "vein.codegen.bitmask.reserved_zero_mask",
        ),
        (
            "partial-reserved.ncl",
            r#"{
              PartialPolicy = {
                __kamacite_type = "v1",
                kind = "bitmask",
                width = "u32",
                flags = [{ name = "FLAG_A", bit = 0 }],
                reserved_zero_mask = "0x0000fffe",
              },
            }"#,
            &[],
            "vein.codegen.bitmask.reserved_zero_mask",
        ),
        (
            "missing-fleet-type.ncl",
            r#"{
              RescueGuardPolicy = {
                __kamacite_type = "v1",
                kind = "bitmask",
                width = "u64",
                flags = [{ name = "PROTECTED_RESCUE_ALLOWLIST", bit = 0 }],
                reserved_zero_mask = "0xfffffffffffffffe",
              },
            }"#,
            &["--require-fleet-types"],
            "vein.codegen.required_type",
        ),
        (
            "schema-drift.ncl",
            r#"{
              RescueGuardPolicy = {
                __kamacite_type = "v1",
                kind = "bitmask",
                width = "u64",
                flags = [{ name = "PROTECTED_RESCUE_ALLOWLIST", bit = 0 }],
                reserved_zero_mask = "0xfffffffffffffffe",
              },
            }"#,
            &[
                "--expected-schema-blake3",
                "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            ],
            "vein.codegen.schema_digest_drift",
        ),
    ];

    for (filename, content, extra_args, expected_field) in cases {
        directory.write(filename, content.as_bytes())?;
        let out_dir = directory.path.join(format!("must-not-write-{filename}"));
        let preserves = directory
            .path
            .join(format!("must-not-write-{filename}.preserves"));
        let out_dir_str = out_dir.to_string_lossy().to_string();
        let preserves_str = preserves.to_string_lossy().to_string();
        let mut args = vec![
            "vein",
            "generate-domain-types",
            "--file",
            *filename,
            "--out-dir",
            out_dir_str.as_str(),
            "--preserves-out",
            preserves_str.as_str(),
        ];
        args.extend_from_slice(extra_args);

        let result = run(&directory.path, &args)?;
        assert!(
            !result.status.success(),
            "expected {filename} to fail closed: {}",
            output_text(&result)
        );
        assert!(
            !out_dir.exists(),
            "expected zero partial output dir for {filename}"
        );
        assert!(
            !preserves.exists(),
            "expected zero partial preserves receipt for {filename}"
        );
        let report: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        assert_eq!(report["passed"], false);
        assert!(report["receipt"].is_null());
        let diagnostics = report["diagnostics"]
            .as_array()
            .ok_or("expected diagnostics array")?;
        assert!(
            diagnostics
                .iter()
                .any(|d| d["field"].as_str() == Some(*expected_field)),
            "expected diagnostic field `{expected_field}` for {filename}, got: {diagnostics:?}"
        );
    }

    Ok(())
}
