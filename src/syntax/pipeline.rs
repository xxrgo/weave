//! File-local C++ calls and collection transformations. A recovered
//! function contributes its name to ambiguity checks but no usable edges.
use super::{
    MAX_NODES, Node,
    growth::{code, iteration, method, only, pair, path},
    start_line,
    work::{callee, field, iterator_pair, ordered},
};
use crate::facts::{Function, Order, Pipeline, Projection};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn isolated(root: Node) -> bool {
    let mut c = root.walk();
    for _ in 0..MAX_NODES {
        let n = c.node();
        if n.is_error() || n.is_missing() {
            return false;
        }
        if n.has_error() && n.kind() != "function_definition" && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return true;
            }
        }
    }
    false
}

#[derive(Default)]
pub(super) struct Plan {
    arity: Option<usize>,
    calls: Vec<(String, usize, u32)>,
    locals: BTreeSet<String>,
    reset: Vec<(String, u32)>,
    pipe: Pipeline,
}

fn skip(n: Node) -> bool {
    matches!(
        n.kind(),
        "lambda_expression"
            | "class_specifier"
            | "struct_specifier"
            | "function_definition"
            | "comment"
            | "string_literal"
            | "preproc_def"
            | "preproc_function_def"
    )
}
fn param_list(node: Node) -> Option<Node> {
    let mut d = field(node, "declarator")?;
    for _ in 0..6 {
        if let Some(params) = field(d, "parameters") {
            return Some(params);
        }
        d = field(d, "declarator")?;
    }
    None
}
fn binding<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    let mut d = field(n, "declarator")?;
    for _ in 0..6 {
        if d.kind() == "identifier" {
            return path(d, src);
        }
        d = field(d, "declarator").or_else(|| only(d))?;
    }
    None
}
fn block(mut n: Node) -> Option<usize> {
    for _ in 0..16 {
        n = n.parent()?;
        if n.kind() == "compound_statement" {
            return Some(n.id());
        }
    }
    None
}

// Only accept a complete zero-based walk over a named sequence. C++
// integral conversions on the size do not identify a different receiver.
fn indexed<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    let init = field(n, "initializer")?;
    let decl = field(init, "declarator")?;
    if code(field(decl, "value")?, src) != "0" {
        return None;
    }
    let index = binding(init, src)?;
    let (left, mut size) = pair(field(n, "condition")?, "<")?;
    if path(left, src)? != index {
        return None;
    }
    let step = field(n, "update")?;
    if step.kind() != "update_expression"
        || path(field(step, "argument")?, src)? != index
        || !code(step, src).contains("++")
    {
        return None;
    }
    if let Some(f) = callee(size)
        && f.kind() == "primitive_type"
    {
        size = only(field(size, "arguments")?)?;
    }
    let (seq, name, args) = method(size, src)?;
    (name == "size" && args.named_child_count() == 0).then_some((index, seq))
}

struct Transfer {
    scope: usize,
    input: String,
    output: String,
    read: u32,
    append: u32,
}

fn transfer(n: Node, src: &str) -> Option<Transfer> {
    let (item, input) = iteration(n, src).or_else(|| indexed(n, src))?;
    let range = n.kind() == "for_range_loop";
    let mut aliases = BTreeMap::<&str, u32>::new();
    let body = field(n, "body")?;
    if range {
        aliases.insert(item, start_line(n));
    }
    let mut c = body.walk();
    for _ in 0..384 {
        let node = c.node();
        if node.kind() == "init_declarator" {
            if let (Some(id), Some(rhs)) = (binding(node, src), field(node, "value")) {
                if let Some(line) = from_item(rhs, src, &aliases, item, input, range) {
                    aliases.insert(id, line);
                } else {
                    aliases.remove(id);
                }
            }
        } else if node.kind() == "assignment_expression" || node.kind() == "update_expression" {
            if let Some(name) = field(node, "left")
                .or_else(|| field(node, "argument"))
                .and_then(|x| path(x, src))
            {
                if name == item || name == input {
                    return None;
                }
                aliases.remove(name);
            }
        } else if node.kind() == "call_expression"
            && let Some((output, verb, args)) = method(node, src)
            && matches!(verb, "push_back" | "emplace_back")
            && input != output
            && let Some(read) = from_item(args, src, &aliases, item, input, range)
        {
            return Some(Transfer {
                scope: block(n)?,
                input: input.into(),
                output: output.into(),
                read,
                append: start_line(node),
            });
        }
        if !skip(node)
            && !matches!(
                node.kind(),
                "for_statement" | "for_range_loop" | "while_statement"
            )
            && c.goto_first_child()
        {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return None;
            }
        }
    }
    None
}

fn from_item(
    n: Node,
    src: &str,
    names: &BTreeMap<&str, u32>,
    index: &str,
    input: &str,
    range: bool,
) -> Option<u32> {
    let mut c = n.walk();
    for _ in 0..96 {
        let x = c.node();
        if x.kind() == "identifier"
            && let Some(line) = names.get(code(x, src))
        {
            return Some(*line);
        }
        if !range
            && x.kind() == "subscript_expression"
            && path(field(x, "argument")?, src) == Some(input)
            && path(only(field(x, "indices")?)?, src) == Some(index)
        {
            return Some(start_line(x));
        }
        if !skip(x) && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return None;
            }
        }
    }
    None
}

