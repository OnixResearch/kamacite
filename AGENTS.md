# Agent Notes

## Repository purpose

`kamacite` defines the lossless interchange boundary for Nickel-authored configuration/contracts, Rust-owned adapters and validators, and bounded Steel Scheme predicates or probes.

## Lifecycle

Use native Cairn artifacts under `.cairn/` for product decisions:

- accepted specs: `.cairn/specs/`
- active changes: `.cairn/changes/`
- archived changes: `.cairn/archive/`

Run normal Rust and harness validation through Kamacite's repo-owned package and development shell:

```bash
nix develop . -c cargo test --workspace
nix run .#kamacite -- validate --root . --manifest fixtures/manifest.json
nix flake check
```

Run lifecycle validation through the packaged Cairn lifecycle tool input:

```bash
nix run .#lifecycle-validate -- --root .
```

## Format boundary

- Preserves is the canonical encoded IR candidate for Kamacite value/envelope identity.
- JSON is a compatibility projection only; do not treat JSON export as the authority for losslessness.
- MLIR is an architecture reference for dialect-style vocabularies, verifiers, attributes, locations, and receipt-producing passes; do not treat MLIR text or bytecode as Kamacite canonical IR.
- Use Kamacite-owned layering instead of another language's IR: source envelopes, canonical Preserves values, adapter descriptors, target artifacts, and receipts have separate identities and non-claims.
- Nickel remains the preferred human-authored contract/config language.
- Nickel integration must preserve source envelopes separately from `nickel export` projections; use Nickel's reference CLI/crates for evaluation semantics instead of reimplementing them.
- Rust owns pure validation cores, canonicalization, hashing, adapter DTOs, and receipts.
- Steel Scheme is bounded adapter/probe logic only; do not grant ambient filesystem, process, network, credential, clock, random, dylib, package-manager, or mutation authority by default.
- Steel integration should use explicit Engine/evaluator identity, typed host-function registration, declared built-in modules, module contracts, and deterministic receipts. Do not treat Steel bytecode, opaque closures, or JSON strings as Kamacite canonical IR.
- Kamacite owns algebraic-effect descriptors and receipts as canonical data: effect signatures, rows, summaries, handler descriptors, replay profiles, and effect-log projections. Do not treat this as a Kamacite evaluator, runtime, or host-authority grant; undeclared effects and capabilities fail closed.
- WebAssembly is an optional adapter/validator target, not Kamacite's IR. WASM inputs and outputs must remain Kamacite IR/source-envelope bytes plus deterministic receipts.
- LLVM is an optional compiled-target/provenance artifact, not Kamacite's IR. LLVM receipts must bind compiler version, target triple, optimization level, pass pipeline, debug-info availability, and BLAKE3 artifact hashes without claiming source losslessness or semantic equivalence.
- Rust MIR, rustc reports, GHC Core, STG, bytecode, interface files, object files, and compiler reports are target/provenance evidence only unless a later Cairn narrows their role.
- Use Haskell-inspired design discipline only as implementation guidance: pure core/effect shell, algebraic artifact alternatives, explicit effect data, law-based adapters, property-style fixtures, typed identity domains, and total diagnostics. Do not treat Haskell source, GHC Core, STG, bytecode, interface files, laziness, typeclass resolution, or monad terminology as Kamacite IR or receipt authority.
- Follow Unison-inspired identity discipline: canonical content owns identity; names, paths, aliases, and labels are metadata. Use BLAKE3 over Kamacite canonical bytes rather than adopting another language's hash format.
- Valence is the evidence/linkage integration target for Kamacite receipts; Kamacite still owns source preservation, value interchange, adapter classes, and round-trip claims.
- Octet is the checked Rust/provenance rail for future Kamacite Rust code; do not treat Octet findings as proof of Nickel/Rust/Steel semantic equivalence.

## Losslessness claims

Never claim arbitrary source-to-source translation across Nickel, Rust, and Steel. Preserve original source bytes and BLAKE3 hashes, then make narrower claims about parsed projections or constrained Kamacite IR values.

Do not call Kamacite a programming language unless a later Cairn change defines a human-authored syntax, grammar, evaluator, type rules, and semantics. Prefer "IR", "source-envelope format", "receipt contract", or "constrained policy vocabulary" for the current scope.

Every new conversion or validation behavior needs positive and negative fixtures before it is considered implemented.

## Cross-Repo Rising-Tide Mandate

- **Never work around upstream bugs locally — fix them upstream:** Whenever an experiment, workflow, or integration uncovers a bug, missing primitive, performance bottleneck, or ergonomic gap in any of our repositories (`OnixResearch/*`, `onixcomputer/*`, `brittonr/*` — including `lattice`, `kiln`, `mneme`, `cairn`, `vein`, `octet`, `noble-lang`, `onix-core`, `OnixOS`, `rsi-lab`, and all `*-lab` repos), spawn a dedicated swarm worker (with a narrow Kiln claim) to fix it upstream in that repository with regression tests and merge to `main`, then immediately update the consuming repository and verify end-to-end.
- **No silent local workarounds:** Do not leave permanent monkey-patches or copy-pasted fallbacks in one repo for defects that belong in another owned repo; every improvement compounds across the entire ecosystem (*rising tides raise all ships*).

## Lattice-First Orchestration Mandate

- **Orchestrate multi-step & multi-lab workflows in Lattice (`*.ncl`), not Python or Bash glue:** Whenever a workflow chains two or more stages, invokes multiple `OnixResearch/*-lab` or fleet binaries, fans out parallel checks/arms, or branches on pass/fail/promotion gates, author and run it as a typed **Lattice Nickel DAG (`*.ncl`)** via `lattice` (calling compiled Rust CLIs directly from Lattice nodes, using native `Condition`, `Merge(All)`, and `Merge(First)` edges) rather than writing sequential Python or Bash orchestrator scripts.
- **Keep leaf helpers thin and atomic:** Python or shell scripts are strictly for single-node atomic compute/adapters (e.g., thin JSON formatting, GPU worker kernels, or single-stage unit logic), never for multi-stage pipeline orchestration, ad-hoc retry loops, or stringing together multiple lab tools.
- **Fix Lattice upstream when orchestration hits a gap:** If a workflow cannot be expressed cleanly in Lattice (e.g., missing node policy, timeout/resume behavior, or conditional merge edge case), apply the **Cross-Repo Rising-Tide Mandate** — fix it upstream in `OnixResearch/lattice` with regression tests and merge to `main` instead of falling back to Python/Bash orchestration.
