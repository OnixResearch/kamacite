# Design: Pinned Nickel Sandbox & Pure Preserves Core

1. **Nickel Evaluator Resolution**: Embed optional Nix store fallback path at build time (`KAMACITE_DEFAULT_NICKEL_BIN`) + `PATH`/`~/.nix-profile/bin/nickel` fallback while preserving explicit `--evaluator-command` override.
2. **Hybrid `from_predicate` Contract Export**: For top-level bindings whose value is a `std.contract.from_predicate` expression referencing `let`/imported constants, evaluate the referenced pattern expressions inside `nickel_sandbox` and attach both the evaluated regex string and source-envelope BLAKE3.
3. **Zero-I/O Pure Core**: Isolate `preserves_codec`, `function_address`, and `evidence_chain` behind a zero-I/O feature/crate so `vein-core` can depend on them without violating its zero-I/O invariant.
