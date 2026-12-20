## Context

Kamacite already anchors three key interchange capabilities in `crates/kamacite-core` and `crates/kamacite-cli`:

1. **`vein` Multi-Target Domain Codegen (`crates/kamacite-core/src/vein/codegen.rs`, commit `5cb8270`):** Parses Nickel string-refinement contracts (`parse_anchored_ascii_regex`) and deterministically generates `domain_types.rs` (`#![no_std]` Rust), `domain_types.ts` (TypeScript), and `DomainTypesEquiv.lean` (Lean 4) with content-addressed `GeneratedArtifactDigest` receipts (`DOMAIN_TYPES_CODEGEN_SCHEMA_VERSION = "kamacite.domain-types-codegen.v1"`).
2. **Pure Preserves Core & `vein_envelope` (`crates/kamacite-core/src/preserves/codec.rs` & `crates/kamacite-core/src/vein/envelope.rs`, commit `8b7cb98`):** Encodes, decodes, canonicalizes, and verifies records under `kamacite-preserves-packed-canonical-v2-preserves-rs-5.0.0-rc.7` without ambient filesystem/network side effects, paired with `kamacite-validate migrate-preserves` (`crates/kamacite-cli/src/main.rs`) and sandboxed Nickel evaluation (`crates/kamacite-cli/src/nickel/sandbox.rs`, `crates/kamacite-cli/src/vein/nickel_hybrid.rs`).
3. **Proof-Carrying Compiler Evidence (`crates/kamacite-core/src/vein/semantic_cutoff.rs`, commit `e599d6a`):** Encodes `SemanticCutoffCertV1` and ingests `NobleRecipeV1` inside canonical Preserves with explicit `non_claims`, Vermilion zero-Z3 axiom ceiling checks (`{propext, Classical.choice, Quot.sound}`), and fail-closed rejection on unproved rewrite rules or stale caller contracts.

Today, however, fleet policy bitmasks (such as `PROTECTED_RESCUE_ALLOWLIST`, `SymlinkClass` wire codes, Rising-Tide promotion flags, and quorum tier bits), cross-repo interchange envelopes (TCB manifests, Rising-Tide receipts, Mantle action results, flake-replay records, Aspen GC leases), and CLI flag/digest contracts still exist as independent, hand-maintained definitions across repositories. This design extends Kamacite's existing pure-core modules to serve as the single canonical spine for all three surfaces.

## Decisions

### Decision: Extend `vein/codegen.rs` Beyond Anchored Strings to Records, Enums, and Fixed-Width Policy Bitmasks

**Choice:** Extend `crates/kamacite-core/src/vein/codegen.rs` to lower structured Nickel contract records, closed tagged enums, bounded unsigned integer fields, and explicit `u64`/`u32` bitmask definitions (preserving exact bit positions, reserved-zero masks, and wire endianness) from a single canonical Nickel contract bundle into `#![no_std]` Rust (`domain_types.rs`), Lean 4 (`DomainTypesEquiv.lean`), and TypeScript (`domain_types.ts`). Define the canonical nine-type fleet catalog: `RescueGuardPolicy`, `MantleSealPolicy`, `RisingTidePolicy`, `QuorumAuthPolicy`, `FleetTcbPins`, `SourceGateTrust`, `MantleGcLease`, `FlakeReplayRecord`, and `MantleRemoteBuilders`.

**Rationale:** Anchored regex types alone cannot eliminate drift in the 64-byte/128-byte binary ABI structs and policy bitmasks shared between `noble-lang` `.nssa`/Lean 4 proofs, `OnixOS` `#![no_std]` decision cores, `mantle` seal gates, `aspen` GC lease evaluators, and UI/CLI TypeScript consumers. Generating Rust, Lean 4, and TypeScript from ONE Nickel source—and emitting a deterministic BLAKE3 schema digest embedded in every generated file—makes bit-position or enum-discriminant drift a compile-time failure across all 7 repos.

### Decision: Standardize All Fleet Interchange on `vein_envelope` + `kamacite-preserves-packed-canonical-v2`

**Choice:** Represent all fleet security, build, orchestration, and compiler evidence artifacts as typed `vein_envelope` records encoded under `kamacite-preserves-packed-canonical-v2`:
- Fleet TCB manifests (`kamacite.fleet-tcb-manifest.v1`) binding `FleetTcbPins`, bundle BLAKE3 digests, `meaning_closure_blake3`, and LMS root pins.
- Rising-Tide receipts and schedules (`kamacite.rising-tide-receipt.v1`, `kamacite.rising-tide-schedule.v1`) binding `RisingTidePolicy`, subject digests, and host non-substitution invariants.
- Mantle action results and flake-replay bundles (`kamacite.mantle-action-result.v1`, `kamacite.mantle-flake-replay.v1`, `kamacite.mantle-dag.v1`, `kamacite.mantle-seal-policy.v1`).
- Aspen GC leases/fences and Steel/Rust/Nickel state snapshots (`kamacite.aspen-gc-lease.v1`, `kamacite.aspen-state-envelope.v1`).
- Compiler proof evidence (`NobleRecipeV1` and `semantic-cutoff-cert-v1` in `crates/kamacite-core/src/vein/semantic_cutoff.rs`).

