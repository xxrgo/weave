//! Connect only direct statements. An assignment, callback or unrelated
//! branch between sites can change the identity or lifetime of the data.
use super::{Function, MAX_FUNCTIONS, MAX_NODES, MAX_SOURCE_BYTES, Node, lang, start_line};
use crate::facts::{Growth, LoopWork};

pub(super) fn code<'a>(n: Node, src: &'a str) -> &'a str {
    &src[n.byte_range()]
}
pub(super) fn only(n: Node) -> Option<Node> {
    let mut cursor = n.walk();
    let mut kids = n.named_children(&mut cursor).filter(|c| !c.is_extra());
    let first = kids.next()?;
    kids.next().is_none().then_some(first)
}
pub(super) fn peel(mut n: Node) -> Option<Node> {
    for _ in 0..6 {
        match n.kind() {
            "parenthesized_expression" | "condition_clause" | "expression_statement" => {
                n = only(n)?
            }
            _ => return Some(n),
        }
    }
    None
}
pub(super) fn first(n: Node) -> Option<Node> {
    match n.kind() {
        "block" | "compound_statement" | "statement_block" => {
            let mut c = n.walk();
            peel(n.named_children(&mut c).find(|x| !x.is_extra())?)
        }
        _ => peel(n),
    }
}
pub(super) fn member(n: Node) -> Option<(Node, Node)> {
    let (obj, key) = match n.kind() {
        "attribute" => ("object", "attribute"),
        "member_expression" => ("object", "property"),
        "member_access_expression" => ("expression", "name"),
        "dot_index_expression" => ("table", "field"),
        "field_expression" if n.child_by_field_name("value").is_some() => ("value", "field"),
        "field_expression" => ("argument", "field"),
        _ => return None,
    };
    Some((n.child_by_field_name(obj)?, n.child_by_field_name(key)?))
}
// Retain exact, short paths only. Never compare truncated expressions.
pub(super) fn path<'a>(mut n: Node, src: &'a str) -> Option<&'a str> {
    if super::csharp::positional(n) {
        n = only(n)?;
    }
    let text = code(n, src);
    if text.len() > 96
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || "_.$".contains(c))
    {
        return None;
    }
    for _ in 0..6 {
        if matches!(n.kind(), "identifier" | "self" | "this") {
            return Some(text);
        }
        n = member(n)?.0;
    }
    None
}
fn borrowed(n: Node) -> Option<Node> {
    if n.kind() == "reference_expression" {
        n.child_by_field_name("value")
    } else {
        Some(n)
    }
}
pub(super) fn iteration<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    if n.kind() == "for_statement" && n.child_by_field_name("clause").is_some() {
        return super::lua::iteration(n, src);
    }
    let (var, input) = match n.kind() {
        "for_expression" => ("pattern", "value"),
        "for_statement" | "foreach_statement" => ("left", "right"),
        "for_in_statement" if n.child_by_field_name("operator")?.kind() == "of" => {
            ("left", "right")
        }
        "for_range_loop" => ("declarator", "right"),
        _ => return None,
    };
    let mut id = n.child_by_field_name(var)?;
    if matches!(id.kind(), "reference_declarator" | "reference_pattern") {
        id = only(id)?;
    }
    if id.kind() != "identifier" {
        return None;
    }
    let mut input = borrowed(n.child_by_field_name(input)?)?;
    if n.kind() == "for_expression" && input.kind() == "call_expression" {
        let (seq, method, args) = method(input, src)?;
        if matches!(method, "iter" | "iter_mut" | "into_iter") && args.named_child_count() == 0 {
            return Some((path(id, src)?, seq));
        }
        return None;
    }
    input = peel(input)?;
    Some((path(id, src)?, path(input, src)?))
}

