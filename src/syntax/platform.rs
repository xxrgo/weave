//! Look only at an actual call on an array expression, a typed parameter
//! or a lexical chain of constant bindings. A method spelling alone is
//! insufficient. No compiler, type checker or project settings are read.
use super::{
    Node,
    growth::{code, member, only, path, peel},
    start_line,
    work::field,
};
use crate::facts::ArrayUse;

// Small standard-library surface checked against TypeScript's lib.es*.array
// declarations. These are API facts, not a prediction of runtime support.
fn library(name: &str) -> Option<u16> {
    match name {
        "includes" => Some(2016),
        "flat" | "flatMap" => Some(2019),
        "at" => Some(2022),
        "findLast" | "findLastIndex" | "toReversed" | "toSorted" | "toSpliced" | "with" => {
            Some(2023)
        }
        _ => None,
    }
}
fn array_type(n: Node, src: &str) -> bool {
    field(n, "type").is_some_and(|t| {
        if t.byte_range().len() > 256 {
            return false;
        }
        let ty = code(t, src)
            .trim_start_matches(':')
            .trim()
            .trim_start_matches("readonly ");
        ty.ends_with("[]")
            || ((ty.starts_with("Array<") || ty.starts_with("ReadonlyArray<")) && ty.ends_with('>'))
    })
}
fn value<'a>(mut use_site: Node<'a>, src: &str, name: &str) -> Option<Node<'a>> {
    let mut left = 160;
    for _ in 0..32 {
        let parent = use_site.parent()?;
        match parent.kind() {
            "statement_block" | "program" => {
                let mut c = parent.walk();
                let mut found = None;
                for stmt in parent.named_children(&mut c) {
                    if left == 0 {
                        return None;
                    }
                    left -= 1;
                    if matches!(stmt.kind(), "function_declaration" | "class_declaration")
                        && field(stmt, "name").is_some_and(|x| code(x, src) == name)
                    {
                        return None;
                    }
                    if !matches!(stmt.kind(), "lexical_declaration" | "variable_declaration") {
                        continue;
                    }
                    let mut v = stmt.walk();
                    for var in stmt
                        .named_children(&mut v)
                        .filter(|v| v.kind() == "variable_declarator")
                    {
                        if left == 0 {
                            return None;
                        }
                        left -= 1;
                        let id = field(var, "name")?;
                        if id.kind() != "identifier" {
                            if code(id, src)
                                .split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
                                .any(|x| x == name)
                            {
                                return None;
                            }
                            continue;
                        }
                        if code(id, src) != name {
                            continue;
                        }
                        if found.is_some()
                            || stmt.end_byte() > use_site.start_byte()
                            || stmt.child(0)?.kind() != "const"
                        {
                            return None;
                        }
                        found = Some(var);
                    }
                }
                if found.is_some() {
                    return found;
                }
            }
            "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "method_definition" => {
                if field(parent, "parameter").is_some_and(|v| code(v, src) == name) {
                    return None;
                }
                if let Some(params) = field(parent, "parameters") {
                    if params.named_child_count() > 32 {
                        return None;
                    }
                    let mut c = params.walk();
                    for p in params.named_children(&mut c).filter(|p| !p.is_extra()) {
                        let id = field(p, "pattern")?;
                        if id.kind() != "identifier" {
                            return None;
                        }
                        if code(id, src) == name {
                            return Some(p);
                        }
                    }
                }
            }
            "for_in_statement" | "for_statement" | "catch_clause" | "class_body" => return None,
            _ => (),
        }
        use_site = parent;
    }
    None
}
fn returned<'a>(binding: Node<'a>, src: &str) -> Option<Node<'a>> {
    let func = field(binding, "value")?;
    if !matches!(func.kind(), "arrow_function" | "function_expression")
        || func.child(0)?.kind() == "async"
        || field(func, "parameters")?.named_child_count() != 0
    {
        return None;
    }
    let body = field(func, "body")?;
    if body.kind() != "statement_block" {
        return Some(body);
    }
    if body.byte_range().len() > 4096 || body.named_child_count() > 32 {
        return None;
    }
    let mut c = body.walk();
    let last = body
        .named_children(&mut c)
        .filter(|n| !n.is_extra())
        .last()?;
    if last.kind() != "return_statement" {
        return None;
    }
    // No other return is inferred through an unexamined control arm.
    if src[body.start_byte()..last.start_byte()].contains("return") {
        return None;
    }
    only(last)
}
fn source(mut n: Node, src: &str, via: &mut Vec<u32>) -> Option<u32> {
    for _ in 0..5 {
        n = peel(n)?;
        match n.kind() {
            "array" => return Some(start_line(n)),
            "identifier" => {
                let v = value(n, src, path(n, src)?)?;
                if array_type(v, src) {
                    return Some(start_line(v));
                }
                via.push(start_line(v));
                n = field(v, "value")?;
            }
            "call_expression" => {
                let callee = field(n, "function")?;
                if let Some((recv, method)) = member(callee) {
                    if code(method, src) == "map" && recv.kind() == "call_expression" {
                        let (_, before) = member(field(recv, "function")?)?;
                        if matches!(code(before, src), "filter" | "slice" | "map" | "flatMap") {
                            return Some(start_line(method));
                        }
                    }
                    return None;
                }
                if callee.kind() != "identifier" || field(n, "arguments")?.named_child_count() != 0
                {
                    return None;
                }
                let v = value(n, src, path(callee, src)?)?;
                n = returned(v, src)?;
                via.push(start_line(n));
            }
            _ => return None,
        }
    }
    None
}
pub(super) fn observe(n: Node, src: &str) -> Option<ArrayUse> {
    let (recv, method) = member(field(n, "function")?)?;
    let name = code(method, src);
    let year = library(name)?;
    let mut via = vec![];
    let origin = source(recv, src, &mut via)?;
    if via.len() > 4 {
        return None;
    }
    let negative_index = name == "at"
        && field(n, "arguments")?
            .named_child(0)
            .is_some_and(|v| v.kind() == "unary_expression" && code(v, src).starts_with('-'));
    Some(ArrayUse {
        method: name.into(),
        year,
        origin,
        via,
        line: start_line(method),
        negative_index,
    })
}

