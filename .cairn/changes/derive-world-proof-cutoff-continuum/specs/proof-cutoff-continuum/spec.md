# Proof-Carrying Language & Zero-Z3 Semantic Cutoff Specification

## Purpose

Defines the cross-repo semantic early-cutoff certificate, zero-Z3 Lean 4 obligation binding, and diff-time drift prevention contract for Derive-the-World Wave 11.

## Requirements

### Requirement: Proof-Carrying Semantic Early Cutoff
`kamacite` MUST only emit `SEMANTIC_CUTOFF_PROOF=PASS` when a `NobleRecipeV1` rewrite trace is backed by a verified `NobleRewriteTraceSem` proof, passes the separate constant-time gate, and validates cleanly under `validate-vein-proof-cert --cert-logical-path`.

#### Scenario: Alpha-rename triggers semantic early cutoff without spurious rebuild
- **GIVEN** a `.nssa` module whose alpha-canonicalized digest under `NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1` matches a previously sealed Mantle CAS recipe receipt
- **WHEN** `evaluate_semantic_early_cutoff` and `validate-vein-proof-cert` execute
- **THEN** downstream build and audit stages reuse the verified receipt and emit `SEMANTIC_CUTOFF_PROOF=PASS`.

#### Scenario: Unproved rewrite rule fails closed
- **GIVEN** a `NobleRecipeV1` referencing an unproved rewrite rule hash
- **WHEN** verification runs
- **THEN** it fails closed with `E_RECIPE_UNPROVED_RULE` and emits `SEMANTIC_CUTOFF_PROOF=FAIL`.

### Requirement: Zero-Z3 Axiom Ceiling for Vermilion Obligations
Proof receipts ingested from `brittonr/vermilion` MUST be verified strictly within the Lean 4 kernel with zero `sorry`, `admit`, `bv_decide`, or external Z3 oracle axioms (`axioms <= [propext, Classical.choice, Quot.sound]`).

#### Scenario: External solver axiom is rejected
- **GIVEN** a proof receipt containing an unapproved axiom outside `[propext, Classical.choice, Quot.sound]`
- **WHEN** `kamacite` audits the receipt
- **THEN** ingestion fails closed and blocks Wave 11 promotion.

### Requirement: Diff-Time Rust-Nickel and Algorithmic Drift Gate
Every Wave 11 promotion MUST pass `cargo octet --diff-base --rust-nickel-drift --algo-equiv` before sealing `WAVE11_VERDICT=PASS`.

#### Scenario: Rust-Nickel contract drift blocks cutoff
- **GIVEN** a diff that alters a Rust canonical digest validator without updating its paired Nickel contract
- **WHEN** `cargo octet --diff-base --rust-nickel-drift` executes
- **THEN** the gate rejects the diff and prevents `WAVE11_VERDICT=PASS`.
