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

/// Builds a data-only Nickel wrapper expression when `source` has a top-level
/// record containing at least one extractable `std.contract.from_predicate`
/// binding. Returns `None` when no predicate binding is rewritten.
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
        if let Some(patterns) = extract_from_predicate_patterns(rhs_trimmed) {
            let value_expr = if patterns.len() == 1 {
                patterns[0].clone()
            } else {
                format!("[{}]", patterns.join(", "))
            };
            rewritten_entries.push(format!("  {field_name} = {value_expr},"));
            rewrote_any = true;
        } else if !looks_like_non_exportable_contract(rhs_trimmed) {
            rewritten_entries.push(format!("  {field_name} = {rhs_trimmed},"));
        }
    }

    if !rewrote_any {
        return None;
    }

    Some(format!(
        "{preamble}{{\n{}\n}}{suffix}",
        rewritten_entries.join("\n")
    ))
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

fn extract_from_predicate_patterns(rhs: &str) -> Option<Vec<String>> {
    let unwrapped = unwrap_outer_parens(rhs);
    let predicate_expr = extract_predicate_argument(unwrapped)?;
    let predicate_unwrapped = unwrap_outer_parens(predicate_expr);
    let (param_name, body) = match parse_fun_lambda(predicate_unwrapped) {
        Some((param, body)) => (Some(param), body),
        None => (None, predicate_unwrapped),
    };
    let patterns = collect_is_match_patterns(body, param_name);
    (!patterns.is_empty()).then_some(patterns)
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

fn collect_is_match_patterns(body: &str, param_name: Option<&str>) -> Vec<String> {
    let bytes = body.as_bytes();
    let mut patterns = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        if let Some(next) = skip_comment_or_string(body, index) {
            index = next;
            continue;
        }
        if matches_path_at(body, index, IS_MATCH_PATH) {
            let after_call = index + IS_MATCH_PATH.len();
            let rest = strip_leading_ws_and_comments(&body[after_call..]);
            if let Some((pat_expr, consumed)) = parse_nickel_atom_expr(rest) {
                let pat = pat_expr.trim();
                let is_bound_param = param_name.is_some_and(|param| pat == param);
                if !pat.is_empty() && !is_bound_param && !patterns.iter().any(|p| p == pat) {
                    patterns.push(pat.to_string());
                }
                let offset = body.len().saturating_sub(rest.len());
                index = offset.saturating_add(consumed);
                continue;
            }
        }
        index += 1;
    }
    patterns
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
}