/// A value passed to the loop's current function is assigned back and
/// consumed on exit. Merely storing or registering the function cannot match.
pub(super) fn serial(loop_node: Node, src: &str) -> Option<crate::facts::SerialStep> {
    let step = field(loop_node, "left")?;
    if step.kind() != "identifier" || loop_node.child_by_field_name("operator")?.kind() != "of" {
        return None;
    }
    let body = field(loop_node, "body")?;
    let expr = if body.kind() == "statement_block" {
        only(body)?
    } else {
        body
    };
    let assign = only(expr)?;
    if assign.kind() != "assignment_expression" {
        return None;
    }
    let name = path(field(assign, "left")?, src)?;
    let awaited = field(assign, "right")?;
    if awaited.kind() != "await_expression" || name == code(step, src) {
        return None;
    }
    let call = only(awaited)?;
    if call.kind() != "call_expression"
        || field(call, "function")?.kind() != "identifier"
        || code(field(call, "function")?, src) != code(step, src)
        || path(only(field(call, "arguments")?)?, src) != Some(name)
    {
        return None;
    }
    let before = loop_node.prev_named_sibling()?;
    if before.kind() != "lexical_declaration" || before.child(0)?.kind() != "let" {
        return None;
    }
    let binding = only(before)?;
    if code(field(binding, "name")?, src) != name || field(binding, "value").is_none() {
        return None;
    }
    let exit = loop_node.next_named_sibling()?;
    if !matches!(exit.kind(), "return_statement" | "throw_statement")
        || path(only(exit)?, src) != Some(name)
    {
        return None;
    }
    Some(crate::facts::SerialStep {
        input: start_line(before),
        loop_line: start_line(loop_node),
        invocation: start_line(call),
        exit: start_line(exit),
        throws: exit.kind() == "throw_statement",
    })
}
