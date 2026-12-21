#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::assertion_density,
        tigerstyle::function_length,
        tigerstyle::non_trait_imports,
        reason = "Pure Nickel wrapper rewriter for hybrid std.contract.from_predicate sandbox evaluation."
    )
)]

//! Pure source rewriter for hybrid `std.contract.from_predicate` evaluation.
//!
//! When a Nickel contract file exports a top-level record containing
//! `std.contract.from_predicate` lambdas referencing `let`-bound or imported
//! regex expressions, direct `nickel export` fails because functions cannot be
//! serialized. This module constructs a small wrapper expression preserving the
//! file's `let`/import preamble and replacing extractable predicate contracts
//! with their pattern expressions so they can be evaluated inside `nickel_sandbox`.

const FROM_PREDICATE_PATH: &str = "std.contract.from_predicate";
const IS_MATCH_PATH: &str = "std.string.is_match";
const IS_STRING_PATH: &str = "std.is_string";
const STRING_LENGTH_PATH: &str = "std.string.length";

/// Builds a data-only Nickel wrapper expression when `source` has a top-level
/// record containing at least one extractable `std.contract.from_predicate`
/// binding, or top-level `let`-bound `std.contract.from_predicate` definitions
/// in the preamble (as used in fleet policy contracts such as
/// `cairn-policy/lifecycle-store-contracts.ncl` and `audits/ast-grep/contracts.ncl`).
/// Returns `None` when no predicate binding is rewritten.
pub fn build_from_predicate_wrapper(source: &str) -> Option<String> {
    let (record_open, record_close) = find_top_level_record_span(source)?;
    let preamble = &source[..record_open];
    let body = &source[record_open + 1..record_close];
    let suffix = &source[record_close + 1..];

    let mut rewritten_entries = Vec::new();
    let mut rewrote_any = false;
    for raw_entry in split_top_level_commas(body) {
        let trimmed = strip_leading_ws_and_comments(raw_entry).trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let Some((header, rhs)) = split_field_assignment(trimmed) else {
            continue;
        };
        let field_name = extract_field_name(header)?;
        let rhs_trimmed = strip_leading_ws_and_comments(rhs).trim_end();
        if let Some(value_expr) = extract_from_predicate_value(rhs_trimmed) {
            rewritten_entries.push(format!("  {field_name} = {value_expr},"));
            rewrote_any = true;
        } else if !looks_like_non_exportable_contract(rhs_trimmed) {
            rewritten_entries.push(format!("  {field_name} = {rhs_trimmed},"));
        }
    }

    if rewrote_any {
        return Some(format!(
            "{preamble}{{\n{}\n}}{suffix}",
            rewritten_entries.join("\n")
        ));
    }

    // Fallback for fleet contract files that define `std.contract.from_predicate`
    // bindings via top-level `let Name = ... in` statements in the preamble and
    // export record schemas from the final record.
    let let_entries = extract_preamble_predicate_entries(preamble);
    if let_entries.is_empty() {
        return None;
    }
    let rendered_entries: Vec<String> = let_entries
        .into_iter()
        .map(|(name, value_expr)| format!("  {name} = {value_expr},"))
        .collect();
    Some(format!(
        "{preamble}{{\n{}\n}}\n",
        rendered_entries.join("\n")
    ))
}

fn extract_preamble_predicate_entries(preamble: &str) -> Vec<(String, String)> {
    let bytes = preamble.as_bytes();
    let mut index = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut entries: Vec<(String, String)> = Vec::new();

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(preamble, index) {
            index = next;
            continue;
        }
        if paren_depth == 0
            && bracket_depth == 0
            && brace_depth == 0
            && matches_keyword_at(preamble, index, "let")
            && let Some((name, rhs, next_idx)) = parse_top_level_let_binding(preamble, index)
        {
            let rhs_trimmed = strip_leading_ws_and_comments(rhs).trim_end();
            if let Some(value_expr) = extract_from_predicate_value(rhs_trimmed) {
                if let Some(existing) = entries.iter_mut().find(|(k, _)| k == name) {
                    existing.1 = value_expr;
                } else {
                    entries.push((name.to_string(), value_expr));
                }
            }
            index = next_idx;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }

    entries
}

