//! Build a per-file index of implementation contrasts during extraction.
//! Hashes are short-lived. Persist only contrasts with two concrete sites.
use super::{
    Node,
    growth::{code, iteration, only, path},
    start_line,
    work::field,
};
use crate::facts::{Alternative, Contrast, Function};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Catalog {
    shapes: Vec<Shape>,
    each: BTreeMap<(usize, u32), String>,
    choices: super::choices::Catalog,
    prepared: super::prepared::Catalog,
}
#[derive(Default)]
struct Shape {
    body: Option<[u8; 32]>,
    contract: Option<[u8; 32]>,
    rust: Option<std::ops::Range<usize>>,
    input: Option<String>,
    parameters: Vec<String>,
}
fn parameter(p: Node) -> Option<Node> {
    match p.kind() {
        "identifier" => Some(p),
        "parameter" | "required_parameter" => field(p, "pattern"),
        "typed_parameter" => p.named_child(0),
        _ => None,
    }
}
fn shape(n: Node, src: &str) -> Option<Shape> {
    let body = field(n, "body")?;
    let params = field(n, "parameters").or_else(|| field(field(n, "declarator")?, "parameters"))?;
    if params.byte_range().len() > 1024 || body.byte_range().len() > 65536 {
        return None;
    }
    if params.named_child_count() == 1 {
        return Some(Shape {
            input: Some(path(parameter(only(params)?)?, src)?.into()),
            ..Default::default()
        });
    }
    if !(2..=8).contains(&params.named_child_count()) || body.byte_range().len() < 40 {
        return None;
    }
    let ret = field(n, "return_type").or_else(|| field(n, "type"))?;
    if ret.byte_range().len() > 256 {
        return None;
    }
    let mut hash = blake3::Hasher::new();
    hash.update(code(ret, src).as_bytes());
    hash.update(&[0]);
    let mut key = hash.clone();
    key.update(code(params, src).as_bytes());
    hash.update(code(body, src).as_bytes());
    Some(Shape {
        body: Some(*hash.finalize().as_bytes()),
        contract: Some(*key.finalize().as_bytes()),
        rust: (n.kind() == "function_item").then(|| n.byte_range()),
        input: None,
        parameters: (0..params.named_child_count() as u32)
            .filter_map(|i| path(parameter(params.named_child(i)?)?, src).map(str::to_owned))
            .collect(),
    })
}

