//! Pure, zero-I/O dimensional and refined quantity newtype code generator.
//!
//! Parses quantity contracts from either JSON (`kamacite.quantity-spec.v1`) or
//! `quantity-contracts`-shaped Nickel source files and emits:
//! 1. `#![no_std]` Rust `#[repr(transparent)]` newtypes enforcing compile-time
//!    affine algebra (`Absolute`, `Point`, `Difference`), non-negativity,
//!    explicit bounds, and declared-only unit conversions.
//! 2. Nominal branded TypeScript types, runtime parsers, and explicit
//!    conversions.
//! 3. Self-contained Lean 4.37.1 proof modules (0 `sorry`, 0 custom `axiom`)
//!    proving non-negativity preservation under addition, non-negativity
//!    preservation under explicit conversions, and `Point` difference
//!    cancellation (`(a - b) + b = a`).
//! 4. Deterministic BLAKE3-bound codegen receipts
//!    (`kamacite.quantities-codegen.v1`).

use crate::identity::Blake3Hex;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write as _;
use serde::{Deserialize, Serialize};

pub const QUANTITY_SPEC_SCHEMA_VERSION: &str = "kamacite.quantity-spec.v1";
pub const QUANTITY_CODEGEN_SCHEMA_VERSION: &str = "kamacite.quantities-codegen.v1";

pub const QUANTITY_CRATE_MANIFEST_FILE: &str = "Cargo.toml";
pub const QUANTITY_CRATE_LIB_FILE: &str = "src/lib.rs";

pub const DEFAULT_BANNED_RAW_QUANTITY_TYPES: &[&str] = &[
    "u64", "i64", "usize", "isize", "u32", "i32", "f64", "Duration",
];

const MAX_SPECS: usize = 512;
const MAX_CRATE_NAME_LEN: usize = 64;
const MAX_NICKEL_DEPTH: usize = 64;

/// Affine character of a dimensional quantity (matches `quantity-contracts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuantityCharacter {
    /// Ratio/extent quantity with a true zero (e.g., `ByteBudget`, `ItemCount`, `TimeoutMs`).
    Absolute,
    /// Affine position/coordinate (e.g., `TimestampMs`); adding two points is
    /// unrepresentable at compile time.
    Point,
    /// Signed or non-negative displacement between points (e.g., `DurationDeltaMs`).
    Difference,
}

impl QuantityCharacter {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Absolute => "absolute",
            Self::Point => "point",
            Self::Difference => "difference",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "absolute" => Ok(Self::Absolute),
            "point" => Ok(Self::Point),
            "difference" => Ok(Self::Difference),
            other => Err(format!(
                "unsupported quantity character `{other}`; expected `absolute`, `point`, or `difference`"
            )),
        }
    }
}

/// An explicitly declared linear unit conversion (`value * scale_num / scale_den`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DeclaredQuantityConversion {
    pub target_type: String,
    pub target_unit: String,
    pub scale_num: i64,
    pub scale_den: i64,
}

/// Canonical specification for one dimensional/refined quantity newtype.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct QuantityContractSpec {
    pub type_name: String,
    pub meaning: String,
    pub dimension: String,
    pub unit: String,
    pub character: QuantityCharacter,
    pub non_negative: bool,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    #[serde(default)]
    pub field_stems: Vec<String>,
    #[serde(default)]
    pub conversions: Vec<DeclaredQuantityConversion>,
}

/// Top-level JSON document envelope (`kamacite.quantity-spec.v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantitySpecDocument {
    pub schema: String,
    pub quantities: Vec<QuantityContractSpec>,
}

/// One normalized quantity record in a `kamacite.quantities-codegen.v1` receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantityCodegenEntry {
    pub type_name: String,
    pub meaning: String,
    pub dimension: String,
    pub unit: String,
    pub character: QuantityCharacter,
    pub non_negative: bool,
    pub field_stems: Vec<String>,
    pub banned_raw_types: Vec<String>,
}

/// Shared deterministic codegen receipt (`kamacite.quantities-codegen.v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantityCodegenReceipt {
    pub schema: String,
    pub spec_blake3: Blake3Hex,
    pub rust_blake3: Blake3Hex,
    pub lean_blake3: Blake3Hex,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nssa_blake3: Option<Blake3Hex>,
    pub quantities: Vec<QuantityCodegenEntry>,
}

impl QuantityCodegenReceipt {
    /// Binds generated Noble SSA (`.nssa`) source bytes into this receipt.
    #[must_use]
    pub fn with_nssa_code(mut self, nssa_code: &str) -> Self {
        self.nssa_blake3 = Some(Blake3Hex::from_bytes(nssa_code.as_bytes()));
        self
    }
}

// ---------------------------------------------------------------------------
// Parsing: JSON (`kamacite.quantity-spec.v1`) and Nickel (`quantity-contracts`)
// ---------------------------------------------------------------------------

/// Parses quantity specifications from either a JSON document
/// (`kamacite.quantity-spec.v1`) or a `quantity-contracts`-shaped Nickel file.
pub fn parse_quantity_specs(source: &str) -> Result<Vec<QuantityContractSpec>, String> {
    let trimmed = source.trim_start();
    if trimmed.is_empty() {
        return Err("quantity specification input is empty".to_string());
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return parse_quantity_specs_json(trimmed);
    }
    parse_quantity_specs_nickel(source)
}

/// Parses a JSON quantity specification (`kamacite.quantity-spec.v1`, an array
/// of specs, or a single spec object).
pub fn parse_quantity_specs_json(source: &str) -> Result<Vec<QuantityContractSpec>, String> {
    let value: serde_json::Value = serde_json::from_str(source)
        .map_err(|error| format!("invalid JSON quantity spec: {error}"))?;
    let raw_specs: Vec<QuantityContractSpec> = match &value {
        serde_json::Value::Array(_) => serde_json::from_value(value)
            .map_err(|error| format!("invalid JSON quantity spec array: {error}"))?,
        serde_json::Value::Object(map) => {
            if map.contains_key("schema") || map.contains_key("quantities") {
                let doc: QuantitySpecDocument = serde_json::from_value(value).map_err(|error| {
                    format!("invalid kamacite.quantity-spec.v1 document: {error}")
                })?;
                if doc.schema != QUANTITY_SPEC_SCHEMA_VERSION {
                    return Err(format!(
                        "unsupported quantity spec schema `{}`; expected `{QUANTITY_SPEC_SCHEMA_VERSION}`",
                        doc.schema
                    ));
                }
                doc.quantities
            } else {
                let single: QuantityContractSpec = serde_json::from_value(value)
                    .map_err(|error| format!("invalid JSON quantity spec object: {error}"))?;
                vec![single]
            }
        }
        _ => {
            return Err(
                "JSON quantity spec must be a kamacite.quantity-spec.v1 object or array"
                    .to_string(),
            );
        }
    };
    validate_and_normalize_quantity_specs(&raw_specs)
}

/// Parses a `quantity-contracts`-shaped Nickel source string using a pure,
/// zero-I/O tokenizer and bounded recursive-descent evaluator.
pub fn parse_quantity_specs_nickel(source: &str) -> Result<Vec<QuantityContractSpec>, String> {
    let tokens = tokenize_nickel(source)?;
    let mut parser = NickelParser::new(&tokens);
    let expr = parser.parse_expr(0)?;
    parser.expect_eof()?;
    let mut env = BTreeMap::new();
    let value = eval_nickel_expr(&expr, &mut env, 0)?;
    let raw_specs = extract_specs_from_nickel_value(&value)?;
    validate_and_normalize_quantity_specs(&raw_specs)
}

// ---------------------------------------------------------------------------
// Validation & deterministic normalization
// ---------------------------------------------------------------------------

/// Validates every quantity contract invariant and returns a deterministically
/// sorted, normalized list of specifications.
pub fn validate_and_normalize_quantity_specs(
    specs: &[QuantityContractSpec],
) -> Result<Vec<QuantityContractSpec>, String> {
    if specs.is_empty() {
        return Err("quantity specification must declare at least one quantity".to_string());
    }
    if specs.len() > MAX_SPECS {
        return Err(format!(
            "quantity specification declares {} entries, exceeding maximum of {MAX_SPECS}",
            specs.len()
        ));
    }

    let mut normalized = Vec::with_capacity(specs.len());
    let mut seen_names = BTreeSet::new();
    let mut reserved_diff_names = BTreeSet::new();

    for spec in specs {
        validate_pascal_ident(&spec.type_name)?;
        if spec.type_name == "QuantityError" {
            return Err("quantity type_name `QuantityError` is reserved".to_string());
        }
        if !seen_names.insert(spec.type_name.clone()) {
            return Err(format!("duplicate quantity type_name `{}`", spec.type_name));
        }
        if spec.character == QuantityCharacter::Point {
            reserved_diff_names.insert(format!("{}Diff", spec.type_name));
        }

        validate_non_empty_label("meaning", &spec.meaning, &spec.type_name)?;
        validate_non_empty_label("dimension", &spec.dimension, &spec.type_name)?;
        validate_non_empty_label("unit", &spec.unit, &spec.type_name)?;

        if spec.non_negative
            && let Some(min_val) = spec.min
            && min_val < 0
        {
            return Err(format!(
                "quantity `{}` sets non_negative = true with negative min ({min_val})",
                spec.type_name
            ));
        }
        if spec.non_negative
            && let Some(max_val) = spec.max
            && max_val < 0
        {
            return Err(format!(
                "quantity `{}` sets non_negative = true with negative max ({max_val})",
                spec.type_name
            ));
        }
        if let (Some(min_val), Some(max_val)) = (spec.min, spec.max)
            && min_val > max_val
        {
            return Err(format!(
                "quantity `{}` has min ({min_val}) > max ({max_val})",
                spec.type_name
            ));
        }

        let field_stems = normalize_field_stems(spec)?;
        let mut conversions = spec.conversions.clone();
        conversions.sort();
        conversions.dedup();

        normalized.push(QuantityContractSpec {
            type_name: spec.type_name.clone(),
            meaning: spec.meaning.clone(),
            dimension: spec.dimension.clone(),
            unit: spec.unit.clone(),
            character: spec.character,
            non_negative: spec.non_negative,
            min: spec.min,
            max: spec.max,
            field_stems,
            conversions,
        });
    }

    for diff_name in &reserved_diff_names {
        if seen_names.contains(diff_name) {
            return Err(format!(
                "quantity type_name `{diff_name}` collides with generated Point diff type"
            ));
        }
    }

    normalized.sort_by(|left, right| left.type_name.cmp(&right.type_name));

    let by_name: BTreeMap<&str, &QuantityContractSpec> = normalized
        .iter()
        .map(|spec| (spec.type_name.as_str(), spec))
        .collect();

    for spec in &normalized {
        let mut seen_methods = BTreeSet::new();
        for conv in &spec.conversions {
            if conv.scale_den <= 0 {
                return Err(format!(
                    "conversion on `{}` to `{}` must have scale_den > 0 (got {})",
                    spec.type_name, conv.target_type, conv.scale_den
                ));
            }
            if conv.scale_num <= 0 {
                return Err(format!(
                    "conversion on `{}` to `{}` must have scale_num > 0 (got {})",
                    spec.type_name, conv.target_type, conv.scale_num
                ));
            }
            validate_non_empty_label("target_unit", &conv.target_unit, &spec.type_name)?;
            let target = by_name.get(conv.target_type.as_str()).ok_or_else(|| {
                format!(
                    "conversion on `{}` references unknown target_type `{}`",
                    spec.type_name, conv.target_type
                )
            })?;
            if target.unit != conv.target_unit {
                return Err(format!(
                    "conversion on `{}` declares target_unit `{}` which does not match `{}` unit `{}`",
                    spec.type_name, conv.target_unit, target.type_name, target.unit
                ));
            }
            if target.dimension != spec.dimension {
                return Err(format!(
                    "conversion from `{}` ({}) to `{}` ({}) cannot change physical dimension",
                    spec.type_name, spec.dimension, target.type_name, target.dimension
                ));
            }
            if target.character != spec.character {
                return Err(format!(
                    "conversion from `{}` ({}) to `{}` ({}) cannot change quantity character",
                    spec.type_name,
                    spec.character.as_str(),
                    target.type_name,
                    target.character.as_str()
                ));
            }
            let unit_method = to_snake_ident(&conv.target_unit);
            if unit_method.is_empty() {
                return Err(format!(
                    "conversion target_unit `{}` on `{}` cannot form a valid identifier",
                    conv.target_unit, spec.type_name
                ));
            }
            if !seen_methods.insert(unit_method.clone()) {
                return Err(format!(
                    "duplicate conversion method `to_{unit_method}` on `{}`",
                    spec.type_name
                ));
            }
        }
    }

    Ok(normalized)
}

fn validate_pascal_ident(name: &str) -> Result<(), String> {
    if name.is_empty() || !name.is_ascii() {
        return Err(format!(
            "quantity type_name `{name}` must be a non-empty ASCII PascalCase identifier"
        ));
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_uppercase() {
        return Err(format!(
            "quantity type_name `{name}` must start with an uppercase ASCII letter"
        ));
    }
    if !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return Err(format!(
            "quantity type_name `{name}` may only contain ASCII letters and digits"
        ));
    }
    Ok(())
}

