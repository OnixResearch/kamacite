# Fleet Canonical Contract Codegen, Preserves Envelopes, and CLI Contract Spine

## ADDED Requirements

### Requirement: Single-Source Multi-Target Fleet Domain Codegen
r[kamacite.fleet_spine.domain_codegen]

`crates/kamacite-core/src/vein/codegen.rs` and `crates/kamacite-cli/src/vein/commands.rs` MUST generate `#![no_std]` Rust (`domain_types.rs`), Lean 4 (`DomainTypesEquiv.lean`), and TypeScript (`domain_types.ts`) definitions deterministically from a single canonical Nickel contract schema covering all nine canonical fleet domain types: `RescueGuardPolicy`, `MantleSealPolicy`, `RisingTidePolicy`, `QuorumAuthPolicy`, `FleetTcbPins`, `SourceGateTrust`, `MantleGcLease`, `FlakeReplayRecord`, and `MantleRemoteBuilders`. Every generated target artifact MUST embed the canonical BLAKE3 digest of the input Nickel schema and MUST be byte-for-byte reproducible across runs and hosts.

#### Scenario: Identical canonical Nickel schema produces byte-identical Rust, Lean 4, and TypeScript artifacts
- GIVEN the canonical fleet Nickel contract schema defining all nine fleet domain types (`RescueGuardPolicy`, `MantleSealPolicy`, `RisingTidePolicy`, `QuorumAuthPolicy`, `FleetTcbPins`, `SourceGateTrust`, `MantleGcLease`, `FlakeReplayRecord`, `MantleRemoteBuilders`)
- WHEN `kamacite-validate vein generate-domain-types` executes twice in isolated environments
- THEN `domain_types.rs` (`#![no_std]`), `DomainTypesEquiv.lean`, and `domain_types.ts` are byte-for-byte identical, embed the exact same schema BLAKE3 digest, and pass target syntax/type checks

#### Scenario: Missing required domain type or schema drift fails closed
- GIVEN a Nickel contract bundle omitting one of the nine canonical fleet types or presenting a mismatched schema BLAKE3 digest against a consumer pin
- WHEN `generate_domain_types` validates the bundle
- THEN codegen fails closed with a structured diagnostic and emits zero partial output files

### Requirement: Policy Bitmask & Wire-Layout Equivalence Across Rust, Lean 4, and TypeScript
r[kamacite.fleet_spine.policy_bitmasks]

`crates/kamacite-core/src/vein/codegen.rs` MUST validate fixed-width `u32`/`u64` policy bitmasks, closed enum discriminants, and reserved-zero masks declared in canonical Nickel contracts (`RescueGuardPolicy`, `MantleSealPolicy`, `RisingTidePolicy`, `QuorumAuthPolicy`) before code generation. Codegen MUST reject overlapping bit positions, out-of-range bit shifts, and unmasked reserved bits fail-closed, and MUST emit matching bit constants, reserved-zero enforcement predicates, and Lean 4 equivalence lemmas in `DomainTypesEquiv.lean`.

#### Scenario: Overlapping policy bitmask or non-zero reserved bit specification fails closed
- GIVEN a Nickel policy bitmask contract declaring two distinct flags at bit position `4` OR omitting reserved-zero mask validation on unused upper bits
- WHEN `generate_domain_types` validates the policy layout
- THEN validation fails closed with a bitmask-layout diagnostic and refuses to emit Rust, Lean 4, or TypeScript outputs

#### Scenario: Generated Rust and Lean 4 bitmasks reject non-zero reserved bits identically
- GIVEN generated `RescueGuardPolicy` and `MantleSealPolicy` artifacts in `domain_types.rs` and `DomainTypesEquiv.lean`
- WHEN evaluated on a wire word with any reserved bit set to `1`
- THEN both the `#![no_std]` Rust validator and the Lean 4 predicate reject the word fail-closed

### Requirement: Canonical Fleet Preserves Envelopes (`vein_envelope` + `kamacite-preserves-packed-canonical-v2`)
r[kamacite.fleet_spine.preserves_envelopes]

`crates/kamacite-core/src/vein/envelope.rs` and `crates/kamacite-core/src/preserves/codec.rs` MUST define and verify canonical `vein_envelope` record schemas encoded strictly under `kamacite-preserves-packed-canonical-v2` (`kamacite-preserves-packed-canonical-v2-preserves-rs-5.0.0-rc.7`) for: (a) fleet TCB manifests (`FleetTcbPins`), (b) Rising-Tide receipts and schedules, (c) Mantle action results (`mantle-action-result`) and flake-replay bundles (`mantle.flake-replay`), and (d) Aspen GC leases/fences and Steel/Rust/Nickel state envelopes. Verification MUST reject non-canonical Preserves byte sequences, unknown schema labels, unknown trailing fields, and schema-digest mismatches fail-closed.

#### Scenario: Canonical fleet Preserves envelope round-trips with stable BLAKE3 identity
- GIVEN a typed fleet TCB manifest, Rising-Tide receipt, Mantle action result, flake-replay bundle, or Aspen GC lease record encoded via `encode_vein_preserves_record`
- WHEN decoded via `decode_vein_preserves_record` and re-encoded via `canonicalize_preserves`
- THEN the resulting bytes and BLAKE3 digest are identical to the original canonical Preserves payload

