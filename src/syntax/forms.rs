//! Compare the complete selection logic before separating invocation from
//! lookup. Return expressions and control paths must match in every arm.
use super::{
    Node,
    growth::{code, only, path},
    start_line,
    work::field,
};
use crate::facts::{SelectionForm, YieldForm};

pub(super) fn parameters(node: Node, src: &str) -> Option<Vec<String>> {
    let args = field(node, "parameters")?;
    if args.named_child_count() > 32 || args.byte_range().len() > 4096 {
        return None;
    }
    let mut names = vec![];
    let mut cursor = args.walk();
    for arg in args.named_children(&mut cursor).filter(|v| !v.is_extra()) {
        let n = match arg.kind() {
            "keyword_separator" | "positional_separator" => continue,
            "identifier" => arg,
            "typed_parameter" => arg.named_child(0)?,
            "typed_default_parameter" | "default_parameter" => field(arg, "name")?,
            "list_splat_pattern" | "dictionary_splat_pattern" => only(arg)?,
            _ => return None,
        };
        names.push(path(n, src)?.to_owned())
    }
    Some(names)
}

pub(super) fn selection(node: Node, src: &str) -> Option<SelectionForm> {
    let body = field(node, "body")?;
    if node.parent()?.kind() != "module"
        || node.child(0)?.kind() == "async"
        || body.byte_range().len() > 16384
        || body.named_child_count() < 2
    {
        return None;
    }
    let raw = code(body, src);
    if !raw.contains("return") || !raw.contains("if") {
        return None;
    }
    let mut hash = blake3::Hasher::new();
    let mut stack = vec![body];
    let mut lines = Vec::new();
    let mut invoked = None;
    let mut visited = 0;
    let mut guards = 0;
    while let Some(n) = stack.pop() {
        visited += 1;
        if visited > 768 || n.child_count() > 128 {
            return None;
        }
        if n.is_extra() {
            continue;
        }
        if n.kind() == "expression_statement"
            && body.named_child(0) == Some(n)
            && only(n)?.kind() == "string"
        {
            continue;
        }
        match n.kind() {
            "function_definition" | "class_definition" | "lambda" | "yield" | "await" => {
                return None;
            }
            "if_statement" => guards += 1,
            "return_statement" => {
                let expr = only(n)?;
                let call = expr.kind() == "call";
                if invoked.replace(call).is_some_and(|v| v != call) {
                    return None;
                }
                let selected = if call { field(expr, "function")? } else { expr };
                if !matches!(selected.kind(), "identifier" | "subscript" | "attribute") {
                    return None;
                }
                lines.push(start_line(n));
                hash.update(b"return\0");
                stack.push(selected);
                continue;
            }
            _ => (),
        }
        hash.update(n.kind().as_bytes());
        let mut cursor = n.walk();
        let children = n
            .children(&mut cursor)
            .filter(|v| !v.is_extra())
            .collect::<Vec<_>>();
        hash.update(&(children.len() as u32).to_le_bytes());
        if children.is_empty() {
            hash.update(code(n, src).as_bytes());
            hash.update(&[0]);
        }
        stack.extend(children.into_iter().rev());
    }
    if guards == 0 || !(2..=3).contains(&lines.len()) {
        return None;
    }
    Some(SelectionForm {
        digest: *hash.finalize().as_bytes(),
        calls: invoked?,
        returns: lines,
    })
}

pub(super) fn projection(node: Node, src: &str) -> Option<YieldForm> {
    let pair = only(node)?;
    if !matches!(pair.kind(), "expression_list" | "tuple") || pair.named_child_count() != 2 {
        return None;
    }
    let key = path(pair.named_child(0)?, src)?;
    let value = pair.named_child(1)?;
    let (whole, seq) = match value.kind() {
        "subscript" if code(field(value, "subscript")?, src) == "0" => {
            (false, field(value, "value")?)
        }
        "call" if code(field(value, "function")?, src) == "list" => {
            (true, only(field(value, "arguments")?)?)
        }
        _ => return None,
    };
    let name = path(seq, src)?;
    let mut stmt = node;
    for _ in 0..10 {
        stmt = stmt.parent()?;
        if stmt.kind() == "for_statement" {
            break;
        }
        if matches!(stmt.kind(), "function_definition" | "lambda") {
            return None;
        }
    }
    if stmt.kind() != "for_statement" {
        return None;
    }
    let left = field(stmt, "left")?;
    if left.named_child_count() != 2
        || path(left.named_child(0)?, src)? != key
        || path(left.named_child(1)?, src)? != name
        || name == key
    {
        return None;
    }
    let input = field(stmt, "right")?;
    if input.byte_range().len() > 256 {
        return None;
    }
    Some(YieldForm {
        source: *blake3::hash(code(input, src).as_bytes()).as_bytes(),
        whole,
        at: start_line(node),
        input: start_line(stmt),
    })
}