fn validate_non_empty_label(field: &str, value: &str, type_name: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!(
            "quantity `{type_name}` has an empty `{field}` field"
        ));
    }
    if value.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(format!(
            "quantity `{type_name}` field `{field}` contains control characters"
        ));
    }
    Ok(())
}

fn normalize_field_stems(spec: &QuantityContractSpec) -> Result<Vec<String>, String> {
    let mut stems = BTreeSet::new();
    if spec.field_stems.is_empty() {
        let meaning_snake = to_snake_ident(&spec.meaning);
        let unit_snake = to_snake_ident(&spec.unit);
        let unit_short = short_unit_suffix(&unit_snake);
        let type_snake = pascal_to_snake(&spec.type_name);
        if !meaning_snake.is_empty() && !unit_short.is_empty() {
            let short_stem = join_stem(&meaning_snake, unit_short);
            if is_valid_snake_stem(&short_stem) {
                stems.insert(short_stem);
            }
        }
        if !meaning_snake.is_empty() && !unit_snake.is_empty() && unit_snake != unit_short {
            let long_stem = join_stem(&meaning_snake, &unit_snake);
            if is_valid_snake_stem(&long_stem) {
                stems.insert(long_stem);
            }
        }
        if is_valid_snake_stem(&type_snake) {
            stems.insert(type_snake);
        }
        if stems.is_empty() {
            return Err(format!(
                "could not derive a valid snake_case field_stem for `{}`",
                spec.type_name
            ));
        }
    } else {
        for raw in &spec.field_stems {
            if !is_valid_snake_stem(raw) {
                return Err(format!(
                    "quantity `{}` has invalid snake_case field_stem `{raw}`",
                    spec.type_name
                ));
            }
            stems.insert(raw.clone());
        }
    }
    Ok(stems.into_iter().collect())
}

fn is_valid_snake_stem(stem: &str) -> bool {
    let bytes = stem.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn join_stem(prefix: &str, suffix: &str) -> String {
    if prefix == suffix || prefix.ends_with(&format!("_{suffix}")) {
        prefix.to_string()
    } else {
        format!("{prefix}_{suffix}")
    }
}

fn short_unit_suffix(unit_snake: &str) -> &str {
    match unit_snake {
        "millisecond" | "milliseconds" | "msec" => "ms",
        "microsecond" | "microseconds" | "usec" => "us",
        "nanosecond" | "nanoseconds" | "nsec" => "ns",
        "second" | "seconds" | "sec" => "s",
        "minute" | "minutes" => "min",
        "hour" | "hours" => "hr",
        "byte" | "bytes" => "bytes",
        "kilobyte" | "kilobytes" => "kb",
        "megabyte" | "megabytes" => "mb",
        "basis_point" | "basis_points" | "bps" => "bps",
        "percent" | "percentage" => "pct",
        "count" | "items" | "item" => "count",
        other => other,
    }
}

fn to_snake_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn pascal_to_snake(pascal: &str) -> String {
    let mut out = String::with_capacity(pascal.len() + 4);
    let bytes = pascal.as_bytes();
    for (idx, &byte) in bytes.iter().enumerate() {
        if idx > 0 && byte.is_ascii_uppercase() {
            let prev = bytes[idx - 1];
            let next_is_lower = bytes.get(idx + 1).is_some_and(u8::is_ascii_lowercase);
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || next_is_lower {
                out.push('_');
            }
        }
        out.push(char::from(byte.to_ascii_lowercase()));
    }
    out
}

fn to_pascal_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut cap_next = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if cap_next {
                out.push(ch.to_ascii_uppercase());
                cap_next = false;
            } else {
                out.push(ch.to_ascii_lowercase());
            }
        } else {
            cap_next = true;
        }
    }
    out
}

fn derive_type_name(meaning: &str, unit: &str) -> String {
    let meaning_pascal = to_pascal_ident(meaning);
    let unit_snake = to_snake_ident(unit);
    let unit_short = short_unit_suffix(&unit_snake);
    let unit_pascal = to_pascal_ident(unit_short);
    if meaning_pascal.is_empty() {
        return format!("Quantity{unit_pascal}");
    }
    if !unit_pascal.is_empty() && !meaning_pascal.ends_with(&unit_pascal) {
        format!("{meaning_pascal}{unit_pascal}")
    } else {
        meaning_pascal
    }
}

// ---------------------------------------------------------------------------
// 1. Rust `#![no_std]` code generator
// ---------------------------------------------------------------------------

/// Emits a standalone `#![no_std]` Rust module implementing every validated
/// quantity contract with compile-time affine algebra and explicit conversions.
pub fn emit_quantity_rust(specs: &[QuantityContractSpec]) -> Result<String, String> {
    let normalized = validate_and_normalize_quantity_specs(specs)?;
    let mut out = String::new();

    out.push_str("#![no_std]\n");
    out.push_str("#![forbid(unsafe_code)]\n\n");
    out.push_str("// Generated by kamacite-validate generate-quantities\n");
    out.push_str("// Schema: kamacite.quantities-codegen.v1\n");
    out.push_str("// Do not edit by hand; regenerate from source quantity contracts.\n\n");

    out.push_str("/// Validation error returned when constructing a refined quantity newtype.\n");
    out.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]\n");
    out.push_str("pub enum QuantityError {\n");
    out.push_str("    /// Value violated `non_negative = true`.\n");
    out.push_str("    NegativeValue { value: i64 },\n");
    out.push_str("    /// Value fell below the declared minimum bound.\n");
    out.push_str("    BelowMin { value: i64, min: i64 },\n");
    out.push_str("    /// Value exceeded the declared maximum bound.\n");
    out.push_str("    AboveMax { value: i64, max: i64 },\n");
    out.push_str("}\n\n");

    out.push_str("impl core::fmt::Display for QuantityError {\n");
    out.push_str("    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {\n");
    out.push_str("        match *self {\n");
    out.push_str(
        "            Self::NegativeValue { value } => write!(f, \"quantity value {value} must be non-negative\"),\n",
    );
    out.push_str(
        "            Self::BelowMin { value, min } => write!(f, \"quantity value {value} is below minimum {min}\"),\n",
    );
    out.push_str(
        "            Self::AboveMax { value, max } => write!(f, \"quantity value {value} exceeds maximum {max}\"),\n",
    );
    out.push_str("        }\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");
    out.push_str("impl core::error::Error for QuantityError {}\n");

    for spec in &normalized {
        render_rust_quantity(&mut out, spec);
    }

    Ok(out)
}

fn render_rust_quantity(out: &mut String, spec: &QuantityContractSpec) {
    let name = &spec.type_name;
    let meaning_lit = escape_string_lit(&spec.meaning);
    let dim_lit = escape_string_lit(&spec.dimension);
    let unit_lit = escape_string_lit(&spec.unit);
    let char_lit = escape_string_lit(spec.character.as_str());

    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "/// Dimensional quantity `{name}` (meaning: `{}`, dimension: `{}`, unit: `{}`, character: `{}`).",
        spec.meaning,
        spec.dimension,
        spec.unit,
        spec.character.as_str()
    );
    out.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]\n");
    out.push_str("#[repr(transparent)]\n");
    let _ = writeln!(out, "pub struct {name}(i64);\n");

    if spec.character == QuantityCharacter::Point {
        let diff_name = format!("{name}Diff");
        let _ = writeln!(
            out,
            "/// Affine difference displacement paired with point quantity `{name}`."
        );
        out.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]\n");
        out.push_str("#[repr(transparent)]\n");
        let _ = writeln!(out, "pub struct {diff_name}(i64);\n");

        let _ = writeln!(out, "impl {diff_name} {{");
        out.push_str("    #[must_use]\n");
        out.push_str("    pub const fn new(delta: i64) -> Self {\n");
        out.push_str("        Self(delta)\n");
        out.push_str("    }\n\n");
        out.push_str("    #[must_use]\n");
        out.push_str("    pub const fn value(self) -> i64 {\n");
        out.push_str("        self.0\n");
        out.push_str("    }\n\n");
        out.push_str("    #[must_use]\n");
        out.push_str("    pub const fn checked_add(self, rhs: Self) -> Option<Self> {\n");
        out.push_str("        match self.0.checked_add(rhs.0) {\n");
        out.push_str("            Some(sum) => Some(Self(sum)),\n");
        out.push_str("            None => None,\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");
        out.push_str("    #[must_use]\n");
        out.push_str("    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {\n");
        out.push_str("        match self.0.checked_sub(rhs.0) {\n");
        out.push_str("            Some(diff) => Some(Self(diff)),\n");
        out.push_str("            None => None,\n");
        out.push_str("        }\n");
        out.push_str("    }\n\n");
        out.push_str("    #[must_use]\n");
        out.push_str("    pub const fn checked_neg(self) -> Option<Self> {\n");
        out.push_str("        match self.0.checked_neg() {\n");
        out.push_str("            Some(neg) => Some(Self(neg)),\n");
        out.push_str("            None => None,\n");
        out.push_str("        }\n");
        out.push_str("    }\n");
        out.push_str("}\n\n");
    }

    let _ = writeln!(out, "impl {name} {{");
    let _ = writeln!(out, "    pub const MEANING: &'static str = {meaning_lit};");
    let _ = writeln!(out, "    pub const DIMENSION: &'static str = {dim_lit};");
    let _ = writeln!(out, "    pub const UNIT: &'static str = {unit_lit};");
    let _ = writeln!(out, "    pub const CHARACTER: &'static str = {char_lit};");
    let _ = writeln!(
        out,
        "    pub const NON_NEGATIVE: bool = {};",
        spec.non_negative
    );
    if let Some(min_val) = spec.min {
        let _ = writeln!(
            out,
            "    pub const MIN: i64 = {};",
            format_rust_i64(min_val)
        );
    }
    if let Some(max_val) = spec.max {
        let _ = writeln!(
            out,
            "    pub const MAX: i64 = {};",
            format_rust_i64(max_val)
        );
    }

    out.push_str("\n    pub const fn try_new(value: i64) -> Result<Self, QuantityError> {\n");
    if spec.non_negative {
        out.push_str("        if value < 0 {\n");
        out.push_str("            return Err(QuantityError::NegativeValue { value });\n");
        out.push_str("        }\n");
    }
    if let Some(min_val) = spec.min
        && !(spec.non_negative && min_val == 0)
    {
        let lit = format_rust_i64(min_val);
        let _ = writeln!(out, "        if value < {lit} {{");
        let _ = writeln!(
            out,
            "            return Err(QuantityError::BelowMin {{ value, min: {lit} }});"
        );
        out.push_str("        }\n");
    }
    if let Some(max_val) = spec.max {
        let lit = format_rust_i64(max_val);
        let _ = writeln!(out, "        if value > {lit} {{");
        let _ = writeln!(
            out,
            "            return Err(QuantityError::AboveMax {{ value, max: {lit} }});"
        );
        out.push_str("        }\n");
    }
    out.push_str("        Ok(Self(value))\n");
    out.push_str("    }\n\n");

    out.push_str("    #[must_use]\n");
    out.push_str("    pub const fn value(self) -> i64 {\n");
    out.push_str("        self.0\n");
    out.push_str("    }\n");

    match spec.character {
        QuantityCharacter::Absolute | QuantityCharacter::Difference => {
            out.push_str("\n    #[must_use]\n");
            out.push_str("    pub const fn checked_add(self, rhs: Self) -> Option<Self> {\n");
            out.push_str("        match self.0.checked_add(rhs.0) {\n");
            out.push_str("            Some(sum) => match Self::try_new(sum) {\n");
            out.push_str("                Ok(valid) => Some(valid),\n");
            out.push_str("                Err(_) => None,\n");
            out.push_str("            },\n");
            out.push_str("            None => None,\n");
            out.push_str("        }\n");
            out.push_str("    }\n\n");

            out.push_str("    #[must_use]\n");
            out.push_str("    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {\n");
            out.push_str("        match self.0.checked_sub(rhs.0) {\n");
            out.push_str("            Some(diff) => match Self::try_new(diff) {\n");
            out.push_str("                Ok(valid) => Some(valid),\n");
            out.push_str("                Err(_) => None,\n");
            out.push_str("            },\n");
            out.push_str("            None => None,\n");
            out.push_str("        }\n");
            out.push_str("    }\n");

            // Non-negative Absolute quantities cannot be negated (compile-time unrepresentable).
            // Signed Absolute and Difference quantities expose checked_neg.
            let allow_neg = spec.character == QuantityCharacter::Difference || !spec.non_negative;
            if allow_neg {
                out.push_str("\n    #[must_use]\n");
                out.push_str("    pub const fn checked_neg(self) -> Option<Self> {\n");
                out.push_str("        match self.0.checked_neg() {\n");
                out.push_str("            Some(neg) => match Self::try_new(neg) {\n");
                out.push_str("                Ok(valid) => Some(valid),\n");
                out.push_str("                Err(_) => None,\n");
                out.push_str("            },\n");
                out.push_str("            None => None,\n");
                out.push_str("        }\n");
                out.push_str("    }\n");
            }
        }
        QuantityCharacter::Point => {
            let diff_name = format!("{name}Diff");
            out.push_str("\n    /// Subtracts two points, yielding a signed displacement.\n");
            out.push_str(
                "    /// Adding two points is intentionally unrepresentable at compile time.\n",
            );
            out.push_str("    #[must_use]\n");
            let _ = writeln!(
                out,
                "    pub const fn checked_sub(self, rhs: Self) -> Option<{diff_name}> {{"
            );
            out.push_str("        match self.0.checked_sub(rhs.0) {\n");
            let _ = writeln!(out, "            Some(delta) => Some({diff_name}(delta)),");
            out.push_str("            None => None,\n");
            out.push_str("        }\n");
            out.push_str("    }\n\n");

            out.push_str("    /// Translates this point by an affine displacement.\n");
            out.push_str("    #[must_use]\n");
            let _ = writeln!(
                out,
                "    pub const fn checked_add_diff(self, delta: {diff_name}) -> Option<Self> {{"
            );
            out.push_str("        match self.0.checked_add(delta.0) {\n");
            out.push_str("            Some(next) => match Self::try_new(next) {\n");
            out.push_str("                Ok(valid) => Some(valid),\n");
            out.push_str("                Err(_) => None,\n");
            out.push_str("            },\n");
            out.push_str("            None => None,\n");
            out.push_str("        }\n");
            out.push_str("    }\n");
        }
    }

    for conv in &spec.conversions {
        let method_unit = to_snake_ident(&conv.target_unit);
        let target = &conv.target_type;
        let num = conv.scale_num;
        let den = conv.scale_den;
        out.push_str("\n    /// Explicitly declared linear unit conversion.\n");
        out.push_str("    #[must_use]\n");
        let _ = writeln!(
            out,
            "    pub const fn to_{method_unit}(self) -> Option<{target}> {{"
        );
        let _ = writeln!(
            out,
            "        let scaled = match (self.0 as i128).checked_mul({num}_i128) {{"
        );
        out.push_str("            Some(v) => v,\n");
        out.push_str("            None => return None,\n");
        out.push_str("        };\n");
        let _ = writeln!(
            out,
            "        let divided = match scaled.checked_div({den}_i128) {{"
        );
        out.push_str("            Some(v) => v,\n");
        out.push_str("            None => return None,\n");
        out.push_str("        };\n");
        out.push_str("        if divided < (i64::MIN as i128) || divided > (i64::MAX as i128) {\n");
        out.push_str("            return None;\n");
        out.push_str("        }\n");
        let _ = writeln!(out, "        match {target}::try_new(divided as i64) {{");
        out.push_str("            Ok(valid) => Some(valid),\n");
        out.push_str("            Err(_) => None,\n");
        out.push_str("        }\n");
        out.push_str("    }\n");
    }

    out.push_str("}\n");
}

