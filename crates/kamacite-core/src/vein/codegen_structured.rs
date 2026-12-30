#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::assertion_density,
        tigerstyle::excessive_file_length,
        tigerstyle::function_length,
        tigerstyle::non_trait_imports,
        reason = "Pure zero-I/O structured schema codegen (policy bitmasks, closed enums, bounded integers, records) emitting #![no_std] Rust, TypeScript, and Lean 4."
    )
)]

//! Pure zero-I/O validation and multi-target code generation for structured
//! Nickel domain contracts:
//! - fixed-width `u32`/`u64` policy bitmasks with bit-overlap and reserved-zero
//!   fail-closed validation,
//! - closed tagged enums with explicit discriminants and wire names,
//! - bounded unsigned integers (`u8`/`u16`/`u32`/`u64`),
//! - structured records referencing domain types, bitmasks, enums, bounded
//!   integers, and other records.

#[cfg(feature = "std")]
use super::{
    REQUIREMENT_CODEGEN_INPUT, RecordFieldSpec, RecordFieldType, RecordSchemaSpec,
    escape_rust_string, field_type_needs, is_valid_snake_field_name, push_rust_doc_comment,
    render_record_rust_type, render_record_ts_check, render_record_ts_type,
    to_screaming_snake_case, validate_record_field_type,
};
use super::{REQUIREMENT_CODEGEN_NAME, normalize_type_name, sort_dedup_diagnostics};
use crate::diagnostic::{Diagnostic, DiagnosticCode};
#[cfg(feature = "std")]
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
#[cfg(feature = "std")]
use alloc::vec;
use alloc::vec::Vec;
#[cfg(feature = "std")]
use core::fmt::Write as _;
use serde::{Deserialize, Serialize};

/// Canonical sorted catalog of the nine fleet domain types required by
/// `kamacite.fleet_spine.domain_codegen`.
pub const CANONICAL_FLEET_DOMAIN_TYPES: &[&str] = &[
    "FlakeReplayRecord",
    "FleetTcbPins",
    "MantleGcLease",
    "MantleRemoteBuilders",
    "MantleSealPolicy",
    "QuorumAuthPolicy",
    "RescueGuardPolicy",
    "RisingTidePolicy",
    "SourceGateTrust",
];

const REQUIREMENT_CODEGEN_BITMASK: &str = "kamacite.fleet_spine.policy_bitmasks";
const REQUIREMENT_CODEGEN_STRUCTURED: &str = "kamacite.fleet_spine.domain_codegen";

/// Controls how `serde` derives and impls are emitted in generated Rust.
#[cfg(feature = "std")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RustSerdeMode {
    None,
    FeatureGated,
    Unconditional,
}

/// Fixed wire width of a policy bitmask (`u32` or `u64`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BitmaskWidth {
    U32,
    U64,
}

impl BitmaskWidth {
    pub const fn bits(self) -> u8 {
        match self {
            Self::U32 => 32,
            Self::U64 => 64,
        }
    }

    pub const fn all_bits_mask(self) -> u64 {
        match self {
            Self::U32 => u32::MAX as u64,
            Self::U64 => u64::MAX,
        }
    }

    pub const fn wire_byte_len(self) -> usize {
        match self {
            Self::U32 => 4,
            Self::U64 => 8,
        }
    }

    pub const fn rust_type(self) -> &'static str {
        match self {
            Self::U32 => "u32",
            Self::U64 => "u64",
        }
    }

    pub const fn lean_type(self) -> &'static str {
        match self {
            Self::U32 => "UInt32",
            Self::U64 => "UInt64",
        }
    }
}

/// Explicit wire byte-order for fixed-width policy bitmask encoding.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BitmaskEndianness {
    #[default]
    Little,
    Big,
}

/// One flag bit declaration inside a [`PolicyBitmaskSpec`].
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct BitmaskFlagSpec {
    pub name: String,
    pub bit: u8,
    #[serde(default)]
    pub doc: Option<String>,
}

/// Canonical policy bitmask contract specification.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct PolicyBitmaskSpec {
    pub type_name: String,
    pub width: BitmaskWidth,
    #[serde(default)]
    pub endianness: BitmaskEndianness,
    pub flags: Vec<BitmaskFlagSpec>,
    /// Must be explicitly declared and equal `width.all_bits_mask() & !defined_mask`.
    pub reserved_zero_mask: Option<u64>,
    #[serde(default)]
    pub doc: Option<String>,
}

/// Validated policy bitmask with guaranteed non-overlapping bits and exact
/// reserved-zero partition (`defined_mask ^ reserved_zero_mask == all_bits`).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ValidatedBitmask {
    pub spec: PolicyBitmaskSpec,
    pub defined_mask: u64,
    pub reserved_zero_mask: u64,
}

/// Explicit integer representation width for a [`ClosedEnumSpec`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EnumReprWidth {
    #[default]
    U8,
    U16,
    U32,
}

impl EnumReprWidth {
    pub const fn max_value(self) -> u32 {
        match self {
            Self::U8 => u8::MAX as u32,
            Self::U16 => u16::MAX as u32,
            Self::U32 => u32::MAX,
        }
    }

    pub const fn rust_type(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
        }
    }

    pub const fn lean_type(self) -> &'static str {
        match self {
            Self::U8 => "UInt8",
            Self::U16 => "UInt16",
            Self::U32 => "UInt32",
        }
    }
}

/// One variant entry in a [`ClosedEnumSpec`].
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct EnumVariantSpec {
    pub name: String,
    pub wire_name: String,
    pub discriminant: u32,
    #[serde(default)]
    pub doc: Option<String>,
}

/// Closed tagged enum contract specification.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ClosedEnumSpec {
    pub type_name: String,
    #[serde(default)]
    pub repr_width: EnumReprWidth,
    pub variants: Vec<EnumVariantSpec>,
    #[serde(default)]
    pub doc: Option<String>,
}

/// Unsigned integer width for a [`BoundedIntSpec`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BoundedIntWidth {
    U8,
    U16,
    U32,
    U64,
}

impl BoundedIntWidth {
    pub const fn max_value(self) -> u64 {
        match self {
            Self::U8 => u8::MAX as u64,
            Self::U16 => u16::MAX as u64,
            Self::U32 => u32::MAX as u64,
            Self::U64 => u64::MAX,
        }
    }

    pub const fn rust_type(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
        }
    }

    pub const fn lean_type(self) -> &'static str {
        match self {
            Self::U8 => "UInt8",
            Self::U16 => "UInt16",
            Self::U32 => "UInt32",
            Self::U64 => "UInt64",
        }
    }

    pub const fn lean_le_lemma(self) -> &'static str {
        match self {
            Self::U8 => "UInt8.le_iff_toNat_le",
            Self::U16 => "UInt16.le_iff_toNat_le",
            Self::U32 => "UInt32.le_iff_toNat_le",
            Self::U64 => "UInt64.le_iff_toNat_le",
        }
    }
}

/// Bounded unsigned integer newtype contract specification.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct BoundedIntSpec {
    pub type_name: String,
    pub width: BoundedIntWidth,
    pub min: u64,
    pub max: u64,
    #[serde(default)]
    pub doc: Option<String>,
}

/// Parsed structured contract kind admitted inside `generate_domain_types`.
#[cfg(feature = "std")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum StructuredTypeSpec {
    Bitmask(ValidatedBitmask),
    Enum(ClosedEnumSpec),
    BoundedInt(BoundedIntSpec),
    Record(RecordSchemaSpec),
}

#[cfg(feature = "std")]
impl StructuredTypeSpec {
    pub(super) fn display_pattern(&self) -> String {
        match self {
            Self::Bitmask(bm) => format!(
                "bitmask:{}:defined={}:reserved={}",
                bm.spec.width.rust_type(),
                format_hex_compact(bm.spec.width, bm.defined_mask),
                format_hex_compact(bm.spec.width, bm.reserved_zero_mask),
            ),
            Self::Enum(en) => format!(
                "enum:{}:variants={}",
                en.repr_width.rust_type(),
                en.variants.len()
            ),
            Self::BoundedInt(bi) => {
                format!(
                    "bounded_int:{}:{}..={}",
                    bi.width.rust_type(),
                    bi.min,
                    bi.max
                )
            }
            Self::Record(rec) => match rec.schema_version.as_deref() {
                Some(ver) => format!("record:fields={}:schema={ver}", rec.fields.len()),
                None => format!("record:fields={}", rec.fields.len()),
            },
        }
    }
}

