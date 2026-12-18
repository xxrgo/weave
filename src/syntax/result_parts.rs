//! Follow an unpacking by position, through adjacent statements only.
//! Keep parameter identities and the class offset local to this parse.
mod js;
mod positional;
use super::{
    Lang, MAX_ARGS, Node,
    growth::{code, member, method, only, pair, peel},
    named_args,
    setup::{member_call, statements},
    start_line,
    work::field,
};
use crate::facts::{Function, RELATION_BUDGET, Relation, ResultParts, Syntax, Unpack};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Input {
    Parameter(usize),
    Literal(String),
}

enum Use {
    Return(usize, u32),
    Store(Vec<(String, u32)>),
}

struct Path {
    scope: usize,
    method: String,
    unpack: Unpack,
    guard: Guard,
    width: usize,
    inputs: Vec<Input>,
    end: Use,
}

#[derive(Default, Eq, Ord, PartialEq, PartialOrd)]
enum Guard {
    #[default]
    Direct,
    Present,
    Variant(String),
}

#[derive(Default)]
pub(super) struct Catalog {
    methods: Vec<Method>,
    paths: Vec<Path>,
}

struct Method {
    scope: usize,
    function: usize,
    product: Option<Product>,
}

struct Product {
    width: usize,
    span: (u32, u32),
}

// An explicit final product provides a third entry point and can also
// contradict an unpack. Never infer its width from a spread or a call.
fn product(rows: &[Node]) -> Option<Product> {
    let ret = *rows.last()?;
    let span = (start_line(ret), super::line(ret.end_position()));
    // A stub or unconditional failure cannot supply even one slot.
    if rows.len() == 1
        && (matches!(ret.kind(), "pass_statement" | "raise_statement")
            || ret.kind() == "return_statement" && ret.named_child_count() == 0
            || ret.kind() == "expression_statement" && only(ret)?.kind() == "ellipsis")
    {
        return Some(Product { width: 0, span });
    }
    if ret.kind() != "return_statement" {
        return None;
    }
    let value = peel(only(ret)?)?;
    let width = match value.kind() {
        // Sparse literals have positions that named children alone omit.
        "array" => positional::slots(value)
            .filter(|items| items.iter().all(|n| n.kind() != "spread_element"))
            .map_or(0, |items| items.len()),
        "tuple" | "expression_list" | "list" if value.named_child_count() <= MAX_ARGS => {
            let mut width = 0;
            for item in named_args(value) {
                if item.kind() == "list_splat" {
                    return None;
                }
                width += 1;
            }
            width
        }
        "none" | "true" | "false" | "integer" | "float" if rows.len() == 1 => 0,
        _ => return None,
    };
    Some(Product { width, span })
}

fn name<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    (n.kind() == "identifier" && n.byte_range().len() <= 72).then(|| code(n, src))
}

fn assignment(n: Node) -> Option<(Node, Node)> {
    let a = peel(n)?;
    if !matches!(a.kind(), "assignment" | "assignment_expression") || field(a, "type").is_some() {
        return None;
    }
    Some((field(a, "left")?, peel(field(a, "right")?)?))
}

// Require a declaration in Rust and JS. An assignment to an existing
// binding may change outer state instead of introducing a local.
fn binding(n: Node) -> Option<(Node, Node)> {
    match n.kind() {
        "lexical_declaration" => {
            let decl = only(n)?;
            Some((field(decl, "name")?, peel(field(decl, "value")?)?))
        }
        "let_declaration" if field(n, "alternative").is_none() => {
            Some((field(n, "pattern")?, peel(field(n, "value")?)?))
        }
        _ if peel(n)?.kind() == "assignment" => assignment(n),
        _ => None,
    }
}