fn format_rust_i64(value: i64) -> String {
    if value == i64::MIN {
        "i64::MIN".to_string()
    } else {
        format!("{value}_i64")
    }
}

/// Renders a standalone `#![no_std]` `Cargo.toml` manifest for `--emit-crate`.
pub fn render_quantity_crate_manifest(crate_name: &str) -> Result<String, String> {
    if crate_name.is_empty() || crate_name.len() > MAX_CRATE_NAME_LEN || !crate_name.is_ascii() {
        return Err(format!(
            "crate name `{crate_name}` must be a non-empty ASCII identifier of at most {MAX_CRATE_NAME_LEN} bytes"
        ));
    }
    let bytes = crate_name.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err(format!(
            "crate name `{crate_name}` must start with an ASCII lowercase letter"
        ));
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "crate name `{crate_name}` may only contain ASCII lowercase letters, digits, `-`, or `_`"
        ));
    }
    let mut out = String::new();
    out.push_str("# Generated by kamacite-validate generate-quantities\n");
    out.push_str("# Schema: kamacite.quantities-codegen.v1. Do not edit by hand.\n\n");
    out.push_str("[package]\n");
    let _ = writeln!(out, "name = \"{crate_name}\"");
    out.push_str("version = \"0.1.0\"\n");
    out.push_str("edition = \"2024\"\n");
    out.push_str("publish = false\n");
    Ok(out)
}

// ---------------------------------------------------------------------------
// 2. TypeScript nominal branded type code generator
// ---------------------------------------------------------------------------

/// Emits nominal branded TypeScript quantity types, runtime parsers, affine
/// helpers, and explicit declared unit conversions.
pub fn emit_quantity_typescript(specs: &[QuantityContractSpec]) -> Result<String, String> {
    let normalized = validate_and_normalize_quantity_specs(specs)?;
    let mut out = String::new();

    out.push_str(
        "// Generated by kamacite-validate generate-quantities (kamacite.quantities-codegen.v1).\n",
    );
    out.push_str("// Do not edit by hand; regenerate from source quantity contracts.\n");

    for spec in &normalized {
        let name = &spec.type_name;
        let dim_lit = escape_string_lit(&spec.dimension);
        let unit_lit = escape_string_lit(&spec.unit);

        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "export type {name} = number & {{ readonly __brand: \"{name}\"; readonly __dimension: {dim_lit}; readonly __unit: {unit_lit} }};"
        );

        let mut checks = vec!["Number.isSafeInteger(value)".to_string()];
        if spec.non_negative {
            checks.push("value >= 0".to_string());
        }
        if let Some(min_val) = spec.min
            && !(spec.non_negative && min_val == 0)
        {
            checks.push(format!("value >= {min_val}"));
        }
        if let Some(max_val) = spec.max {
            checks.push(format!("value <= {max_val}"));
        }
        let cond = checks.join(" && ");

        let _ = writeln!(
            out,
            "export function is{name}(value: number): value is {name} {{"
        );
        let _ = writeln!(out, "  return {cond};");
        out.push_str("}\n");

        let _ = writeln!(out, "export function parse{name}(value: number): {name} {{");
        let _ = writeln!(out, "  if (!is{name}(value)) {{");
        let _ = writeln!(
            out,
            "    throw new RangeError(`invalid {name}: ${{value}}`);"
        );
        out.push_str("  }\n");
        out.push_str("  return value;\n");
        out.push_str("}\n");

        match spec.character {
            QuantityCharacter::Absolute | QuantityCharacter::Difference => {
                let _ = writeln!(
                    out,
                    "export function add{name}(lhs: {name}, rhs: {name}): {name} {{"
                );
                let _ = writeln!(out, "  return parse{name}(lhs + rhs);");
                out.push_str("}\n");
                let _ = writeln!(
                    out,
                    "export function sub{name}(lhs: {name}, rhs: {name}): {name} {{"
                );
                let _ = writeln!(out, "  return parse{name}(lhs - rhs);");
                out.push_str("}\n");
                if spec.character == QuantityCharacter::Difference || !spec.non_negative {
                    let _ = writeln!(out, "export function neg{name}(value: {name}): {name} {{");
                    let _ = writeln!(out, "  return parse{name}(-value);");
                    out.push_str("}\n");
                }
            }
            QuantityCharacter::Point => {
                let diff_name = format!("{name}Diff");
                let _ = writeln!(
                    out,
                    "export type {diff_name} = number & {{ readonly __brand: \"{diff_name}\"; readonly __dimension: {dim_lit}; readonly __unit: {unit_lit} }};"
                );
                let _ = writeln!(
                    out,
                    "export function parse{diff_name}(value: number): {diff_name} {{"
                );
                out.push_str("  if (!Number.isSafeInteger(value)) {\n");
                let _ = writeln!(
                    out,
                    "    throw new RangeError(`invalid {diff_name}: ${{value}}`);"
                );
                out.push_str("  }\n");
                let _ = writeln!(out, "  return value as {diff_name};");
                out.push_str("}\n");
                let _ = writeln!(
                    out,
                    "export function sub{name}(lhs: {name}, rhs: {name}): {diff_name} {{"
                );
                let _ = writeln!(out, "  return parse{diff_name}(lhs - rhs);");
                out.push_str("}\n");
                let _ = writeln!(
                    out,
                    "export function add{name}Diff(point: {name}, delta: {diff_name}): {name} {{"
                );
                let _ = writeln!(out, "  return parse{name}(point + delta);");
                out.push_str("}\n");
            }
        }

        for conv in &spec.conversions {
            let target = &conv.target_type;
            let unit_pascal = to_pascal_ident(&conv.target_unit);
            let _ = writeln!(
                out,
                "export function convert{name}To{unit_pascal}(value: {name}): {target} {{"
            );
            let _ = writeln!(
                out,
                "  return parse{target}(Math.trunc((value * {}) / {}));",
                conv.scale_num, conv.scale_den
            );
            out.push_str("}\n");
        }
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 3. Lean 4.37.1 proof module generator (0 sorry, 0 custom axiom)
// ---------------------------------------------------------------------------

/// Emits a self-contained Lean 4.37.1 proof module with 0 `sorry` and 0 custom
/// `axiom`, proving non-negativity preservation under addition, non-negativity
/// preservation under explicit conversions, and `Point` difference cancellation.
pub fn emit_quantity_lean(specs: &[QuantityContractSpec]) -> Result<String, String> {
    let normalized = validate_and_normalize_quantity_specs(specs)?;
    let mut out = String::new();

    out.push_str("-- Generated by kamacite-validate generate-quantities\n");
    out.push_str("-- Schema: kamacite.quantities-codegen.v1\n");
    out.push_str("-- Standard Lean kernel compatibility: propext, Classical.choice, Quot.sound\n");
    out.push_str("-- All proof obligations discharged completely.\n\n");
    out.push_str("namespace KamaciteQuantities\n");

    for spec in &normalized {
        let name = &spec.type_name;
        let _ = writeln!(out);
        let _ = writeln!(out, "structure {name} where");
        out.push_str("  val : Int\n");
        if spec.non_negative {
            out.push_str("  nonneg : 0 ≤ val\n");
        }
        if let Some(min_val) = spec.min
            && !(spec.non_negative && min_val == 0)
        {
            let _ = writeln!(out, "  ge_min : ({min_val} : Int) ≤ val");
        }
        if let Some(max_val) = spec.max {
            let _ = writeln!(out, "  le_max : val ≤ ({max_val} : Int)");
        }

        match spec.character {
            QuantityCharacter::Absolute | QuantityCharacter::Difference => {
                if spec.non_negative {
                    let _ = writeln!(out);
                    let _ = writeln!(
                        out,
                        "theorem {name}_add_nonneg (a b : {name}) : 0 ≤ a.val + b.val := by"
                    );
                    out.push_str("  have ha := a.nonneg\n");
                    out.push_str("  have hb := b.nonneg\n");
                    out.push_str("  omega\n");
                } else {
                    let _ = writeln!(out);
                    let _ = writeln!(
                        out,
                        "theorem {name}_add_neg_cancel (a : {name}) : a.val + (-a.val) = 0 := by"
                    );
                    out.push_str("  omega\n");
                }
            }
            QuantityCharacter::Point => {
                let diff_name = format!("{name}Diff");
                let _ = writeln!(out);
                let _ = writeln!(out, "structure {diff_name} where");
                out.push_str("  delta : Int\n");

                let _ = writeln!(out);
                let _ = writeln!(out, "def {name}.sub (a b : {name}) : {diff_name} :=");
                out.push_str("  { delta := a.val - b.val }\n");

                let _ = writeln!(out);
                let _ = writeln!(
                    out,
                    "def {name}.addDiffRaw (p : {name}) (d : {diff_name}) : Int :="
                );
                out.push_str("  p.val + d.delta\n");

                let _ = writeln!(out);
                let _ = writeln!(out, "theorem {name}_diff_cancel (a b : {name}) :");
                let _ = writeln!(out, "    ({name}.sub a b).delta + b.val = a.val := by");
                let _ = writeln!(out, "  simp only [{name}.sub]");
                out.push_str("  omega\n");

                let _ = writeln!(out);
                let _ = writeln!(out, "theorem {name}_addDiff_cancel (a b : {name}) :");
                let _ = writeln!(
                    out,
                    "    {name}.addDiffRaw b ({name}.sub a b) = a.val := by"
                );
                let _ = writeln!(out, "  simp only [{name}.addDiffRaw, {name}.sub]");
                out.push_str("  omega\n");
            }
        }

        for conv in &spec.conversions {
            let unit_snake = to_snake_ident(&conv.target_unit);
            let raw_fn = format!("{name}_to_{unit_snake}_raw");
            let num = conv.scale_num;
            let den = conv.scale_den;

            let _ = writeln!(out);
            let _ = writeln!(out, "def {raw_fn} (a : {name}) : Int :=");
            let _ = writeln!(out, "  Int.tdiv (a.val * ({num} : Int)) ({den} : Int)");

            let _ = writeln!(out);
            if spec.non_negative {
                let _ = writeln!(
                    out,
                    "theorem {name}_to_{unit_snake}_nonneg (a : {name}) : 0 ≤ {raw_fn} a := by"
                );
                let _ = writeln!(out, "  unfold {raw_fn}");
                out.push_str("  have ha := a.nonneg\n");
                out.push_str("  exact Int.tdiv_nonneg (Int.mul_nonneg ha (by omega)) (by omega)\n");
            } else {
                let _ = writeln!(
                    out,
                    "theorem {name}_to_{unit_snake}_nonneg_of_nonneg (a : {name}) (ha : 0 ≤ a.val) : 0 ≤ {raw_fn} a := by"
                );
                let _ = writeln!(out, "  unfold {raw_fn}");
                out.push_str("  exact Int.tdiv_nonneg (Int.mul_nonneg ha (by omega)) (by omega)\n");
            }
        }
    }

    out.push_str("\nend KamaciteQuantities\n");
    Ok(out)
}

// ---------------------------------------------------------------------------
// 4. Noble SSA (`.nssa`) total, pointer-free, UB-free kernel generator
// ---------------------------------------------------------------------------

/// Emits total, pointer-free, UB-free Noble SSA (`.nssa`) kernels matching
/// `noble-ssa`'s multi-function module grammar (`nssa_module.rs`):
/// - `<snake>_validate(%v: i64) -> i64` returning `1` iff `%v` satisfies all
///   non-negative and min/max bounds, else `0`.
/// - Compile-time affine algebra:
///   - `Absolute` & `Difference`: `<snake>_checked_add` and `<snake>_checked_sub`
///     with explicit two's-complement overflow guards and bounds checks.
///   - `Point`: NO `<snake>_checked_add` (`Point + Point` is unrepresentable);
///     emits `<snake>_checked_sub` (yielding signed delta) and
///     `<snake>_checked_add_diff`.
///   - `NonNegative` `Absolute`: NO `<snake>_checked_neg`; signed `Absolute` and
///     `Difference` emit `<snake>_checked_neg`.
/// - Explicit declared conversions only (`<snake>_to_<unit>`).
pub fn emit_quantity_nssa(specs: &[QuantityContractSpec]) -> Result<String, String> {
    let normalized = validate_and_normalize_quantity_specs(specs)?;
    let by_name: BTreeMap<&str, &QuantityContractSpec> = normalized
        .iter()
        .map(|spec| (spec.type_name.as_str(), spec))
        .collect();

    let mut out = String::new();
    out.push_str("// Generated by kamacite-validate generate-quantities\n");
    out.push_str("// Schema: kamacite.quantities-codegen.v1\n");
    out.push_str("// Total, pointer-free, UB-free Noble SSA (.nssa) quantity kernels.\n");

    // Emit all validators first so every subsequent kernel can call any validator.
    for spec in &normalized {
        render_nssa_validator(&mut out, spec);
    }

    for spec in &normalized {
        render_nssa_operations(&mut out, spec, &by_name);
    }

    Ok(out)
}

fn nssa_invalid_sentinel(spec: &QuantityContractSpec) -> i64 {
    if spec.non_negative { -1 } else { 0 }
}

fn render_nssa_validator(out: &mut String, spec: &QuantityContractSpec) {
    let snake = pascal_to_snake(&spec.type_name);
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "// Validate `{}` (meaning: `{}`, dimension: `{}`, unit: `{}`, character: `{}`).",
        spec.type_name,
        spec.meaning,
        spec.dimension,
        spec.unit,
        spec.character.as_str()
    );
    let _ = writeln!(out, "fn {snake}_validate(%v: i64) -> i64 {{");

    let mut checks: Vec<String> = Vec::new();
    if spec.non_negative {
        out.push_str("  %ok_nn = i64.ge %v, 0\n");
        checks.push("%ok_nn".to_string());
    }
    if let Some(min_val) = spec.min
        && !(spec.non_negative && min_val == 0)
    {
        let _ = writeln!(out, "  %ok_min = i64.ge %v, {min_val}");
        checks.push("%ok_min".to_string());
    }
    if let Some(max_val) = spec.max {
        let _ = writeln!(out, "  %ok_max = i64.le %v, {max_val}");
        checks.push("%ok_max".to_string());
    }

    match checks.as_slice() {
        [] => {
            out.push_str("  %ok = i64.eq %v, %v\n");
            out.push_str("  ret %ok\n");
        }
        [only] => {
            let _ = writeln!(out, "  ret {only}");
        }
        [first, second] => {
            let _ = writeln!(out, "  %ok = i64.and {first}, {second}");
            out.push_str("  ret %ok\n");
        }
        [first, second, third] => {
            let _ = writeln!(out, "  %ok_lo = i64.and {first}, {second}");
            let _ = writeln!(out, "  %ok = i64.and %ok_lo, {third}");
            out.push_str("  ret %ok\n");
        }
        _ => {
            let mut acc = checks[0].clone();
            for (idx, item) in checks.iter().enumerate().skip(1) {
                let next_var = format!("%ok_step_{idx}");
                let _ = writeln!(out, "  {next_var} = i64.and {acc}, {item}");
                acc = next_var;
            }
            let _ = writeln!(out, "  ret {acc}");
        }
    }
    out.push_str("}\n");
}