fn parse_top_level_let_binding(text: &str, let_idx: usize) -> Option<(&str, &str, usize)> {
    let bytes = text.as_bytes();
    let mut index = let_idx + 3;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut eq_idx = None;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'=' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                let prev = index.checked_sub(1).and_then(|pos| bytes.get(pos)).copied();
                let next = bytes.get(index + 1).copied();
                if !matches!(prev, Some(b'=' | b'!' | b'<' | b'>'))
                    && !matches!(next, Some(b'=' | b'>'))
                {
                    eq_idx = Some(index);
                    break;
                }
            }
            _ => {}
        }
        index += 1;
    }

    let eq_pos = eq_idx?;
    let header = &text[let_idx + 3..eq_pos];
    let name = extract_field_name(header)?;

    // Scan RHS until matching `in` at depth 0.
    let rhs_start = eq_pos + 1;
    let mut cursor = rhs_start;
    let mut nested_let_depth = 0usize;
    paren_depth = 0;
    bracket_depth = 0;
    brace_depth = 0;

    while cursor < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, cursor) {
            cursor = next;
            continue;
        }
        if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
            if matches_keyword_at(text, cursor, "let") {
                nested_let_depth = nested_let_depth.saturating_add(1);
                cursor += 3;
                continue;
            }
            if matches_keyword_at(text, cursor, "in") {
                if nested_let_depth == 0 {
                    return Some((name, &text[rhs_start..cursor], cursor + 2));
                }
                nested_let_depth = nested_let_depth.saturating_sub(1);
                cursor += 2;
                continue;
            }
        }
        match bytes[cursor] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        cursor += 1;
    }

    None
}

fn find_top_level_record_span(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut let_depth: usize = 0;
    let mut paren_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut brace_depth: usize = 0;
    let mut record_open = None;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(source, index) {
            index = next;
            continue;
        }
        let byte = bytes[index];
        if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
            if matches_keyword_at(source, index, "let") {
                let_depth = let_depth.saturating_add(1);
                index += 3;
                continue;
            }
            if matches_keyword_at(source, index, "in") {
                let_depth = let_depth.saturating_sub(1);
                index += 2;
                continue;
            }
            if byte == b'{' && let_depth == 0 {
                record_open = Some(index);
                break;
            }
        }
        match byte {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }

    let open = record_open?;
    let close = find_matching_delimiter(source, open, b'{', b'}')?;
    Some((open, close))
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut entries = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let mut paren_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut brace_depth: usize = 0;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b',' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                entries.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    if start < text.len() {
        entries.push(&text[start..]);
    }
    entries
}