// Follow the non-None arm of the actual binding. A truthiness check, an
// elif or trailing work after a branch can select a different result.
fn success<'t>(
    guard: Node<'t>,
    rest: &[Node<'t>],
    local: &str,
    src: &str,
    js: bool,
) -> Option<Vec<Node<'t>>> {
    let test = peel(field(guard, "condition")?)?;
    let (missing, present, empty) = if js {
        ("===", "!==", "null")
    } else {
        ("is", "is not", "none")
    };
    let (positive, (a, b)) = if let Some(sides) = pair(test, present) {
        (true, sides)
    } else {
        (false, pair(test, missing)?)
    };
    if ![(a, b), (b, a)]
        .iter()
        .any(|&(id, null)| name(id, src) == Some(local) && null.kind() == empty)
    {
        return None;
    }
    let then = field(guard, "consequence")?;
    let otherwise = match field(guard, "alternative") {
        Some(alt) if alt.kind() == "else_clause" && rest.is_empty() => Some(only(alt)?),
        Some(_) => return None,
        None => None,
    };
    let exits = |block: Node| {
        block.kind() == "return_statement"
            || only(block).is_some_and(|stmt| stmt.kind() == "return_statement")
    };
    if positive {
        if !rest.is_empty() || !otherwise.is_none_or(exits) {
            return None;
        }
        statements(then)
    } else if exits(then) {
        match otherwise {
            Some(block) => statements(block),
            None => Some(rest.to_vec()),
        }
    } else {
        None
    }
}

fn pattern(n: Node) -> Option<Vec<Node>> {
    // Leave room for the producer, both calls and the return in the proof.
    (matches!(
        n.kind(),
        "pattern_list" | "tuple_pattern" | "list_pattern" | "array_pattern"
    ) && (2..=4).contains(&n.named_child_count()))
    .then_some(())?;
    positional::slots(n)
}

fn store(n: Node, src: &str, receiver: &str) -> Option<(String, u32)> {
    let (obj, key) = member(n)?;
    (code(obj, src) == receiver
        && matches!(
            key.kind(),
            "identifier" | "field_identifier" | "property_identifier"
        )
        && key.byte_range().len() <= 72)
        .then(|| (code(key, src).into(), start_line(key)))
}

fn usage(targets: &[Node], mut tail: &[Node], src: &str, receiver: &str) -> Option<Use> {
    let mut writes = Vec::new();
    if targets.first()?.kind() == "attribute" {
        for &target in targets {
            writes.push(store(target, src, receiver)?);
        }
    } else {
        let locals = targets
            .iter()
            .map(|&t| name(t, src))
            .collect::<Option<Vec<_>>>()?;
        if locals.contains(&"self") {
            return None;
        }
        let slot = |expr| {
            let id = name(expr, src)?;
            let pos = locals.iter().position(|&local| local == id)?;
            (!locals[pos + 1..].contains(&id)).then_some(pos)
        };
        if let [ret] = tail
            && let ret = peel(*ret)?
            && matches!(ret.kind(), "return_statement" | "return_expression")
        {
            return Some(Use::Return(slot(peel(only(ret)?)?)?, start_line(ret)));
        }
        let mut slots = vec![None; locals.len()];
        let (left, right) = assignment(*tail.first()?)?;
        if let Some(fields) = pattern(left) {
            if fields.len() != locals.len()
                || !matches!(right.kind(), "expression_list" | "tuple" | "list")
                || right.named_child_count() != fields.len()
            {
                return None;
            }
            for (lhs, rhs) in fields.into_iter().zip(named_args(right)) {
                slots[slot(rhs)?] = Some(store(lhs, src, receiver)?);
            }
            tail = &tail[1..];
        } else {
            let (assignments, rest) = tail.split_at_checked(locals.len())?;
            for &stmt in assignments {
                let (lhs, rhs) = assignment(stmt)?;
                slots[slot(rhs)?] = Some(store(lhs, src, receiver)?);
            }
            tail = rest;
        }
        writes = slots.into_iter().collect::<Option<_>>()?;
    }
    // Calls after the writes can notify observers. Never step over a call
    // between the unpacking and the stores, or accept a subsequent overwrite.
    if let Some((last, rest)) = tail.split_last()
        && last.kind() == "return_statement"
    {
        tail = rest;
    }
    if writes
        .iter()
        .enumerate()
        .any(|(i, (key, _))| writes[..i].iter().any(|w| w.0 == *key))
    {
        return None;
    }
    for &stmt in tail {
        let expr = peel(stmt)?;
        if matches!(expr.kind(), "call" | "call_expression") {
            continue;
        }
        let (key, _) = store(field(expr, "left")?, src, receiver)?;
        if expr.kind() != "augmented_assignment" || writes.iter().any(|w| w.0 == key) {
            return None;
        }
    }
    Some(Use::Store(writes))
}

