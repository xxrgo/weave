//! Straight-line evidence only. Keep argument positions separate from names.
//! Discovery resolves the call and checks that the same slot was ordered.
use super::{
    Lang, Node,
    growth::{code, only, peel},
    start_line,
    work::{field, ordered},
};
use crate::facts::{AfterCall, ArgumentRead, Function, Stage, Work};

fn supported(lang: Lang) -> bool {
    lang.is_js() || matches!(lang, Lang::Python | Lang::Lua)
}

fn statement(n: Node) -> bool {
    !n.is_extra() && n.kind() != "empty_statement"
}

pub(super) fn ordered_input(node: Node, lang: Lang, src: &str, f: &Function) -> Option<usize> {
    if !supported(lang) || node.byte_range().len() > 32768 {
        return None;
    }
    let Work::Output {
        stage: Stage::Order,
        line,
        ..
    } = f.work.first()?
    else {
        return None;
    };
    let sig = f.signature.as_ref()?;
    if sig.instance {
        return None;
    }
    let body = field(node, "body")?;
    let mut c = body.walk();
    let mut rows = body.named_children(&mut c).filter(|n| statement(*n));
    let sort = rows.next()?;
    // JavaScript sort() returns its receiver. toSorted() creates a copy.
    if lang.is_js() && sort.kind() == "return_statement" && rows.next().is_none() {
        let value = peel(only(sort)?)?;
        let call = match value.kind() {
            "subscript_expression" | "member_expression" => field(value, "object")?,
            _ => value,
        };
        let name = ordered(call, src)?;
        return sig.parameters.iter().position(|p| p == name);
    }
    // A preceding assignment could have replaced the input with a private copy.
    if start_line(sort) != *line
        || rows.next()?.kind() != "return_statement"
        || rows.next().is_some()
    {
        return None;
    }
    let name = if lang == Lang::Lua {
        // Lua's output detector already checked table.sort and the returned table.
        code(field(sort, "arguments")?.named_child(0)?, src)
    } else {
        ordered(sort, src)?
    };
    sig.parameters.iter().position(|p| p == name)
}

// Only accept a single simple result binding. Destructuring, chained assignment,
// implicit writes and assignments back to the argument invalidate this link.
fn binding(call: Node) -> Option<(Node, Node)> {
    let parent = call.parent()?;
    match parent.kind() {
        "assignment" if field(parent, "right") == Some(call) => {
            let stmt = parent.parent()?;
            (stmt.kind() == "expression_statement" && only(stmt) == Some(parent))
                .then_some((stmt, field(parent, "left")?))
        }
        "variable_declarator" if field(parent, "value") == Some(call) => {
            let stmt = parent.parent()?;
            (matches!(stmt.kind(), "lexical_declaration" | "variable_declaration")
                && only(stmt) == Some(parent))
            .then_some((stmt, field(parent, "name")?))
        }
        "expression_list" if only(parent) == Some(call) => {
            let assign = parent.parent()?;
            if assign.kind() != "assignment_statement" {
                return None;
            }
            let var = only(assign.named_child(0)?)?;
            let stmt = assign.parent()?;
            Some((
                if stmt.kind() == "variable_declaration" {
                    stmt
                } else {
                    assign
                },
                var,
            ))
        }
        _ => None,
    }
}

fn index<'a>(n: Node, src: &'a str) -> Option<(&'a str, u32)> {
    let (value, key) = match n.kind() {
        "subscript" if n.named_child_count() == 2 => (field(n, "value")?, field(n, "subscript")?),
        "subscript_expression" => (field(n, "object")?, field(n, "index")?),
        "bracket_index_expression" => (field(n, "table")?, field(n, "field")?),
        _ => return None,
    };
    if value.kind() != "identifier" {
        return None;
    }
    let key = code(key, src);
    if key.len() > 9
        || !key.bytes().all(|b| b.is_ascii_digit())
        || key.len() > 1 && key.starts_with('0')
    {
        return None;
    }
    Some((code(value, src), key.parse().ok()?))
}

pub(super) fn observe(
    call: Node,
    body: usize,
    args: &[Node],
    lang: Lang,
    src: &str,
) -> Option<AfterCall> {
    if !supported(lang)
        || args.is_empty()
        || args.len() > super::MAX_ARGS
        || !args.iter().any(|a| a.kind() == "identifier")
    {
        return None;
    }
    let parent = call.parent()?;
    let container =
        if lang == Lang::Lua && parent.kind() == "expression_list" && only(parent) == Some(call) {
            parent.parent()?
        } else {
            parent
        };
    if container.kind() == "return_statement"
        && only(container).is_some_and(|v| v == call || v == parent)
    {
        let block = container.parent()?;
        if block.id() == body
            && only(block) == Some(container)
            && args.iter().all(|a| a.kind() == "identifier")
        {
            return Some(AfterCall::Forward);
        }
        return None;
    }
    let (stmt, bound) = if parent.kind() == "expression_statement" && only(parent) == Some(call) {
        (parent, None)
    } else if lang == Lang::Lua && parent.id() == body {
        (call, None)
    } else {
        let (stmt, name) = binding(call)?;
        if name.kind() != "identifier" {
            return None;
        }
        (stmt, Some(code(name, src)))
    };
    if stmt.parent()?.id() != body {
        return None;
    }
    let mut next = stmt.next_named_sibling()?;
    for _ in 0..8 {
        if statement(next) {
            break;
        }
        next = next.next_named_sibling()?;
    }
    if next.kind() != "return_statement" || next.byte_range().len() > 2048 {
        return None;
    }
    let result = peel(only(next)?)?;
    let mut reads: Vec<ArgumentRead> = Vec::new();
    let mut visit = |value: Node| -> Option<()> {
        let value = peel(value)?;
        let (name, i) = if value.kind() == "identifier" {
            (code(value, src), None)
        } else {
            let (name, index) = index(value, src)?;
            if lang == Lang::Lua && index == 0 {
                return Some(());
            }
            (name, Some(index))
        };
        if Some(name) != bound {
            for (slot, a) in args.iter().enumerate() {
                if a.kind() == "identifier"
                    && code(*a, src) == name
                    && name.len() <= super::MAX_ARG_CHARS
                {
                    let read = ArgumentRead {
                        slot,
                        index: i,
                        line: start_line(value),
                    };
                    if let Some(prior) = reads.iter_mut().find(|r| r.slot == slot) {
                        // A full return or a higher position can rule out a
                        // shortcut that would preserve only the first two.
                        if i.is_none() || prior.index.is_some() && i > prior.index {
                            *prior = read
                        }
                    } else {
                        reads.push(read)
                    }
                }
            }
        }
        Some(())
    };
    if matches!(
        result.kind(),
        "expression_list" | "tuple" | "array" | "list"
    ) {
        if result.named_child_count() > 16 {
            return None;
        }
        let mut c = result.walk();
        for value in result.named_children(&mut c).filter(|n| !n.is_extra()) {
            visit(value)?;
        }
    } else {
        visit(result)?
    }
    (!reads.is_empty()).then_some(AfterCall::Reads(reads))
}