fn split_field_assignment(entry: &str) -> Option<(&str, &str)> {
    let bytes = entry.as_bytes();
    let mut index = 0;
    let mut paren_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut brace_depth: usize = 0;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(entry, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'=' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                let prev = index.checked_sub(1).and_then(|pos| bytes.get(pos)).copied();
                let next = bytes.get(index + 1).copied();
                if !matches!(prev, Some(b'=' | b'!' | b'<' | b'>'))
                    && !matches!(next, Some(b'=' | b'>'))
                {
                    return Some((entry[..index].trim(), entry[index + 1..].trim()));
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn extract_field_name(header: &str) -> Option<&str> {
    let trimmed = strip_leading_ws_and_comments(header).trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(trimmed, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'|' | b':') {
            break;
        }
        index += 1;
    }
    let name = trimmed[..index].trim();
    (!name.is_empty()).then_some(name)
}

fn extract_from_predicate_value(rhs: &str) -> Option<String> {
    let unwrapped = unwrap_outer_parens(rhs);
    let predicate_expr = extract_predicate_argument(unwrapped)?;
    let predicate_unwrapped = unwrap_outer_parens(predicate_expr);
    let (param_name, body) = match parse_fun_lambda(predicate_unwrapped) {
        Some((param, body)) => (Some(param), body),
        None => (None, predicate_unwrapped),
    };

    let body = unwrap_outer_parens(body);
    let mut nullable = false;
    let mut non_null_body = body;

    if let Some(param) = param_name {
        let or_branches = split_top_level_binary_op(body, b'|');
        if or_branches.len() == 2 {
            let left = unwrap_outer_parens(or_branches[0]);
            let right = unwrap_outer_parens(or_branches[1]);
            if is_null_check(left, param) {
                nullable = true;
                non_null_body = right;
            } else if is_null_check(right, param) {
                nullable = true;
                non_null_body = left;
            }
        }
    }

    let clauses = split_top_level_binary_op(non_null_body, b'&');
    let mut length_guards: Vec<(&'static str, usize)> = Vec::new();
    let mut match_any: Vec<String> = Vec::new();
    let mut not_match: Vec<String> = Vec::new();
    let mut unsupported_clause: Option<String> = None;

    for raw_clause in clauses {
        let clause = unwrap_outer_parens(raw_clause);
        if clause.is_empty() {
            continue;
        }
        if let Some(param) = param_name
            && is_string_type_check(clause, param)
        {
            continue;
        }
        if let Some(param) = param_name
            && let Some(guard) = parse_length_guard(clause, param)
        {
            length_guards.push(guard);
            continue;
        }
        if let Some(neg_pat) = parse_negated_is_match_expr(clause, param_name) {
            if !not_match.iter().any(|p| p == &neg_pat) {
                not_match.push(neg_pat);
            }
            continue;
        }
        if let Some(pos_pat) = parse_is_match_expr(clause, param_name) {
            if !match_any.is_empty() {
                unsupported_clause = Some(format!(
                    "multiple conjoined positive is_match clauses are not supported: `{clause}`"
                ));
            } else {
                match_any.push(pos_pat);
            }
            continue;
        }
        // Check for finite regex disjunction `std.string.is_match A v || std.string.is_match B v`.
        let disjuncts = split_top_level_binary_op(clause, b'|');
        if disjuncts.len() >= 2 {
            let mut parsed_alts = Vec::with_capacity(disjuncts.len());
            let mut all_matches = true;
            for alt in &disjuncts {
                if let Some(pat) = parse_is_match_expr(unwrap_outer_parens(alt), param_name) {
                    if !parsed_alts.iter().any(|p| p == &pat) {
                        parsed_alts.push(pat);
                    }
                } else {
                    all_matches = false;
                    break;
                }
            }
            if all_matches && !parsed_alts.is_empty() {
                if !match_any.is_empty() {
                    unsupported_clause = Some(format!(
                        "multiple conjoined positive is_match groups are not supported: `{clause}`"
                    ));
                } else {
                    match_any = parsed_alts;
                }
                continue;
            }
        }
        // Unrecognized clause.
        if unsupported_clause.is_none() {
            unsupported_clause = Some(clause.to_string());
        }
    }

    let mentions_is_match = contains_path_outside_strings(body, IS_MATCH_PATH);
    if !mentions_is_match && match_any.is_empty() && not_match.is_empty() {
        // Not a regex or path-traversal contract (e.g. NonEmptyString, enum, number range).
        return None;
    }

    if let Some(detail) = unsupported_clause {
        let escaped_detail = escape_nickel_string(&detail);
        return Some(format!(
            "{{ __kamacite_predicate = \"v1\", unsupported = true, detail = {escaped_detail} }}"
        ));
    }

    if match_any.is_empty() && not_match.is_empty() {
        return None;
    }

    // Preserve 100% backward-compatible plain string emission for simple single-regex predicates.
    if !nullable && length_guards.is_empty() && not_match.is_empty() && match_any.len() == 1 {
        return match_any.into_iter().next();
    }

    let length_items: Vec<String> = length_guards
        .iter()
        .map(|(op, value)| format!("{{ op = \"{op}\", value = {value} }}"))
        .collect();
    Some(format!(
        "{{ __kamacite_predicate = \"v1\", nullable = {nullable}, length_guards = [{}], match_any = [{}], not_match = [{}] }}",
        length_items.join(", "),
        match_any.join(", "),
        not_match.join(", "),
    ))
}

fn split_top_level_binary_op(text: &str, op_byte: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b if b == op_byte
                && paren_depth == 0
                && bracket_depth == 0
                && brace_depth == 0
                && bytes.get(index + 1) == Some(&op_byte) =>
            {
                parts.push(text[start..index].trim());
                index += 2;
                start = index;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    if start <= text.len() {
        parts.push(text[start..].trim());
    }
    parts
}

fn is_null_check(clause: &str, param: &str) -> bool {
    let Some((lhs, rhs)) = split_top_level_eq(clause) else {
        return false;
    };
    let lhs = unwrap_outer_parens(lhs);
    let rhs = unwrap_outer_parens(rhs);
    (lhs == param && rhs == "null") || (lhs == "null" && rhs == param)
}

fn split_top_level_eq(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'=' if paren_depth == 0
                && bracket_depth == 0
                && brace_depth == 0
                && bytes.get(index + 1) == Some(&b'=') =>
            {
                return Some((text[..index].trim(), text[index + 2..].trim()));
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn is_string_type_check(clause: &str, param: &str) -> bool {
    if matches_path_at(clause, 0, IS_STRING_PATH) {
        let rest = unwrap_outer_parens(strip_leading_ws_and_comments(
            &clause[IS_STRING_PATH.len()..],
        ));
        return rest == param;
    }
    if let Some((lhs, rhs)) = split_top_level_pipe(clause) {
        return unwrap_outer_parens(lhs) == param && unwrap_outer_parens(rhs) == IS_STRING_PATH;
    }
    false
}

fn parse_length_guard(clause: &str, param: &str) -> Option<(&'static str, usize)> {
    let (lhs, op_str, rhs) = split_top_level_comparison(clause)?;
    let lhs = unwrap_outer_parens(lhs);
    let rhs = unwrap_outer_parens(rhs);

    if is_string_length_of(lhs, param) {
        let value = parse_ascii_uint(rhs)?;
        let op = match op_str {
            ">" => "gt",
            ">=" => "ge",
            "<" => "lt",
            "<=" => "le",
            "==" => "eq",
            _ => return None,
        };
        return Some((op, value));
    }
    if is_string_length_of(rhs, param) {
        let value = parse_ascii_uint(lhs)?;
        let op = match op_str {
            ">" => "lt",
            ">=" => "le",
            "<" => "gt",
            "<=" => "ge",
            "==" => "eq",
            _ => return None,
        };
        return Some((op, value));
    }
    None
}

fn is_string_length_of(expr: &str, param: &str) -> bool {
    let expr = unwrap_outer_parens(expr);
    if matches_path_at(expr, 0, STRING_LENGTH_PATH) {
        let rest = unwrap_outer_parens(strip_leading_ws_and_comments(
            &expr[STRING_LENGTH_PATH.len()..],
        ));
        return rest == param;
    }
    if let Some((lhs, rhs)) = split_top_level_pipe(expr) {
        return unwrap_outer_parens(lhs) == param && unwrap_outer_parens(rhs) == STRING_LENGTH_PATH;
    }
    false
}

fn split_top_level_comparison(text: &str) -> Option<(&str, &'static str, &str)> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            _ if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                let slice = &text[index..];
                if slice.starts_with(">=") {
                    return Some((text[..index].trim(), ">=", text[index + 2..].trim()));
                }
                if slice.starts_with("<=") {
                    return Some((text[..index].trim(), "<=", text[index + 2..].trim()));
                }
                if slice.starts_with("==") {
                    return Some((text[..index].trim(), "==", text[index + 2..].trim()));
                }
                if slice.starts_with('>') {
                    let prev = index.checked_sub(1).and_then(|pos| bytes.get(pos)).copied();
                    if !matches!(prev, Some(b'|' | b'=')) {
                        return Some((text[..index].trim(), ">", text[index + 1..].trim()));
                    }
                }
                if slice.starts_with('<') {
                    return Some((text[..index].trim(), "<", text[index + 1..].trim()));
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_ascii_uint(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<usize>().ok()
}

fn parse_negated_is_match_expr(clause: &str, param_name: Option<&str>) -> Option<String> {
    let trimmed = unwrap_outer_parens(clause);
    let after_bang = trimmed.strip_prefix('!')?;
    if after_bang.starts_with('=') {
        return None;
    }
    let inner = unwrap_outer_parens(after_bang);
    parse_is_match_expr(inner, param_name)
}

fn parse_is_match_expr(clause: &str, param_name: Option<&str>) -> Option<String> {
    let trimmed = unwrap_outer_parens(clause);
    if matches_path_at(trimmed, 0, IS_MATCH_PATH) {
        let rest = strip_leading_ws_and_comments(&trimmed[IS_MATCH_PATH.len()..]);
        let (pat_expr, consumed) = parse_nickel_atom_expr(rest)?;
        let pat = pat_expr.trim();
        if pat.is_empty() || param_name.is_some_and(|p| pat == p) {
            return None;
        }
        let trailing = unwrap_outer_parens(&rest[consumed..]);
        match param_name {
            Some(param) if trailing == param => return Some(pat.to_string()),
            None if trailing.is_empty() => return Some(pat.to_string()),
            _ => return None,
        }
    }
    if let Some((lhs, rhs)) = split_top_level_pipe(trimmed) {
        let lhs = unwrap_outer_parens(lhs);
        let rhs = unwrap_outer_parens(rhs);
        if param_name.is_some_and(|p| lhs == p) && matches_path_at(rhs, 0, IS_MATCH_PATH) {
            let rest = strip_leading_ws_and_comments(&rhs[IS_MATCH_PATH.len()..]);
            let (pat_expr, consumed) = parse_nickel_atom_expr(rest)?;
            let pat = pat_expr.trim();
            let trailing = strip_leading_ws_and_comments(&rest[consumed..]).trim();
            if !pat.is_empty() && trailing.is_empty() && param_name.is_none_or(|p| pat != p) {
                return Some(pat.to_string());
            }
        }
    }
    None
}

fn split_top_level_pipe(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'|' if paren_depth == 0
                && bracket_depth == 0
                && brace_depth == 0
                && bytes.get(index + 1) == Some(&b'>') =>
            {
                return Some((text[..index].trim(), text[index + 2..].trim()));
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn contains_path_outside_strings(text: &str, path: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        if matches_path_at(text, index, path) {
            return true;
        }
        index += 1;
    }
    false
}

fn escape_nickel_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '%' => out.push_str("\\%"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn extract_predicate_argument(expr: &str) -> Option<&str> {
    if let Some(rest) = expr.strip_prefix(FROM_PREDICATE_PATH) {
        let first = rest.as_bytes().first().copied()?;
        if first.is_ascii_whitespace() || first == b'(' {
            let arg = rest.trim();
            return (!arg.is_empty()).then_some(arg);
        }
    }
    let trimmed = expr.trim_end();
    if let Some(before) = trimmed.strip_suffix(FROM_PREDICATE_PATH) {
        let before = before.trim_end();
        if let Some(lhs) = before.strip_suffix("|>") {
            let arg = lhs.trim();
            return (!arg.is_empty()).then_some(arg);
        }
    }
    None
}

fn parse_fun_lambda(expr: &str) -> Option<(&str, &str)> {
    if !matches_keyword_at(expr, 0, "fun") {
        return None;
    }
    let after_fun = strip_leading_ws_and_comments(&expr[3..]);
    let param_end = after_fun
        .bytes()
        .position(|byte| !is_ident_continue(byte))
        .unwrap_or(after_fun.len());
    if param_end == 0 {
        return None;
    }
    let param = &after_fun[..param_end];
    let after_param = strip_leading_ws_and_comments(&after_fun[param_end..]);
    let body = after_param.strip_prefix("=>")?.trim();
    (!body.is_empty()).then_some((param, body))
}

fn parse_nickel_atom_expr(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    if first == b'(' {
        let close = find_matching_delimiter(text, 0, b'(', b')')?;
        return Some((&text[..=close], close + 1));
    }
    if first == b'"' || text.starts_with("m%\"") {
        let end = skip_comment_or_string(text, 0)?;
        return Some((&text[..end], end));
    }
    if is_ident_start(first) {
        let mut index = 0;
        while index < bytes.len() {
            if is_ident_continue(bytes[index]) {
                index += 1;
            } else if bytes[index] == b'.' {
                index += 1;
                if bytes.get(index) == Some(&b'"') {
                    index = skip_comment_or_string(text, index)?;
                }
            } else {
                break;
            }
        }
        return (index > 0).then_some((&text[..index], index));
    }
    None
}

fn looks_like_non_exportable_contract(rhs: &str) -> bool {
    let unwrapped = unwrap_outer_parens(rhs);
    matches_keyword_at(unwrapped, 0, "fun")
        || unwrapped.starts_with("std.contract.")
        || unwrapped.contains("|> std.contract.")
}

fn unwrap_outer_parens(mut text: &str) -> &str {
    loop {
        let trimmed = strip_leading_ws_and_comments(text).trim_end();
        if trimmed.starts_with('(')
            && trimmed.ends_with(')')
            && find_matching_delimiter(trimmed, 0, b'(', b')') == Some(trimmed.len() - 1)
        {
            text = &trimmed[1..trimmed.len() - 1];
        } else {
            return trimmed;
        }
    }
}

fn strip_leading_ws_and_comments(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            index += 1;
        } else if bytes[index] == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
        } else {
            break;
        }
    }
    &text[index..]
}

fn skip_comment_or_string(text: &str, index: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let byte = *bytes.get(index)?;
    if byte == b'#' {
        let mut cursor = index + 1;
        while cursor < bytes.len() && bytes[cursor] != b'\n' {
            cursor += 1;
        }
        return Some(cursor);
    }
    if byte == b'"' {
        let mut cursor = index + 1;
        while cursor < bytes.len() {
            if bytes[cursor] == b'\\' {
                cursor = cursor.saturating_add(2);
                continue;
            }
            if bytes[cursor] == b'"' {
                return Some(cursor + 1);
            }
            cursor += 1;
        }
        return Some(bytes.len());
    }
    if text[index..].starts_with("m%\"") {
        let start = index + 3;
        if let Some(rel_end) = text[start..].find("\"%") {
            return Some(start + rel_end + 2);
        }
        return Some(bytes.len());
    }
    None
}

fn find_matching_delimiter(text: &str, open_idx: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(open_idx) != Some(&open) {
        return None;
    }
    let mut depth: usize = 0;
    let mut index = open_idx;
    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(text, index) {
            index = next;
            continue;
        }
        if bytes[index] == open {
            depth = depth.saturating_add(1);
        } else if bytes[index] == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

fn matches_keyword_at(text: &str, index: usize, keyword: &str) -> bool {
    let bytes = text.as_bytes();
    if !text[index..].starts_with(keyword) {
        return false;
    }
    let before_ok = index == 0 || !is_ident_continue(bytes[index - 1]);
    let after_idx = index + keyword.len();
    let after_ok = after_idx >= bytes.len() || !is_ident_continue(bytes[after_idx]);
    before_ok && after_ok
}

fn matches_path_at(text: &str, index: usize, path: &str) -> bool {
    let bytes = text.as_bytes();
    if !text[index..].starts_with(path) {
        return false;
    }
    let before_ok = index == 0 || !is_ident_continue(bytes[index - 1]);
    let after_idx = index + path.len();
    let after_ok = after_idx >= bytes.len()
        || (!is_ident_continue(bytes[after_idx]) && bytes[after_idx] != b'.');
    before_ok && after_ok
}

const fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

const fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'\'')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_imported_from_predicate_lambda_and_preserves_preamble() {
        let source = "\
let base = import \"./base.ncl\" in
{
  Blake3Digest = std.contract.from_predicate (fun s => std.string.is_match base.hex_pat s),
}
";
        let wrapped = build_from_predicate_wrapper(source);
        assert_eq!(
            wrapped.as_deref(),
            Some("let base = import \"./base.ncl\" in\n{\n  Blake3Digest = base.hex_pat,\n}\n")
        );
    }

    #[test]
    fn rewrites_piped_predicates_and_preserves_plain_data_fields() {
        let source = "\
let base = import \"./base.ncl\" in
let local_cfg = { extra = 1 } in
{
  PipedBody = std.contract.from_predicate (fun s => s |> std.string.is_match base.hex_pat),
  PipedContract = (fun s => std.is_string s && std.string.is_match \"^[a-z]+$\" s) |> std.contract.from_predicate,
  Composed = std.contract.from_predicate (fun s => std.string.is_match (base.prefix ++ \"$\") s),
  Port = 8080,
  OtherContract = std.contract.custom (fun _ v => 'Ok v),
}
";
        let wrapped = build_from_predicate_wrapper(source);
        assert_eq!(
            wrapped.as_deref(),
            Some(concat!(
                "let base = import \"./base.ncl\" in\n",
                "let local_cfg = { extra = 1 } in\n",
                "{\n",
                "  PipedBody = base.hex_pat,\n",
                "  PipedContract = \"^[a-z]+$\",\n",
                "  Composed = (base.prefix ++ \"$\"),\n",
                "  Port = 8080,\n",
                "}\n",
            ))
        );
    }

    #[test]
    fn returns_none_when_no_from_predicate_binding_exists() {
        let broken = "let x = unknown_symbol in { a = x }\n";
        assert!(build_from_predicate_wrapper(broken).is_none());
    }

    #[test]
    fn rewrites_nullable_length_disjunction_and_negated_path_predicates() {
        let source = r#"
{
  OptionalBlake3Hex = std.contract.from_predicate (fun value =>
    value == null || (std.is_string value && std.string.is_match "^[0-9a-f]{64}$" value)
  ),
  SafePolicyPath = std.contract.from_predicate (fun value =>
    std.is_string value
    && std.string.length value > 0
    && std.string.is_match "^[.A-Za-z0-9][A-Za-z0-9._/-]*$" value
  ),
  SafeRelativePath = std.contract.from_predicate (fun value =>
    std.is_string value
    && std.string.length value > 0
    && (
      std.string.is_match "^[A-Za-z0-9][A-Za-z0-9._/-]*$" value
      || std.string.is_match "^\\.cairn(/[A-Za-z0-9][A-Za-z0-9._/-]*)?$" value
    )
  ),
  RootRelativePath = std.contract.from_predicate (fun value =>
    std.is_string value
    && std.string.length value > 0
    && !(std.string.is_match "^/" value)
    && !(std.string.is_match "(^|/)\\.\\.(/|$)" value)
  ),
}
"#;
        let wrapped = build_from_predicate_wrapper(source).expect("expected wrapper");
        assert!(wrapped.contains(
            r#"OptionalBlake3Hex = { __kamacite_predicate = "v1", nullable = true, length_guards = [], match_any = ["^[0-9a-f]{64}$"], not_match = [] },"#
        ));
        assert!(wrapped.contains(
            r#"SafePolicyPath = { __kamacite_predicate = "v1", nullable = false, length_guards = [{ op = "gt", value = 0 }], match_any = ["^[.A-Za-z0-9][A-Za-z0-9._/-]*$"], not_match = [] },"#
        ));
        assert!(wrapped.contains(
            r#"SafeRelativePath = { __kamacite_predicate = "v1", nullable = false, length_guards = [{ op = "gt", value = 0 }], match_any = ["^[A-Za-z0-9][A-Za-z0-9._/-]*$", "^\\.cairn(/[A-Za-z0-9][A-Za-z0-9._/-]*)?$"], not_match = [] },"#
        ));
        assert!(wrapped.contains(
            r#"RootRelativePath = { __kamacite_predicate = "v1", nullable = false, length_guards = [{ op = "gt", value = 0 }], match_any = [], not_match = ["^/", "(^|/)\\.\\.(/|$)"] },"#
        ));
    }

    #[test]
    fn extracts_let_bound_preamble_predicates_when_record_exports_schemas() {
        let source = r#"
let NonEmptyString = std.contract.from_predicate (fun value =>
  std.is_string value && std.string.length value > 0
) in
let Blake3Hex = std.contract.from_predicate (fun value =>
  std.is_string value && std.string.is_match "^[0-9a-f]{64}$" value
) in
let OptionalStoreId = std.contract.from_predicate (fun value =>
  value == null || (std.is_string value && std.string.is_match "^[a-z0-9][a-z0-9._-]*$" value)
) in
let Schema = { id | OptionalStoreId, digest | Blake3Hex } in
{
  Schema = Schema,
}
"#;
        let wrapped = build_from_predicate_wrapper(source).expect("expected wrapper");
        assert!(wrapped.contains("  Blake3Hex = \"^[0-9a-f]{64}$\","));
        assert!(
            wrapped
                .contains("  OptionalStoreId = { __kamacite_predicate = \"v1\", nullable = true")
        );
        assert!(!wrapped.contains("  NonEmptyString ="));
    }

    #[test]
    fn marks_unsupported_clause_combined_with_is_match_for_fail_closed_codegen() {
        let source = r#"
{
  Weakened = std.contract.from_predicate (fun value =>
    std.is_string value && std.string.is_match "^[a-z]+$" value && value != "admin"
  ),
}
"#;
        let wrapped = build_from_predicate_wrapper(source).expect("expected wrapper");
        assert!(wrapped.contains("unsupported = true"));
    }
}
