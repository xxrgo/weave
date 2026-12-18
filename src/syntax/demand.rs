//! Rust iterator uses with a shared binding. Record the actual consumer
//! and reject an unrelated collection or a changed loop predicate.
use super::{
    Node,
    growth::{code, member, only, pair, path, peel},
    start_line,
    work::{callee, field},
};
use crate::facts::{Function, OrderedProjection, Partition, ReadAlias};

fn method<'a>(node: Node<'a>, src: &str, name: &str) -> Option<(Node<'a>, Node<'a>)> {
    let (recv, op) = member(callee(node)?)?;
    (code(op, src) == name).then_some((recv, field(node, "arguments")?))
}
fn no_args<'a>(node: Node<'a>, src: &str, name: &str) -> Option<Node<'a>> {
    let (value, args) = method(node, src, name)?;
    (args.named_child_count() == 0).then_some(value)
}
fn binding<'a>(stmt: Node, src: &'a str) -> Option<&'a str> {
    let id = field(stmt, "pattern")?;
    (stmt.kind() == "let_declaration" && id.kind() == "identifier")
        .then(|| path(id, src))
        .flatten()
}
fn vec_collect<'a>(stmt: Node<'a>, src: &str) -> Option<Node<'a>> {
    let value = field(stmt, "value")?;
    let ty = field(stmt, "type").or_else(|| field(field(value, "function")?, "type_arguments"))?;
    if ty.byte_range().len() > 192
        || !code(ty, src)
            .trim_start_matches('<')
            .trim_start()
            .starts_with("Vec<")
    {
        return None;
    }
    no_args(value, src, "collect")
}
fn projection(body: Node, src: &str) -> Option<OrderedProjection> {
    let mut c = body.walk();
    let statements = body
        .named_children(&mut c)
        .filter(|s| !s.is_extra())
        .collect::<Vec<_>>();
    let [.., init, order, project] = statements.as_slice() else {
        return None;
    };
    let name = binding(*init, src)?;
    vec_collect(*init, src)?;
    let sort = peel(*order)?;
    let (obj, op) = member(callee(sort)?)?;
    let sort_name = code(op, src);
    if !matches!(
        sort_name,
        "sort_by_key" | "sort_unstable_by_key" | "sort_by_cached_key"
    ) || path(obj, src) != Some(name)
        || only(field(sort, "arguments")?)?.kind() != "closure_expression"
    {
        return None;
    }
    let mut end = peel(*project)?;
    if end.kind() == "return_expression" {
        end = only(end)?
    }
    let map = no_args(end, src, "collect")?;
    let (iter, args) = method(map, src, "map")?;
    let source = no_args(iter, src, "into_iter").or_else(|| no_args(iter, src, "iter"))?;
    let closure = only(args)?;
    let input = only(field(closure, "parameters")?)?;
    let selected = field(closure, "body")?;
    let (base, _) = member(selected)?;
    if path(source, src) != Some(name) || path(input, src)? != path(base, src)? {
        return None;
    }
    Some(OrderedProjection {
        collect: start_line(*init),
        sort: start_line(sort),
        project: start_line(end),
        stable: sort_name != "sort_unstable_by_key",
    })
}
fn alias(stmt: Node, src: &str) -> Option<ReadAlias> {
    let name = binding(stmt, src)?;
    let value = field(stmt, "value")?;
    let receiver = no_args(value, src, "borrow").or_else(|| no_args(value, src, "as_ref"))?;
    let target = path(receiver, src)?;
    let base = target.split('.').next()?;
    let suffix = code(value, src).strip_prefix(base)?;
    if suffix.len() > 128 || !suffix.starts_with('.') {
        return None;
    }
    Some(ReadAlias {
        line: start_line(stmt),
        name: name.into(),
        base: base.into(),
        access: suffix.into(),
    })
}
fn partition(node: Node, src: &str) -> Option<Partition> {
    let pattern = field(node, "pattern")?;
    let key = if pattern.kind() == "tuple_pattern" {
        no_args(field(node, "value")?, src, "enumerate")?;
        pattern.named_child(0)?
    } else {
        pattern
    };
    let key = path(key, src)?;
    if key == "_" {
        return None;
    }
    let body = field(node, "body")?;
    let mut c = body.walk();
    let stmt = body.named_children(&mut c).find(|n| !n.is_extra())?;
    let filter = vec_collect(stmt, src)?;
    let (items, args) = method(filter, src, "filter")?;
    let input = path(no_args(items, src, "iter")?, src)?;
    if input.split('.').next() == Some(key) {
        return None;
    }
    let condition = only(args)?;
    let item = path(only(field(condition, "parameters")?)?, src)?;
    if item == key {
        return None;
    }
    let (a, b) = pair(field(condition, "body")?, "==")?;
    let indexed = if path(a, src) == Some(key) {
        b
    } else if path(b, src) == Some(key) {
        a
    } else {
        return None;
    };
    let uses = if indexed.kind() == "call_expression" {
        let args = field(indexed, "arguments")?;
        args.named_child_count() < 8 && path(args.named_child(0)?, src) == Some(item)
    } else {
        path(member(indexed)?.0, src) == Some(item)
    };
    if !uses {
        return None;
    }
    Some(Partition {
        outer: start_line(node),
        filter: start_line(callee(filter)?.child_by_field_name("field")?),
        collect: start_line(stmt),
        input: input.into(),
    })
}
pub(super) fn observe(n: Node, src: &str, f: &mut Function) {
    let Some(body) = field(n, "body") else { return };
    if body.kind() != "block" || body.named_child_count() > 128 || body.byte_range().len() > 65536 {
        return;
    }
    let raw = code(body, src);
    if raw.contains("sort_by") {
        f.key_order = policy(n, body, src).map(Box::new);
    }
    if raw.contains("sort") && raw.contains("collect") {
        f.ordering = projection(body, src).map(Box::new)
    }
    let mut c = body.walk();
    for stmt in body.named_children(&mut c).filter(|n| !n.is_extra()) {
        if stmt.kind() == "let_declaration"
            && f.aliases.len() < 16
            && let Some(read) = alias(stmt, src)
        {
            f.aliases.push(read)
        }
        if f.partition.is_none()
            && let Some(loop_node) = peel(stmt)
            && loop_node.kind() == "for_expression"
        {
            f.partition = partition(loop_node, src).map(Box::new)
        }
    }
}