fn render_nssa_operations(
    out: &mut String,
    spec: &QuantityContractSpec,
    by_name: &BTreeMap<&str, &QuantityContractSpec>,
) {
    let snake = pascal_to_snake(&spec.type_name);
    let sentinel = nssa_invalid_sentinel(spec);

    match spec.character {
        QuantityCharacter::Absolute | QuantityCharacter::Difference => {
            // Checked addition with explicit two's-complement signed overflow check.
            let _ = writeln!(out);
            let _ = writeln!(out, "fn {snake}_checked_add(%a: i64, %b: i64) -> i64 {{");
            let _ = writeln!(out, "  %a_ok = call {snake}_validate(%a)");
            let _ = writeln!(out, "  %b_ok = call {snake}_validate(%b)");
            out.push_str("  %in_ok = i64.and %a_ok, %b_ok\n");
            out.push_str("  %sum = i64.add %a, %b\n");
            out.push_str("  %xor_ab = i64.xor %a, %b\n");
            out.push_str("  %xor_sa = i64.xor %sum, %a\n");
            out.push_str("  %same_sign = i64.ge %xor_ab, 0\n");
            out.push_str("  %sign_flip = i64.lt %xor_sa, 0\n");
            out.push_str("  %ovf = i64.and %same_sign, %sign_flip\n");
            out.push_str("  %no_ovf = i64.eq %ovf, 0\n");
            let _ = writeln!(out, "  %sum_ok = call {snake}_validate(%sum)");
            out.push_str("  %chk = i64.and %no_ovf, %sum_ok\n");
            out.push_str("  %all_ok = i64.and %in_ok, %chk\n");
            out.push_str("  %res = if %all_ok {\n");
            out.push_str("    yield %sum\n");
            out.push_str("  } else {\n");
            let _ = writeln!(out, "    yield {sentinel}");
            out.push_str("  }\n");
            out.push_str("  ret %res\n");
            out.push_str("}\n");

            // Checked subtraction with explicit signed overflow check.
            let _ = writeln!(out);
            let _ = writeln!(out, "fn {snake}_checked_sub(%a: i64, %b: i64) -> i64 {{");
            let _ = writeln!(out, "  %a_ok = call {snake}_validate(%a)");
            let _ = writeln!(out, "  %b_ok = call {snake}_validate(%b)");
            out.push_str("  %in_ok = i64.and %a_ok, %b_ok\n");
            out.push_str("  %diff = i64.sub %a, %b\n");
            out.push_str("  %xor_ab = i64.xor %a, %b\n");
            out.push_str("  %xor_da = i64.xor %diff, %a\n");
            out.push_str("  %diff_sign = i64.lt %xor_ab, 0\n");
            out.push_str("  %sign_flip = i64.lt %xor_da, 0\n");
            out.push_str("  %ovf = i64.and %diff_sign, %sign_flip\n");
            out.push_str("  %no_ovf = i64.eq %ovf, 0\n");
            let _ = writeln!(out, "  %diff_ok = call {snake}_validate(%diff)");
            out.push_str("  %chk = i64.and %no_ovf, %diff_ok\n");
            out.push_str("  %all_ok = i64.and %in_ok, %chk\n");
            out.push_str("  %res = if %all_ok {\n");
            out.push_str("    yield %diff\n");
            out.push_str("  } else {\n");
            let _ = writeln!(out, "    yield {sentinel}");
            out.push_str("  }\n");
            out.push_str("  ret %res\n");
            out.push_str("}\n");

            // Non-negative Absolute quantities cannot be negated (omitted at codegen time).
            if spec.character == QuantityCharacter::Difference || !spec.non_negative {
                let _ = writeln!(out);
                let _ = writeln!(out, "fn {snake}_checked_neg(%v: i64) -> i64 {{");
                let _ = writeln!(out, "  %v_ok = call {snake}_validate(%v)");
                out.push_str("  %not_min = i64.ne %v, -9223372036854775808\n");
                out.push_str("  %neg = i64.neg %v\n");
                let _ = writeln!(out, "  %neg_ok = call {snake}_validate(%neg)");
                out.push_str("  %chk = i64.and %not_min, %neg_ok\n");
                out.push_str("  %all_ok = i64.and %v_ok, %chk\n");
                out.push_str("  %res = if %all_ok {\n");
                out.push_str("    yield %neg\n");
                out.push_str("  } else {\n");
                let _ = writeln!(out, "    yield {sentinel}");
                out.push_str("  }\n");
                out.push_str("  ret %res\n");
                out.push_str("}\n");
            }
        }
        QuantityCharacter::Point => {
            // Point + Point is intentionally omitted (unrepresentable at compile time).
            // Point - Point yields a signed displacement delta.
            let _ = writeln!(out);
            let _ = writeln!(out, "fn {snake}_checked_sub(%a: i64, %b: i64) -> i64 {{");
            let _ = writeln!(out, "  %a_ok = call {snake}_validate(%a)");
            let _ = writeln!(out, "  %b_ok = call {snake}_validate(%b)");
            out.push_str("  %in_ok = i64.and %a_ok, %b_ok\n");
            out.push_str("  %delta = i64.sub %a, %b\n");
            out.push_str("  %xor_ab = i64.xor %a, %b\n");
            out.push_str("  %xor_da = i64.xor %delta, %a\n");
            out.push_str("  %diff_sign = i64.lt %xor_ab, 0\n");
            out.push_str("  %sign_flip = i64.lt %xor_da, 0\n");
            out.push_str("  %ovf = i64.and %diff_sign, %sign_flip\n");
            out.push_str("  %no_ovf = i64.eq %ovf, 0\n");
            out.push_str("  %all_ok = i64.and %in_ok, %no_ovf\n");
            out.push_str("  %res = if %all_ok {\n");
            out.push_str("    yield %delta\n");
            out.push_str("  } else {\n");
            out.push_str("    yield 0\n");
            out.push_str("  }\n");
            out.push_str("  ret %res\n");
            out.push_str("}\n");

            // Point + signed displacement yields a validated Point.
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "fn {snake}_checked_add_diff(%p: i64, %delta: i64) -> i64 {{"
            );
            let _ = writeln!(out, "  %p_ok = call {snake}_validate(%p)");
            out.push_str("  %next = i64.add %p, %delta\n");
            out.push_str("  %xor_pd = i64.xor %p, %delta\n");
            out.push_str("  %xor_np = i64.xor %next, %p\n");
            out.push_str("  %same_sign = i64.ge %xor_pd, 0\n");
            out.push_str("  %sign_flip = i64.lt %xor_np, 0\n");
            out.push_str("  %ovf = i64.and %same_sign, %sign_flip\n");
            out.push_str("  %no_ovf = i64.eq %ovf, 0\n");
            let _ = writeln!(out, "  %next_ok = call {snake}_validate(%next)");
            out.push_str("  %chk = i64.and %no_ovf, %next_ok\n");
            out.push_str("  %all_ok = i64.and %p_ok, %chk\n");
            out.push_str("  %res = if %all_ok {\n");
            out.push_str("    yield %next\n");
            out.push_str("  } else {\n");
            let _ = writeln!(out, "    yield {sentinel}");
            out.push_str("  }\n");
            out.push_str("  ret %res\n");
            out.push_str("}\n");
        }
    }

    for conv in &spec.conversions {
        let unit_snake = to_snake_ident(&conv.target_unit);
        let target_snake = pascal_to_snake(&conv.target_type);
        let target_sentinel = by_name
            .get(conv.target_type.as_str())
            .map_or(-1, |target| nssa_invalid_sentinel(target));
        let num = conv.scale_num;
        let den = conv.scale_den;

        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "// Explicit declared conversion `{}` -> `{}` ({num}/{den}).",
            spec.type_name, conv.target_type
        );
        let _ = writeln!(out, "fn {snake}_to_{unit_snake}(%v: i64) -> i64 {{");
        let _ = writeln!(out, "  %src_ok = call {snake}_validate(%v)");

        if den == 1 {
            let max_in = i64::MAX / num;
            let min_in = i64::MIN / num;
            let _ = writeln!(out, "  %in_hi = i64.le %v, {max_in}");
            let _ = writeln!(out, "  %in_lo = i64.ge %v, {min_in}");
            out.push_str("  %mul_safe = i64.and %in_hi, %in_lo\n");
            let _ = writeln!(out, "  %conv = i64.mul %v, {num}");
            let _ = writeln!(out, "  %dst_ok = call {target_snake}_validate(%conv)");
            out.push_str("  %chk = i64.and %mul_safe, %dst_ok\n");
            out.push_str("  %all_ok = i64.and %src_ok, %chk\n");
        } else {
            // Static denominator `den > 0` guarantees total, trap-free division in Noble SSA.
            out.push_str("  %vf = i64.to_f64 %v\n");
            if num == 1 {
                let _ = writeln!(out, "  %div_f = f64.div %vf, {den}.0");
            } else {
                let _ = writeln!(out, "  %scaled_f = f64.mul %vf, {num}.0");
                let _ = writeln!(out, "  %div_f = f64.div %scaled_f, {den}.0");
            }
            out.push_str("  %conv = f64.to_i64 %div_f\n");
            let _ = writeln!(out, "  %dst_ok = call {target_snake}_validate(%conv)");
            out.push_str("  %all_ok = i64.and %src_ok, %dst_ok\n");
        }

        out.push_str("  %res = if %all_ok {\n");
        out.push_str("    yield %conv\n");
        out.push_str("  } else {\n");
        let _ = writeln!(out, "    yield {target_sentinel}");
        out.push_str("  }\n");
        out.push_str("  ret %res\n");
        out.push_str("}\n");
    }
}

