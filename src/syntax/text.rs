//! Bounded text helpers: compact expressions and string literal contents.

/// Collapses whitespace runs, drops whitespace around `.`/`(`/`)`/`,` joins,
/// and truncates to `max` characters with a trailing `...`.
pub(super) fn compact(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            pending_space = false;
            let joins = |ch: char| matches!(ch, '.' | '(' | ')' | '[' | ']' | ',' | '?');
            if !joins(c) && !out.ends_with(['.', '(', '[']) {
                out.push(' ');
                chars += 1;
            }
        }
        if chars >= max {
            out.push_str("...");
            return out;
        }
        out.push(c);
        chars += 1;
    }
    out
}

/// Truncates to `max` characters on a char boundary.
pub(super) fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => text[..i].to_string(),
        None => text.to_string(),
    }
}

/// Text between the first and last quote character of `raw`.
pub(super) fn between_quotes<'a>(raw: &'a str, quotes: &[char]) -> Option<&'a str> {
    let start = raw.find(quotes)?;
    let end = raw.rfind(quotes)?;
    (end > start).then(|| &raw[start + 1..end])
}

/// Undoes quote and backslash escapes only; other escapes stay verbatim so
/// lines stay comparable with what an editor shows.
pub(super) fn unescape_quotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(n @ ('"' | '\'' | '\\' | '`')) => out.push(n),
            Some(n) => {
                out.push('\\');
                out.push(n);
            }
            None => out.push('\\'),
        }
    }
    out
}
