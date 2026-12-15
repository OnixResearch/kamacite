# Tasks

- [ ] Add build-time Nix pin + automatic `nickel` resolution fallback to `kamacite-cli` (`export-nickel-contracts` & `verify-nickel-equivalence`).
- [ ] Support hybrid evaluation of `std.contract.from_predicate` bindings referencing imported/`let`-bound regex constants in `export-nickel-contracts`.
- [ ] Expose a zero-I/O pure crate or feature profile for `Preserves`, `FunctionAddress`, and `EvidenceChain`.
- [ ] Add positive/negative tests in `crates/kamacite-cli/tests/vein-cli.rs` and verify `cargo clippy --all-targets -- -D warnings`.
