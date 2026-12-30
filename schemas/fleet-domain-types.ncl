# Canonical Fleet Domain Types & Policy Bitmask Schema (`kamacite.domain-types-codegen.v1`).
#
# Single source of truth for `#![no_std]` Rust (`domain_types.rs`), TypeScript
# (`domain_types.ts`), and Lean 4 (`DomainTypesEquiv.lean`) definitions across
# the 7-repository Onix fleet (`kamacite`, `noble-lang`, `OnixOS`, `mantle`,
# `aspen`, `kiln`, and `onix-core`).
{
  # ---------------------------------------------------------------------------
  # Validated string domain types
  # ---------------------------------------------------------------------------
  Blake3Hex = "^[0-9a-f]{64}$",
  B3Digest = "^b3:[0-9a-f]{64}$",

  # ---------------------------------------------------------------------------
  # Closed wire enums & bounded integers
  # ---------------------------------------------------------------------------
  SymlinkClass = {
    __kamacite_type = "v1",
    kind = "enum",
    repr = "u8",
    doc = "Closed wire classification of filesystem entries for rescue and seal policy.",
    variants = [
      { name = "RegularFile", wire_name = "regular_file", discriminant = 0 },
      { name = "Directory", wire_name = "directory", discriminant = 1 },
      { name = "InternalSymlink", wire_name = "internal_symlink", discriminant = 2 },
      { name = "ExternalSymlink", wire_name = "external_symlink", discriminant = 3 },
      { name = "DanglingSymlink", wire_name = "dangling_symlink", discriminant = 4 },
    ],
  },

  RisingTideProvenanceClass = {
    __kamacite_type = "v1",
    kind = "enum",
    repr = "u8",
    doc = "Closed provenance class of a Rising-Tide verification receipt.",
    variants = [
      { name = "LoopbackUnit", wire_name = "loopback_unit", discriminant = 0 },
      { name = "CassetteReplay", wire_name = "cassette_replay", discriminant = 1 },
      {
        name = "DeterministicChaosControlVm",
        wire_name = "deterministic_chaos_control_vm",
        discriminant = 2,
      },
      { name = "FreshPhysicalHost", wire_name = "fresh_physical_host", discriminant = 3 },
      { name = "CrossHostLive", wire_name = "cross_host_live", discriminant = 4 },
    ],
  },

  QuorumThreshold = {
    __kamacite_type = "v1",
    kind = "bounded_int",
    width = "u8",
    min = 1,
    max = 16,
    doc = "Bounded threshold quorum approval count (1..=16).",
  },

  # ---------------------------------------------------------------------------
  # Policy bitmasks (u32 / u64 with explicit reserved-zero masks)
  # ---------------------------------------------------------------------------
  RescueGuardPolicy = {
    __kamacite_type = "v1",
    kind = "bitmask",
    width = "u64",
    endianness = "little",
    doc = "Rescue guard policy bitmask enforcing protected allowlist and recovery invariants.",
    flags = [
      {
        name = "PROTECTED_RESCUE_ALLOWLIST",
        bit = 0,
        doc = "Enforce protected rescue path allowlist.",
      },
      {
        name = "DENY_SYMLINK_TRAVERSAL",
        bit = 1,
        doc = "Reject symlink traversal outside the rescue root.",
      },
      {
        name = "REQUIRE_READONLY_BOOT",
        bit = 2,
        doc = "Require read-only boot partition mount during rescue.",
      },
      {
        name = "DENY_NETWORK_RECOVERY",
        bit = 3,
        doc = "Forbid ambient network access during local rescue recovery.",
      },
      {
        name = "REQUIRE_SIGNED_IMAGE",
        bit = 4,
        doc = "Require a verified TCB signature on the rescue image.",
      },
      {
        name = "AUDIT_ALL_OPERATIONS",
        bit = 5,
        doc = "Require canonical Preserves audit receipts for every rescue action.",
      },
    ],
    reserved_zero_mask = "0xffffffffffffffc0",
  },

  MantleSealPolicy = {
    __kamacite_type = "v1",
    kind = "bitmask",
    width = "u32",
    endianness = "little",
    doc = "Mantle seal verification policy bitmask.",
    flags = [
      {
        name = "REQUIRE_BLAKE3_DIGEST",
        bit = 0,
        doc = "Require canonical lowercase 64-hex BLAKE3 digests on outputs.",
      },
      {
        name = "DENY_FLOATING_INPUTS",
        bit = 1,
        doc = "Reject unlocked or floating flake inputs.",
      },
      {
        name = "REQUIRE_SANDBOX_ISOLATION",
        bit = 2,
        doc = "Enforce hermetic sandbox isolation for sealed builds.",
      },
      {
        name = "DENY_NETWORK_DURING_BUILD",
        bit = 3,
        doc = "Forbid network access inside sealed derivations.",
      },
      {
        name = "REQUIRE_SIGNATURE_VERIFY",
        bit = 4,
        doc = "Require cryptographic seal signature verification.",
      },
      {
        name = "REJECT_DANGLING_SYMLINKS",
        bit = 5,
        doc = "Reject dangling or escaping symlinks in sealed outputs.",
      },
    ],
    reserved_zero_mask = "0xffffffc0",
  },

  RisingTidePolicy = {
    __kamacite_type = "v1",
    kind = "bitmask",
    width = "u32",
    endianness = "little",
    doc = "Rising-Tide world promotion and anti-substitution policy bitmask.",
    flags = [
      {
        name = "REQUIRE_LOOPBACK_UNIT",
        bit = 0,
        doc = "Require LoopbackUnit provenance class receipt.",
      },
      {
        name = "REQUIRE_CASSETTE_REPLAY",
        bit = 1,
        doc = "Require CassetteReplay provenance class receipt.",
      },
      {
        name = "REQUIRE_CHAOS_CONTROL_VM",
        bit = 2,
        doc = "Require DeterministicChaosControlVm provenance class receipt.",
      },
      {
        name = "REQUIRE_FRESH_PHYSICAL_HOST",
        bit = 3,
        doc = "Require FreshPhysicalHost provenance class receipt.",
      },
      {
        name = "REQUIRE_CROSS_HOST_LIVE",
        bit = 4,
        doc = "Require CrossHostLive provenance class receipt.",
      },
      {
        name = "DENY_CLASS_SUBSTITUTION",
        bit = 5,
        doc = "Strictly forbid cross-class receipt substitution.",
      },
      {
        name = "REQUIRE_SIGNED_RECEIPTS",
        bit = 6,
        doc = "Require verified cryptographic signatures on promotion receipts.",
      },
      {
        name = "FAIL_CLOSED_ON_STALE_FENCE",
        bit = 7,
        doc = "Reject stale generation fence tokens fail-closed.",
      },
    ],
    reserved_zero_mask = "0xffffff00",
  },

  QuorumAuthPolicy = {
    __kamacite_type = "v1",
    kind = "bitmask",
    width = "u32",
    endianness = "little",
    doc = "Threshold quorum authorization and break-glass policy bitmask.",
    flags = [
      {
        name = "REQUIRE_THRESHOLD_QUORUM",
        bit = 0,
        doc = "Require threshold root quorum approval.",
      },
      {
        name = "REQUIRE_DISTINCT_CUSTODY_DOMAINS",
        bit = 1,
        doc = "Require approvers from distinct custody domains.",
      },
      {
        name = "ALLOW_OFFLINE_BREAKGLASS_LOCAL",
        bit = 2,
        doc = "Permit offline local break-glass recovery without network or raft.",
      },
      {
        name = "DENY_SELF_APPROVAL",
        bit = 3,
        doc = "Forbid requester self-approval toward quorum threshold.",
      },
      {
        name = "REQUIRE_EPHEMERAL_TTL_BOUND",
        bit = 4,
        doc = "Enforce bounded ephemeral lease TTL ceiling.",
      },
      {
        name = "REQUIRE_AUDIT_RECEIPT",
        bit = 5,
        doc = "Require canonical Preserves quorum audit receipt.",
      },
    ],
    reserved_zero_mask = "0xffffffc0",
  },

  # ---------------------------------------------------------------------------
  # Structured fleet records
  # ---------------------------------------------------------------------------
  FleetTcbPins = {
    __kamacite_type = "v1",
    kind = "record",
    schema_version = "kamacite.fleet-tcb-pins.v1",
    doc = "Canonical fleet TCB root pins binding bundle, meaning closure, LMS root, and policy bitmasks.",
    fields = [
      { name = "schema", type = "string" },
      { name = "bundle_blake3", type = { domain = "Blake3Hex" } },
      { name = "meaning_closure_blake3", type = { domain = "Blake3Hex" } },
      { name = "lms_root_pin", type = { domain = "Blake3Hex" } },
      { name = "rescue_guard_policy", type = { bitmask = "RescueGuardPolicy" } },
      { name = "mantle_seal_policy", type = { bitmask = "MantleSealPolicy" } },
      { name = "non_claims", type = { list = "string" } },
    ],
  },

  SourceGateTrust = {
    __kamacite_type = "v1",
    kind = "record",
    schema_version = "aspen.source-gate-trust.v2",
    doc = "Canonical source-gate-trust claim record verified against a PinnedTrustRoot.",
    fields = [
      { name = "schema", type = "string" },
      { name = "host", type = "string" },
      { name = "molten_bin_path", type = "string" },
      { name = "molten_bin_blake3", type = { domain = "Blake3Hex" } },
      { name = "fleet_tcb_ca_dir", type = "string" },
      { name = "fleet_tcb_pins_blake3", type = { domain = "Blake3Hex" } },
      { name = "claimed_signer_pubkey_hex", type = { domain = "Blake3Hex" } },
      { name = "quorum_auth_policy", type = { bitmask = "QuorumAuthPolicy" } },
      { name = "non_claims", type = { list = "string" } },
    ],
  },

  MantleGcLease = {
    __kamacite_type = "v1",
    kind = "record",
    schema_version = "aspen.mantle.gc-lease.v1",
    doc = "Aspen-owned active fleet build lease pinning Mantle store paths against garbage collection.",
    fields = [
      { name = "schema", type = "string" },
      { name = "lease_id", type = "string" },
      { name = "host", type = "string" },
      { name = "pinned_store_paths", type = { list = "string" } },
      { name = "created_at_ms", type = "u64" },
      { name = "expires_at_ms", type = "u64" },
    ],
  },

  FlakeReplayRecord = {
    __kamacite_type = "v1",
    kind = "record",
    schema_version = "aspen.mantle.flake-replay-index-entry.v1",
    doc = "Aspen-indexed flake-replay or debug-snapshot record binding a reproduction bundle digest.",
    fields = [
      { name = "replay_id", type = "string" },
      { name = "schema", type = "string" },
      { name = "host", type = "string" },
      { name = "repo", type = "string" },
      { name = "rev", type = "string" },
      { name = "target", type = "string" },
      { name = "bundle_blake3", type = { domain = "Blake3Hex" } },
      { name = "iroh_blob_ticket", type = "string" },
      { name = "fabric_time_ms", type = "u64" },
      { name = "non_claims", type = { list = "string" } },
    ],
  },

  MantleRemoteBuilders = {
    __kamacite_type = "v1",
    kind = "record",
    schema_version = "kamacite.mantle-remote-builders.v1",
    doc = "Canonical remote builder descriptor bound to Mantle seal policy and SSH host key digest.",
    fields = [
      { name = "schema", type = "string" },
      { name = "host", type = "string" },
      { name = "supported_systems", type = { list = "string" } },
      { name = "max_jobs", type = { bounded_u32 = { min = 1, max = 1024 } } },
      { name = "speed_factor", type = { bounded_u16 = { min = 1, max = 1000 } } },
      { name = "mandatory_features", type = { list = "string" } },
      { name = "seal_policy", type = { bitmask = "MantleSealPolicy" } },
      { name = "ssh_host_key_blake3", type = { domain = "Blake3Hex" } },
      { name = "non_claims", type = { list = "string" } },
    ],
  },
}
