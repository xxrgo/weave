//! A local cleanup guard can be visible even in a macro-heavy translation
//! unit. Use only complete statements in an intact function body. No global
//! ownership or link is recovered from this evidence.
use super::{
    Node,
    growth::{code, member, only, path},
    start_line,
    work::field,
};
use crate::facts::Rollback;

fn operation<'a>(stmt: Node, src: &'a str) -> Option<(&'a str, &'a str, usize)> {
    if stmt.kind() != "expression_statement" {
        return None;
    }
    let call = only(stmt)?;
    if call.kind() != "call_expression" {
        return None;
    }
    let (obj, op) = member(field(call, "function")?)?;
    if obj.kind() != "identifier" || op.kind() != "field_identifier" {
        return None;
    }
    Some((
        path(obj, src)?,
        code(op, src),
        field(call, "arguments")?.named_child_count(),
    ))
}
fn append<'a>(stmt: Node, src: &'a str) -> Option<&'a str> {
    let (recv, op, _) = operation(stmt, src)?;
    matches!(op, "push_back" | "emplace_back").then_some(recv)
}
fn recognize(init: Node, src: &str) -> Option<Rollback> {
    let block = init.parent()?;
    if block.kind() != "compound_statement"
        || block.has_error()
        || block.parent()?.kind() != "function_definition"
    {
        return None;
    }
    let ty = code(field(init, "type")?, src);
    if !ty.starts_with("std::unique_ptr<") || ty.len() > 384 {
        return None;
    }
    let decl = field(init, "declarator")?;
    let guard = path(field(decl, "declarator")?, src)?;
    let value = field(decl, "value")?;
    if value.kind() != "initializer_list" || value.named_child_count() != 2 {
        return None;
    }
    let pointer = value.named_child(0)?;
    if pointer.kind() != "pointer_expression" || pointer.child(0)?.kind() != "&" {
        return None;
    }
    let seq = path(field(pointer, "argument")?, src)?;
    let deleter = path(value.named_child(1)?, src)?;
    if !ty
        .split_whitespace()
        .collect::<String>()
        .ends_with(&format!(",decltype({deleter})>"))
    {
        return None;
    }
    let definition = init.prev_named_sibling()?;
    let lambda = field(definition, "declarator")?;
    if path(field(lambda, "declarator")?, src) != Some(deleter) {
        return None;
    }
    let handler = field(lambda, "value")?;
    if handler.kind() != "lambda_expression" {
        return None;
    }
    let arg = only(field(field(handler, "declarator")?, "parameters")?)?;
    let param = path(field(field(arg, "declarator")?, "declarator")?, src)?;
    let cleanup = only(field(handler, "body")?)?;
    if operation(cleanup, src) != Some((param, "pop_back", 0)) {
        return None;
    }
    let first = definition.prev_named_sibling()?;
    let second = init.next_named_sibling()?;
    let other = append(second, src)?;
    if append(first, src)? != seq || other == seq || other == guard {
        return None;
    }
    let mut release = second.next_named_sibling()?;
    if release.kind() == "expression_statement" && only(release)?.kind() == "assignment_expression"
    {
        let assign = only(release)?;
        if field(assign, "left")?.kind() != "field_expression" || assign.byte_range().len() > 256 {
            return None;
        }
        if code(assign, src)
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|x| x == guard)
        {
            return None;
        }
        release = release.next_named_sibling()?;
    }
    if operation(release, src) != Some((guard, "release", 0)) {
        return None;
    }
    Some(Rollback {
        first: start_line(first),
        cleanup: start_line(cleanup),
        guard: start_line(init),
        second: start_line(second),
        release: start_line(release),
    })
}

pub(super) fn observe(root: Node, src: &str) -> Vec<Rollback> {
    let mut out = vec![];
    if !src.contains("unique_ptr") || !src.contains("pop_back") || !src.contains("release") {
        return out;
    }
    let mut cursor = root.walk();
    for _ in 0..super::MAX_NODES {
        let n = cursor.node();
        if n.kind() == "declaration"
            && !n.has_error()
            && let Some(hit) = recognize(n, src)
        {
            if out.len() == 32 {
                return vec![];
            }
            out.push(hit)
        }
        if !matches!(
            n.kind(),
            "preproc_def"
                | "preproc_function_def"
                | "comment"
                | "string_literal"
                | "lambda_expression"
        ) && cursor.goto_first_child()
        {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return out;
            }
        }
    }
    vec![]
}