pub(super) fn method<'a, 't>(call: Node<'t>, src: &'a str) -> Option<(&'a str, &'a str, Node<'t>)> {
    let (object, name) = member(call.child_by_field_name("function")?)?;
    Some((
        path(object, src)?,
        code(name, src),
        call.child_by_field_name("arguments")?,
    ))
}
pub(super) fn pair<'t>(n: Node<'t>, op: &str) -> Option<(Node<'t>, Node<'t>)> {
    if !matches!(n.kind(), "comparison_operator" | "binary_expression")
        || n.child_count() != 3
        || n.child(1)?.kind() != op
    {
        return None;
    }
    Some((n.child(0)?, n.child(2)?))
}
fn cpp_find(n: Node, src: &str, store: &str, item: &str) -> Option<()> {
    let (search, end) = pair(n, "==")?;
    if code(search.child_by_field_name("function")?, src) != "std::find" {
        return None;
    }
    let args = search.child_by_field_name("arguments")?;
    if args.named_child_count() != 3 || path(args.named_child(2)?, src)? != item {
        return None;
    }
    let iter = |n| {
        let (obj, m, args) = method(n, src)?;
        (obj == store && args.named_child_count() == 0).then_some(m)
    };
    let last = iter(end)?;
    (iter(args.named_child(1)?)? == last
        && matches!(
            (iter(args.named_child(0)?)?, last),
            ("begin", "end") | ("cbegin", "cend")
        ))
    .then_some(())
}
// Only admit an append as the sole action on a miss. A reset after
// insertion or a different continuation invalidates a growing sequence.
fn single(n: Node) -> Option<Node> {
    match n.kind() {
        "block" | "compound_statement" | "statement_block" => peel(only(n)?),
        _ => peel(n),
    }
}
fn membership<'a>(
    body: Node,
    guard: Node,
    item: &str,
    src: &'a str,
) -> Option<(&'a str, LoopWork)> {
    if guard.child_by_field_name("alternative").is_some() {
        return None;
    }
    let cond = peel(guard.child_by_field_name("condition")?)?;
    let action = single(guard.child_by_field_name("consequence")?)?;
    let skip = matches!(action.kind(), "continue_statement" | "continue_expression");
    let push = if skip {
        if action.named_child_count() != 0 {
            return None;
        }
        let mut cursor = body.walk();
        let mut statements = body.named_children(&mut cursor).filter(|c| !c.is_extra());
        statements.next()?;
        let append = peel(statements.next()?)?;
        if statements.next().is_some() {
            return None;
        }
        append
    } else {
        single(body)?;
        action
    };
    let (store, verb, args) = method(push, src)?;
    if path(only(args)?, src)? != item || root(store) == item {
        return None;
    }
    match verb {
        "append" => {
            let (probe, seq) = pair(cond, if skip { "in" } else { "not in" })?;
            if path(probe, src)? != item || path(seq, src)? != store {
                return None;
            }
        }
        "push" | "Add" => {
            let call = if skip {
                cond
            } else if matches!(cond.kind(), "unary_expression" | "prefix_unary_expression")
                && cond.child(0)?.kind() == "!"
            {
                peel(only(cond)?)?
            } else {
                return None;
            };
            let (seq, name, args) = method(call, src)?;
            let expected = match (verb, call.child_by_field_name("function")?.kind()) {
                ("push", "field_expression") => "contains",
                ("push", "member_expression") => "includes",
                ("Add", "member_access_expression") => "Contains",
                _ => return None,
            };
            if seq != store || name != expected || path(borrowed(only(args)?)?, src)? != item {
                return None;
            }
        }
        "push_back" if !skip => cpp_find(cond, src, store, item)?,
        _ => return None,
    }
    Some((
        store,
        LoopWork::Membership {
            test: start_line(cond),
            append: start_line(push),
        },
    ))
}
pub(super) fn root(expr: &str) -> &str {
    expr.split('.').next().unwrap_or_default()
}
fn join<'a>(inner: Node, item: &str, src: &'a str) -> Option<(&'a str, LoopWork)> {
    let (other, seq) = iteration(inner, src)?;
    if other == item || root(seq) == item || root(seq) == other {
        return None;
    }
    let guard = first(inner.child_by_field_name("body")?)?;
    if !matches!(guard.kind(), "if_expression" | "if_statement") {
        return None;
    }
    let test = peel(guard.child_by_field_name("condition")?)?;
    let (a, b) = pair(test, "==").or_else(|| pair(test, "==="))?;
    let (mut left, mut right) = (path(a, src)?, path(b, src)?);
    if root(left) == other {
        std::mem::swap(&mut left, &mut right)
    }
    if root(left) != item || root(right) != other {
        return None;
    }
    Some((
        seq,
        LoopWork::Join {
            inner: start_line(inner),
            comparison: start_line(test),
            left: left.into(),
            right: right.into(),
        },
    ))
}
pub(super) fn observe(n: Node, src: &str) -> Option<Growth> {
    let (item, input) = iteration(n, src)?;
    let statement = first(n.child_by_field_name("body")?)?;
    let (collection, work) = match statement.kind() {
        "if_expression" | "if_statement" => {
            membership(n.child_by_field_name("body")?, statement, item, src)?
        }
        _ => join(statement, item, src)?,
    };
    if input == collection || root(input) == item {
        return None;
    }
    Some(Growth {
        outer: start_line(n),
        input: input.into(),
        collection: collection.into(),
        work,
    })
}