/// Validates a [`PolicyBitmaskSpec`] fail-closed, rejecting empty flag sets,
/// invalid or duplicate flag names, out-of-range bit positions, overlapping
/// bits, omitted `reserved_zero_mask`, and unmasked unused bits.
pub fn validate_policy_bitmask(
    spec: &PolicyBitmaskSpec,
) -> Result<ValidatedBitmask, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    validate_canonical_pascal_type_name(
        &spec.type_name,
        "vein.codegen.bitmask.type_name",
        &mut diagnostics,
    );

    if spec.flags.is_empty() {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::MissingInput,
                REQUIREMENT_CODEGEN_BITMASK,
                "vein.codegen.bitmask.flags",
                "policy bitmask must declare at least one flag bit",
            )
            .with_detail("type_name", spec.type_name.clone()),
        );
    }

    let mut defined_mask = 0u64;
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut seen_bits: BTreeMap<u8, String> = BTreeMap::new();

    for flag in &spec.flags {
        if !is_valid_screaming_flag_name(&flag.name) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.bitmask.flag_name",
                    "bitmask flag name must be a valid non-reserved ASCII SCREAMING_SNAKE_CASE identifier",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("flag", flag.name.clone()),
            );
        } else if !seen_names.insert(flag.name.clone()) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.bitmask.flag_name",
                    "duplicate flag name in policy bitmask",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("flag", flag.name.clone()),
            );
        }

        if flag.bit >= spec.width.bits() {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.bitmask.bit_range",
                    format!(
                        "bitmask flag `{}` bit position {} exceeds {}-bit width",
                        flag.name,
                        flag.bit,
                        spec.width.bits()
                    ),
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("flag", flag.name.clone())
                .with_detail("bit", flag.bit.to_string()),
            );
            continue;
        }

        if let Some(previous) = seen_bits.insert(flag.bit, flag.name.clone()) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.bitmask.bit_overlap",
                    format!(
                        "overlapping policy bitmask position {}: both `{previous}` and `{}` claim bit {}",
                        flag.bit, flag.name, flag.bit
                    ),
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("bit", flag.bit.to_string())
                .with_detail("first_flag", previous)
                .with_detail("second_flag", flag.name.clone()),
            );
            continue;
        }

        defined_mask |= 1u64 << u32::from(flag.bit);
    }

    let width_mask = spec.width.all_bits_mask();
    let expected_reserved = width_mask & !defined_mask;
    let reserved_zero_mask = match spec.reserved_zero_mask {
        None => {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::MissingInput,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.bitmask.reserved_zero_mask",
                    "policy bitmask must explicitly declare `reserved_zero_mask` covering all unused bits",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail(
                    "expected_reserved_zero_mask",
                    format_hex_compact(spec.width, expected_reserved),
                ),
            );
            0
        }
        Some(declared) => {
            if (declared & !width_mask) != 0 {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::UnsupportedClaim,
                        REQUIREMENT_CODEGEN_BITMASK,
                        "vein.codegen.bitmask.reserved_zero_mask",
                        format!(
                            "reserved_zero_mask exceeds {}-bit width for `{}`",
                            spec.width.bits(),
                            spec.type_name
                        ),
                    )
                    .with_detail("type_name", spec.type_name.clone())
                    .with_detail("actual", format!("0x{declared:x}")),
                );
            } else if (declared & defined_mask) != 0 {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::DuplicateArtifactIdentity,
                        REQUIREMENT_CODEGEN_BITMASK,
                        "vein.codegen.bitmask.reserved_zero_mask",
                        "reserved_zero_mask overlaps one or more defined policy flag bits",
                    )
                    .with_detail("type_name", spec.type_name.clone())
                    .with_detail(
                        "overlap",
                        format_hex_compact(spec.width, declared & defined_mask),
                    ),
                );
            } else if declared != expected_reserved {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::NonCanonicalInput,
                        REQUIREMENT_CODEGEN_BITMASK,
                        "vein.codegen.bitmask.reserved_zero_mask",
                        "reserved_zero_mask leaves unused policy bits unmasked",
                    )
                    .with_detail("type_name", spec.type_name.clone())
                    .with_detail(
                        "expected",
                        format_hex_compact(spec.width, expected_reserved),
                    )
                    .with_detail("actual", format_hex_compact(spec.width, declared)),
                );
            }
            declared
        }
    };

    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }

    Ok(ValidatedBitmask {
        spec: spec.clone(),
        defined_mask,
        reserved_zero_mask,
    })
}

/// Validates a [`ClosedEnumSpec`] fail-closed, rejecting empty variant lists,
/// invalid or duplicate variant/wire names, duplicate discriminants, or
/// discriminants exceeding `repr_width`.
pub fn validate_closed_enum(spec: &ClosedEnumSpec) -> Result<(), Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    validate_canonical_pascal_type_name(
        &spec.type_name,
        "vein.codegen.enum.type_name",
        &mut diagnostics,
    );

    if spec.variants.is_empty() {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::MissingInput,
                REQUIREMENT_CODEGEN_BITMASK,
                "vein.codegen.enum.variants",
                "closed enum must declare at least one variant",
            )
            .with_detail("type_name", spec.type_name.clone()),
        );
    }

    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut seen_wires: BTreeSet<String> = BTreeSet::new();
    let mut seen_discriminants: BTreeSet<u32> = BTreeSet::new();
    let max_disc = spec.repr_width.max_value();

    for variant in &spec.variants {
        match normalize_type_name(&variant.name) {
            Ok(normalized) if normalized == variant.name => {
                if !seen_names.insert(variant.name.clone()) {
                    diagnostics.push(
                        Diagnostic::new(
                            DiagnosticCode::DuplicateArtifactIdentity,
                            REQUIREMENT_CODEGEN_BITMASK,
                            "vein.codegen.enum.variant_name",
                            "duplicate variant name in closed enum",
                        )
                        .with_detail("type_name", spec.type_name.clone())
                        .with_detail("variant", variant.name.clone()),
                    );
                }
            }
            Ok(expected) => {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::NonCanonicalInput,
                        REQUIREMENT_CODEGEN_BITMASK,
                        "vein.codegen.enum.variant_name",
                        "enum variant name must be canonical PascalCase",
                    )
                    .with_detail("type_name", spec.type_name.clone())
                    .with_detail("variant", variant.name.clone())
                    .with_detail("expected", expected),
                );
            }
            Err(diag) => {
                diagnostics.push(diag.with_detail("type_name", spec.type_name.clone()));
            }
        }

        if !is_valid_wire_name(&variant.wire_name) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.enum.wire_name",
                    "enum variant wire_name must be a non-empty lowercase ASCII identifier",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("wire_name", variant.wire_name.clone()),
            );
        } else if !seen_wires.insert(variant.wire_name.clone()) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.enum.wire_name",
                    "duplicate variant wire_name in closed enum",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("wire_name", variant.wire_name.clone()),
            );
        }

        if variant.discriminant > max_disc {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.enum.discriminant",
                    format!(
                        "enum variant `{}` discriminant {} exceeds {} maximum ({max_disc})",
                        variant.name,
                        variant.discriminant,
                        spec.repr_width.rust_type()
                    ),
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("variant", variant.name.clone()),
            );
        } else if !seen_discriminants.insert(variant.discriminant) {
            diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::DuplicateArtifactIdentity,
                    REQUIREMENT_CODEGEN_BITMASK,
                    "vein.codegen.enum.discriminant",
                    "duplicate discriminant in closed enum",
                )
                .with_detail("type_name", spec.type_name.clone())
                .with_detail("discriminant", variant.discriminant.to_string()),
            );
        }
    }

    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }
    Ok(())
}

/// Validates a [`BoundedIntSpec`] fail-closed, rejecting invalid type names,
/// inverted ranges (`min > max`), and upper bounds exceeding the declared
/// unsigned integer width.
pub fn validate_bounded_int(spec: &BoundedIntSpec) -> Result<(), Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    validate_canonical_pascal_type_name(
        &spec.type_name,
        "vein.codegen.bounded_int.type_name",
        &mut diagnostics,
    );

    if spec.min > spec.max {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::NonCanonicalInput,
                REQUIREMENT_CODEGEN_STRUCTURED,
                "vein.codegen.bounded_int.bounds",
                format!(
                    "bounded integer `{}` min ({}) must be <= max ({})",
                    spec.type_name, spec.min, spec.max
                ),
            )
            .with_detail("type_name", spec.type_name.clone()),
        );
    }
    let width_max = spec.width.max_value();
    if spec.max > width_max {
        diagnostics.push(
            Diagnostic::new(
                DiagnosticCode::UnsupportedClaim,
                REQUIREMENT_CODEGEN_STRUCTURED,
                "vein.codegen.bounded_int.bounds",
                format!(
                    "bounded integer `{}` max ({}) exceeds {} maximum ({width_max})",
                    spec.type_name,
                    spec.max,
                    spec.width.rust_type()
                ),
            )
            .with_detail("type_name", spec.type_name.clone()),
        );
    }

    if !diagnostics.is_empty() {
        return Err(sort_dedup_diagnostics(diagnostics));
    }
    Ok(())
}

fn validate_canonical_pascal_type_name(
    type_name: &str,
    field: &'static str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match normalize_type_name(type_name) {
        Ok(normalized) => {
            if normalized != type_name {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::NonCanonicalInput,
                        REQUIREMENT_CODEGEN_NAME,
                        field,
                        "type name must already be canonical PascalCase",
                    )
                    .with_detail("type_name", type_name.to_string())
                    .with_detail("expected", normalized),
                );
            }
        }
        Err(diag) => diagnostics.push(diag),
    }
}

fn is_valid_screaming_flag_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return false;
    }
    !matches!(
        name,
        "WIDTH_BITS" | "DEFINED_MASK" | "RESERVED_ZERO_MASK" | "SCHEMA_BLAKE3" | "PATTERN" | "ALL"
    )
}

fn is_valid_wire_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn format_hex_compact(width: BitmaskWidth, value: u64) -> String {
    match width {
        BitmaskWidth::U32 => format!("0x{:08x}", value as u32),
        BitmaskWidth::U64 => format!("0x{value:016x}"),
    }
}

#[cfg(feature = "std")]
pub(super) use std_codegen::{
    parse_structured_type_binding, render_lean_structured_cert, render_rust_structured_item,
    render_ts_structured_item, structured_rust_import_needs, validate_bundle_record_references,
};

#[cfg(feature = "std")]
mod std_codegen {
    use super::*;

