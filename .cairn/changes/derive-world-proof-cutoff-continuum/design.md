# Design: Wave 11 — Proof-Carrying Language & Zero-Z3 Semantic Cutoff

## Functional Derivation Contract

```text
semantic_cutoff_cert = H_cutoff(
    noble_recipe_v1_digest,
    nssa_alpha_canon_digest,
    noble_rewrite_trace_sem_lean_receipt,
    vermilion_zero_z3_obligation_receipt,
    kamacite_vein_proof_cert_receipt,
    octet_diff_base_drift_verdict
) -> SemanticCutoffDecision { ReuseDownstream(verified_root) | Rebuild | FailClosed(error_code) }
```

## Four Converging Pillars

1. **4-Layer Semantic Early Cutoff (`noble-verify-core/src/recipe.rs` + `NobleRewriteTraceSem.lean`)**:
   - Alpha-renames and proved rewrite traces canonicalize via `alpha_normalize_nssa_source` (`NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1`) and `evaluate_semantic_early_cutoff`.
   - Separate CT (constant-time) gate prevents timing-channel regressions from piggybacking on semantic equivalence.
   - Rejected unproved rules emit `E_RECIPE_UNPROVED_RULE` and stale caller contracts emit `E_RECIPE_STALE_CALLER_CONTRACT`.
2. **100% Zero-Z3 Rust Proof Obligations (`vermilion`)**:
   - `lean/Vermilion/Obligations.lean` proves Rust safety & hypervisor invariants (`pvh_pt_audit`) strictly within Lean 4's kernel (`<= [propext, Classical.choice, Quot.sound]`, zero Z3, zero `sorry`/`admit`/`bv_decide`).
3. **Worktree-Independent Proof-Cert Interchange (`kamacite`)**:
   - `validate-vein-proof-cert --cert-logical-path` and `export-nickel-contracts` normalize logical paths across ephemeral worktrees and bind pinned Nickel evaluation + pure Preserves bytes (`add-pinned-nickel-eval-and-pure-preserves-core`).
4. **Diff-Time Seam & Algorithmic Drift Gate (`octet`)**:
   - `cargo octet --diff-base --rust-nickel-drift --algo-equiv --fleet-index` verifies that no uncertified Rust↔Nickel contract drift or algorithmic divergence crosses the merge boundary.