// ---------------------------------------------------------------------------
// 5. Deterministic BLAKE3 receipt builder (`kamacite.quantities-codegen.v1`)
// ---------------------------------------------------------------------------

/// Builds the deterministic `kamacite.quantities-codegen.v1` receipt binding
/// canonical spec bytes, generated Rust source, and generated Lean 4 source
/// via BLAKE3 digests.
pub fn build_quantity_receipt(
    specs: &[QuantityContractSpec],
    rust_code: &str,
    lean_code: &str,
) -> QuantityCodegenReceipt {
    let mut normalized = validate_and_normalize_quantity_specs(specs).unwrap_or_else(|_| {
        let mut fallback = specs.to_vec();
        fallback.sort_by(|left, right| left.type_name.cmp(&right.type_name));
        fallback
    });
    normalized.sort_by(|left, right| left.type_name.cmp(&right.type_name));

    let canonical_spec_bytes = serde_json::to_vec(&normalized).unwrap_or_default();
    let spec_blake3 = Blake3Hex::from_bytes(&canonical_spec_bytes);
    let rust_blake3 = Blake3Hex::from_bytes(rust_code.as_bytes());
    let lean_blake3 = Blake3Hex::from_bytes(lean_code.as_bytes());

    let banned_raw_types: Vec<String> = DEFAULT_BANNED_RAW_QUANTITY_TYPES
        .iter()
        .map(|ty| (*ty).to_string())
        .collect();

    let quantities = normalized
        .into_iter()
        .map(|spec| QuantityCodegenEntry {
            type_name: spec.type_name,
            meaning: spec.meaning,
            dimension: spec.dimension,
            unit: spec.unit,
            character: spec.character,
            non_negative: spec.non_negative,
            field_stems: spec.field_stems,
            banned_raw_types: banned_raw_types.clone(),
        })
        .collect();

    QuantityCodegenReceipt {
        schema: QUANTITY_CODEGEN_SCHEMA_VERSION.to_string(),
        spec_blake3,
        rust_blake3,
        lean_blake3,
        nssa_blake3: None,
        quantities,
    }
}

/// Builds the deterministic `kamacite.quantities-codegen.v1` receipt binding
/// canonical spec bytes, Rust, Lean 4, and Noble SSA (`.nssa`) artifacts.
pub fn build_quantity_receipt_with_nssa(
    specs: &[QuantityContractSpec],
    rust_code: &str,
    lean_code: &str,
    nssa_code: &str,
) -> QuantityCodegenReceipt {
    build_quantity_receipt(specs, rust_code, lean_code).with_nssa_code(nssa_code)
}

fn escape_string_lit(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

// ---------------------------------------------------------------------------
// Pure zero-I/O Nickel subset tokenizer, parser, and bounded evaluator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum NickelToken {
    Let,
    In,
    Import,
    True,
    False,
    Null,
    Ident(String),
    Str(String),
    Int(i64),
    FloatLit,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Comma,
    Eq,
    Pipe,
    Amp,
    Dot,
    Colon,
    Semi,
}

fn tokenize_nickel(source: &str) -> Result<Vec<NickelToken>, String> {
    let bytes = source.as_bytes();
    let mut idx = 0usize;
    let mut tokens = Vec::new();

    while idx < bytes.len() {
        let byte = bytes[idx];
        if byte.is_ascii_whitespace() {
            idx += 1;
            continue;
        }
        if byte == b'#' {
            while idx < bytes.len() && bytes[idx] != b'\n' {
                idx += 1;
            }
            continue;
        }
        match byte {
            b'{' => {
                tokens.push(NickelToken::LBrace);
                idx += 1;
            }
            b'}' => {
                tokens.push(NickelToken::RBrace);
                idx += 1;
            }
            b'[' => {
                tokens.push(NickelToken::LBracket);
                idx += 1;
            }
            b']' => {
                tokens.push(NickelToken::RBracket);
                idx += 1;
            }
            b'(' => {
                tokens.push(NickelToken::LParen);
                idx += 1;
            }
            b')' => {
                tokens.push(NickelToken::RParen);
                idx += 1;
            }
            b',' => {
                tokens.push(NickelToken::Comma);
                idx += 1;
            }
            b'=' => {
                tokens.push(NickelToken::Eq);
                idx += 1;
            }
            b'|' => {
                tokens.push(NickelToken::Pipe);
                idx += 1;
            }
            b'&' => {
                tokens.push(NickelToken::Amp);
                idx += 1;
            }
            b'.' => {
                tokens.push(NickelToken::Dot);
                idx += 1;
            }
            b':' => {
                tokens.push(NickelToken::Colon);
                idx += 1;
            }
            b';' => {
                tokens.push(NickelToken::Semi);
                idx += 1;
            }
            b'"' => {
                let (text, next_idx) = scan_nickel_string(source, idx)?;
                tokens.push(NickelToken::Str(text));
                idx = next_idx;
            }
            b'-' if idx + 1 < bytes.len() && bytes[idx + 1].is_ascii_digit() => {
                let (tok, next_idx) = scan_nickel_number(source, idx)?;
                tokens.push(tok);
                idx = next_idx;
            }
            b'0'..=b'9' => {
                let (tok, next_idx) = scan_nickel_number(source, idx)?;
                tokens.push(tok);
                idx = next_idx;
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let start = idx;
                while idx < bytes.len()
                    && (bytes[idx].is_ascii_alphanumeric()
                        || bytes[idx] == b'_'
                        || bytes[idx] == b'-')
                {
                    idx += 1;
                }
                let word = &source[start..idx];
                let token = match word {
                    "let" => NickelToken::Let,
                    "in" => NickelToken::In,
                    "import" => NickelToken::Import,
                    "true" => NickelToken::True,
                    "false" => NickelToken::False,
                    "null" => NickelToken::Null,
                    _ => NickelToken::Ident(word.to_string()),
                };
                tokens.push(token);
            }
            other => {
                return Err(format!(
                    "unexpected character `{}` at byte offset {idx} in Nickel quantity contract",
                    char::from(other)
                ));
            }
        }
    }

    Ok(tokens)
}

fn scan_nickel_string(source: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = source.as_bytes();
    let mut idx = start + 1;
    let mut out = String::new();
    while idx < bytes.len() {
        let byte = bytes[idx];
        if byte == b'"' {
            return Ok((out, idx + 1));
        }
        if byte == b'\\' {
            idx += 1;
            if idx >= bytes.len() {
                return Err("unterminated escape sequence in Nickel string literal".to_string());
            }
            let esc = bytes[idx];
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                other => {
                    return Err(format!(
                        "unsupported escape `\\{}` in Nickel string literal",
                        char::from(other)
                    ));
                }
            }
            idx += 1;
        } else {
            let rest = &source[idx..];
            let Some(ch) = rest.chars().next() else {
                break;
            };
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    Err("unterminated string literal in Nickel quantity contract".to_string())
}

fn scan_nickel_number(source: &str, start: usize) -> Result<(NickelToken, usize), String> {
    let bytes = source.as_bytes();
    let mut idx = start;
    if bytes[idx] == b'-' {
        idx += 1;
    }
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    let mut is_float = false;
    if idx < bytes.len()
        && bytes[idx] == b'.'
        && idx + 1 < bytes.len()
        && bytes[idx + 1].is_ascii_digit()
    {
        is_float = true;
        idx += 1;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
    }
    let slice = &source[start..idx];
    if is_float {
        Ok((NickelToken::FloatLit, idx))
    } else {
        let value = slice
            .parse::<i64>()
            .map_err(|error| format!("invalid integer `{slice}` in Nickel contract: {error}"))?;
        Ok((NickelToken::Int(value), idx))
    }
}

#[derive(Clone, Debug)]
enum NickelExpr {
    Let {
        name: String,
        value: alloc::boxed::Box<NickelExpr>,
        body: alloc::boxed::Box<NickelExpr>,
    },
    Import,
    Record(Vec<(String, NickelExpr)>),
    Array(Vec<NickelExpr>),
    Merge(alloc::boxed::Box<NickelExpr>, alloc::boxed::Box<NickelExpr>),
    FieldAccess(alloc::boxed::Box<NickelExpr>, String),
    Ident(String),
    Str(String),
    Int(i64),
    Float,
    Bool(bool),
    Null,
}

struct NickelParser<'a> {
    tokens: &'a [NickelToken],
    pos: usize,
}

