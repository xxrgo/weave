//! Verify positions from punctuation too. A JavaScript hole and a Rust
//! wildcard can be absent from the list of named nodes.
use super::{Node, code, field, name, peel, statements};

pub(super) fn slots(pattern: Node) -> Option<Vec<Node>> {
    if pattern.child_count() > 24 {
        return None;
    }
    let mut cursor = pattern.walk();
    let mut slots = Vec::new();
    let mut next = true;
    for n in pattern.children(&mut cursor).filter(|n| !n.is_extra()) {
        match n.kind() {
            "(" | ")" | "[" | "]" => {}
            "," if !next => next = true,
            _ if next && n.is_named() => {
                slots.push(n);
                next = false;
            }
            _ => return None,
        }
    }
    (2..=4).contains(&slots.len()).then_some(slots)
}

// Only follow a single tuple payload through an exact variant match.
// Its tag is a grouping key, never a claim about its domain meaning.
pub(super) fn variant<'t>(
    rows: &[Node<'t>],
    local: &str,
    src: &str,
) -> Option<(Node<'t>, Vec<Node<'t>>, String)> {
    let (first, tail) = rows.split_first()?;
    if !tail.is_empty()
        && !matches!(tail,[n] if matches!(n.kind(),"integer_literal"|"boolean_literal"|"unit_expression"))
    {
        return None;
    }
    let branch = peel(*first)?;
    if field(branch, "alternative").is_some() {
        return None;
    }
    let test = field(branch, "condition")?;
    if test.kind() != "let_condition" || name(field(test, "value")?, src)? != local {
        return None;
    }
    let pat = field(test, "pattern")?;
    if pat.kind() != "tuple_struct_pattern"
        || pat.named_child_count() != 2
        || pat.child_count() != 4
    {
        return None;
    }
    let tag = field(pat, "type")?;
    if tag.kind() != "identifier" || tag.byte_range().len() > 72 {
        return None;
    }
    let parts = pat.named_child(1)?;
    if parts.kind() != "tuple_pattern" {
        return None;
    }
    let body = statements(field(branch, "consequence")?)?;
    Some((parts, body, code(tag, src).into()))
}