// A common collection name is not enough: sorting by score and later
// sorting by id is usually intentional. Compare a visible primary key;
// leave custom comparators and compound projections to the agent.
fn primary_key(f: Node, args: Node, src: &str) -> Option<String> {
    let base = match code(f, src) {
        "std::sort" | "std::stable_sort" | "std::is_sorted" => 2,
        "std::ranges::sort" | "std::ranges::stable_sort" => 1,
        _ => return None,
    };
    if args.named_child_count() == base {
        return Some("default".into());
    }
    if args.named_child_count() != base + 1 {
        return None;
    }
    let fun = args.named_child(base as u32)?;
    if fun.kind() != "lambda_expression" {
        return None;
    }
    let params = param_list(fun)?;
    if params.named_child_count() != 2 {
        return None;
    }
    let a = binding(params.named_child(0)?, src)?;
    let b = binding(params.named_child(1)?, src)?;
    let mut c = field(fun, "body")?.walk();
    for _ in 0..120 {
        let n = c.node();
        if n.kind() == "binary_expression"
            && n.child_count() == 3
            && matches!(n.child(1)?.kind(), "<" | ">")
        {
            let left = path(n.child(0)?, src)?.strip_prefix(a)?.strip_prefix('.')?;
            let right = path(n.child(2)?, src)?.strip_prefix(b)?.strip_prefix('.')?;
            if left != right {
                return None;
            }
            return Some(format!("{}{}", n.child(1)?.kind(), left));
        }
        if !skip(n) && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return None;
            }
        }
    }
    None
}

pub(super) fn collect(node: Node, src: &str) -> Option<Plan> {
    if node.has_error() {
        return None;
    }
    let mut plan = Plan::default();
    if let Some(params) = param_list(node) {
        if params.named_child_count() > 64 {
            return None;
        }
        plan.arity = Some(params.named_child_count());
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            if let Some(name) = binding(p, src) {
                plan.locals.insert(name.into());
            }
        }
    }
    let mut c = field(node, "body")?.walk();
    let mut transfers = Vec::new();
    for _ in 0..65000 {
        let n = c.node();
        if n.kind() == "declaration"
            && let Some(name) = binding(n, src)
        {
            plan.locals.insert(name.into());
        }
        if matches!(n.kind(), "for_statement" | "for_range_loop")
            && let Some(t) = transfer(n, src)
        {
            transfers.push(t);
        }
        if let Some(f) = callee(n)
            && let Some(args) = field(n, "arguments")
        {
            let line = start_line(n);
            if f.kind() == "identifier"
                && let Some(name) = path(f, src)
            {
                plan.calls
                    .push((name.into(), args.named_child_count(), line));
            }
            if let Some((seq, "clear" | "assign" | "swap" | "resize" | "erase", _)) = method(n, src)
            {
                plan.reset.push((seq.into(), line));
            }
            let checked = code(f, src) == "std::is_sorted";
            let target = if checked {
                iterator_pair(args, src)
            } else {
                ordered(n, src)
            };
            if let Some(seq) = target {
                plan.pipe.orders.push(Order {
                    key: primary_key(f, args, src),
                    sequence: seq.into(),
                    line,
                    check_only: checked,
                    shared: false,
                });
                if !checked && let Some(scope) = block(n) {
                    for t in transfers
                        .iter()
                        .filter(|t| t.scope == scope && t.output == seq && t.append <= line)
                    {
                        if plan
                            .reset
                            .iter()
                            .any(|(v, l)| v == seq && *l >= t.append && *l <= line)
                        {
                            continue;
                        }
                        plan.pipe.projections.push(Projection {
                            shared: false,
                            input: t.input.clone(),
                            output: seq.into(),
                            read: t.read,
                            append: t.append,
                            order: line,
                        });
                    }
                }
            }
        }
        if n.kind() == "assignment_expression"
            && let Some(lhs) = field(n, "left").and_then(|v| path(v, src))
        {
            plan.reset.push((lhs.into(), start_line(n)));
        }
        if plan.calls.len() > 512
            || plan.locals.len() > 512
            || transfers.len() > 128
            || plan.pipe.orders.len() > 64
            || plan.reset.len() > 128
            || plan.pipe.projections.len() > 128
        {
            return None;
        }
        if !skip(n) && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                for order in &mut plan.pipe.orders {
                    order.shared = !plan.locals.contains(&order.sequence);
                }
                return Some(plan);
            }
        }
    }
    None
}

pub(super) fn connect(functions: &mut [Function], mut plans: Vec<Option<Plan>>) {
    let mut names = BTreeMap::new();
    let mut members = BTreeSet::new();
    for (index, f) in functions.iter().enumerate() {
        if f.owner.is_some() {
            members.insert(f.name.clone());
        }
        names
            .entry((f.owner.clone(), f.name.clone()))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(index));
    }
    let arities: Vec<_> = plans
        .iter()
        .map(|p| p.as_ref().and_then(|p| p.arity))
        .collect();
    for (idx, f) in functions.iter_mut().enumerate() {
        let Some(mut p) = plans[idx].take() else {
            continue;
        };
        p.pipe.ambiguous_anchor = names[&(f.owner.clone(), f.name.clone())].is_none()
            || f.owner.is_none() && members.contains(&f.name);
        for (name, count, line) in p.calls {
            if p.locals.contains(&name) {
                continue;
            }
            let Some(next) = names.get(&(f.owner.clone(), name.clone())) else {
                if f.owner.is_none() {
                    p.pipe.external.push((name, count, line))
                }
                continue;
            };
            let Some(next) = next else { continue };
            if *next != idx && arities[*next] == Some(count) {
                p.pipe.calls.push((line, *next));
            }
        }
        for item in &mut p.pipe.projections {
            item.shared = !p.locals.contains(&item.input)
                && !p
                    .reset
                    .iter()
                    .any(|(s, line)| s == &item.input && *line <= item.read);
        }
        f.pipeline = Some(Box::new(p.pipe));
    }
}