impl<'a> NickelParser<'a> {
    const fn new(tokens: &'a [NickelToken]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&'a NickelToken> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a NickelToken> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn expect_eof(&self) -> Result<(), String> {
        if let Some(tok) = self.peek() {
            return Err(format!(
                "unexpected trailing token `{tok:?}` in Nickel quantity contract"
            ));
        }
        Ok(())
    }

    fn parse_expr(&mut self, depth: usize) -> Result<NickelExpr, String> {
        if depth > MAX_NICKEL_DEPTH {
            return Err("Nickel quantity contract nesting depth exceeded".to_string());
        }
        if matches!(self.peek(), Some(NickelToken::Let)) {
            self.next();
            let name = match self.next() {
                Some(NickelToken::Ident(id)) => id.clone(),
                other => {
                    return Err(format!(
                        "expected identifier after `let` in Nickel contract, found {other:?}"
                    ));
                }
            };
            // Skip optional contract annotations on let binding name (e.g. `let x | Foo = ...`).
            while matches!(self.peek(), Some(NickelToken::Pipe)) {
                self.next();
                self.skip_contract_annotation(depth + 1)?;
            }
            if !matches!(self.next(), Some(NickelToken::Eq)) {
                return Err(format!(
                    "expected `=` after `let {name}` in Nickel contract"
                ));
            }
            let value = self.parse_expr(depth + 1)?;
            if !matches!(self.next(), Some(NickelToken::In)) {
                return Err(format!(
                    "expected `in` after `let {name} = ...` in Nickel contract"
                ));
            }
            let body = self.parse_expr(depth + 1)?;
            return Ok(NickelExpr::Let {
                name,
                value: alloc::boxed::Box::new(value),
                body: alloc::boxed::Box::new(body),
            });
        }

        let mut expr = self.parse_merge(depth + 1)?;
        while matches!(self.peek(), Some(NickelToken::Pipe)) {
            self.next();
            self.skip_contract_annotation(depth + 1)?;
        }
        // Allow chained `&` after an inline contract annotation if present.
        while matches!(self.peek(), Some(NickelToken::Amp)) {
            self.next();
            let rhs = self.parse_postfix(depth + 1)?;
            expr = NickelExpr::Merge(alloc::boxed::Box::new(expr), alloc::boxed::Box::new(rhs));
            while matches!(self.peek(), Some(NickelToken::Pipe)) {
                self.next();
                self.skip_contract_annotation(depth + 1)?;
            }
        }
        Ok(expr)
    }

    fn parse_merge(&mut self, depth: usize) -> Result<NickelExpr, String> {
        let mut left = self.parse_postfix(depth + 1)?;
        while matches!(self.peek(), Some(NickelToken::Amp)) {
            self.next();
            let right = self.parse_postfix(depth + 1)?;
            left = NickelExpr::Merge(alloc::boxed::Box::new(left), alloc::boxed::Box::new(right));
        }
        Ok(left)
    }

    fn parse_postfix(&mut self, depth: usize) -> Result<NickelExpr, String> {
        let mut expr = self.parse_primary(depth + 1)?;
        while matches!(self.peek(), Some(NickelToken::Dot)) {
            self.next();
            let field = match self.next() {
                Some(NickelToken::Ident(name)) => name.clone(),
                Some(NickelToken::Str(name)) => name.clone(),
                other => {
                    return Err(format!(
                        "expected field name after `.` in Nickel contract, found {other:?}"
                    ));
                }
            };
            expr = NickelExpr::FieldAccess(alloc::boxed::Box::new(expr), field);
        }
        Ok(expr)
    }

    fn parse_primary(&mut self, depth: usize) -> Result<NickelExpr, String> {
        if depth > MAX_NICKEL_DEPTH {
            return Err("Nickel quantity contract nesting depth exceeded".to_string());
        }
        match self.next() {
            Some(NickelToken::Import) => match self.next() {
                Some(NickelToken::Str(_)) => Ok(NickelExpr::Import),
                other => Err(format!(
                    "expected string literal after `import`, found {other:?}"
                )),
            },
            Some(NickelToken::LBrace) => self.parse_record(depth + 1),
            Some(NickelToken::LBracket) => self.parse_array(depth + 1),
            Some(NickelToken::LParen) => {
                let inner = self.parse_expr(depth + 1)?;
                if !matches!(self.next(), Some(NickelToken::RParen)) {
                    return Err("expected `)` in Nickel contract".to_string());
                }
                Ok(inner)
            }
            Some(NickelToken::Str(s)) => Ok(NickelExpr::Str(s.clone())),
            Some(NickelToken::Int(v)) => Ok(NickelExpr::Int(*v)),
            Some(NickelToken::FloatLit) => Ok(NickelExpr::Float),
            Some(NickelToken::True) => Ok(NickelExpr::Bool(true)),
            Some(NickelToken::False) => Ok(NickelExpr::Bool(false)),
            Some(NickelToken::Null) => Ok(NickelExpr::Null),
            Some(NickelToken::Ident(name)) => Ok(NickelExpr::Ident(name.clone())),
            other => Err(format!(
                "unexpected token `{other:?}` while parsing Nickel quantity contract"
            )),
        }
    }

    fn parse_record(&mut self, depth: usize) -> Result<NickelExpr, String> {
        let mut fields = Vec::new();
        while !matches!(self.peek(), Some(NickelToken::RBrace) | None) {
            let key = match self.next() {
                Some(NickelToken::Ident(id)) => id.clone(),
                Some(NickelToken::Str(s)) => s.clone(),
                other => {
                    return Err(format!(
                        "expected record field name in Nickel contract, found {other:?}"
                    ));
                }
            };
            // Skip metadata annotations like `unit | force = "millisecond"`.
            while matches!(self.peek(), Some(NickelToken::Pipe)) {
                self.next();
                self.skip_contract_annotation(depth + 1)?;
            }
            if !matches!(self.next(), Some(NickelToken::Eq)) {
                return Err(format!(
                    "expected `=` for record field `{key}` in Nickel contract"
                ));
            }
            let value = self.parse_expr(depth + 1)?;
            fields.push((key, value));
            if matches!(self.peek(), Some(NickelToken::Comma)) {
                self.next();
            } else {
                break;
            }
        }
        if !matches!(self.next(), Some(NickelToken::RBrace)) {
            return Err("expected `}` closing record in Nickel contract".to_string());
        }
        Ok(NickelExpr::Record(fields))
    }

    fn parse_array(&mut self, depth: usize) -> Result<NickelExpr, String> {
        let mut items = Vec::new();
        while !matches!(self.peek(), Some(NickelToken::RBracket) | None) {
            items.push(self.parse_expr(depth + 1)?);
            if matches!(self.peek(), Some(NickelToken::Comma)) {
                self.next();
            } else {
                break;
            }
        }
        if !matches!(self.next(), Some(NickelToken::RBracket)) {
            return Err("expected `]` closing array in Nickel contract".to_string());
        }
        Ok(NickelExpr::Array(items))
    }

    fn skip_contract_annotation(&mut self, depth: usize) -> Result<(), String> {
        if depth > MAX_NICKEL_DEPTH {
            return Err("Nickel contract annotation nesting depth exceeded".to_string());
        }
        match self.next() {
            Some(NickelToken::Ident(_)) => {
                while matches!(self.peek(), Some(NickelToken::Dot)) {
                    self.next();
                    if !matches!(
                        self.next(),
                        Some(NickelToken::Ident(_) | NickelToken::Str(_))
                    ) {
                        return Err("expected field name in Nickel contract annotation".to_string());
                    }
                }
                Ok(())
            }
            Some(NickelToken::LParen) => {
                let mut paren_depth = 1usize;
                while paren_depth > 0 {
                    match self.next() {
                        Some(NickelToken::LParen) => paren_depth += 1,
                        Some(NickelToken::RParen) => paren_depth -= 1,
                        Some(_) => {}
                        None => {
                            return Err(
                                "unterminated `(` in Nickel contract annotation".to_string()
                            );
                        }
                    }
                }
                Ok(())
            }
            Some(NickelToken::LBrace) => {
                let mut brace_depth = 1usize;
                while brace_depth > 0 {
                    match self.next() {
                        Some(NickelToken::LBrace) => brace_depth += 1,
                        Some(NickelToken::RBrace) => brace_depth -= 1,
                        Some(_) => {}
                        None => {
                            return Err(
                                "unterminated `{` in Nickel contract annotation".to_string()
                            );
                        }
                    }
                }
                Ok(())
            }
            other => Err(format!(
                "unsupported Nickel contract annotation starting with {other:?}"
            )),
        }
    }
}

#[derive(Clone, Debug)]
enum NickelValue {
    Record(BTreeMap<String, NickelValue>),
    Array(Vec<NickelValue>),
    Str(String),
    Int(i64),
    Float,
    Bool(bool),
    Null,
    Import,
}

fn eval_nickel_expr(
    expr: &NickelExpr,
    env: &mut BTreeMap<String, NickelValue>,
    depth: usize,
) -> Result<NickelValue, String> {
    if depth > MAX_NICKEL_DEPTH {
        return Err("Nickel quantity contract evaluation depth exceeded".to_string());
    }
    match expr {
        NickelExpr::Let { name, value, body } => {
            let evaluated = eval_nickel_expr(value, env, depth + 1)?;
            let prev = env.insert(name.clone(), evaluated);
            let result = eval_nickel_expr(body, env, depth + 1);
            match prev {
                Some(old) => {
                    env.insert(name.clone(), old);
                }
                None => {
                    env.remove(name);
                }
            }
            result
        }
        NickelExpr::Import => Ok(NickelValue::Import),
        NickelExpr::Str(s) => Ok(NickelValue::Str(s.clone())),
        NickelExpr::Int(v) => Ok(NickelValue::Int(*v)),
        NickelExpr::Float => Ok(NickelValue::Float),
        NickelExpr::Bool(b) => Ok(NickelValue::Bool(*b)),
        NickelExpr::Null => Ok(NickelValue::Null),
        NickelExpr::Ident(name) => env
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unbound identifier `{name}` in Nickel quantity contract")),
        NickelExpr::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(eval_nickel_expr(item, env, depth + 1)?);
            }
            Ok(NickelValue::Array(values))
        }
        NickelExpr::Record(fields) => {
            let mut map = BTreeMap::new();
            for (key, val_expr) in fields {
                let val = eval_nickel_expr(val_expr, env, depth + 1)?;
                map.insert(key.clone(), val);
            }
            Ok(NickelValue::Record(map))
        }
        NickelExpr::FieldAccess(base, field) => {
            let base_val = eval_nickel_expr(base, env, depth + 1)?;
            match base_val {
                NickelValue::Record(map) => map
                    .get(field)
                    .cloned()
                    .ok_or_else(|| format!("field `{field}` not found on Nickel record")),
                other => Err(format!(
                    "cannot access field `{field}` on non-record Nickel value {other:?}"
                )),
            }
        }
        NickelExpr::Merge(left, right) => {
            let lv = eval_nickel_expr(left, env, depth + 1)?;
            let rv = eval_nickel_expr(right, env, depth + 1)?;
            merge_nickel_values(lv, rv)
        }
    }
}

fn merge_nickel_values(left: NickelValue, right: NickelValue) -> Result<NickelValue, String> {
    match (left, right) {
        (NickelValue::Record(mut lmap), NickelValue::Record(rmap)) => {
            for (key, rval) in rmap {
                match lmap.remove(&key) {
                    Some(lval @ NickelValue::Record(_))
                        if matches!(rval, NickelValue::Record(_)) =>
                    {
                        lmap.insert(key, merge_nickel_values(lval, rval)?);
                    }
                    _ => {
                        lmap.insert(key, rval);
                    }
                }
            }
            Ok(NickelValue::Record(lmap))
        }
        (_, rval) => Ok(rval),
    }
}

fn extract_specs_from_nickel_value(
    value: &NickelValue,
) -> Result<Vec<QuantityContractSpec>, String> {
    match value {
        NickelValue::Array(items) => {
            let mut specs = Vec::with_capacity(items.len());
            for item in items {
                let map = expect_record(item, "array element")?;
                specs.push(extract_single_quantity_record(map, None)?);
            }
            Ok(specs)
        }
        NickelValue::Record(map) => {
            // Case 1: Single quantity-contracts value `{ specification = {...}, non_negative = ... }`
            if map.contains_key("specification") {
                return Ok(vec![extract_single_quantity_record(map, None)?]);
            }
            // Case 2: Wrapper `{ quantities = [ ... ] }`
            if let Some(NickelValue::Array(items)) = map.get("quantities") {
                let mut specs = Vec::with_capacity(items.len());
                for item in items {
                    let rec = expect_record(item, "quantities entry")?;
                    specs.push(extract_single_quantity_record(rec, None)?);
                }
                return Ok(specs);
            }
            // Case 3: `quantity-contracts` Conversion fixture `{ source = ..., target = ..., declared = true, target_unit = ... }`
            if map.contains_key("source") && map.contains_key("target") {
                return extract_conversion_fixture(map);
            }
            // Case 4: `quantity-contracts` Substitution fixture `{ source = ..., target_specification = ..., interpretation = ... }`
            if map.contains_key("source") && map.contains_key("target_specification") {
                return extract_substitution_fixture(map);
            }
            // Case 5: Named catalog `{ TimeoutMs = { specification = {...}, ... }, ... }`
            let mut specs = Vec::new();
            for (key, entry_val) in map {
                if let NickelValue::Record(entry_map) = entry_val
                    && entry_map.contains_key("specification")
                {
                    specs.push(extract_single_quantity_record(entry_map, Some(key))?);
                }
            }
            if specs.is_empty() {
                return Err(
                    "Nickel quantity contract does not contain any `specification` records"
                        .to_string(),
                );
            }
            Ok(specs)
        }
        _ => Err(
            "Nickel quantity contract must evaluate to a record or array of quantity records"
                .to_string(),
        ),
    }
}

fn extract_conversion_fixture(
    map: &BTreeMap<String, NickelValue>,
) -> Result<Vec<QuantityContractSpec>, String> {
    let declared = get_bool_field(map, "declared")?;
    if !declared {
        return Err("unit conversion must be explicitly declared (`declared = true`)".to_string());
    }
    let target_unit = get_str_field(map, "target_unit")?;
    let source_map = expect_record(
        map.get("source")
            .ok_or_else(|| "conversion record missing `source`".to_string())?,
        "conversion.source",
    )?;
    let target_map = expect_record(
        map.get("target")
            .ok_or_else(|| "conversion record missing `target`".to_string())?,
        "conversion.target",
    )?;

    let mut source_spec = extract_single_quantity_record(source_map, None)?;
    let target_spec = extract_single_quantity_record(target_map, None)?;
    if target_spec.unit != target_unit {
        return Err(format!(
            "conversion target_unit `{target_unit}` does not match target specification unit `{}`",
            target_spec.unit
        ));
    }

    if let (Some(NickelValue::Int(src_v)), Some(NickelValue::Int(dst_v))) =
        (source_map.get("value"), target_map.get("value"))
        && *src_v > 0
        && *dst_v > 0
    {
        let g = gcd_i64(*dst_v, *src_v);
        source_spec.conversions.push(DeclaredQuantityConversion {
            target_type: target_spec.type_name.clone(),
            target_unit: target_spec.unit.clone(),
            scale_num: *dst_v / g,
            scale_den: *src_v / g,
        });
    }

    Ok(vec![source_spec, target_spec])
}

fn extract_substitution_fixture(
    map: &BTreeMap<String, NickelValue>,
) -> Result<Vec<QuantityContractSpec>, String> {
    let source_map = expect_record(
        map.get("source")
            .ok_or_else(|| "substitution record missing `source`".to_string())?,
        "substitution.source",
    )?;
    let target_spec_map = expect_record(
        map.get("target_specification")
            .ok_or_else(|| "substitution record missing `target_specification`".to_string())?,
        "substitution.target_specification",
    )?;
    let source_spec = extract_single_quantity_record(source_map, None)?;
    let target_meaning = get_str_field(target_spec_map, "meaning")?;
    let target_dim = get_str_field(target_spec_map, "dimension")?;
    let target_unit = get_str_field(target_spec_map, "unit")?;
    let target_char = QuantityCharacter::parse(&get_str_field(target_spec_map, "character")?)?;

    if source_spec.meaning != target_meaning {
        let has_interp = matches!(
            map.get("interpretation"),
            Some(NickelValue::Str(text)) if !text.trim().is_empty()
        );
        if !has_interp {
            return Err(
                "different named meanings require an explicit non-empty `interpretation`"
                    .to_string(),
            );
        }
    }
    if source_spec.dimension != target_dim {
        return Err("interpretation cannot change physical dimension".to_string());
    }

    let target_spec = QuantityContractSpec {
        type_name: derive_type_name(&target_meaning, &target_unit),
        meaning: target_meaning,
        dimension: target_dim,
        unit: target_unit,
        character: target_char,
        non_negative: source_spec.non_negative,
        min: source_spec.min,
        max: source_spec.max,
        field_stems: Vec::new(),
        conversions: Vec::new(),
    };

    Ok(vec![source_spec, target_spec])
}

