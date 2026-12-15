# Spec: Pinned Nickel Evaluator & Pure Preserves Core

- `kamacite-validate export-nickel-contracts` MUST evaluate `std.contract.from_predicate (fun s => std.string.is_match base.hex_pat s)` across relative imports without requiring `--evaluator-command` on NixOS hosts.
- The pure Preserves/`FunctionAddress`/`EvidenceChain` API MUST perform zero filesystem, process, network, or clock I/O.
