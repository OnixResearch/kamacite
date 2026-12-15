# Proposal: Pin Nickel Evaluator in kamacite-validate and Expose Zero-I/O Preserves Core

## Why
Live Wave 40 dogfooding showed:
1. `kamacite-validate export-nickel-contracts` fails with `command nickel is unavailable` when `nickel` is not on ambient `PATH`.
2. `std.contract.from_predicate` lambdas referencing imported `let`-bound regexes cannot be serialized directly by `nickel export`.
3. Consumers like `vein-core` hand-assemble raw Preserves JSON maps because no zero-I/O pure Kamacite Preserves/identity crate profile is exported yet.

## What Changes
- Auto-resolve / Nix-pin the `nickel` binary inside `kamacite-validate` so `export-nickel-contracts` and `verify-nickel-equivalence` work without manual `--evaluator-command`.
- Extend `export-nickel-contracts` with hybrid AST+sandbox evaluation for `std.contract.from_predicate` bindings referencing imported/`let`-bound regexes.
- Expose a zero-I/O pure feature profile (or sub-crate) exporting canonical `Preserves`, `FunctionAddress`, and `EvidenceChain` types for `vein-core`, `compiler-lab`, `octet`, and `mneme`.