fn extract_single_quantity_record(
    map: &BTreeMap<String, NickelValue>,
    default_type_name: Option<&str>,
) -> Result<QuantityContractSpec, String> {
    let spec_map = expect_record(
        map.get("specification")
            .ok_or_else(|| "quantity record is missing `specification`".to_string())?,
        "specification",
    )?;
    let meaning = get_str_field(spec_map, "meaning")?;
    let dimension = get_str_field(spec_map, "dimension")?;
    let unit = get_str_field(spec_map, "unit")?;
    let character_str = get_str_field(spec_map, "character")?;
    let character = QuantityCharacter::parse(&character_str)?;

    let non_negative = get_bool_field(map, "non_negative")?;
    let type_name = match map.get("type_name") {
        Some(NickelValue::Str(explicit)) => explicit.clone(),
        Some(other) => {
            return Err(format!("`type_name` must be a string, found {other:?}"));
        }
        None => match default_type_name {
            Some(name) => name.to_string(),
            None => derive_type_name(&meaning, &unit),
        },
    };

    let min = get_optional_i64_field(map, "min")?;
    let max = get_optional_i64_field(map, "max")?;
    let field_stems = get_optional_string_list(map, "field_stems")?;
    let conversions = get_optional_conversions(map)?;

    Ok(QuantityContractSpec {
        type_name,
        meaning,
        dimension,
        unit,
        character,
        non_negative,
        min,
        max,
        field_stems,
        conversions,
    })
}

fn expect_record<'a>(
    value: &'a NickelValue,
    context: &str,
) -> Result<&'a BTreeMap<String, NickelValue>, String> {
    match value {
        NickelValue::Record(map) => Ok(map),
        other => Err(format!(
            "expected Nickel record for `{context}`, found {other:?}"
        )),
    }
}

fn get_str_field(map: &BTreeMap<String, NickelValue>, field: &str) -> Result<String, String> {
    match map.get(field) {
        Some(NickelValue::Str(text)) => Ok(text.clone()),
        Some(NickelValue::Null) => Err(format!(
            "Nickel quantity field `{field}` cannot be null for codegen"
        )),
        Some(other) => Err(format!(
            "Nickel quantity field `{field}` must be a string, found {other:?}"
        )),
        None => Err(format!(
            "Nickel quantity record missing required field `{field}`"
        )),
    }
}

fn get_bool_field(map: &BTreeMap<String, NickelValue>, field: &str) -> Result<bool, String> {
    match map.get(field) {
        Some(NickelValue::Bool(flag)) => Ok(*flag),
        Some(other) => Err(format!(
            "Nickel quantity field `{field}` must be a boolean, found {other:?}"
        )),
        None => Err(format!(
            "Nickel quantity record missing required field `{field}`"
        )),
    }
}

fn get_optional_i64_field(
    map: &BTreeMap<String, NickelValue>,
    field: &str,
) -> Result<Option<i64>, String> {
    match map.get(field) {
        None | Some(NickelValue::Null) => Ok(None),
        Some(NickelValue::Int(val)) => Ok(Some(*val)),
        Some(other) => Err(format!(
            "Nickel quantity field `{field}` must be an integer or null, found {other:?}"
        )),
    }
}

fn get_optional_string_list(
    map: &BTreeMap<String, NickelValue>,
    field: &str,
) -> Result<Vec<String>, String> {
    match map.get(field) {
        None | Some(NickelValue::Null) => Ok(Vec::new()),
        Some(NickelValue::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    NickelValue::Str(s) => out.push(s.clone()),
                    other => {
                        return Err(format!(
                            "Nickel quantity `{field}` element must be a string, found {other:?}"
                        ));
                    }
                }
            }
            Ok(out)
        }
        Some(other) => Err(format!(
            "Nickel quantity field `{field}` must be a string array, found {other:?}"
        )),
    }
}

fn get_optional_conversions(
    map: &BTreeMap<String, NickelValue>,
) -> Result<Vec<DeclaredQuantityConversion>, String> {
    match map.get("conversions") {
        None | Some(NickelValue::Null) => Ok(Vec::new()),
        Some(NickelValue::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let rec = expect_record(item, "conversion entry")?;
                let target_type = get_str_field(rec, "target_type")?;
                let target_unit = get_str_field(rec, "target_unit")?;
                let scale_num = match rec.get("scale_num") {
                    Some(NickelValue::Int(n)) => *n,
                    other => {
                        return Err(format!(
                            "conversion `scale_num` must be an integer, found {other:?}"
                        ));
                    }
                };
                let scale_den = match rec.get("scale_den") {
                    Some(NickelValue::Int(d)) => *d,
                    other => {
                        return Err(format!(
                            "conversion `scale_den` must be an integer, found {other:?}"
                        ));
                    }
                };
                out.push(DeclaredQuantityConversion {
                    target_type,
                    target_unit,
                    scale_num,
                    scale_den,
                });
            }
            Ok(out)
        }
        Some(other) => Err(format!(
            "Nickel quantity field `conversions` must be an array, found {other:?}"
        )),
    }
}

const fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 { 1 } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECIFIED_VALUE_FIXTURE: &str = r#"# r[verify quantity.contracts.specification.pass]
let Contracts = import "../../contracts/quantity.ncl" in
{
  specification = {
    meaning = "request timeout",
    dimension = "time",
    unit = "millisecond",
    character = "difference",
  },
  value = 250,
  non_negative = true,
} | Contracts.QuantityValue
"#;

    const DECLARED_CONVERSION_FIXTURE: &str = r#"# r[verify quantity.contracts.conversion.declared]