#### Scenario: Non-canonical Preserves bytes or unknown field fails closed
- GIVEN a Preserves payload containing non-canonical map ordering, trailing bytes, or an undeclared field in a fleet envelope
- WHEN presented to `verify_typed_preserves` or `decode_vein_preserves_record`
- THEN verification fails closed with a canonicalization or schema diagnostic and refuses admission

### Requirement: Canonical Compiler Evidence Envelopes (`NobleRecipeV1` + `semantic-cutoff-cert-v1`)
r[kamacite.fleet_spine.evidence_envelopes]

`crates/kamacite-core/src/vein/semantic_cutoff.rs` MUST encode and verify `NobleRecipeV1` and `semantic-cutoff-cert-v1` compiler evidence strictly as canonical `kamacite-preserves-packed-canonical-v2` envelopes bound to the canonical fleet schema BLAKE3 digest, enforcing the Vermilion zero-Z3 axiom ceiling (`{propext, Classical.choice, Quot.sound}`), fail-closed rejection of unproved rewrite rules (`E_RECIPE_UNPROVED_RULE`), and fail-closed rejection of constant-time gate violations (`CtGateViolation`).

#### Scenario: Valid `NobleRecipeV1` and `semantic-cutoff-cert-v1` envelope passes Vermilion axiom ceiling
- GIVEN a canonical Preserves `semantic-cutoff-cert-v1` envelope referencing a proved `NobleRecipeV1` whose Lean axioms are a subset of `{propext, Classical.choice, Quot.sound}` and carrying explicit `non_claims`
- WHEN verified by `crates/kamacite-core/src/vein/semantic_cutoff.rs`
- THEN verification emits `SEMANTIC_CUTOFF_PROOF=PASS` with bound canonical Preserves BLAKE3 identity

#### Scenario: Unproved rewrite rule or forbidden axiom fails closed
- GIVEN a `NobleRecipeV1` containing an unproved rewrite rule or a `semantic-cutoff-cert-v1` citing `Lean.ofReduceBool` or an external Z3 oracle axiom
- WHEN verified by `crates/kamacite-core/src/vein/semantic_cutoff.rs`
- THEN verification emits `SEMANTIC_CUTOFF_PROOF=FAIL` with `E_RECIPE_UNPROVED_RULE` or an axiom-ceiling diagnostic

### Requirement: Mandatory Explicit `non_claims` and Deterministic `migrate-preserves` Upgrade
r[kamacite.fleet_spine.non_claims_and_migration]

Every fleet Preserves envelope, codegen receipt, and compiler evidence artifact emitted or verified by Kamacite MUST carry a non-empty list of explicit `non_claims` describing what the artifact does NOT prove. `kamacite-validate migrate-preserves` (`crates/kamacite-cli/src/main.rs`) MUST deterministically migrate legacy JSON fleet manifests and receipts into canonical `kamacite-preserves-packed-canonical-v2` envelopes while rejecting inputs missing required fields or `non_claims`.

#### Scenario: Envelope with empty or missing `non_claims` fails closed
- GIVEN any fleet TCB manifest, Rising-Tide receipt, Mantle action result, Aspen GC lease, or `semantic-cutoff-cert-v1` envelope with an empty `non_claims` list
- WHEN passed to Kamacite envelope validation
- THEN validation fails closed and refuses to certify or migrate the artifact

#### Scenario: Legacy JSON receipt migrates deterministically via `migrate-preserves`
- GIVEN a valid legacy JSON Rising-Tide receipt or fleet TCB manifest with explicit `non_claims`
- WHEN converted using `kamacite-validate migrate-preserves`
- THEN the output is a canonical `kamacite-preserves-packed-canonical-v2` envelope whose BLAKE3 digest is reproducible across independent runs

### Requirement: Locked CLI/JSON Contract Verification Adapters for `onix-core`
r[kamacite.fleet_spine.cli_contract_adapters]

Kamacite MUST define a canonical `kamacite.cli-contract.v1` schema and export Nickel-evaluatable contract verification adapters (`crates/kamacite-cli/src/vein/nickel_hybrid.rs`, `crates/kamacite-cli/src/nickel/sandbox.rs`) locked to the CLI subcommand trees, accepted flags, and digest grammars (`b3:<64-hex>`, bare 64-hex BLAKE3) of `mantle`, `molten`, `onix`, and `kiln`. Evaluating an `onix-core` configuration against these adapters MUST reject unknown CLI flags, removed subcommands, or invalid digest formats at Nickel evaluation time.

#### Scenario: Valid `mantle`, `molten`, `onix`, and `kiln` invocations pass `onix-core` Nickel evaluation
- GIVEN locked `kamacite.cli-contract.v1` adapters for `mantle`, `molten`, `onix`, and `kiln` and an `onix-core` host manifest referencing valid flags and `b3:` digests
- WHEN evaluated via sandboxed Nickel evaluation
- THEN evaluation succeeds with zero contract violations and records the locked adapter BLAKE3 digests

#### Scenario: Drifted CLI flag or malformed digest fails `onix-core` build-time Nickel evaluation
- GIVEN an `onix-core` systemd unit `ExecStart` passing an undeclared flag to `mantle serve daemon` or an unprefixed/truncated digest where `b3:<64-hex>` is required
- WHEN evaluated against the locked Kamacite CLI contract adapters
- THEN Nickel evaluation fails closed before closure realization with an actionable contract violation identifying the offending binary, flag, or digest field
