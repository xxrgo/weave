//! Returned iterator expressions. Preserve the direct callback and a
//! necessary key equality, including when other conditions follow it.
use super::{
    Node,
    growth::{code, member, method, only, pair, path, peel},
    start_line,
    work::{callee, field, predicate},
};
use crate::facts::{Call, Collection};

fn variable<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    (n.kind() == "identifier").then_some(())?;
    path(n, src)
}

fn test(expr: Node, src: &str) -> Option<Collection> {
    let (size, zero) = pair(expr, ">")
        .or_else(|| pair(expr, "!=="))
        .or_else(|| pair(expr, "==="))?;
    if code(zero, src) != "0" {
        return None;
    }
    let (values, length) = member(size)?;
    if code(length, src) != "length" {
        return None;
    }
    let (source, "filter", args) = method(values, src)? else {
        return None;
    };
    let (item, mut guard) = predicate(only(args)?)?;
    let item = variable(item, src)?;
    // Only pull a key from a conjunction. A disjunction can accept
    // records whose key does not match.
    for _ in 0..8 {
        if let Some((lhs, _)) = pair(guard, "&&") {
            guard = peel(lhs)?;
            continue;
        }
        let (a, b) = pair(guard, "===")?;
        for (column, key) in [(a, b), (b, a)] {
            if let Some(key) = variable(key, src)
                && key != item
                && let Some((object, field)) = member(column)
                && variable(object, src) == Some(item)
                && field.byte_range().len() <= 72
            {
                return Some(Collection::Test {
                    line: start_line(guard),
                    source: source.to_owned(),
                    key: key.to_owned(),
                    field: code(field, src).to_owned(),
                });
            }
        }
        return None;
    }
    None
}
pub(super) fn collection(n: Node, src: &str) -> Option<Collection> {
    let body = field(n, "body")?;
    let expr = if body.kind() == "statement_block" {
        let ret = only(body)?;
        if ret.kind() != "return_statement" {
            return None;
        }
        peel(only(ret)?)?
    } else {
        peel(body)?
    };
    if expr.kind() == "binary_expression" {
        return test(expr, src);
    }
    let (source, operation, args) = method(expr, src)?;
    if !matches!(operation, "map" | "filter" | "some" | "every" | "find") {
        return None;
    }
    let callback = only(args)?;
    if callback.child(0)?.kind() == "async" {
        return None;
    }
    let (var, call) = predicate(callback)?;
    let item = variable(var, src)?;
    let name = variable(callee(call)?, src)?;
    if name == item {
        return None;
    }
    let inputs = field(call, "arguments")?;
    if !(2..=7).contains(&inputs.named_child_count()) {
        return None;
    }
    let mut c = inputs.walk();
    let args = inputs
        .named_children(&mut c)
        .map(|n| path(n, src).map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    Some(Collection::Apply {
        line: start_line(expr),
        item: item.into(),
        source: source.into(),
        operation: Call {
            name: name.into(),
            line: start_line(call),
            args,
            ..Default::default()
        },
    })
}
