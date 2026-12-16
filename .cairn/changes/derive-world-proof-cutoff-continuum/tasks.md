# Tasks: Derive-the-World Wave 11 — Proof-Carrying Language & Zero-Z3 Semantic Cutoff

## 1. Kamacite Proof-Cert & Pinned Preserves Interchange
- [x] 1.1 Extend `crates/kamacite-core/src/vein/audit.rs` and `validate-vein-proof-cert` to ingest `NobleRecipeV1` (`noble-recipe/v1`) and `SemanticCutoffDecision` receipts.
- [x] 1.2 Chain `vermilion` zero-Z3 Lean 4 kernel-checked obligation receipts (`axioms <= [propext, Classical.choice, Quot.sound]`) into `semantic-cutoff-cert-v1`.

## 2. Semantic Early Cutoff & Constant-Time Separation
- [x] 2.1 Verify `alpha_normalize_nssa_source` + `NobleRewriteTraceSem` cutoff hits reuse Mantle CAS outputs without re-executing downstream audits.
- [x] 2.2 Verify unproved rewrite rules (`E_RECIPE_UNPROVED_RULE`) and CT gate violations fail closed.

## 3. Diff-Time Rust<->Nickel & Algorithmic Drift Prevention
- [x] 3.1 Wire `cargo octet --diff-base --rust-nickel-drift --algo-equiv --fleet-index` into `derive-world-wave11-proof-cutoff.ncl` as a mandatory pre-cutoff gate.
