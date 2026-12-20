## Phase 1: Canonical Fleet Nickel Schema & Multi-Target Policy Codegen

- [ ] [serial] Extend `crates/kamacite-core/src/vein/codegen.rs` to support structured records, closed enums, bounded integers, and explicit `u32`/`u64` policy bitmasks with bit-overlap and reserved-zero validation, emitting deterministic `#![no_std]` Rust (`domain_types.rs`), Lean 4 (`DomainTypesEquiv.lean`), and TypeScript (`domain_types.ts`) with embedded BLAKE3 schema digests. r[kamacite.fleet_spine.domain_codegen] r[kamacite.fleet_spine.policy_bitmasks]
- [ ] [serial] Author the canonical fleet Nickel contract definitions for all nine domain types (`RescueGuardPolicy`, `MantleSealPolicy`, `RisingTidePolicy`, `QuorumAuthPolicy`, `FleetTcbPins`, `SourceGateTrust`, `MantleGcLease`, `FlakeReplayRecord`, `MantleRemoteBuilders`) and wire generation through `crates/kamacite-cli/src/vein/commands.rs` (`run_generate_domain_types`). r[kamacite.fleet_spine.domain_codegen] r[kamacite.fleet_spine.policy_bitmasks]
- [ ] [parallel] Add golden byte-for-byte cross-target parity tests and negative tests (overlapping bitmasks, non-zero reserved bits, invalid regexes, schema digest drift) in `crates/kamacite-core/src/vein/codegen.rs` and `crates/kamacite-cli/tests/vein-cli.rs`. r[kamacite.fleet_spine.domain_codegen] r[kamacite.fleet_spine.policy_bitmasks]

## Phase 2: Canonical Fleet Preserves Envelopes & Compiler Evidence

- [ ] [serial] Define canonical `vein_envelope` (`kamacite-preserves-packed-canonical-v2`) schemas and typed encode/decode/verify helpers in `crates/kamacite-core/src/vein/envelope.rs` and `crates/kamacite-core/src/preserves/codec.rs` for fleet TCB manifests, Rising-Tide receipts & schedules, Mantle action results & flake-replay bundles, and Aspen GC leases/fences & Steel/Rust/Nickel state snapshots. r[kamacite.fleet_spine.preserves_envelopes]
- [ ] [serial] Extend `crates/kamacite-core/src/vein/semantic_cutoff.rs` to bind `NobleRecipeV1` and `semantic-cutoff-cert-v1` compiler evidence envelopes to generated fleet schema digests, Vermilion zero-Z3 axiom ceilings (`{propext, Classical.choice, Quot.sound}`), and mandatory explicit `non_claims`. r[kamacite.fleet_spine.evidence_envelopes] r[kamacite.fleet_spine.non_claims_and_migration]
- [ ] [parallel] Extend `kamacite-validate migrate-preserves` (`crates/kamacite-cli/src/main.rs`) to migrate legacy fleet JSON receipts/manifests into canonical `kamacite-preserves-packed-canonical-v2` envelopes while rejecting non-canonical bytes, unknown fields, and empty `non_claims` fail-closed. r[kamacite.fleet_spine.preserves_envelopes] r[kamacite.fleet_spine.non_claims_and_migration]

## Phase 3: Locked CLI/JSON Contract Verification Adapters for `onix-core`

- [ ] [serial] Implement `kamacite.cli-contract.v1` descriptor validation and Nickel adapter export in `crates/kamacite-core/src/vein/audit.rs`, `crates/kamacite-cli/src/vein/nickel_hybrid.rs`, and `crates/kamacite-cli/src/nickel/sandbox.rs` covering `mantle`, `molten`, `onix`, and `kiln` subcommands, flags, and digest formats (`b3:` prefixed vs bare 64-hex BLAKE3). r[kamacite.fleet_spine.cli_contract_adapters]
- [ ] [parallel] Add positive and negative Nickel evaluation fixtures proving `onix-core` rejects unknown flags, mismatched subcommand schemas, and malformed digest prefixes at eval time with deterministic diagnostic codes. r[kamacite.fleet_spine.cli_contract_adapters]

## Phase 4: Verification Gate & Evidence Closeout

- [ ] [serial] Run `cargo test --locked -p kamacite-core -p kamacite-cli`, `cargo clippy --locked --no-deps --all-targets -- -D warnings`, `rustfmt --check`, and Cairn validation gates confirming zero warnings, zero regressions, and complete positive/negative fixture coverage across all requirements. r[kamacite.fleet_spine.domain_codegen] r[kamacite.fleet_spine.preserves_envelopes] r[kamacite.fleet_spine.evidence_envelopes] r[kamacite.fleet_spine.cli_contract_adapters]