pub(super) fn cpp_name(node: Node, src: &str) -> Option<(String, Option<String>)> {
    let mut decl = node.child_by_field_name("declarator")?;
    for _ in 0..5 {
        if decl.kind() == "function_declarator" {
            break;
        }
        decl = decl.child_by_field_name("declarator").or_else(|| {
            (decl.kind() == "reference_declarator")
                .then(|| decl.named_child(0))
                .flatten()
        })?;
    }
    if decl.kind() != "function_declarator" {
        return None;
    }
    let mut name = decl.child_by_field_name("declarator")?;
    let owner = if name.kind() == "qualified_identifier" {
        let owner = name.child_by_field_name("scope");
        name = name.child_by_field_name("name")?;
        owner
    } else {
        node.parent()
            .and_then(|n| n.parent())
            .filter(|p| {
                matches!(
                    p.kind(),
                    "class_specifier" | "struct_specifier" | "namespace_definition"
                )
            })
            .and_then(|p| p.child_by_field_name("name"))
    };
    if !matches!(name.kind(), "identifier" | "field_identifier") || name.byte_range().len() > 96 {
        return None;
    }
    Some((
        code(name, src).into(),
        owner
            .filter(|n| n.byte_range().len() <= 96)
            .map(|n| code(n, src).to_owned()),
    ))
}

/// The C++ pass has no global call edges and never changes the
/// general text index. Keep even empty definitions for ambiguity checks.
pub fn focused_cpp(path: &str, src: &str) -> Vec<Function> {
    unit(path, src, &mut None, &mut None, None)
}

