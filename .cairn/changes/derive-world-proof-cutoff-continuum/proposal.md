# Change: Derive-the-World Wave 11 — Proof-Carrying Language & Zero-Z3 Semantic Cutoff

## Why

Waves 0–10 established content-addressed builds, formal convergence, hyper-store verification, autonomous fleet factories, Silicon-to-World cluster commits, and deterministic KVM execution. Yet purely byte-level early cutoff still triggers spurious downstream rebuilds and re-audits whenever an author performs an alpha-rename, semantics-preserving refactor, or proved rewrite trace.

Four downstream codebases now carry the exact real primitives to upgrade byte-level cutoff to **proof-carrying semantic early cutoff**:

1. **`OnixResearch/noble-lang` (`d65c7fb4`, `cebb07cb`, `e67ed695`, `0ac831ed`, `36b0908b`)**: Shipped `#![no_std] NobleRecipeV1` (`crates/noble-verify-core/src/recipe.rs`), 4-layer semantic early cutoff (`evaluate_semantic_early_cutoff`, `SemanticCutoffDecision`), `.nssa` alpha-normalization (`alpha_normalize_nssa_source`, `NSSA_ALPHA_CANON_DIGEST_DOMAIN_V1`), Mantle CAS recipe cache (`crates/noble-store-core/src/mantle_adapter.rs`), standing recipe runner + fat-`.npkg` builder (`crates/noble-lower/src/recipe_runner.rs`), and 2,573 lines of Lean 4 proved rewrite-trace semantics with a separate constant-time (CT) gate (`NobleRewriteTraceSem.lean`).
2. **`brittonr/vermilion` (`b285ab1`, `e73578c`, `ce38109`, `fe61e28`)**: Achieved 100% zero-Z3 kernel-checked Lean 4 core proofs (`lean/Vermilion/Obligations.lean`, zero `sorry`/`admit`/`bv_decide`, axioms strictly $\le$ `[propext, Classical.choice, Quot.sound]`), already verifying ChaosControl's `pvh_pt_audit` page-table obligations.
3. **`OnixResearch/kamacite` (`4093d86`, `2b8268f`, `0afdaad`, `ed9e173`)**: Chains `compiler-lab` audits into worktree-independent proof-cert receipts (`validate-vein-proof-cert --cert-logical-path`, `export-nickel-contracts`, `crates/kamacite-core/src/vein/audit.rs`) and pinned Nickel evaluation + pure Preserves core (`add-pinned-nickel-eval-and-pure-preserves-core`).
4. **`OnixResearch/octet` (`765496aa`, `1c96a558`, `1b880752`, `a78a224f`)**: Runs `vein-core` Wave 37 diff-time gates (`cargo octet --diff-base`, `--rust-nickel-drift`, `--algo-equiv / --semantic-drift`, `--fleet-index`).

## What Changes

Anchor Wave 11's cross-language proof-carrying interchange in `OnixResearch/kamacite`:
- Bind `NobleRecipeV1` + `SemanticCutoffDecision` + `NobleRewriteTraceSem` CT gate receipts into `kamacite`'s proof-cert interchange (`validate-vein-proof-cert`).
- Chain `vermilion` zero-Z3 Lean 4 kernel-checked proof obligations alongside `compiler-lab` `vein-equiv` audits into a single canonical `semantic-cutoff-cert-v1` receipt.
- Gate diff-time promotion on `cargo octet --diff-base --rust-nickel-drift --algo-equiv` so semantic refactors take early cutoff while any Rust↔Nickel or algorithmic drift fails closed.

## Impact

- Upstream dependencies in `kamacite`: `add-pinned-nickel-eval-and-pure-preserves-core`, `add-spacewasm-mvp-adapter-profile`, `add-wit-component-adapter-suite`.
- Downstream consumers: `OnixResearch/kiln` (`derive-world-proof-cutoff-continuum`, `derive-world-wave11-proof-cutoff.ncl`), `OnixResearch/noble-lang`, `brittonr/vermilion`, `OnixResearch/octet`, `OnixResearch/mantle`.
