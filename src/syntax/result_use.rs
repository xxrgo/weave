//! Trace the final value back through one expression or one adjacent binding.
//! Do not rely on the order of nested calls in the flat call list.
use super::{
    Lang, Node,
    growth::{code, member, only, peel},
    start_line,
    work::{callee, field},
};
use crate::facts::{Handoff, MethodBinding, OutputUse};

fn call(n: Node, src: &str) -> Option<(String, u32)> {
    let f = callee(n)?;
    let name = if f.kind() == "identifier" {
        f
    } else {
        member(f)?.1
    };
    let text = code(name, src);
    (text.len() <= 72
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "_$".contains(c)))
    .then(|| (text.into(), start_line(name)))
}

// Named siblings include comments in these grammars. Stop at the first
// non-comment even if it is unsupported, and never walk an unbounded tail.
fn statement(mut n: Node) -> Option<Node> {
    for _ in 0..super::MAX_TAIL_SCAN {
        if !super::lang::is_comment(n.kind()) {
            return Some(n);
        }
        n = n.prev_named_sibling()?;
    }
    None
}

// A plain declaration, never a pattern, property write or conditional binding.
fn binding<'t>(stmt: Node<'t>, name: &str, src: &str) -> Option<Node<'t>> {
    let prior = statement(stmt.prev_named_sibling()?)?;
    let (assignment, lhs, rhs) = match prior.kind() {
        "expression_statement" if only(prior)?.kind() == "assignment" => {
            (only(prior)?, "left", "right")
        }
        "lexical_declaration" | "variable_declaration" => (only(prior)?, "name", "value"),
        "let_declaration" if field(prior, "alternative").is_none() => (prior, "pattern", "value"),
        _ => return None,
    };
    let left = field(assignment, lhs)?;
    (left.kind() == "identifier" && code(left, src) == name).then_some(())?;
    peel(field(assignment, rhs)?)
}

// A prior write can change the receiver or replace the method with a
// different callable. Reject uncertain bindings within this lexical block.
// Calls and descriptors still require runtime confirmation.
fn check_prefix(stmt: Node, src: &str, receiver: &str, method: &str) -> Option<()> {
    let mut stack = vec![stmt.parent()?];
    let mut remaining = 128usize;
    while let Some(n) = stack.pop() {
        match n.kind() {
            "assignment" => {
                let left = field(n, "left")?;
                match left.kind() {
                    "identifier" if code(left, src) != receiver => (),
                    "attribute" if code(field(left, "attribute")?, src) != method => (),
                    _ => return None,
                }
            }
            "global_statement"
            | "nonlocal_statement"
            | "delete_statement"
            | "function_definition"
            | "class_definition"
            | "import_statement"
            | "import_from_statement"
            | "named_expression"
            | "augmented_assignment"
            | "for_statement"
            | "with_statement"
            | "try_statement"
            | "match_statement" => return None,
            _ => (),
        }
        let mut cursor = n.walk();
        for child in n.named_children(&mut cursor) {
            if child.start_byte() >= stmt.start_byte() {
                break;
            }
            remaining = remaining.checked_sub(1)?;
            stack.push(child);
        }
    }
    Some(())
}

/// Preserve the written call and the nearest separate binding. Require a
/// bare invocation, optionally followed by a projection in the return.
pub(super) fn method_binding(node: Node, src: &str) -> Option<MethodBinding> {
    let local = callee(node)?;
    if local.kind() != "identifier" || local.byte_range().len() > 72 {
        return None;
    }
    let parent = node.parent()?;
    let (stmt, expr) = match parent.kind() {
        "expression_statement" | "return_statement" => (parent, node),
        "attribute" if field(parent, "object") == Some(node) => (parent.parent()?, parent),
        "subscript" if field(parent, "value") == Some(node) => (parent.parent()?, parent),
        _ => return None,
    };
    if !matches!(stmt.kind(), "expression_statement" | "return_statement")
        || only(stmt)? != expr
        || stmt.parent()?.kind() != "block"
    {
        return None;
    }
    let name = code(local, src);
    let rhs = binding(stmt, name, src)?;
    let (object, key) = member(rhs)?;
    if object.kind() != "identifier"
        || key.kind() != "identifier"
        || object.byte_range().len() > 72
        || key.byte_range().len() > 72
        || code(object, src) == name
        || start_line(rhs) >= start_line(node)
    {
        return None;
    }
    check_prefix(stmt, src, code(object, src), code(key, src))?;
    Some(MethodBinding {
        line: start_line(rhs),
        receiver: code(object, src).into(),
        method: code(key, src).into(),
    })
}

pub(super) fn observe(node: Node, src: &str, lang: Lang) -> Option<Handoff> {
    let body = field(node, "body")?;
    let block = matches!(body.kind(), "statement_block" | "block");
    let stmt = if block {
        statement(body.named_child(body.named_child_count().checked_sub(1)? as u32)?)?
    } else {
        body
    };
    let expr = match stmt.kind() {
        "return_statement" | "return_expression" => only(stmt)?,
        "expression_statement"
            if lang == Lang::Rust && only(stmt)?.kind() == "return_expression" =>
        {
            only(only(stmt)?)?
        }
        "expression_statement" => return None,
        _ if lang == Lang::Rust || !block && node.kind() == "arrow_function" => stmt,
        _ => return None,
    };
    let expr = peel(expr)?;
    let (input, line, output) = if let Some((obj, key)) = member(expr) {
        let name = code(key, src);
        if name.len() > 48
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "_$".contains(c))
        {
            return None;
        }
        (obj, start_line(key), OutputUse::Member(name.into()))
    } else if matches!(
        expr.kind(),
        "subscript" | "subscript_expression" | "index_expression"
    ) && expr.named_child_count() == 2
    {
        // A computed key can need the entire object. Do not retain the key.
        let obj = expr.named_child(0)?;
        let key = expr.named_child(1)?;
        match key.kind() {
            "identifier" if code(key, src) != code(obj, src) => (),
            "number" | "integer" | "integer_literal" | "string_literal" => (),
            "string" if code(key, src).starts_with(['\'', '"']) => (),
            _ => return None,
        }
        (obj, start_line(key), OutputUse::Index)
    } else {
        let (name, at) = call(expr, src)?;
        let args = field(expr, "arguments")?;
        if !(1..super::MAX_ARGS).contains(&args.named_child_count()) {
            return None;
        }
        let mut cursor = args.walk();
        let mut inputs = args.named_children(&mut cursor).filter(|n| !n.is_extra());
        let first = inputs.next()?;
        // Only a first positional input with no competing calls or spreads.
        if !inputs.all(|n| n.kind() == "identifier") {
            return None;
        }
        (first, at, OutputUse::Argument(name))
    };
    let value = peel(input)?;
    let producer = if block && value.kind() == "identifier" {
        binding(stmt, code(value, src), src)?
    } else {
        value
    };
    Some(Handoff {
        producer: call(producer, src)?,
        line,
        output,
    })
}