pub(super) fn unit(
    path: &str,
    src: &str,
    details: &mut Option<Box<crate::facts::TranslationUnit>>,
    members: &mut Option<Box<crate::facts::MemberFile>>,
    graph: Option<&mut Option<Box<crate::facts::CppFile>>>,
) -> Vec<Function> {
    if !super::cpp(path) || src.len() > MAX_SOURCE_BYTES {
        return vec![];
    }
    let Some(tree) = super::native::parse(src) else {
        return vec![];
    };
    let root = tree.root_node();
    if let Some(graph) = graph {
        *graph = Some(Box::new(super::cpp_index::extract(
            root,
            src,
            lang::is_test_path(path),
        )));
    }
    if lang::is_test_path(path) {
        return vec![];
    }
    *members = super::handoffs::surface(root, src).map(Box::new);
    let guards = super::cleanup::observe(root, src);
    if !guards.is_empty() {
        members.get_or_insert_with(Default::default).rollbacks = guards;
    }
    // Recovery inside an unrelated method must not erase every intact
    // function. Recovery outside a definition can affect ownership.
    if root.has_error() && !super::native::clear(root, src, true) {
        return vec![];
    }
    let mut out = Vec::new();
    let mut c = root.walk();
    let mut active = None;
    let mut alternatives = super::alternatives::Catalog::default();
    let mut links = Vec::new();
    for _ in 0..MAX_NODES {
        let node = c.node();
        let mut descend = true;
        match node.kind() {
            "function_definition" => {
                if out.len() >= MAX_FUNCTIONS {
                    return vec![];
                }
                if !node.has_error() && node.child_by_field_name("body").is_none() {
                    // A defaulted or deleted declaration has no code to audit.
                    descend = false;
                } else if let Some((name, owner)) = cpp_name(node, src) {
                    let plan = super::pipeline::collect(node, src);
                    let intact = plan.is_some();
                    links.push(plan);
                    if intact {
                        active = Some(node.id())
                    } else {
                        descend = false
                    }
                    alternatives.add(node, src);
                    out.push(Function {
                        cpp_branches: if intact {
                            None
                        } else {
                            super::native::branches(node, src, &name)
                        },
                        member_flow: if intact && owner.is_some() {
                            super::handoffs::flow(node, src).map(Box::new)
                        } else {
                            None
                        },
                        name,
                        owner,
                        work: intact
                            .then(|| super::work::output(node, src))
                            .flatten()
                            .into_iter()
                            .collect(),
                        start: start_line(node),
                        end: super::line(node.end_position()),
                        ..Default::default()
                    });
                } else {
                    descend = false
                }
            }
            "lambda_expression" | "class_specifier" | "struct_specifier" if active.is_some() => {
                descend = false
            }
            "for_range_loop" | "for_statement" | "while_statement" if active.is_some() => {
                if let Some(f) = out.last_mut()
                    && let Some(work) = super::work::loop_body(node, src)
                {
                    if f.work.len() >= super::MAX_SITES_PER_FN {
                        return vec![];
                    }
                    f.work.push(work);
                }
                if let Some(f) = out.last_mut()
                    && let Some(fact) = observe(node, src)
                {
                    if f.growth.len() >= super::MAX_SITES_PER_FN {
                        return vec![];
                    }
                    f.growth.push(fact);
                }
            }
            _ => {}
        }
        if descend && c.goto_first_child() {
            continue;
        }
        loop {
            if Some(c.node().id()) == active {
                active = None
            }
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                if links.iter().all(Option::is_some) {
                    alternatives.finish(&mut out, root, src);
                }
                super::pipeline::connect(&mut out, links);
                if !root.has_error() && (src.contains('#') || super::headers::header(path)) {
                    *details = super::headers::observe(root, src).map(Box::new);
                }
                return out;
            }
        }
    }
    vec![]
}

pub(super) fn pass(node: Node, src: &str) -> Option<crate::facts::LoopPass> {
    let (item, input) = iteration(node, src)?;
    let call = single(node.child_by_field_name("body")?)?;
    let name = call.child_by_field_name("function")?;
    if name.kind() != "identifier" || root(input) == item {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    if args.named_child_count() != 2 {
        return None;
    }
    let paths = [
        path(borrowed(args.named_child(0)?)?, src)?,
        path(borrowed(args.named_child(1)?)?, src)?,
    ];
    let item_slot = paths.iter().position(|s| *s == item)?;
    let collection = paths[1 - item_slot];
    if root(collection) == item || collection == input {
        return None;
    }
    Some(crate::facts::LoopPass {
        outer: start_line(node),
        line: start_line(call),
        callee: path(name, src)?.into(),
        input: input.into(),
        collection: collection.into(),
        item_slot,
    })
}

pub(super) fn step(node: Node, src: &str) -> Option<crate::facts::Step> {
    let params = node.child_by_field_name("parameters")?;
    if params.named_child_count() != 2 {
        return None;
    }
    let stmt = first(node.child_by_field_name("body")?)?;
    let param = |i| {
        let p = params.named_child(i)?;
        let n = match p.kind() {
            "identifier" => p,
            "parameter" | "required_parameter" => p.child_by_field_name("pattern")?,
            "typed_parameter" => p.named_child(0)?,
            _ => return None,
        };
        (n.kind() == "identifier").then_some(())?;
        path(n, src)
    };
    let names = [param(0)?, param(1)?];
    if names[0] == names[1] {
        return None;
    }
    (0..2).find_map(|item_slot| {
        let (seq, work) = match stmt.kind() {
            "if_expression" | "if_statement" => membership(
                node.child_by_field_name("body")?,
                stmt,
                names[item_slot],
                src,
            )?,
            _ => join(stmt, names[item_slot], src)?,
        };
        (seq == names[1 - item_slot]).then_some(crate::facts::Step { item_slot, work })
    })
}