Every envelope MUST carry explicit non-empty `non_claims`, MUST round-trip identically through `encode_vein_preserves_record` / `decode_vein_preserves_record`, and MUST fail closed on non-canonical bytes, unknown trailing fields, or missing `non_claims`. Legacy JSON payloads migrate deterministically via `kamacite-validate migrate-preserves` and compatibility JSON projections are strictly derived, read-only views (never authoritative signing inputs).

**Rationale:** JSON canonicalization differences (map key ordering, whitespace, integer/float ambiguity, duplicate keys) cause subtle digest divergence across Rust, Nickel, Steel, and Lean consumers. Preserves binary packed canonical v2 has a single unique byte representation per semantic value, directly matching `crates/kamacite-core/src/preserves/codec.rs`, while mandatory `non_claims` prevent downstream gates from overclaiming what a receipt proves.

### Decision: Export Locked CLI/JSON Contract Verification Adapters for `onix-core` Build-Time Nickel Evaluation

**Choice:** Define a canonical `kamacite.cli-contract.v1` Preserves/Nickel descriptor schema and export verification adapters via `crates/kamacite-cli/src/vein/nickel_hybrid.rs` and `crates/kamacite-cli/src/vein/commands.rs` so `mantle`, `molten`, `onix`, and `kiln` publish locked CLI subcommand trees, accepted flags, argument type/digest contracts (such as `b3:<64-hex>` vs bare 64-hex BLAKE3), and output envelope schemas. `onix-core` imports these locked adapters during sandboxed Nickel evaluation (`crates/kamacite-cli/src/nickel/sandbox.rs`) to validate every emitted systemd unit `ExecStart` command line and configuration digest before closure realization.

**Rationale:** Broken flags in systemd unit `ExecStart=` lines (e.g., passing a renamed `mantle serve daemon` or `onix verify-tcb` flag or wrong digest prefix) currently survive build evaluation and fail only on live host activation. Checking invocations against Kamacite-locked CLI contracts during Nickel evaluation shifts those errors left to milliseconds at eval time.

### Decision: Pure-Core / Thin-Shell Discipline and Explicit Non-Claims

**Choice:** Keep all AST/schema lowering, bitmask layout validation, Preserves canonicalization, envelope verification, and CLI-contract matching inside pure, `#![no_std]`-compatible modules in `crates/kamacite-core/src/vein/` and `crates/kamacite-core/src/preserves/`. Confine filesystem I/O, Nickel subprocess sandboxing, and CLI arg parsing strictly to `crates/kamacite-cli/`. Stamp explicit `non_claims` on every generated codegen receipt, Preserves envelope, and CLI contract report.

**Rationale:** Preserves Kamacite's functional-core / imperative-shell boundary, guarantees deterministic byte-for-byte replay across Linux x86-64 and ARM64 hosts, and avoids expanding external tool trust boundaries.

## Risks / Trade-offs

- **Multi-Repo Schema Evolution Coordination:** Introducing a single canonical Nickel schema for 9 cross-fleet types could create lockstep upgrade friction across 7 repositories. Mitigation: version every schema (`*.v1`), embed the schema BLAKE3 digest in generated outputs and Preserves envelopes, and support deterministic `kamacite-validate migrate-preserves` transitions with dual-read migration fixtures during cutover.
- **Bitmask & Wire-Layout Expressiveness in Nickel:** Nickel lacks native fixed-width integer machine types (`u32`/`u64`). Mitigation: encode explicit bit-width, bit-offset, and reserved-zero metadata in the canonical Nickel contract schema and validate exhaustively (no overlapping bits, no out-of-range shifts, exact struct byte length) inside `crates/kamacite-core/src/vein/codegen.rs` before emitting Rust/Lean/TS code.
- **Sandboxed Nickel Evaluation Latency in `onix-core`:** Evaluating locked CLI contracts for 4 tools across all fleet hosts must remain fast. Mitigation: emit pre-validated, content-addressed Nickel contract modules (`vein export-nickel-contracts`) with pure predicate tables so `onix-core` validates invocations in milliseconds without spawning tool binaries at eval time.
- **Non-Claim Boundary Honesty:** Codegen equivalence (`DomainTypesEquiv.lean`) and CLI contract locking prove structural/schema conformance, not runtime implementation correctness of downstream binaries. Mitigation: require explicit `non_claims` on every emitted envelope and codegen receipt, failing closed when `non_claims` is empty or omitted.