let Contracts = import "../../contracts/quantity.ncl" in
let Source = {
  specification = {
    meaning = "request timeout",
    dimension = "time",
    unit = "second",
    character = "difference",
  },
  value = 2,
  non_negative = true,
}
in
let Target = {
  specification = Source.specification & { unit | force = "millisecond" },
  value = 2000,
  non_negative = true,
}
in
{
  source = Source,
  target = Target,
  declared = true,
  target_unit = "millisecond",
} | Contracts.Conversion
"#;

    fn sample_specs() -> Vec<QuantityContractSpec> {
        vec![
            QuantityContractSpec {
                type_name: "TimeoutMs".to_string(),
                meaning: "rpc_timeout".to_string(),
                dimension: "time".to_string(),
                unit: "ms".to_string(),
                character: QuantityCharacter::Absolute,
                non_negative: true,
                min: Some(1),
                max: Some(300_000),
                field_stems: vec!["timeout_ms".to_string(), "rpc_timeout_ms".to_string()],
                conversions: vec![DeclaredQuantityConversion {
                    target_type: "TimeoutSec".to_string(),
                    target_unit: "s".to_string(),
                    scale_num: 1,
                    scale_den: 1000,
                }],
            },
            QuantityContractSpec {
                type_name: "TimeoutSec".to_string(),
                meaning: "rpc_timeout".to_string(),
                dimension: "time".to_string(),
                unit: "s".to_string(),
                character: QuantityCharacter::Absolute,
                non_negative: true,
                min: Some(0),
                max: Some(300),
                field_stems: Vec::new(),
                conversions: vec![DeclaredQuantityConversion {
                    target_type: "TimeoutMs".to_string(),
                    target_unit: "ms".to_string(),
                    scale_num: 1000,
                    scale_den: 1,
                }],
            },
            QuantityContractSpec {
                type_name: "TimestampMs".to_string(),
                meaning: "event_timestamp".to_string(),
                dimension: "time".to_string(),
                unit: "ms".to_string(),
                character: QuantityCharacter::Point,
                non_negative: true,
                min: None,
                max: None,
                field_stems: vec!["timestamp_ms".to_string()],
                conversions: Vec::new(),
            },
            QuantityContractSpec {
                type_name: "ClockSkewMs".to_string(),
                meaning: "clock_skew".to_string(),
                dimension: "time".to_string(),
                unit: "ms".to_string(),
                character: QuantityCharacter::Difference,
                non_negative: false,
                min: Some(-60_000),
                max: Some(60_000),
                field_stems: vec!["clock_skew_ms".to_string()],
                conversions: Vec::new(),
            },
        ]
    }

    #[test]
    fn parses_real_quantity_contracts_specified_value_fixture() -> Result<(), String> {
        let specs = parse_quantity_specs(SPECIFIED_VALUE_FIXTURE)?;
        assert_eq!(specs.len(), 1);
        let spec = &specs[0];
        assert_eq!(spec.type_name, "RequestTimeoutMs");
        assert_eq!(spec.meaning, "request timeout");
        assert_eq!(spec.dimension, "time");
        assert_eq!(spec.unit, "millisecond");
        assert_eq!(spec.character, QuantityCharacter::Difference);
        assert!(spec.non_negative);
        assert!(spec.field_stems.contains(&"request_timeout_ms".to_string()));
        assert!(
            spec.field_stems
                .contains(&"request_timeout_millisecond".to_string())
        );
        Ok(())
    }

    #[test]
    fn parses_real_quantity_contracts_declared_conversion_fixture() -> Result<(), String> {
        let specs = parse_quantity_specs(DECLARED_CONVERSION_FIXTURE)?;
        assert_eq!(specs.len(), 2);
        let sec = specs
            .iter()
            .find(|s| s.unit == "second")
            .ok_or_else(|| "missing second spec".to_string())?;
        assert_eq!(sec.conversions.len(), 1);
        assert_eq!(sec.conversions[0].target_unit, "millisecond");
        assert_eq!(sec.conversions[0].scale_num, 1000);
        assert_eq!(sec.conversions[0].scale_den, 1);
        Ok(())
    }

    #[test]
    fn parses_json_spec_v1_and_rejects_wrong_schema() -> Result<(), String> {
        let doc = QuantitySpecDocument {
            schema: QUANTITY_SPEC_SCHEMA_VERSION.to_string(),
            quantities: sample_specs(),
        };
        let json =
            serde_json::to_string_pretty(&doc).map_err(|e| format!("serialize failed: {e}"))?;
        let parsed = parse_quantity_specs(&json)?;
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].type_name, "ClockSkewMs");
        assert_eq!(parsed[3].type_name, "TimestampMs");

        let bad_schema = r#"{"schema":"kamacite.quantity-spec.v99","quantities":[]}"#;
        let err = parse_quantity_specs_json(bad_schema)
            .err()
            .ok_or_else(|| "expected bad schema error".to_string())?;
        assert!(err.contains("unsupported quantity spec schema"));
        Ok(())
    }

    #[test]
    fn rust_codegen_enforces_compile_time_affine_and_non_negative_invariants() -> Result<(), String>
    {
        let specs = sample_specs();
        let rust = emit_quantity_rust(&specs)?;

        assert!(rust.contains("#![no_std]"));
        assert!(rust.contains("#![forbid(unsafe_code)]"));
        assert!(rust.contains("#[repr(transparent)]\npub struct TimeoutMs(i64);"));
        assert!(!rust.contains("impl From<i64>"));
        assert!(!rust.contains("impl From<u64>"));

        // TimeoutMs is NonNegative Absolute -> has checked_add/checked_sub, NO checked_neg!
        let timeout_section = rust
            .split("impl TimeoutMs {")
            .nth(1)
            .and_then(|s| s.split("\n}\n").next())
            .ok_or_else(|| "missing TimeoutMs impl".to_string())?;
        assert!(timeout_section.contains("pub const fn checked_add(self, rhs: Self)"));
        assert!(timeout_section.contains("pub const fn checked_sub(self, rhs: Self)"));
        assert!(!timeout_section.contains("checked_neg"));
        assert!(timeout_section.contains("pub const fn to_s(self) -> Option<TimeoutSec>"));

        // TimestampMs is Point -> NO checked_add(Self, Self), has TimestampMsDiff + checked_add_diff!
        assert!(rust.contains("pub struct TimestampMsDiff(i64);"));
        let ts_section = rust
            .split("impl TimestampMs {")
            .nth(1)
            .and_then(|s| s.split("\n}\n").next())
            .ok_or_else(|| "missing TimestampMs impl".to_string())?;
        assert!(!ts_section.contains("fn checked_add("));
        assert!(
            ts_section
                .contains("pub const fn checked_sub(self, rhs: Self) -> Option<TimestampMsDiff>")
        );
        assert!(ts_section.contains(
            "pub const fn checked_add_diff(self, delta: TimestampMsDiff) -> Option<Self>"
        ));

        // ClockSkewMs is signed Difference -> has checked_neg!
        let skew_section = rust
            .split("impl ClockSkewMs {")
            .nth(1)
            .and_then(|s| s.split("\n}\n").next())
            .ok_or_else(|| "missing ClockSkewMs impl".to_string())?;
        assert!(skew_section.contains("pub const fn checked_neg(self) -> Option<Self>"));

        Ok(())
    }

    #[test]
    fn typescript_codegen_emits_nominal_brands_parsers_and_conversions() -> Result<(), String> {
        let specs = sample_specs();
        let ts = emit_quantity_typescript(&specs)?;
        assert!(ts.contains(
            "export type TimeoutMs = number & { readonly __brand: \"TimeoutMs\"; readonly __dimension: \"time\"; readonly __unit: \"ms\" };"
        ));
        assert!(ts.contains("export function parseTimeoutMs(value: number): TimeoutMs"));
        assert!(ts.contains("export function convertTimeoutMsToS(value: TimeoutMs): TimeoutSec"));
        assert!(!ts.contains("export function negTimeoutMs("));
        assert!(!ts.contains("export function addTimestampMs("));
        assert!(ts.contains("export function addTimestampMsDiff("));
        assert!(ts.contains("export function negClockSkewMs("));
        Ok(())
    }

    #[test]
    fn lean_codegen_has_zero_sorry_zero_axiom_and_proves_all_theorems() -> Result<(), String> {
        let specs = sample_specs();
        let lean = emit_quantity_lean(&specs)?;
        assert!(!lean.contains("sorry"));
        assert!(!lean.contains("axiom "));
        assert!(lean.contains("theorem TimeoutMs_add_nonneg"));
        assert!(lean.contains("theorem TimeoutMs_to_s_nonneg"));
        assert!(lean.contains("theorem TimestampMs_diff_cancel"));
        assert!(lean.contains("theorem TimestampMs_addDiff_cancel"));
        assert!(lean.contains("theorem ClockSkewMs_add_neg_cancel"));
        Ok(())
    }

    #[test]
    fn receipt_is_deterministic_and_matches_shared_schema() -> Result<(), String> {
        let specs_a = sample_specs();
        let mut specs_b = specs_a.clone();
        specs_b.reverse();

        let rust_a = emit_quantity_rust(&specs_a)?;
        let lean_a = emit_quantity_lean(&specs_a)?;
        let rust_b = emit_quantity_rust(&specs_b)?;
        let lean_b = emit_quantity_lean(&specs_b)?;

        assert_eq!(rust_a, rust_b);
        assert_eq!(lean_a, lean_b);

        let receipt_a = build_quantity_receipt(&specs_a, &rust_a, &lean_a);
        let receipt_b = build_quantity_receipt(&specs_b, &rust_b, &lean_b);
        assert_eq!(receipt_a, receipt_b);
        assert_eq!(receipt_a.schema, "kamacite.quantities-codegen.v1");
        assert_eq!(receipt_a.spec_blake3.as_str().len(), 64);
        assert_eq!(receipt_a.rust_blake3.as_str().len(), 64);
        assert_eq!(receipt_a.lean_blake3.as_str().len(), 64);

        let timeout_entry = receipt_a
            .quantities
            .iter()
            .find(|q| q.type_name == "TimeoutMs")
            .ok_or_else(|| "missing TimeoutMs receipt entry".to_string())?;
        assert_eq!(timeout_entry.meaning, "rpc_timeout");
        assert_eq!(timeout_entry.dimension, "time");
        assert_eq!(timeout_entry.unit, "ms");
        assert_eq!(timeout_entry.character, QuantityCharacter::Absolute);
        assert!(timeout_entry.non_negative);
        assert_eq!(
            timeout_entry.field_stems,
            vec!["rpc_timeout_ms".to_string(), "timeout_ms".to_string()]
        );
        assert!(timeout_entry.banned_raw_types.contains(&"u64".to_string()));
        assert!(
            timeout_entry
                .banned_raw_types
                .contains(&"Duration".to_string())
        );
        Ok(())
    }

    #[test]
    fn rejects_cross_dimension_conversion_and_undeclared_nickel_conversion() -> Result<(), String> {
        let bad_specs = vec![
            QuantityContractSpec {
                type_name: "TimeoutMs".to_string(),
                meaning: "rpc_timeout".to_string(),
                dimension: "time".to_string(),
                unit: "ms".to_string(),
                character: QuantityCharacter::Absolute,
                non_negative: true,
                min: None,
                max: None,
                field_stems: Vec::new(),
                conversions: vec![DeclaredQuantityConversion {
                    target_type: "ByteBudget".to_string(),
                    target_unit: "bytes".to_string(),
                    scale_num: 1,
                    scale_den: 1,
                }],
            },
            QuantityContractSpec {
                type_name: "ByteBudget".to_string(),
                meaning: "payload_budget".to_string(),
                dimension: "information".to_string(),
                unit: "bytes".to_string(),
                character: QuantityCharacter::Absolute,
                non_negative: true,
                min: None,
                max: None,
                field_stems: Vec::new(),
                conversions: Vec::new(),
            },
        ];
        let err = emit_quantity_rust(&bad_specs)
            .err()
            .ok_or_else(|| "expected dimension mismatch error".to_string())?;
        assert!(err.contains("cannot change physical dimension"));

        let undeclared_ncl = r#"{
          source = {
            specification = { meaning = "t", dimension = "time", unit = "s", character = "absolute" },
            value = 1,
            non_negative = true,
          },
          target = {
            specification = { meaning = "t", dimension = "time", unit = "ms", character = "absolute" },
            value = 1000,
            non_negative = true,
          },
          declared = false,
          target_unit = "ms",
        }"#;
        let err2 = parse_quantity_specs_nickel(undeclared_ncl)
            .err()
            .ok_or_else(|| "expected undeclared conversion error".to_string())?;
        assert!(err2.contains("explicitly declared"));
        Ok(())
    }

    #[test]
    fn parses_named_nickel_catalog_with_bounds_and_conversions() -> Result<(), String> {
        let catalog = r#"
# Fleet quantity catalog
{
  TimeoutMs = {
    specification = {
      meaning = "rpc_timeout",
      dimension = "time",
      unit = "ms",
      character = "absolute",
    },
    non_negative = true,
    min = 1,
    max = 300000,
    field_stems = ["timeout_ms", "rpc_timeout_ms"],
    conversions = [
      { target_type = "TimeoutSec", target_unit = "s", scale_num = 1, scale_den = 1000 },
    ],
  },
  TimeoutSec = {
    specification = {
      meaning = "rpc_timeout",
      dimension = "time",
      unit = "s",
      character = "absolute",
    },
    non_negative = true,
    min = 0,
    max = 300,
  },
  ByteBudget = {
    specification = {
      meaning = "payload_budget",
      dimension = "information",
      unit = "bytes",
      character = "absolute",
    },
    non_negative = true,
    max = 1048576,
  },
}
"#;
        let specs = parse_quantity_specs(catalog)?;
        assert_eq!(specs.len(), 3);
        let timeout_ms = specs
            .iter()
            .find(|s| s.type_name == "TimeoutMs")
            .ok_or_else(|| "missing TimeoutMs".to_string())?;
        assert_eq!(timeout_ms.min, Some(1));
        assert_eq!(timeout_ms.max, Some(300_000));
        assert_eq!(timeout_ms.conversions.len(), 1);
        assert_eq!(timeout_ms.conversions[0].scale_den, 1000);

        let budget = specs
            .iter()
            .find(|s| s.type_name == "ByteBudget")
            .ok_or_else(|| "missing ByteBudget".to_string())?;
        assert!(budget.field_stems.contains(&"byte_budget".to_string()));
        assert!(
            budget
                .field_stems
                .contains(&"payload_budget_bytes".to_string())
        );
        Ok(())
    }

    #[test]
    fn parses_real_explicit_interpretation_fixture() -> Result<(), String> {
        const EXPLICIT_INTERP: &str = r#"# r[verify quantity.contracts.meaning]
let Contracts = import "../../contracts/quantity.ncl" in
{
  source = {
    specification = {
      meaning = "network timeout",
      dimension = "time",
      unit = "millisecond",
      character = "difference",
    },
    value = 500,
    non_negative = true,
  },
  target_specification = {
    meaning = "process deadline",
    dimension = "time",
    unit = "millisecond",
    character = "difference",
  },
  interpretation = "use the network timeout as the process deadline",
} | Contracts.Substitution
"#;
        let specs = parse_quantity_specs(EXPLICIT_INTERP)?;
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].type_name, "NetworkTimeoutMs");
        assert_eq!(specs[1].type_name, "ProcessDeadlineMs");
        Ok(())
    }

    #[test]
    fn rejects_invalid_bounds_and_non_positive_scale_den() -> Result<(), String> {
        let mut neg_min = sample_specs();
        neg_min[0].min = Some(-5);
        assert!(validate_and_normalize_quantity_specs(&neg_min).is_err());

        let mut zero_den = sample_specs();
        zero_den[0].conversions[0].scale_den = 0;
        assert!(validate_and_normalize_quantity_specs(&zero_den).is_err());

        let mut bad_range = sample_specs();
        bad_range[0].min = Some(500);
        bad_range[0].max = Some(100);
        assert!(validate_and_normalize_quantity_specs(&bad_range).is_err());

        assert!(render_quantity_crate_manifest("valid-quantities_1").is_ok());
        assert!(render_quantity_crate_manifest("InvalidCrate").is_err());
        Ok(())
    }

    #[cfg(feature = "std")]
    #[test]
    fn lean_output_passes_kamacite_lean_soundness_audit() -> Result<(), String> {
        let lean = emit_quantity_lean(&sample_specs())?;
        let audit = crate::audit_lean_proof_source(&lean);
        assert_eq!(audit.sorry_count, 0);
        assert_eq!(audit.custom_axiom_count, 0);
        Ok(())
    }

    #[test]
    fn nssa_codegen_emits_valid_total_noble_ssa_and_enforces_affine_invariants()
    -> Result<(), String> {
        let specs = sample_specs();
        let nssa = emit_quantity_nssa(&specs)?;

        // Pointer-free, loop-free, UB-free guarantees.
        for forbidden in [
            "buf.",
            "slice.",
            "while",
            "loop",
            "unsafe",
            "call_indirect",
            "i64.sdiv",
        ] {
            assert!(
                !nssa.contains(forbidden),
                "unexpected forbidden token `{forbidden}` in generated .nssa"
            );
        }

        // Validators and affine operations match compile-time invariants.
        assert!(nssa.contains("fn timeout_ms_validate(%v: i64) -> i64 {"));
        assert!(nssa.contains("fn timeout_ms_checked_add(%a: i64, %b: i64) -> i64 {"));
        assert!(nssa.contains("fn timeout_ms_checked_sub(%a: i64, %b: i64) -> i64 {"));
        assert!(!nssa.contains("fn timeout_ms_checked_neg("));
        assert!(nssa.contains("fn timeout_ms_to_s(%v: i64) -> i64 {"));
        assert!(nssa.contains("fn timeout_sec_to_ms(%v: i64) -> i64 {"));

        // Point omits checked_add(Point, Point) and exposes checked_sub + checked_add_diff.
        assert!(nssa.contains("fn timestamp_ms_validate(%v: i64) -> i64 {"));
        assert!(!nssa.contains("fn timestamp_ms_checked_add("));
        assert!(nssa.contains("fn timestamp_ms_checked_sub(%a: i64, %b: i64) -> i64 {"));
        assert!(nssa.contains("fn timestamp_ms_checked_add_diff(%p: i64, %delta: i64) -> i64 {"));
        assert!(!nssa.contains("fn timestamp_ms_checked_neg("));

        // Signed difference exposes checked_neg.
        assert!(nssa.contains("fn clock_skew_ms_checked_neg(%v: i64) -> i64 {"));

        // Structural validation against real `noble-ssa` (`nssa_module.rs`) opcode set:
        // every `%var = <op> ...` must use an admitted opcode or `call`/`if`.
        let valid_ops: BTreeSet<&str> = [
            "call",
            "if",
            "i64.add",
            "i64.sub",
            "i64.mul",
            "i64.and",
            "i64.or",
            "i64.xor",
            "i64.shl",
            "i64.shr",
            "i64.sar",
            "i64.neg",
            "i64.eq",
            "i64.ne",
            "i64.lt",
            "i64.le",
            "i64.gt",
            "i64.ge",
            "i64.ult",
            "i64.ule",
            "i64.ugt",
            "i64.uge",
            "i64.to_f64",
            "f64.add",
            "f64.sub",
            "f64.mul",
            "f64.div",
            "f64.to_i64",
        ]
        .into_iter()
        .collect();

        let mut fn_count = 0usize;
        let mut ret_count = 0usize;
        for line in nssa.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if trimmed.starts_with("fn ") {
                fn_count += 1;
                assert!(trimmed.ends_with("-> i64 {"));
            } else if trimmed.starts_with("ret ") {
                ret_count += 1;
            } else if trimmed.starts_with('%') {
                let rhs = trimmed
                    .split_once(" = ")
                    .map(|(_, r)| r)
                    .ok_or_else(|| format!("malformed SSA assignment: {trimmed}"))?;
                let op = rhs
                    .split_whitespace()
                    .next()
                    .ok_or_else(|| format!("missing op in SSA assignment: {trimmed}"))?;
                assert!(
                    valid_ops.contains(op),
                    "emitted unsupported noble-ssa op `{op}` in line: {trimmed}"
                );
            }
        }
        assert!(fn_count >= 10);
        assert_eq!(fn_count, ret_count);

        // Receipt binding with and without nssa_blake3.
        let rust = emit_quantity_rust(&specs)?;
        let lean = emit_quantity_lean(&specs)?;
        let base_receipt = build_quantity_receipt(&specs, &rust, &lean);
        assert!(base_receipt.nssa_blake3.is_none());
        let base_json = serde_json::to_string(&base_receipt)
            .map_err(|e| format!("serialize base receipt: {e}"))?;
        assert!(!base_json.contains("nssa_blake3"));

        let nssa_receipt = build_quantity_receipt_with_nssa(&specs, &rust, &lean, &nssa);
        assert_eq!(
            nssa_receipt.nssa_blake3,
            Some(Blake3Hex::from_bytes(nssa.as_bytes()))
        );
        let nssa_json = serde_json::to_string(&nssa_receipt)
            .map_err(|e| format!("serialize nssa receipt: {e}"))?;
        assert!(nssa_json.contains("nssa_blake3"));
        Ok(())
    }
}