// Expensive comparisons are only needed for a pair of identical bodies.
// Compare types at the same named input, not indentation, a trailing comma
// or the ignored extra arguments of a trait adapter.
fn storage(left: &Shape, right: &Shape, root: Node, src: &str) -> Option<bool> {
    let (Some(a), Some(b)) = (&left.rust, &right.rust) else {
        return Some(left.contract != right.contract);
    };
    let first = root.named_descendant_for_byte_range(a.start, a.end)?;
    let second = root.named_descendant_for_byte_range(b.start, b.end)?;
    let p = field(first, "parameters")?;
    let q = field(second, "parameters")?;
    let mut pc = p.walk();
    let mut qc = q.walk();
    let ps = p.named_children(&mut pc).filter(|n| !n.is_extra());
    let mut qs = q.named_children(&mut qc).filter(|n| !n.is_extra());
    let mut changed = Vec::new();
    for x in ps {
        let y = qs.next()?;
        if x.kind() == "self_parameter" && y.kind() == "self_parameter" {
            continue;
        }
        let name = path(parameter(x)?, src)?;
        if name != path(parameter(y)?, src)? {
            return None;
        }
        let a = code(field(x, "type")?, src);
        let b = code(field(y, "type")?, src);
        if !a
            .split_whitespace()
            .flat_map(str::chars)
            .eq(b.split_whitespace().flat_map(str::chars))
        {
            changed.push(name);
        }
    }
    if changed.is_empty() || qs.next().is_some() {
        return None;
    }
    let mut cursor = field(first, "body")?.walk();
    for _ in 0..1024 {
        let n = cursor.node();
        if n.kind() == "identifier" && changed.contains(&code(n, src)) {
            return Some(true);
        }
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return None;
                }
            }
        }
    }
    None
}
impl Catalog {
    pub(super) fn add(&mut self, node: Node, src: &str) {
        self.prepared.observe(self.shapes.len(), node, src);
        self.choices.observe(self.shapes.len(), node, src);
        self.shapes.push(shape(node, src).unwrap_or_default())
    }
    pub(super) fn loop_site(&mut self, i: usize, node: Node, src: &str) {
        if let Some((item, input)) =
            iteration(node, src).or_else(|| super::choices::distinct_items(node, src))
            && self.shapes[i].input.as_deref() == Some(input)
        {
            self.each
                .entry((i, start_line(node)))
                .and_modify(String::clear)
                .or_insert_with(|| item.into());
        }
    }
    pub(super) fn finish(self, functions: &mut [Function], root: Node, src: &str) {
        let mut groups: BTreeMap<Key, Vec<(usize, u32)>> = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for (i, f) in functions.iter().enumerate() {
            *counts.entry(f.name.clone()).or_insert(0usize) += 1;
            if f.is_test || f.calls.len() > 64 || f.name.starts_with("test_") {
                continue;
            }
            let Some(shape) = self.shapes.get(i) else {
                continue;
            };
            if let Some(hash) = shape.body {
                groups
                    .entry(Key::Body(hash))
                    .or_default()
                    .push((i, f.start));
            }
            if let Some(hash) = shape.contract {
                groups
                    .entry(Key::Interface(hash))
                    .or_default()
                    .push((i, f.start));
            }
            let Some(param) = shape.input.as_deref() else {
                continue;
            };
            for call in &f.calls {
                let Some(receiver) = call.receiver.as_ref() else {
                    continue;
                };
                if call.deferred
                    || call.args.len() != 1
                    || receiver.len() > 72
                    || !receiver.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
                    || f.writes.iter().any(|(_, v)| v == receiver)
                    || receiver == param
                {
                    continue;
                }
                let expected = match call.loop_line {
                    Some(line) => self.each.get(&(i, line)).map(String::as_str),
                    None => Some(param),
                };
                if expected != Some(call.args[0].as_str()) || call.args[0].is_empty() {
                    continue;
                }
                groups
                    .entry(Key::Access(receiver.clone(), call.name.clone()))
                    .or_default()
                    .push((i, call.line));
            }
        }
        self.prepared.connect(functions);
        self.choices.connect(functions, &counts);
        for (key, items) in groups {
            let [(a, at), (b, bt)] = items.as_slice() else {
                continue;
            };
            let (first, other) = (&functions[*a], &functions[*b]);
            if a == b
                || first.owner != other.owner
                || first.name == other.name
                || counts[&first.name] != 1
                || counts[&other.name] != 1
                || first.alternative.is_some()
                || other.alternative.is_some()
            {
                continue;
            }
            let (kind, left, right) = match key {
                Key::Body(_)
                    if storage(&self.shapes[*a], &self.shapes[*b], root, src) == Some(true) =>
                {
                    (Contrast::Storage, *at, *bt)
                }
                Key::Interface(_)
                    if self.shapes[*a].body != self.shapes[*b].body
                        && !first.loops.is_empty()
                        && !other.loops.is_empty() =>
                {
                    let Some((x, y)) = common(first, other, Some(&self.shapes[*a].parameters))
                    else {
                        continue;
                    };
                    (Contrast::Interface, x, y)
                }
                Key::Access(_, _)
                    if first.loops.is_empty() != other.loops.is_empty()
                        && common(first, other, None).is_some() =>
                {
                    (Contrast::Batch, *at, *bt)
                }
                _ => continue,
            };
            for (i, j, here, there) in [(*a, *b, left, right), (*b, *a, right, left)] {
                functions[i].alternative = Some(Box::new(Alternative {
                    kind,
                    here,
                    there,
                    peer: functions[j].name.clone(),
                    start: functions[j].start,
                    preparation: None,
                }));
            }
        }
    }
}
#[derive(Ord, PartialOrd, Eq, PartialEq)]
enum Key {
    Body([u8; 32]),
    Interface([u8; 32]),
    Access(String, String),
}

fn common(a: &Function, b: &Function, parameters: Option<&[String]>) -> Option<(u32, u32)> {
    for x in a.calls.iter().filter(|c| {
        !c.deferred
            && c.name.len() >= 3
            && match parameters {
                Some(inputs) => {
                    c.receiver.as_ref().is_some_and(|r| inputs.contains(r))
                        && !matches!(
                            c.name.as_str(),
                            "len"
                                | "size"
                                | "count"
                                | "is_empty"
                                | "iter"
                                | "clone"
                                | "to_owned"
                                | "to_string"
                                | "into_iter"
                        )
                }
                None => c.receiver.is_none(),
            }
    }) {
        if let Some(y) = b.calls.iter().find(|y| {
            !y.deferred
                && x.name == y.name
                && x.receiver == y.receiver
                && x.args.len() == y.args.len()
        }) {
            return Some((x.line, y.line));
        }
    }
    None
}