/// Exactly materialize, order with the other input, return the iterator.
/// Matching input and return declarations strengthen the comparison but
/// do not resolve aliases, feature flags or callback behavior.
fn policy(n: Node, body: Node, src: &str) -> Option<crate::facts::KeyOrder> {
    let params = field(n, "parameters")?;
    if params.named_child_count() != 2 || params.byte_range().len() > 768 {
        return None;
    }
    let mut c = body.walk();
    let statements = body
        .named_children(&mut c)
        .filter(|n| !n.is_extra())
        .collect::<Vec<_>>();
    let [init, sort, ret] = statements.as_slice() else {
        return None;
    };
    let variable = binding(*init, src)?;
    let construct = field(*init, "value")?;
    if code(callee(construct)?, src) != "Vec::from_iter" {
        return None;
    }
    let input = path(only(field(construct, "arguments")?)?, src)?;
    let first = params.named_child(0)?;
    let param = if first.kind() == "self_parameter" {
        "self"
    } else {
        path(field(first, "pattern")?, src)?
    };
    let key = path(field(params.named_child(1)?, "pattern")?, src)?;
    if input != param || key == variable || key == param {
        return None;
    }
    let op = peel(*sort)?;
    let (recv, method) = member(callee(op)?)?;
    if path(recv, src) != Some(variable) || path(only(field(op, "arguments")?)?, src) != Some(key) {
        return None;
    }
    let cached = match code(method, src) {
        "sort_by_cached_key" => true,
        "sort_by_key" => false,
        _ => return None,
    };
    if path(no_args(peel(*ret)?, src, "into_iter")?, src) != Some(variable) {
        return None;
    }
    let mut signature = blake3::Hasher::new();
    let first_type = if first.kind() == "self_parameter" {
        first
    } else {
        field(first, "type")?
    };
    for thing in [
        first_type,
        field(params.named_child(1)?, "type")?,
        field(n, "return_type")?,
    ] {
        if thing.byte_range().len() > 768 {
            return None;
        }
        signature.update(code(thing, src).as_bytes());
        signature.update(&[0]);
    }
    Some(crate::facts::KeyOrder {
        cached,
        signature: *signature.finalize().as_bytes(),
        build: start_line(*init),
        sort: start_line(op),
        output: start_line(*ret),
    })
}