    // ---------------------------------------------------------------------------
    // Parsing `__kamacite_type = "v1"` evaluated Nickel JSON payloads
    // ---------------------------------------------------------------------------

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawMaskValue {
        Integer(u64),
        HexString(String),
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawBitmaskPayload {
        #[serde(rename = "__kamacite_type")]
        _version: String,
        #[serde(rename = "kind")]
        _kind: String,
        width: String,
        #[serde(default)]
        endianness: Option<String>,
        #[serde(default)]
        doc: Option<String>,
        flags: Vec<BitmaskFlagSpec>,
        #[serde(default)]
        reserved_zero_mask: Option<RawMaskValue>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawEnumPayload {
        #[serde(rename = "__kamacite_type")]
        _version: String,
        #[serde(rename = "kind")]
        _kind: String,
        #[serde(default)]
        repr: Option<String>,
        #[serde(default)]
        doc: Option<String>,
        variants: Vec<EnumVariantSpec>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawBoundedIntPayload {
        #[serde(rename = "__kamacite_type")]
        _version: String,
        #[serde(rename = "kind")]
        _kind: String,
        width: String,
        min: u64,
        max: u64,
        #[serde(default)]
        doc: Option<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawRecordFieldPayload {
        name: String,
        #[serde(rename = "type")]
        field_type: serde_json::Value,
        #[serde(default)]
        doc: Option<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawRecordPayload {
        #[serde(rename = "__kamacite_type")]
        _version: String,
        #[serde(rename = "kind")]
        _kind: String,
        #[serde(default)]
        schema_version: Option<String>,
        #[serde(default)]
        doc: Option<String>,
        fields: Vec<RawRecordFieldPayload>,
    }

    /// Parses an evaluated Nickel JSON binding tagged with `__kamacite_type = "v1"`.
    /// Returns `None` if the binding does not carry `__kamacite_type`.
    pub fn parse_structured_type_binding(
        binding_name: &str,
        source_path: &str,
        value_json: &str,
    ) -> Option<Result<StructuredTypeSpec, Vec<Diagnostic>>> {
        let parsed_value: serde_json::Value = serde_json::from_str(value_json).ok()?;
        let obj = parsed_value.as_object()?;
        let version_val = obj.get("__kamacite_type")?;

        let type_err = |field: &'static str, message: String| {
            vec![
                Diagnostic::new(
                    DiagnosticCode::UnsupportedClaim,
                    REQUIREMENT_CODEGEN_STRUCTURED,
                    field,
                    message,
                )
                .with_detail("binding", binding_name.to_string())
                .with_detail("path", source_path.to_string()),
            ]
        };

        let Some(version) = version_val.as_str() else {
            return Some(Err(type_err(
                "vein.codegen.structured.version",
                "`__kamacite_type` must be a string version tag".to_string(),
            )));
        };
        if version != "v1" {
            return Some(Err(type_err(
                "vein.codegen.structured.version",
                format!("unsupported `__kamacite_type` version `{version}`"),
            )));
        }
        let Some(kind) = obj.get("kind").and_then(serde_json::Value::as_str) else {
            return Some(Err(type_err(
            "vein.codegen.structured.kind",
            "structured contract missing string `kind` (`bitmask`, `enum`, `bounded_int`, or `record`)"
                .to_string(),
        )));
        };

        let type_name = match normalize_type_name(binding_name) {
            Ok(name) => name,
            Err(diag) => return Some(Err(vec![diag])),
        };

        match kind {
            "bitmask" => Some(parse_bitmask_payload(&type_name, parsed_value, &type_err)),
            "enum" => Some(parse_enum_payload(&type_name, parsed_value, &type_err)),
            "bounded_int" => Some(parse_bounded_int_payload(
                &type_name,
                parsed_value,
                &type_err,
            )),
            "record" => Some(parse_record_payload(&type_name, parsed_value, &type_err)),
            other => Some(Err(type_err(
                "vein.codegen.structured.kind",
                format!("unsupported structured contract kind `{other}`"),
            ))),
        }
    }

    fn parse_bitmask_payload(
        type_name: &str,
        value: serde_json::Value,
        type_err: &dyn Fn(&'static str, String) -> Vec<Diagnostic>,
    ) -> Result<StructuredTypeSpec, Vec<Diagnostic>> {
        let raw: RawBitmaskPayload = serde_json::from_value(value).map_err(|error| {
            type_err(
                "vein.codegen.bitmask",
                format!("malformed bitmask contract payload: {error}"),
            )
        })?;
        let width = match raw.width.as_str() {
            "u32" => BitmaskWidth::U32,
            "u64" => BitmaskWidth::U64,
            other => {
                return Err(type_err(
                    "vein.codegen.bitmask.width",
                    format!("unsupported bitmask width `{other}`; expected `u32` or `u64`"),
                ));
            }
        };
        let endianness = match raw.endianness.as_deref() {
            None | Some("little") => BitmaskEndianness::Little,
            Some("big") => BitmaskEndianness::Big,
            Some(other) => {
                return Err(type_err(
                    "vein.codegen.bitmask.endianness",
                    format!("unsupported bitmask endianness `{other}`; expected `little` or `big`"),
                ));
            }
        };
        let reserved_zero_mask = match raw.reserved_zero_mask {
            None => None,
            Some(RawMaskValue::Integer(n)) => Some(n),
            Some(RawMaskValue::HexString(hex)) => Some(
                parse_hex_u64(&hex)
                    .map_err(|msg| type_err("vein.codegen.bitmask.reserved_zero_mask", msg))?,
            ),
        };
        let spec = PolicyBitmaskSpec {
            type_name: type_name.to_string(),
            width,
            endianness,
            flags: raw.flags,
            reserved_zero_mask,
            doc: raw.doc,
        };
        let validated = validate_policy_bitmask(&spec)?;
        Ok(StructuredTypeSpec::Bitmask(validated))
    }

    fn parse_hex_u64(raw: &str) -> Result<u64, String> {
        let Some(hex_body) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) else {
            return Err(format!(
                "reserved_zero_mask string `{raw}` must start with `0x`"
            ));
        };
        let cleaned: String = hex_body.chars().filter(|&c| c != '_').collect();
        if cleaned.is_empty()
            || cleaned.len() > 16
            || !cleaned.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(format!(
                "reserved_zero_mask `{raw}` is not a valid 64-bit hexadecimal mask"
            ));
        }
        u64::from_str_radix(&cleaned, 16)
            .map_err(|error| format!("reserved_zero_mask `{raw}` parse error: {error}"))
    }

    fn parse_enum_payload(
        type_name: &str,
        value: serde_json::Value,
        type_err: &dyn Fn(&'static str, String) -> Vec<Diagnostic>,
    ) -> Result<StructuredTypeSpec, Vec<Diagnostic>> {
        let raw: RawEnumPayload = serde_json::from_value(value).map_err(|error| {
            type_err(
                "vein.codegen.enum",
                format!("malformed closed enum contract payload: {error}"),
            )
        })?;
        let repr_width = match raw.repr.as_deref() {
            None | Some("u8") => EnumReprWidth::U8,
            Some("u16") => EnumReprWidth::U16,
            Some("u32") => EnumReprWidth::U32,
            Some(other) => {
                return Err(type_err(
                    "vein.codegen.enum.repr",
                    format!("unsupported enum repr `{other}`; expected `u8`, `u16`, or `u32`"),
                ));
            }
        };
        let spec = ClosedEnumSpec {
            type_name: type_name.to_string(),
            repr_width,
            variants: raw.variants,
            doc: raw.doc,
        };
        validate_closed_enum(&spec)?;
        Ok(StructuredTypeSpec::Enum(spec))
    }

    fn parse_bounded_int_payload(
        type_name: &str,
        value: serde_json::Value,
        type_err: &dyn Fn(&'static str, String) -> Vec<Diagnostic>,
    ) -> Result<StructuredTypeSpec, Vec<Diagnostic>> {
        let raw: RawBoundedIntPayload = serde_json::from_value(value).map_err(|error| {
            type_err(
                "vein.codegen.bounded_int",
                format!("malformed bounded integer contract payload: {error}"),
            )
        })?;
        let width = match raw.width.as_str() {
            "u8" => BoundedIntWidth::U8,
            "u16" => BoundedIntWidth::U16,
            "u32" => BoundedIntWidth::U32,
            "u64" => BoundedIntWidth::U64,
            other => {
                return Err(type_err(
                    "vein.codegen.bounded_int.width",
                    format!(
                        "unsupported bounded integer width `{other}`; expected `u8`, `u16`, `u32`, or `u64`"
                    ),
                ));
            }
        };
        let spec = BoundedIntSpec {
            type_name: type_name.to_string(),
            width,
            min: raw.min,
            max: raw.max,
            doc: raw.doc,
        };
        validate_bounded_int(&spec)?;
        Ok(StructuredTypeSpec::BoundedInt(spec))
    }

    fn parse_record_payload(
        type_name: &str,
        value: serde_json::Value,
        type_err: &dyn Fn(&'static str, String) -> Vec<Diagnostic>,
    ) -> Result<StructuredTypeSpec, Vec<Diagnostic>> {
        let raw: RawRecordPayload = serde_json::from_value(value).map_err(|error| {
            type_err(
                "vein.codegen.record",
                format!("malformed record contract payload: {error}"),
            )
        })?;
        let mut fields = Vec::with_capacity(raw.fields.len());
        for raw_field in raw.fields {
            let field_type = parse_record_field_type_json(&raw_field.name, &raw_field.field_type)
                .map_err(|msg| type_err("vein.codegen.record.field_type", msg))?;
            fields.push(RecordFieldSpec {
                name: raw_field.name,
                field_type,
                doc: raw_field.doc,
            });
        }
        let spec = RecordSchemaSpec {
            type_name: type_name.to_string(),
            schema_version: raw.schema_version,
            doc: raw.doc,
            fields,
        };
        validate_record_spec_local(&spec)?;
        Ok(StructuredTypeSpec::Record(spec))
    }

    fn parse_record_field_type_json(
        field_name: &str,
        value: &serde_json::Value,
    ) -> Result<RecordFieldType, String> {
        if let Some(prim) = value.as_str() {
            return match prim {
                "string" => Ok(RecordFieldType::String),
                "bool" => Ok(RecordFieldType::Bool),
                "u8" => Ok(RecordFieldType::U8),
                "u16" => Ok(RecordFieldType::U16),
                "u32" => Ok(RecordFieldType::U32),
                "u64" => Ok(RecordFieldType::U64),
                "i32" => Ok(RecordFieldType::I32),
                other => Err(format!(
                    "unsupported primitive field type `{other}` on field `{field_name}`"
                )),
            };
        }
        let Some(obj) = value.as_object() else {
            return Err(format!(
                "field `{field_name}` type must be a primitive string or tagged object"
            ));
        };
        if obj.len() != 1 {
            return Err(format!(
                "field `{field_name}` tagged type object must have exactly one key"
            ));
        }
        let Some((tag, inner)) = obj.iter().next() else {
            return Err(format!("field `{field_name}` has empty type descriptor"));
        };
        match tag.as_str() {
            "domain" => inner
                .as_str()
                .map(|name| RecordFieldType::DomainType(name.to_string()))
                .ok_or_else(|| format!("field `{field_name}` `domain` target must be a string")),
            "bitmask" => inner
                .as_str()
                .map(|name| RecordFieldType::BitmaskRef(name.to_string()))
                .ok_or_else(|| format!("field `{field_name}` `bitmask` target must be a string")),
            "enum_type" => inner
                .as_str()
                .map(|name| RecordFieldType::EnumRef(name.to_string()))
                .ok_or_else(|| format!("field `{field_name}` `enum_type` target must be a string")),
            "bounded_int" => inner
                .as_str()
                .map(|name| RecordFieldType::BoundedIntRef(name.to_string()))
                .ok_or_else(|| {
                    format!("field `{field_name}` `bounded_int` target must be a string")
                }),
            "record" => inner
                .as_str()
                .map(|name| RecordFieldType::RecordRef(name.to_string()))
                .ok_or_else(|| format!("field `{field_name}` `record` target must be a string")),
            "optional" => Ok(RecordFieldType::Optional(Box::new(
                parse_record_field_type_json(field_name, inner)?,
            ))),
            "list" => Ok(RecordFieldType::List(Box::new(
                parse_record_field_type_json(field_name, inner)?,
            ))),
            "string_map" => Ok(RecordFieldType::StringMap(Box::new(
                parse_record_field_type_json(field_name, inner)?,
            ))),
            "bounded_u8" => {
                let (min, max) = parse_inline_bounds(field_name, inner, u8::MAX as u64)?;
                Ok(RecordFieldType::BoundedU8 {
                    min: min as u8,
                    max: max as u8,
                })
            }
            "bounded_u16" => {
                let (min, max) = parse_inline_bounds(field_name, inner, u16::MAX as u64)?;
                Ok(RecordFieldType::BoundedU16 {
                    min: min as u16,
                    max: max as u16,
                })
            }
            "bounded_u32" => {
                let (min, max) = parse_inline_bounds(field_name, inner, u32::MAX as u64)?;
                Ok(RecordFieldType::BoundedU32 {
                    min: min as u32,
                    max: max as u32,
                })
            }
            "bounded_u64" => {
                let (min, max) = parse_inline_bounds(field_name, inner, u64::MAX)?;
                Ok(RecordFieldType::BoundedU64 { min, max })
            }
            other => Err(format!(
                "unsupported field type tag `{other}` on field `{field_name}`"
            )),
        }
    }

    fn parse_inline_bounds(
        field_name: &str,
        value: &serde_json::Value,
        width_max: u64,
    ) -> Result<(u64, u64), String> {
        let Some(obj) = value.as_object() else {
            return Err(format!(
                "bounded integer field `{field_name}` requires `{{ min, max }}` object"
            ));
        };
        let Some(min) = obj.get("min").and_then(serde_json::Value::as_u64) else {
            return Err(format!(
                "bounded integer field `{field_name}` missing non-negative integer `min`"
            ));
        };
        let Some(max) = obj.get("max").and_then(serde_json::Value::as_u64) else {
            return Err(format!(
                "bounded integer field `{field_name}` missing non-negative integer `max`"
            ));
        };
        if min > max {
            return Err(format!(
                "bounded integer field `{field_name}` min ({min}) must be <= max ({max})"
            ));
        }
        if max > width_max {
            return Err(format!(
                "bounded integer field `{field_name}` max ({max}) exceeds width maximum ({width_max})"
            ));
        }
        Ok((min, max))
    }

    fn validate_record_spec_local(spec: &RecordSchemaSpec) -> Result<(), Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        validate_canonical_pascal_type_name(
            &spec.type_name,
            "vein.codegen.record.type_name",
            &mut diagnostics,
        );
        if spec.fields.is_empty() {
            diagnostics.push(Diagnostic::new(
                DiagnosticCode::MissingInput,
                REQUIREMENT_CODEGEN_INPUT,
                "vein.codegen.record.fields",
                "record schema must declare at least one field",
            ));
        }
        let mut seen_fields: BTreeSet<String> = BTreeSet::new();
        for field in &spec.fields {
            if !is_valid_snake_field_name(&field.name) {
                diagnostics.push(
                Diagnostic::new(
                    DiagnosticCode::NonCanonicalInput,
                    REQUIREMENT_CODEGEN_NAME,
                    "vein.codegen.record.field_name",
                    "record field name must be a non-empty lowercase ASCII snake_case identifier",
                )
                .with_detail("field", field.name.clone()),
            );
            } else if !seen_fields.insert(field.name.clone()) {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::DuplicateArtifactIdentity,
                        REQUIREMENT_CODEGEN_NAME,
                        "vein.codegen.record.field_name",
                        "duplicate field name in record schema",
                    )
                    .with_detail("field", field.name.clone()),
                );
            }
            validate_record_field_type(&field.name, &field.field_type, &mut diagnostics);
        }
        if !diagnostics.is_empty() {
            return Err(sort_dedup_diagnostics(diagnostics));
        }
        Ok(())
    }

    /// Validates cross-references from records to declared string domain types,
    /// bitmasks, enums, bounded integers, and other records (including direct
    /// value-cycle detection).
    pub fn validate_bundle_record_references(
        string_types: &BTreeSet<String>,
        bitmask_types: &BTreeSet<String>,
        enum_types: &BTreeSet<String>,
        bounded_int_types: &BTreeSet<String>,
        records: &BTreeMap<String, &RecordSchemaSpec>,
    ) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for (rec_name, rec) in records {
            for field in &rec.fields {
                check_field_ref(
                    rec_name,
                    &field.name,
                    &field.field_type,
                    string_types,
                    bitmask_types,
                    enum_types,
                    bounded_int_types,
                    records,
                    &mut diagnostics,
                );
            }
        }

        // Detect direct value cycles across RecordRef fields (non-list/non-map).
        let mut visiting = BTreeSet::new();
        let mut visited = BTreeSet::new();
        for rec_name in records.keys() {
            if has_direct_record_cycle(rec_name, records, &mut visiting, &mut visited) {
                diagnostics.push(
                    Diagnostic::new(
                        DiagnosticCode::UnsupportedClaim,
                        REQUIREMENT_CODEGEN_STRUCTURED,
                        "vein.codegen.record.cycle",
                        format!(
                            "record `{rec_name}` participates in a direct by-value reference cycle"
                        ),
                    )
                    .with_detail("type_name", rec_name.clone()),
                );
            }
        }

        diagnostics
    }

    #[allow(clippy::too_many_arguments)]
    fn check_field_ref(
        rec_name: &str,
        field_name: &str,
        field_type: &RecordFieldType,
        string_types: &BTreeSet<String>,
        bitmask_types: &BTreeSet<String>,
        enum_types: &BTreeSet<String>,
        bounded_int_types: &BTreeSet<String>,
        records: &BTreeMap<String, &RecordSchemaSpec>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        match field_type {
            RecordFieldType::DomainType(target) => {
                if !string_types.contains(target) {
                    diagnostics.push(missing_ref_diag(rec_name, field_name, "domain", target));
                }
            }
            RecordFieldType::BitmaskRef(target) => {
                if !bitmask_types.contains(target) {
                    diagnostics.push(missing_ref_diag(rec_name, field_name, "bitmask", target));
                }
            }
            RecordFieldType::EnumRef(target) => {
                if !enum_types.contains(target) {
                    diagnostics.push(missing_ref_diag(rec_name, field_name, "enum", target));
                }
            }
            RecordFieldType::BoundedIntRef(target) => {
                if !bounded_int_types.contains(target) {
                    diagnostics.push(missing_ref_diag(
                        rec_name,
                        field_name,
                        "bounded_int",
                        target,
                    ));
                }
            }
            RecordFieldType::RecordRef(target) => {
                if !records.contains_key(target) {
                    diagnostics.push(missing_ref_diag(rec_name, field_name, "record", target));
                }
            }
            RecordFieldType::Optional(inner)
            | RecordFieldType::List(inner)
            | RecordFieldType::StringMap(inner) => {
                check_field_ref(
                    rec_name,
                    field_name,
                    inner,
                    string_types,
                    bitmask_types,
                    enum_types,
                    bounded_int_types,
                    records,
                    diagnostics,
                );
            }
            RecordFieldType::String
            | RecordFieldType::Bool
            | RecordFieldType::U8
            | RecordFieldType::U16
            | RecordFieldType::U32
            | RecordFieldType::U64
            | RecordFieldType::I32
            | RecordFieldType::BoundedU8 { .. }
            | RecordFieldType::BoundedU16 { .. }
            | RecordFieldType::BoundedU32 { .. }
            | RecordFieldType::BoundedU64 { .. } => {}
        }
    }

    fn missing_ref_diag(rec_name: &str, field_name: &str, kind: &str, target: &str) -> Diagnostic {
        Diagnostic::new(
        DiagnosticCode::MissingInput,
        REQUIREMENT_CODEGEN_STRUCTURED,
        "vein.codegen.record.reference",
        format!(
            "record `{rec_name}` field `{field_name}` references undeclared {kind} type `{target}`"
        ),
    )
    .with_detail("record", rec_name.to_string())
    .with_detail("field", field_name.to_string())
    .with_detail("target", target.to_string())
    }

    fn has_direct_record_cycle(
        name: &str,
        records: &BTreeMap<String, &RecordSchemaSpec>,
        visiting: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) -> bool {
        if visited.contains(name) {
            return false;
        }
        if !visiting.insert(name.to_string()) {
            return true;
        }
        if let Some(rec) = records.get(name) {
            for field in &rec.fields {
                if let Some(target) = direct_record_ref(&field.field_type)
                    && has_direct_record_cycle(target, records, visiting, visited)
                {
                    return true;
                }
            }
        }
        visiting.remove(name);
        visited.insert(name.to_string());
        false
    }

    fn direct_record_ref(field_type: &RecordFieldType) -> Option<&str> {
        match field_type {
            RecordFieldType::RecordRef(target) => Some(target.as_str()),
            RecordFieldType::Optional(inner) => direct_record_ref(inner),
            _ => None,
        }
    }

    // ---------------------------------------------------------------------------
    // Formatting helpers
    // ---------------------------------------------------------------------------

    fn format_rust_hex(width: BitmaskWidth, value: u64) -> String {
        match width {
            BitmaskWidth::U32 => {
                let v = value as u32;
                format!("0x{:04x}_{:04x}", (v >> 16) & 0xffff, v & 0xffff)
            }
            BitmaskWidth::U64 => {
                format!(
                    "0x{:04x}_{:04x}_{:04x}_{:04x}",
                    (value >> 48) & 0xffff,
                    (value >> 32) & 0xffff,
                    (value >> 16) & 0xffff,
                    value & 0xffff
                )
            }
        }
    }

    // ---------------------------------------------------------------------------
    // 1. Rust `#![no_std]` code emitters for structured types
    // ---------------------------------------------------------------------------

    pub fn structured_rust_import_needs(spec: &StructuredTypeSpec) -> (bool, bool, bool) {
        match spec {
            StructuredTypeSpec::Bitmask(_)
            | StructuredTypeSpec::BoundedInt(_)
            | StructuredTypeSpec::Enum(_) => (false, false, false),
            StructuredTypeSpec::Record(rec) => {
                let mut needs_string = false;
                let mut needs_vec = false;
                let mut needs_map = false;
                for field in &rec.fields {
                    let (s, v, m) = field_type_needs(&field.field_type);
                    needs_string |= s;
                    needs_vec |= v;
                    needs_map |= m;
                }
                (needs_string, needs_vec, needs_map)
            }
        }
    }

    pub fn render_rust_structured_item(
        out: &mut String,
        spec: &StructuredTypeSpec,
        serde_mode: RustSerdeMode,
    ) {
        match spec {
            StructuredTypeSpec::Bitmask(bm) => render_rust_bitmask(out, bm, serde_mode),
            StructuredTypeSpec::Enum(en) => render_rust_enum(out, en, serde_mode),
            StructuredTypeSpec::BoundedInt(bi) => render_rust_bounded_int(out, bi, serde_mode),
            StructuredTypeSpec::Record(rec) => render_rust_record_in_bundle(out, rec, serde_mode),
        }
    }

    fn render_rust_bitmask(out: &mut String, bm: &ValidatedBitmask, serde_mode: RustSerdeMode) {
        let name = &bm.spec.type_name;
        let ty = bm.spec.width.rust_type();
        let width_bits = bm.spec.width.bits();
        let byte_len = bm.spec.width.wire_byte_len();
        let defined_hex = format_rust_hex(bm.spec.width, bm.defined_mask);
        let reserved_hex = format_rust_hex(bm.spec.width, bm.reserved_zero_mask);
        let pattern_lit = escape_rust_string(&format!(
            "reserved_zero_mask={}",
            format_hex_compact(bm.spec.width, bm.reserved_zero_mask)
        ));
        let (from_bytes_fn, to_bytes_fn) = match bm.spec.endianness {
            BitmaskEndianness::Little => ("from_le_bytes", "to_le_bytes"),
            BitmaskEndianness::Big => ("from_be_bytes", "to_be_bytes"),
        };

        out.push('\n');
        if let Some(doc) = bm.spec.doc.as_deref() {
            push_rust_doc_comment(out, "", doc);
        } else {
            let _ = writeln!(out, "/// Validated {ty} policy bitmask `{name}`.");
        }
        out.push_str("#[repr(transparent)]\n");
        out.push_str(
            "#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]\n",
        );
        let _ = writeln!(out, "pub struct {name}({ty});\n");
        let _ = writeln!(out, "impl {name} {{");
        let _ = writeln!(out, "    pub const WIDTH_BITS: u8 = {width_bits};");
        let _ = writeln!(out, "    pub const DEFINED_MASK: {ty} = {defined_hex};");
        let _ = writeln!(
            out,
            "    pub const RESERVED_ZERO_MASK: {ty} = {reserved_hex};"
        );
        let _ = writeln!(out, "    pub const PATTERN: &'static str = {pattern_lit};");
        for flag in &bm.spec.flags {
            if let Some(doc) = flag.doc.as_deref() {
                push_rust_doc_comment(out, "    ", doc);
            }
            let _ = writeln!(
                out,
                "    pub const {}: {ty} = 1{ty} << {};",
                flag.name, flag.bit
            );
        }

        out.push_str("\n    #[inline]\n");
        out.push_str("    pub const fn empty() -> Self {\n");
        out.push_str("        Self(0)\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(out, "    pub const fn is_valid_bits(bits: {ty}) -> bool {{");
        out.push_str("        (bits & Self::RESERVED_ZERO_MASK) == 0\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(
            out,
            "    pub const fn from_bits(bits: {ty}) -> Result<Self, DomainTypeError> {{"
        );
        out.push_str("        if Self::is_valid_bits(bits) {\n");
        out.push_str("            Ok(Self(bits))\n");
        out.push_str("        } else {\n");
        out.push_str("            Err(DomainTypeError {\n");
        let _ = writeln!(out, "                type_name: \"{name}\",");
        out.push_str("                pattern: Self::PATTERN,\n");
        out.push_str("            })\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(out, "    pub const fn bits(self) -> {ty} {{");
        out.push_str("        self.0\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(
            out,
            "    pub const fn contains(self, mask: {ty}) -> bool {{"
        );
        out.push_str("        (self.0 & mask) == mask\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(
            out,
            "    pub const fn from_wire_bytes(bytes: [u8; {byte_len}]) -> Result<Self, DomainTypeError> {{"
        );
        let _ = writeln!(out, "        Self::from_bits({ty}::{from_bytes_fn}(bytes))");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(
            out,
            "    pub const fn to_wire_bytes(self) -> [u8; {byte_len}] {{"
        );
        let _ = writeln!(out, "        self.0.{to_bytes_fn}()");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl TryFrom<{ty}> for {name} {{");
        out.push_str("    type Error = DomainTypeError;\n\n");
        let _ = writeln!(
            out,
            "    fn try_from(bits: {ty}) -> Result<Self, Self::Error> {{"
        );
        out.push_str("        Self::from_bits(bits)\n");
        out.push_str("    }\n");
        out.push_str("}\n");

        if serde_mode != RustSerdeMode::None {
            let ser_method = match bm.spec.width {
                BitmaskWidth::U32 => "serialize_u32",
                BitmaskWidth::U64 => "serialize_u64",
            };
            out.push('\n');
            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl serde::Serialize for {name} {{");
            out.push_str("    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>\n");
            out.push_str("    where\n");
            out.push_str("        S: serde::Serializer,\n");
            out.push_str("    {\n");
            let _ = writeln!(out, "        serializer.{ser_method}(self.0)");
            out.push_str("    }\n");
            out.push_str("}\n\n");

            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl<'de> serde::Deserialize<'de> for {name} {{");
            out.push_str("    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>\n");
            out.push_str("    where\n");
            out.push_str("        D: serde::Deserializer<'de>,\n");
            out.push_str("    {\n");
            let _ = writeln!(
                out,
                "        let raw = <{ty} as serde::Deserialize<'de>>::deserialize(deserializer)?;"
            );
            out.push_str("        Self::from_bits(raw).map_err(serde::de::Error::custom)\n");
            out.push_str("    }\n");
            out.push_str("}\n");
        }
    }

    fn render_rust_enum(out: &mut String, en: &ClosedEnumSpec, serde_mode: RustSerdeMode) {
        let name = &en.type_name;
        let repr_ty = en.repr_width.rust_type();
        let count = en.variants.len();
        let pattern_lit = escape_rust_string(&format!("closed_enum:{repr_ty}"));

        out.push('\n');
        if let Some(doc) = en.doc.as_deref() {
            push_rust_doc_comment(out, "", doc);
        } else {
            let _ = writeln!(out, "/// Closed tagged enum `{name}`.");
        }
        let _ = writeln!(out, "#[repr({repr_ty})]");
        out.push_str("#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]\n");
        let _ = writeln!(out, "pub enum {name} {{");
        for variant in &en.variants {
            if let Some(doc) = variant.doc.as_deref() {
                push_rust_doc_comment(out, "    ", doc);
            }
            let _ = writeln!(out, "    {} = {},", variant.name, variant.discriminant);
        }
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl {name} {{");
        let _ = writeln!(out, "    pub const PATTERN: &'static str = {pattern_lit};");
        let _ = writeln!(out, "    pub const ALL: [Self; {count}] = [");
        for variant in &en.variants {
            let _ = writeln!(out, "        Self::{},", variant.name);
        }
        out.push_str("    ];\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(out, "    pub const fn discriminant(self) -> {repr_ty} {{");
        let _ = writeln!(out, "        self as {repr_ty}");
        out.push_str("    }\n\n");

        let _ = writeln!(
            out,
            "    pub const fn from_discriminant(code: {repr_ty}) -> Result<Self, DomainTypeError> {{"
        );
        out.push_str("        match code {\n");
        for variant in &en.variants {
            let _ = writeln!(
                out,
                "            {} => Ok(Self::{}),",
                variant.discriminant, variant.name
            );
        }
        out.push_str("            _ => Err(DomainTypeError {\n");
        let _ = writeln!(out, "                type_name: \"{name}\",");
        out.push_str("                pattern: Self::PATTERN,\n");
        out.push_str("            }),\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        out.push_str("    pub const fn as_str(self) -> &'static str {\n");
        out.push_str("        match self {\n");
        for variant in &en.variants {
            let wire_lit = escape_rust_string(&variant.wire_name);
            let _ = writeln!(out, "            Self::{} => {wire_lit},", variant.name);
        }
        out.push_str("        }\n");
        out.push_str("    }\n\n");

        out.push_str("    pub fn parse_str(s: &str) -> Result<Self, DomainTypeError> {\n");
        out.push_str("        match s {\n");
        for variant in &en.variants {
            let wire_lit = escape_rust_string(&variant.wire_name);
            let _ = writeln!(out, "            {wire_lit} => Ok(Self::{}),", variant.name);
        }
        out.push_str("            _ => Err(DomainTypeError {\n");
        let _ = writeln!(out, "                type_name: \"{name}\",");
        out.push_str("                pattern: Self::PATTERN,\n");
        out.push_str("            }),\n");
        out.push_str("        }\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl fmt::Display for {name} {{");
        out.push_str("    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n");
        out.push_str("        f.write_str(self.as_str())\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl TryFrom<{repr_ty}> for {name} {{");
        out.push_str("    type Error = DomainTypeError;\n\n");
        let _ = writeln!(
            out,
            "    fn try_from(code: {repr_ty}) -> Result<Self, Self::Error> {{"
        );
        out.push_str("        Self::from_discriminant(code)\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl TryFrom<&str> for {name} {{");
        out.push_str("    type Error = DomainTypeError;\n\n");
        out.push_str("    fn try_from(value: &str) -> Result<Self, Self::Error> {\n");
        out.push_str("        Self::parse_str(value)\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl core::str::FromStr for {name} {{");
        out.push_str("    type Err = DomainTypeError;\n\n");
        out.push_str("    fn from_str(s: &str) -> Result<Self, Self::Err> {\n");
        out.push_str("        Self::parse_str(s)\n");
        out.push_str("    }\n");
        out.push_str("}\n");

        if serde_mode != RustSerdeMode::None {
            out.push('\n');
            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl serde::Serialize for {name} {{");
            out.push_str("    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>\n");
            out.push_str("    where\n");
            out.push_str("        S: serde::Serializer,\n");
            out.push_str("    {\n");
            out.push_str("        serializer.serialize_str(self.as_str())\n");
            out.push_str("    }\n");
            out.push_str("}\n\n");

            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl<'de> serde::Deserialize<'de> for {name} {{");
            out.push_str("    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>\n");
            out.push_str("    where\n");
            out.push_str("        D: serde::Deserializer<'de>,\n");
            out.push_str("    {\n");
            out.push_str(
            "        let raw = <alloc::string::String as serde::Deserialize<'de>>::deserialize(deserializer)?;\n",
        );
            out.push_str("        Self::parse_str(&raw).map_err(serde::de::Error::custom)\n");
            out.push_str("    }\n");
            out.push_str("}\n");
        }
    }

    fn render_rust_bounded_int(out: &mut String, bi: &BoundedIntSpec, serde_mode: RustSerdeMode) {
        let name = &bi.type_name;
        let ty = bi.width.rust_type();
        let width_max = bi.width.max_value();
        let pattern_lit = escape_rust_string(&format!("{}..={}", bi.min, bi.max));

        out.push('\n');
        if let Some(doc) = bi.doc.as_deref() {
            push_rust_doc_comment(out, "", doc);
        } else {
            let _ = writeln!(
                out,
                "/// Bounded {ty} newtype `{name}` (`{}..={}`).",
                bi.min, bi.max
            );
        }
        out.push_str("#[repr(transparent)]\n");
        out.push_str("#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]\n");
        let _ = writeln!(out, "pub struct {name}({ty});\n");
        let _ = writeln!(out, "impl {name} {{");
        let _ = writeln!(out, "    pub const MIN: {ty} = {};", bi.min);
        let _ = writeln!(out, "    pub const MAX: {ty} = {};", bi.max);
        let _ = writeln!(
            out,
            "    pub const PATTERN: &'static str = {pattern_lit};\n"
        );

        out.push_str("    #[inline]\n");
        let _ = writeln!(out, "    pub const fn is_valid(value: {ty}) -> bool {{");
        if bi.min == 0 && bi.max == width_max {
            out.push_str("        let _ = value;\n        true\n");
        } else if bi.min == 0 {
            out.push_str("        value <= Self::MAX\n");
        } else if bi.max == width_max {
            out.push_str("        value >= Self::MIN\n");
        } else {
            out.push_str("        value >= Self::MIN && value <= Self::MAX\n");
        }
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(
            out,
            "    pub const fn new(value: {ty}) -> Result<Self, DomainTypeError> {{"
        );
        out.push_str("        if Self::is_valid(value) {\n");
        out.push_str("            Ok(Self(value))\n");
        out.push_str("        } else {\n");
        out.push_str("            Err(DomainTypeError {\n");
        let _ = writeln!(out, "                type_name: \"{name}\",");
        out.push_str("                pattern: Self::PATTERN,\n");
        out.push_str("            })\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");

        out.push_str("    #[inline]\n");
        let _ = writeln!(out, "    pub const fn get(self) -> {ty} {{");
        out.push_str("        self.0\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl TryFrom<{ty}> for {name} {{");
        out.push_str("    type Error = DomainTypeError;\n\n");
        let _ = writeln!(
            out,
            "    fn try_from(value: {ty}) -> Result<Self, Self::Error> {{"
        );
        out.push_str("        Self::new(value)\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");

        let _ = writeln!(out, "impl fmt::Display for {name} {{");
        out.push_str("    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n");
        out.push_str("        fmt::Display::fmt(&self.0, f)\n");
        out.push_str("    }\n");
        out.push_str("}\n");

        if serde_mode != RustSerdeMode::None {
            let ser_method = match bi.width {
                BoundedIntWidth::U8 => "serialize_u8",
                BoundedIntWidth::U16 => "serialize_u16",
                BoundedIntWidth::U32 => "serialize_u32",
                BoundedIntWidth::U64 => "serialize_u64",
            };
            out.push('\n');
            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl serde::Serialize for {name} {{");
            out.push_str("    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>\n");
            out.push_str("    where\n");
            out.push_str("        S: serde::Serializer,\n");
            out.push_str("    {\n");
            let _ = writeln!(out, "        serializer.{ser_method}(self.0)");
            out.push_str("    }\n");
            out.push_str("}\n\n");

            if serde_mode == RustSerdeMode::FeatureGated {
                out.push_str("#[cfg(feature = \"serde\")]\n");
            }
            let _ = writeln!(out, "impl<'de> serde::Deserialize<'de> for {name} {{");
            out.push_str("    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>\n");
            out.push_str("    where\n");
            out.push_str("        D: serde::Deserializer<'de>,\n");
            out.push_str("    {\n");
            let _ = writeln!(
                out,
                "        let raw = <{ty} as serde::Deserialize<'de>>::deserialize(deserializer)?;"
            );
            out.push_str("        Self::new(raw).map_err(serde::de::Error::custom)\n");
            out.push_str("    }\n");
            out.push_str("}\n");
        }
    }

    fn render_rust_record_in_bundle(
        out: &mut String,
        spec: &RecordSchemaSpec,
        serde_mode: RustSerdeMode,
    ) {
        out.push('\n');
        if let Some(doc) = spec.doc.as_deref() {
            push_rust_doc_comment(out, "", doc);
        } else {
            let _ = writeln!(
                out,
                "/// Structured fleet domain record `{}`.",
                spec.type_name
            );
        }
        match serde_mode {
            RustSerdeMode::None => {
                out.push_str("#[derive(Clone, Debug, Eq, PartialEq)]\n");
            }
            RustSerdeMode::FeatureGated => {
                out.push_str("#[derive(Clone, Debug, Eq, PartialEq)]\n");
                out.push_str(
                "#[cfg_attr(feature = \"serde\", derive(serde::Serialize, serde::Deserialize))]\n",
            );
                out.push_str("#[cfg_attr(feature = \"serde\", serde(deny_unknown_fields))]\n");
            }
            RustSerdeMode::Unconditional => {
                out.push_str(
                "#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]\n",
            );
                out.push_str("#[serde(deny_unknown_fields)]\n");
            }
        }
        let _ = writeln!(out, "pub struct {} {{", spec.type_name);
        for field in &spec.fields {
            if let Some(doc) = field.doc.as_deref() {
                push_rust_doc_comment(out, "    ", doc);
            }
            if matches!(field.field_type, RecordFieldType::Optional(_)) {
                match serde_mode {
                    RustSerdeMode::None => {}
                    RustSerdeMode::FeatureGated => {
                        out.push_str(
                        "    #[cfg_attr(feature = \"serde\", serde(default, skip_serializing_if = \"Option::is_none\"))]\n",
                    );
                    }
                    RustSerdeMode::Unconditional => {
                        out.push_str(
                            "    #[serde(default, skip_serializing_if = \"Option::is_none\")]\n",
                        );
                    }
                }
            }
            let rust_ty = render_record_rust_type(&field.field_type);
            let _ = writeln!(out, "    pub {}: {rust_ty},", field.name);
        }
        out.push_str("}\n");

        let bounded_fields = collect_record_inline_bounded_fields(spec);
        if spec.schema_version.is_some() || !bounded_fields.is_empty() {
            let _ = writeln!(out, "\nimpl {} {{", spec.type_name);
            if let Some(schema_version) = spec.schema_version.as_deref() {
                let lit = escape_rust_string(schema_version);
                let _ = writeln!(out, "    pub const SCHEMA_VERSION: &'static str = {lit};");
            }
            if !bounded_fields.is_empty() {
                if spec.schema_version.is_some() {
                    out.push('\n');
                }
                out.push_str(
                    "    pub fn validate_bounds(&self) -> Result<(), DomainTypeError> {\n",
                );
                for (field_name, width, min, max) in &bounded_fields {
                    let range_pat = escape_rust_string(&format!("{field_name}:{min}..={max}"));
                    let check = render_inline_bound_reject_cond(field_name, *width, *min, *max);
                    let _ = writeln!(out, "        if {check} {{");
                    out.push_str("            return Err(DomainTypeError {\n");
                    let _ = writeln!(out, "                type_name: \"{}\",", spec.type_name);
                    let _ = writeln!(out, "                pattern: {range_pat},");
                    out.push_str("            });\n");
                    out.push_str("        }\n");
                }
                out.push_str("        Ok(())\n");
                out.push_str("    }\n\n");
                out.push_str("    pub fn is_valid_bounds(&self) -> bool {\n");
                out.push_str("        self.validate_bounds().is_ok()\n");
                out.push_str("    }\n");
            }
            out.push_str("}\n");
        }
    }

    fn collect_record_inline_bounded_fields(
        spec: &RecordSchemaSpec,
    ) -> Vec<(String, BoundedIntWidth, u64, u64)> {
        let mut result = Vec::new();
        for field in &spec.fields {
            match field.field_type {
                RecordFieldType::BoundedU8 { min, max } => {
                    result.push((
                        field.name.clone(),
                        BoundedIntWidth::U8,
                        u64::from(min),
                        u64::from(max),
                    ));
                }
                RecordFieldType::BoundedU16 { min, max } => {
                    result.push((
                        field.name.clone(),
                        BoundedIntWidth::U16,
                        u64::from(min),
                        u64::from(max),
                    ));
                }
                RecordFieldType::BoundedU32 { min, max } => {
                    result.push((
                        field.name.clone(),
                        BoundedIntWidth::U32,
                        u64::from(min),
                        u64::from(max),
                    ));
                }
                RecordFieldType::BoundedU64 { min, max } => {
                    result.push((field.name.clone(), BoundedIntWidth::U64, min, max));
                }
                _ => {}
            }
        }
        result
    }

    fn render_inline_bound_reject_cond(
        field_name: &str,
        width: BoundedIntWidth,
        min: u64,
        max: u64,
    ) -> String {
        let width_max = width.max_value();
        if min == 0 && max == width_max {
            "false".to_string()
        } else if min == 0 {
            format!("self.{field_name} > {max}")
        } else if max == width_max {
            format!("self.{field_name} < {min}")
        } else {
            format!("self.{field_name} < {min} || self.{field_name} > {max}")
        }
    }

    // ---------------------------------------------------------------------------
    // 2. TypeScript code emitters for structured types
    // ---------------------------------------------------------------------------

    pub fn render_ts_structured_item(out: &mut String, spec: &StructuredTypeSpec) {
        match spec {
            StructuredTypeSpec::Bitmask(bm) => render_ts_bitmask(out, bm),
            StructuredTypeSpec::Enum(en) => render_ts_enum(out, en),
            StructuredTypeSpec::BoundedInt(bi) => render_ts_bounded_int(out, bi),
            StructuredTypeSpec::Record(rec) => render_ts_record_in_bundle(out, rec),
        }
    }

    fn render_ts_bitmask(out: &mut String, bm: &ValidatedBitmask) {
        let name = &bm.spec.type_name;
        let prefix = to_screaming_snake_case(name);
        let _ = writeln!(out);
        match bm.spec.width {
            BitmaskWidth::U32 => {
                let defined_hex = format_hex_compact(BitmaskWidth::U32, bm.defined_mask);
                let reserved_hex = format_hex_compact(BitmaskWidth::U32, bm.reserved_zero_mask);
                let _ = writeln!(
                    out,
                    "export type {name} = number & {{ readonly __brand: \"{name}\" }};"
                );
                let _ = writeln!(
                    out,
                    "export const {prefix}_DEFINED_MASK = {defined_hex} as const;"
                );
                let _ = writeln!(
                    out,
                    "export const {prefix}_RESERVED_ZERO_MASK = {reserved_hex} as const;"
                );
                let _ = writeln!(out, "export const {prefix}_FLAGS = {{");
                for flag in &bm.spec.flags {
                    let mask_hex =
                        format_hex_compact(BitmaskWidth::U32, 1u64 << u32::from(flag.bit));
                    let _ = writeln!(out, "  {}: {mask_hex},", flag.name);
                }
                out.push_str("} as const;\n");
                let _ = writeln!(
                    out,
                    "export function is{name}(value: unknown): value is {name} {{"
                );
                let _ = writeln!(
                    out,
                    "  return typeof value === \"number\" && Number.isInteger(value) && value >= 0 && value <= 0xffffffff && (((value >>> 0) & {prefix}_RESERVED_ZERO_MASK) >>> 0) === 0;"
                );
                out.push_str("}\n");
                let _ = writeln!(
                    out,
                    "export function parse{name}(value: unknown): {name} {{"
                );
                let _ = writeln!(out, "  if (!is{name}(value)) {{");
                let _ = writeln!(
                    out,
                    "    throw new Error(\"invalid {name}: non-zero reserved bits or out-of-range u32 bitmask\");"
                );
                out.push_str("  }\n");
                out.push_str("  return value;\n");
                out.push_str("}\n");
            }
            BitmaskWidth::U64 => {
                let defined_hex = format_hex_compact(BitmaskWidth::U64, bm.defined_mask);
                let reserved_hex = format_hex_compact(BitmaskWidth::U64, bm.reserved_zero_mask);
                let _ = writeln!(
                    out,
                    "export type {name} = bigint & {{ readonly __brand: \"{name}\" }};"
                );
                let _ = writeln!(
                    out,
                    "export const {prefix}_DEFINED_MASK = {defined_hex}n as const;"
                );
                let _ = writeln!(
                    out,
                    "export const {prefix}_RESERVED_ZERO_MASK = {reserved_hex}n as const;"
                );
                let _ = writeln!(out, "export const {prefix}_FLAGS = {{");
                for flag in &bm.spec.flags {
                    let mask_hex =
                        format_hex_compact(BitmaskWidth::U64, 1u64 << u32::from(flag.bit));
                    let _ = writeln!(out, "  {}: {mask_hex}n,", flag.name);
                }
                out.push_str("} as const;\n");
                let _ = writeln!(
                    out,
                    "export function is{name}(value: unknown): value is {name} {{"
                );
                let _ = writeln!(
                    out,
                    "  return typeof value === \"bigint\" && value >= 0n && value <= 0xffffffffffffffffn && (value & {prefix}_RESERVED_ZERO_MASK) === 0n;"
                );
                out.push_str("}\n");
                let _ = writeln!(
                    out,
                    "export function parse{name}(value: unknown): {name} {{"
                );
                let _ = writeln!(out, "  if (!is{name}(value)) {{");
                let _ = writeln!(
                    out,
                    "    throw new Error(\"invalid {name}: non-zero reserved bits or out-of-range u64 bitmask\");"
                );
                out.push_str("  }\n");
                out.push_str("  return value;\n");
                out.push_str("}\n");
            }
        }
    }

    fn render_ts_enum(out: &mut String, en: &ClosedEnumSpec) {
        let name = &en.type_name;
        let prefix = to_screaming_snake_case(name);
        let wire_lits: Vec<String> = en
            .variants
            .iter()
            .map(|v| escape_rust_string(&v.wire_name))
            .collect();
        let disc_lits: Vec<String> = en
            .variants
            .iter()
            .map(|v| v.discriminant.to_string())
            .collect();

        let _ = writeln!(out);
        let _ = writeln!(out, "export type {name} = {};", wire_lits.join(" | "));
        let _ = writeln!(out, "export const {prefix}_DISCRIMINANTS = {{");
        for variant in &en.variants {
            let wire_lit = escape_rust_string(&variant.wire_name);
            let _ = writeln!(out, "  {wire_lit}: {},", variant.discriminant);
        }
        out.push_str("} as const;\n");
        let _ = writeln!(
            out,
            "const {prefix}_VALUES = new Set<string>([{}]);",
            wire_lits.join(", ")
        );
        let _ = writeln!(
            out,
            "const {prefix}_CODES = new Set<number>([{}]);",
            disc_lits.join(", ")
        );
        let _ = writeln!(
            out,
            "export function is{name}(value: unknown): value is {name} {{"
        );
        let _ = writeln!(
            out,
            "  return typeof value === \"string\" && {prefix}_VALUES.has(value);"
        );
        out.push_str("}\n");
        let _ = writeln!(
            out,
            "export function parse{name}(value: unknown): {name} {{"
        );
        let _ = writeln!(out, "  if (!is{name}(value)) {{");
        let _ = writeln!(
            out,
            "    throw new Error(\"invalid {name}: unrecognized closed enum variant\");"
        );
        out.push_str("  }\n");
        out.push_str("  return value;\n");
        out.push_str("}\n");
        let _ = writeln!(
            out,
            "export function is{name}Discriminant(code: unknown): code is number {{"
        );
        let _ = writeln!(
            out,
            "  return typeof code === \"number\" && Number.isInteger(code) && {prefix}_CODES.has(code);"
        );
        out.push_str("}\n");
    }

    fn render_ts_bounded_int(out: &mut String, bi: &BoundedIntSpec) {
        let name = &bi.type_name;
        let prefix = to_screaming_snake_case(name);
        let use_bigint = bi.width == BoundedIntWidth::U64 && bi.max > 9_007_199_254_740_991;
        let _ = writeln!(out);
        if use_bigint {
            let _ = writeln!(
                out,
                "export type {name} = bigint & {{ readonly __brand: \"{name}\" }};"
            );
            let _ = writeln!(out, "export const {prefix}_MIN = {}n as const;", bi.min);
            let _ = writeln!(out, "export const {prefix}_MAX = {}n as const;", bi.max);
            let _ = writeln!(
                out,
                "export function is{name}(value: unknown): value is {name} {{"
            );
            let _ = writeln!(
                out,
                "  return typeof value === \"bigint\" && value >= {prefix}_MIN && value <= {prefix}_MAX;"
            );
            out.push_str("}\n");
        } else {
            let _ = writeln!(
                out,
                "export type {name} = number & {{ readonly __brand: \"{name}\" }};"
            );
            let _ = writeln!(out, "export const {prefix}_MIN = {} as const;", bi.min);
            let _ = writeln!(out, "export const {prefix}_MAX = {} as const;", bi.max);
            let _ = writeln!(
                out,
                "export function is{name}(value: unknown): value is {name} {{"
            );
            let _ = writeln!(
                out,
                "  return typeof value === \"number\" && Number.isSafeInteger(value) && value >= {prefix}_MIN && value <= {prefix}_MAX;"
            );
            out.push_str("}\n");
        }
        let _ = writeln!(
            out,
            "export function parse{name}(value: unknown): {name} {{"
        );
        let _ = writeln!(out, "  if (!is{name}(value)) {{");
        let _ = writeln!(
            out,
            "    throw new Error(\"invalid {name}: integer out of declared bounds\");"
        );
        out.push_str("  }\n");
        out.push_str("  return value;\n");
        out.push_str("}\n");
    }

    fn render_ts_record_in_bundle(out: &mut String, spec: &RecordSchemaSpec) {
        let name = &spec.type_name;
        let prefix = to_screaming_snake_case(name);
        let _ = writeln!(out);
        if let Some(schema_version) = spec.schema_version.as_deref() {
            let lit = escape_rust_string(schema_version);
            let _ = writeln!(
                out,
                "export const {prefix}_SCHEMA_VERSION = {lit} as const;"
            );
        }
        let _ = writeln!(out, "export interface {name} {{");
        for field in &spec.fields {
            match &field.field_type {
                RecordFieldType::Optional(inner) => {
                    let ts_ty = render_record_ts_type(inner);
                    let _ = writeln!(out, "  readonly {}?: {ts_ty};", field.name);
                }
                other => {
                    let ts_ty = render_record_ts_type(other);
                    let _ = writeln!(out, "  readonly {}: {ts_ty};", field.name);
                }
            }
        }
        out.push_str("}\n");

        let key_lits: Vec<String> = spec
            .fields
            .iter()
            .map(|f| escape_rust_string(&f.name))
            .collect();
        let _ = writeln!(
            out,
            "const {prefix}_KNOWN_KEYS = new Set<string>([{}]);",
            key_lits.join(", ")
        );
        let _ = writeln!(
            out,
            "export function is{name}(value: unknown): value is {name} {{"
        );
        out.push_str(
            "  if (typeof value !== \"object\" || value === null || Array.isArray(value)) {\n",
        );
        out.push_str("    return false;\n");
        out.push_str("  }\n");
        out.push_str("  const obj = value as Record<string, unknown>;\n");
        out.push_str("  for (const key of Object.keys(obj)) {\n");
        let _ = writeln!(out, "    if (!{prefix}_KNOWN_KEYS.has(key)) {{");
        out.push_str("      return false;\n");
        out.push_str("    }\n");
        out.push_str("  }\n");
        for field in &spec.fields {
            let key_lit = escape_rust_string(&field.name);
            let expr = format!("obj[{key_lit}]");
            let has_own = format!("Object.prototype.hasOwnProperty.call(obj, {key_lit})");
            if let RecordFieldType::Optional(inner) = &field.field_type {
                let inner_check = render_record_ts_check(&expr, inner);
                let _ = writeln!(
                    out,
                    "  if ({has_own} && !({expr} === undefined || {inner_check})) {{ return false; }}"
                );
                continue;
            }
            let check = render_record_ts_check(&expr, &field.field_type);
            let _ = writeln!(out, "  if (!{has_own} || !({check})) {{ return false; }}");
        }
        out.push_str("  return true;\n");
        out.push_str("}\n");
        let _ = writeln!(
            out,
            "export function parse{name}(value: unknown): {name} {{"
        );
        let _ = writeln!(out, "  if (!is{name}(value)) {{");
        let _ = writeln!(
            out,
            "    throw new Error(\"invalid {name}: payload failed schema validation\");"
        );
        out.push_str("  }\n");
        out.push_str("  return value;\n");
        out.push_str("}\n");
    }

    // ---------------------------------------------------------------------------
    // 3. Lean 4 equivalence lemmas for structured types (0 sorry, 0 custom axiom)
    // ---------------------------------------------------------------------------

    pub fn render_lean_structured_cert(out: &mut String, spec: &StructuredTypeSpec) {
        match spec {
            StructuredTypeSpec::Bitmask(bm) => render_lean_bitmask_cert(out, bm),
            StructuredTypeSpec::Enum(en) => render_lean_enum_cert(out, en),
            StructuredTypeSpec::BoundedInt(bi) => render_lean_bounded_int_cert(out, bi),
            StructuredTypeSpec::Record(rec) => render_lean_record_cert(out, rec),
        }
    }

    fn render_lean_bitmask_cert(out: &mut String, bm: &ValidatedBitmask) {
        let name = &bm.spec.type_name;
        let lean_ty = bm.spec.width.lean_type();
        let defined_hex = format_hex_compact(bm.spec.width, bm.defined_mask);
        let reserved_hex = format_hex_compact(bm.spec.width, bm.reserved_zero_mask);
        let all_hex = format_hex_compact(bm.spec.width, bm.spec.width.all_bits_mask());

        let _ = writeln!(
            out,
            "\n-- Policy bitmask `{name}` ({lean_ty}, defined={defined_hex}, reserved={reserved_hex})"
        );
        for flag in &bm.spec.flags {
            let _ = writeln!(
                out,
                "def {name}_{} : {lean_ty} := (1 : {lean_ty}) <<< {}",
                flag.name, flag.bit
            );
        }
        let _ = writeln!(
            out,
            "def {name}_definedMask : {lean_ty} := ({defined_hex} : {lean_ty})"
        );
        let _ = writeln!(
            out,
            "def {name}_reservedZeroMask : {lean_ty} := ({reserved_hex} : {lean_ty})\n"
        );

        let _ = writeln!(out, "def rust_{name}_valid (bits : {lean_ty}) : Bool :=");
        let _ = writeln!(out, "  (bits &&& {name}_reservedZeroMask) == 0\n");
        let _ = writeln!(out, "def nickel_{name}_valid (bits : {lean_ty}) : Bool :=");
        let _ = writeln!(out, "  (bits &&& (~~~{name}_definedMask)) == 0\n");

        let _ = writeln!(out, "theorem {name}_mask_partition :");
        let _ = writeln!(
            out,
            "    {name}_reservedZeroMask = ~~~{name}_definedMask := rfl\n"
        );

        let _ = writeln!(out, "theorem {name}_masks_disjoint :");
        let _ = writeln!(
            out,
            "    ({name}_definedMask &&& {name}_reservedZeroMask) = 0 := rfl\n"
        );

        let _ = writeln!(out, "theorem {name}_masks_cover :");
        let _ = writeln!(
            out,
            "    ({name}_definedMask ||| {name}_reservedZeroMask) = ({all_hex} : {lean_ty}) := rfl\n"
        );

        let _ = writeln!(out, "theorem equiv_{name}_valid (bits : {lean_ty}) :");
        let _ = writeln!(
            out,
            "    rust_{name}_valid bits = nickel_{name}_valid bits := by"
        );
        let _ = writeln!(out, "  unfold rust_{name}_valid nickel_{name}_valid");
        let _ = writeln!(out, "  rw [{name}_mask_partition]\n");

        let _ = writeln!(out, "theorem {name}_reserved_rejects (bits : {lean_ty})");
        let _ = writeln!(out, "    (h : (bits &&& {name}_reservedZeroMask) != 0) :");
        let _ = writeln!(out, "    rust_{name}_valid bits = false := by");
        let _ = writeln!(out, "  unfold rust_{name}_valid");
        let _ = writeln!(
            out,
            "  cases h_eq : ((bits &&& {name}_reservedZeroMask) == 0)"
        );
        out.push_str("  · rfl\n");
        out.push_str("  · simp [bne, h_eq] at h\n");
    }

    fn render_lean_enum_cert(out: &mut String, en: &ClosedEnumSpec) {
        let name = &en.type_name;
        let lean_ty = en.repr_width.lean_type();
        let rust_clauses: Vec<String> = en
            .variants
            .iter()
            .map(|v| format!("(code == ({} : {lean_ty}))", v.discriminant))
            .collect();
        let nickel_clauses: Vec<String> = en
            .variants
            .iter()
            .map(|v| format!("(n == {})", v.discriminant))
            .collect();

        let _ = writeln!(out, "\n-- Closed enum `{name}` ({lean_ty})");
        let _ = writeln!(
            out,
            "def rust_{name}_discriminant_valid (code : {lean_ty}) : Bool :="
        );
        let _ = writeln!(out, "  {}\n", rust_clauses.join(" || "));
        let _ = writeln!(
            out,
            "def nickel_{name}_discriminant_valid (code : {lean_ty}) : Bool :="
        );
        out.push_str("  let n := code.toNat\n");
        let _ = writeln!(out, "  {}\n", nickel_clauses.join(" || "));
        let _ = writeln!(
            out,
            "theorem equiv_{name}_discriminant_valid (code : {lean_ty}) :"
        );
        let _ = writeln!(
            out,
            "    rust_{name}_discriminant_valid code = nickel_{name}_discriminant_valid code := by"
        );
        let _ = writeln!(
            out,
            "  unfold rust_{name}_discriminant_valid nickel_{name}_discriminant_valid"
        );
        out.push_str("  grind\n");
    }

    fn render_lean_bounded_int_cert(out: &mut String, bi: &BoundedIntSpec) {
        let name = &bi.type_name;
        let lean_ty = bi.width.lean_type();
        let le_lemma = bi.width.lean_le_lemma();
        let _ = writeln!(
            out,
            "\n-- Bounded integer `{name}` ({lean_ty}, {}..={})",
            bi.min, bi.max
        );
        let _ = writeln!(out, "def rust_{name}_valid (v : {lean_ty}) : Bool :=");
        let _ = writeln!(
            out,
            "  (({} : {lean_ty}) <= v) && (v <= ({} : {lean_ty}))\n",
            bi.min, bi.max
        );
        let _ = writeln!(out, "def nickel_{name}_valid (v : {lean_ty}) : Bool :=");
        out.push_str("  let n := v.toNat\n");
        let _ = writeln!(out, "  decide ({} <= n && n <= {})\n", bi.min, bi.max);
        let _ = writeln!(out, "theorem equiv_{name}_valid (v : {lean_ty}) :");
        let _ = writeln!(out, "    rust_{name}_valid v = nickel_{name}_valid v := by");
        let _ = writeln!(out, "  unfold rust_{name}_valid nickel_{name}_valid");
        let _ = writeln!(out, "  simp [{le_lemma}]\n");
    }

    fn render_lean_record_cert(out: &mut String, spec: &RecordSchemaSpec) {
        let name = &spec.type_name;
        let _ = writeln!(
            out,
            "\n-- Structured record `{name}` (fields={})",
            spec.fields.len()
        );
        let _ = writeln!(out, "def {name}_fieldCount : Nat := {}", spec.fields.len());
        if let Some(ver) = spec.schema_version.as_deref() {
            let lit = escape_rust_string(ver);
            let _ = writeln!(out, "def {name}_schemaVersion : String := {lit}");
        }
        for (field_name, width, min, max) in collect_record_inline_bounded_fields(spec) {
            let lean_ty = width.lean_type();
            let le_lemma = width.lean_le_lemma();
            let _ = writeln!(
                out,
                "\ndef rust_{name}_{field_name}_valid (v : {lean_ty}) : Bool :="
            );
            let _ = writeln!(
                out,
                "  (({min} : {lean_ty}) <= v) && (v <= ({max} : {lean_ty}))\n"
            );
            let _ = writeln!(
                out,
                "def nickel_{name}_{field_name}_valid (v : {lean_ty}) : Bool :="
            );
            out.push_str("  let n := v.toNat\n");
            let _ = writeln!(out, "  decide ({min} <= n && n <= {max})\n");
            let _ = writeln!(
                out,
                "theorem equiv_{name}_{field_name}_valid (v : {lean_ty}) :"
            );
            let _ = writeln!(
                out,
                "    rust_{name}_{field_name}_valid v = nickel_{name}_{field_name}_valid v := by"
            );
            let _ = writeln!(
                out,
                "  unfold rust_{name}_{field_name}_valid nickel_{name}_{field_name}_valid"
            );
            let _ = writeln!(out, "  simp [{le_lemma}]");
        }
    }
} // mod std_codegen