fn trace(
    scope: usize,
    i: usize,
    f: &Function,
    block: &[Node],
    src: &str,
    lang: Lang,
) -> Option<Path> {
    let (first, mut rows) = block.split_first()?;
    let (mut left, call) = binding(*first)?;
    let (receiver, _, args) = method(call, src)?;
    let expected = if lang.is_js() { "this" } else { "self" };
    if receiver != expected || args.named_child_count() >= MAX_ARGS {
        return None;
    }
    let mut guard = Guard::Direct;
    let present;
    if let Some(local) = name(left, src) {
        if local == "self" {
            return None;
        }
        if lang == Lang::Rust
            && rows
                .first()
                .and_then(|n| peel(*n))
                .is_some_and(|n| n.kind() == "if_expression")
        {
            let (parts, arm, variant) = positional::variant(rows, local, src)?;
            left = parts;
            present = arm;
            rows = &present;
            guard = Guard::Variant(variant);
        } else {
            if let [branch, rest @ ..] = rows
                && branch.kind() == "if_statement"
            {
                present = success(*branch, rest, local, src, lang.is_js())?;
                guard = Guard::Present;
                rows = &present;
            }
            let (stmt, tail) = rows.split_first()?;
            let (pattern, value) = binding(*stmt)?;
            if name(value, src)? != local {
                return None;
            }
            left = pattern;
            rows = tail;
        }
    }
    let targets = pattern(left)?;
    if targets.len() < 2 {
        return None;
    }
    let end = usage(&targets, rows, src, receiver)?;
    let params = &f.signature.as_ref()?.parameters;
    let mut inputs = Vec::new();
    for arg in named_args(args) {
        let v = if arg.kind() == "keyword_argument" {
            field(arg, "value")?
        } else {
            arg
        };
        inputs.push(match v.kind() {
            "true" | "false" | "none" | "integer" | "boolean_literal" | "number"
            | "integer_literal" | "null"
                if v.byte_range().len() <= 32 =>
            {
                Input::Literal(code(v, src).into())
            }
            _ => {
                let id = name(v, src)?;
                Input::Parameter(params.iter().position(|p| p == id)?)
            }
        });
    }
    let site = member_call(call, src)?;
    Some(Path {
        scope,
        method: site.name,
        unpack: Unpack {
            function: i,
            line: site.line,
            column: site.column,
            end: super::line(left.end_position()).max(super::line(call.end_position())),
        },
        guard,
        width: targets.len(),
        inputs,
        end,
    })
}

// Require a complete argument list, including any defaulted parameters.
// Compare the forwarded caller slots in the producer's declaration order.
fn ordered(path: &mut Path, fs: &[Function], producer: usize) -> Option<Vec<Input>> {
    let call = fs[path.unpack.function]
        .calls
        .iter()
        .find(|c| c.line == path.unpack.line && c.name == path.method)?;
    let sig = fs[producer].signature.as_ref()?;
    if call.omitted(sig)? != 0 || call.args.len() != path.inputs.len() {
        return None;
    }
    let keys = call.keywords()?;
    let first = path.inputs.len().checked_sub(keys.len())?;
    if keys.is_empty() {
        return Some(std::mem::take(&mut path.inputs));
    }
    let mut ordered = (0..sig.parameters.len()).map(|_| None).collect::<Vec<_>>();
    for (i, input) in path.inputs.drain(..).enumerate() {
        let slot = if i < first {
            i
        } else {
            sig.parameters.iter().position(|p| *p == keys[i - first])?
        };
        ordered[slot] = Some(input);
    }
    ordered.into_iter().collect()
}