/// An immediately invoked method on the producer expression. Keep it
/// separate from a call on a local that might have been rebound.
pub(super) fn chained(n: Node, src: &str) -> Option<(String, u32)> {
    let attr = n.parent()?;
    let call = attr.parent()?;
    if attr.kind() != "attribute"
        || field(attr, "object")? != n
        || call.kind() != "call"
        || field(call, "function")? != attr
        || field(call, "arguments")?.named_child_count() != 0
    {
        return None;
    }
    let method = field(attr, "attribute")?;
    Some((path(method, src)?.to_owned(), start_line(method)))
}

pub(super) fn storage(f: &mut crate::facts::Function, node: Node, src: &str) {
    let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
        return;
    };
    if f.owner.is_none()
        || f.lexical_params
            .as_ref()
            .and_then(|v| v.first())
            .is_none_or(|n| n != "self")
    {
        return;
    }
    if f.name == "__init__" && left.kind() == "attribute" && f.stored.len() < 32 {
        let input = if right.kind() == "boolean_operator"
            && field(right, "operator").is_some_and(|n| code(n, src) == "or")
            && field(right, "right")
                .is_some_and(|n| n.kind() == "dictionary" && n.named_child_count() == 0)
        {
            field(right, "left")
        } else {
            Some(right)
        };
        if let Some(name) = path(left, src)
            .and_then(|x| x.strip_prefix("self."))
            .filter(|x| !x.contains('.'))
            && let Some(value) = input.and_then(|n| path(n, src))
            && f.lexical_params
                .as_ref()
                .is_some_and(|v| v.iter().skip(1).any(|a| a == value))
        {
            f.stored.push((name.into(), value.into(), start_line(node)))
        }
    } else if right.kind() == "dictionary"
        && right.named_child_count() <= 32
        && left.kind() == "identifier"
        && f.expanded.len() < 16
    {
        let mut cursor = right.walk();
        for item in right.named_children(&mut cursor) {
            if item.kind() == "dictionary_splat"
                && let Some(name) = only(item)
                    .and_then(|n| path(n, src))
                    .and_then(|x| x.strip_prefix("self."))
                    .filter(|x| !x.contains('.'))
                && let Some(local) = path(left, src)
            {
                f.expanded
                    .push((name.into(), local.into(), start_line(node)));
                break;
            }
        }
    }
}

/// A handler inside iteration cannot catch acquisition of the context.
/// Only claim this for a direct context binding and an actual re-raise.
pub(super) fn recovery(n: Node, src: &str) -> Option<[u32; 4]> {
    if n.byte_range().len() > 8192 || n.parent()?.parent()?.kind() != "function_definition" {
        return None;
    }
    let clause = n.named_child(0)?;
    let item = only(clause)?;
    let binding = only(item)?;
    if binding.kind() != "as_pattern" || binding.named_child(0)?.kind() != "call" {
        return None;
    }
    let alias = code(field(binding, "alias")?, src);
    let body = field(n, "body")?;
    let loop_node = only(body)?;
    if loop_node.kind() != "for_statement" || code(field(loop_node, "right")?, src) != alias {
        return None;
    }
    let body = field(loop_node, "body")?;
    let mut cursor = body.walk();
    let tr = body.named_children(&mut cursor).find(|x| !x.is_extra())?;
    if tr.kind() != "try_statement" || tr.named_child_count() != 2 {
        return None;
    }
    let handler = tr.named_child(1)?;
    if handler.kind() != "except_clause" {
        return None;
    }
    let arm = handler.named_child(handler.named_child_count().checked_sub(1)? as u32)?;
    let last = arm.named_child(arm.named_child_count().checked_sub(1)? as u32)?;
    if arm.kind() != "block"
        || arm.named_child_count() < 2
        || last.kind() != "raise_statement"
        || last.named_child_count() != 0
        || arm.named_child(0)?.kind() != "if_statement"
    {
        return None;
    }
    Some([
        start_line(n),
        start_line(loop_node),
        start_line(handler),
        start_line(last),
    ])
}