impl Catalog {
    pub(super) fn observe(
        &mut self,
        node: Node,
        src: &str,
        i: usize,
        f: &Function,
        lang: Lang,
        mut block: Option<&[Node]>,
    ) {
        let Some(parent) = node.parent() else { return };
        if node.child(0).is_some_and(|n| n.kind() == "async")
            || lang.is_js()
                && (0..node.child_count().min(10))
                    .filter_map(|i| node.child(i))
                    .take_while(|n| n.kind() != "formal_parameters")
                    .any(|n| matches!(n.kind(), "async" | "*" | "get" | "set" | "decorator"))
        {
            return;
        }
        if lang == Lang::Python
            && let Some([doc, rest @ ..]) = block
            && doc.kind() == "expression_statement"
            && only(*doc)
                .is_some_and(|s| s.kind() == "string" && code(s, src).starts_with(['\'', '"']))
        {
            block = Some(rest);
        }
        let scope = parent.start_byte();
        self.methods.push(Method {
            scope,
            function: i,
            product: block.and_then(product),
        });
        if let Some(rows) = block
            && let Some(path) = trace(scope, i, f, rows, src, lang)
        {
            self.paths.push(path);
        }
    }

    pub(super) fn finish(self, syntax: &mut Syntax, lang: Lang, root: Node, src: &str) {
        if self.paths.len() < 2 || syntax.incomplete || syntax.relations.len() >= RELATION_BUDGET {
            return;
        }
        let overrides = if lang.is_js() {
            let Some(writes) = js::overrides(root, src) else {
                return;
            };
            writes
        } else {
            BTreeSet::new()
        };
        let fs = &syntax.functions;
        let mut classes = BTreeMap::new();
        for head in &syntax.class_heads {
            classes
                .entry(&head.name)
                .and_modify(|v| *v = false)
                .or_insert(true);
        }
        let mut methods = BTreeMap::new();
        for (index, method) in self.methods.iter().enumerate() {
            let f = &fs[method.function];
            if let Some(owner) = f.owner.as_deref()
                && (overrides.contains(&(owner, "*"))
                    || overrides.contains(&(owner, f.name.as_str())))
            {
                continue;
            }
            if lang == Lang::Python
                && f.owner.as_ref().and_then(|name| classes.get(name)) != Some(&true)
            {
                continue;
            }
            methods
                .entry((method.scope, f.name.as_str()))
                .and_modify(|v| *v = None)
                .or_insert(Some(index));
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for mut path in self.paths {
            let caller = &fs[path.unpack.function];
            if !matches!(
                methods.get(&(path.scope, caller.name.as_str())),
                Some(Some(_))
            ) {
                continue;
            }
            let Some(&Some(index)) = methods.get(&(path.scope, path.method.as_str())) else {
                continue;
            };
            if lang == Lang::Python && methods.contains_key(&(path.scope, "__getattribute__")) {
                continue;
            }
            let Some(inputs) = ordered(&mut path, fs, self.methods[index].function) else {
                continue;
            };
            groups
                .entry((index, inputs, path.width, std::mem::take(&mut path.guard)))
                .or_default()
                .push(path);
        }
        // One writer can have several independent readers. Do not expand
        // ambiguous groups into a cross product.
        for ((index, _, width, _), group) in groups {
            let method = &self.methods[index];
            let value = method.product.as_ref();
            if value.is_some_and(|v| v.width != width) {
                continue;
            }
            let mut writers = group.iter().filter_map(|p| match &p.end {
                Use::Store(v) => Some((&p.unpack, v)),
                _ => None,
            });
            let Some((writer, writes)) = writers.next() else {
                continue;
            };
            if writers.next().is_some() {
                continue;
            }
            for path in &group {
                let Use::Return(slot, returned) = path.end else {
                    continue;
                };
                // Earlier relations retain their place. Entries beyond the
                // query budget cannot be displayed, even on a selected file.
                if syntax.relations.len() >= RELATION_BUDGET {
                    return;
                }
                syntax
                    .relations
                    .push(Relation::ResultParts(Box::new(ResultParts {
                        producer: method.function,
                        value: value.map(|v| v.span),
                        reader: path.unpack,
                        writer: *writer,
                        slot,
                        returned,
                        writes: writes.clone(),
                    })));
            }
        }
    }
}
