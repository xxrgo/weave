//! Contrasts with an explicit relation between input and output.
//! Keep the transient keys local to extraction, including string subscripts.
use super::{
    Node,
    growth::{code, first, iteration, member, method, only, pair, path, peel},
    start_line,
    work::field,
};
use crate::facts::{Alternative, Contrast, Function};
use std::collections::BTreeMap;

pub(super) fn distinct_items<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    if n.kind() != "for_in_statement" || field(n, "operator")?.kind() != "of" {
        return None;
    }
    let right = field(n, "right")?;
    if right.kind() != "new_expression" || code(field(right, "constructor")?, src) != "Set" {
        return None;
    }
    Some((
        path(field(n, "left")?, src)?,
        path(only(field(right, "arguments")?)?, src)?,
    ))
}

fn projection(n: Node, item: &str, src: &str) -> Option<String> {
    let (obj, key) = if n.kind() == "subscript" {
        let key = field(n, "subscript")?;
        if key.kind() != "string" || key.byte_range().len() > 72 {
            return None;
        }
        let name = code(key, src).trim_matches(['\'', '"']);
        if name.is_empty() || !name.chars().all(|v| v.is_alphanumeric() || v == '_') {
            return None;
        }
        (field(n, "value")?, format!("[{name}]"))
    } else {
        let (object, member) = member(n)?;
        if member.byte_range().len() > 72 {
            return None;
        }
        (object, format!(".{}", code(member, src)))
    };
    (path(obj, src)? == item).then_some(key)
}
fn statements(body: Node) -> Option<Vec<Node>> {
    if body.named_child_count() > 8 {
        return None;
    }
    let mut c = body.walk();
    let mut list = body
        .named_children(&mut c)
        .filter(|s| !s.is_extra())
        .collect::<Vec<_>>();
    if list.first().is_some_and(|s| {
        s.kind() == "expression_statement" && only(*s).is_some_and(|n| n.kind() == "string")
    }) {
        list.remove(0);
    }
    Some(list)
}

#[derive(Ord, PartialOrd, Eq, PartialEq)]
enum Key {
    // Match the input and its projection, never the function's spelling.
    Field(String, String),
    Producer(String),
}
type Pair = Vec<(usize, u32, bool)>;
#[derive(Default)]
pub(super) struct Catalog(BTreeMap<Key, Pair>);

fn index(n: Node, src: &str, param: &str) -> Option<(Key, u32)> {
    if n.kind() != "return_statement" {
        return None;
    }
    let expr = only(n)?;
    if expr.kind() != "dictionary_comprehension" || expr.named_child_count() != 2 {
        return None;
    }
    let entry = expr.named_child(0)?;
    let iter = expr.named_child(1)?;
    let var = path(field(iter, "left")?, src)?;
    if path(field(iter, "right")?, src)? != param || path(field(entry, "value")?, src)? != var {
        return None;
    }
    let key = projection(field(entry, "key")?, var, src)?;
    Some((Key::Field(param.into(), key), start_line(entry)))
}

fn search(n: Node, src: &str, params: &[&str]) -> Option<(Key, u32)> {
    let (item, input) = iteration(n, src)?;
    let guard = only(field(n, "body")?)?;
    if guard.kind() != "if_statement" || field(guard, "alternative").is_some() {
        return None;
    }
    let test = field(guard, "condition")?;
    let (left, right) = pair(test, "==")?;
    let ret = only(field(guard, "consequence")?)?;
    if ret.kind() != "return_statement"
        || path(only(ret)?, src)? != item
        || !params.contains(&input)
    {
        return None;
    }
    for (a, b) in [(left, right), (right, left)] {
        if let Some(key) = projection(a, item, src)
            && let Some(wanted) = path(b, src)
            && params.contains(&wanted)
            && wanted != input
            && wanted != item
        {
            return Some((Key::Field(input.into(), key), start_line(test)));
        }
    }
    None
}

// A cache-shaped wrapper, not a claim that the store is a Map or that
// the producer is pure. The miss, fill, and returned read must all agree.
fn memo(guard: Node, ret: Node, src: &str, param: &str) -> Option<(Key, u32)> {
    if guard.kind() != "if_statement"
        || field(guard, "alternative").is_some()
        || ret.kind() != "return_statement"
    {
        return None;
    }
    let condition = peel(field(guard, "condition")?)?;
    if condition.kind() != "unary_expression" || condition.child(0)?.kind() != "!" {
        return None;
    }
    let (store, "has", args) = method(only(condition)?, src)? else {
        return None;
    };
    if store == param || path(only(args)?, src)? != param {
        return None;
    }
    let block = field(guard, "consequence")?;
    if block.kind() == "statement_block" && block.named_child_count() != 1 {
        return None;
    }
    let (target, "set", args) = method(first(block)?, src)? else {
        return None;
    };
    if target != store || args.named_child_count() != 2 || path(args.named_child(0)?, src)? != param
    {
        return None;
    }
    let value = args.named_child(1)?;
    let producer = field(value, "function")?;
    if producer.kind() != "identifier" || path(only(field(value, "arguments")?)?, src)? != param {
        return None;
    }
    let (other, "get", args) = method(only(ret)?, src)? else {
        return None;
    };
    if other != store || path(only(args)?, src)? != param {
        return None;
    }
    Some((
        Key::Producer(path(producer, src)?.into()),
        start_line(value),
    ))
}

impl Catalog {
    pub(super) fn observe(&mut self, i: usize, n: Node, src: &str) {
        if !matches!(n.kind(), "function_definition" | "function_declaration")
            || n.byte_range().len() > 32768
        {
            return;
        }
        let Some(args) = field(n, "parameters") else {
            return;
        };
        if !(1..=2).contains(&args.named_child_count()) {
            return;
        }
        let mut c = args.walk();
        let Some(names) = args
            .named_children(&mut c)
            .map(|v| path(field(v, "pattern").unwrap_or(v), src))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let Some(lines) = field(n, "body").and_then(statements) else {
            return;
        };
        let pair = match (names.as_slice(), lines.as_slice()) {
            ([param], [ret]) => index(*ret, src, param).map(|(k, l)| (k, l, true)),
            ([param], [guard, ret]) => memo(*guard, *ret, src, param).map(|(k, l)| (k, l, true)),
            ([_, _], [loop_node, ..]) => {
                search(*loop_node, src, &names).map(|(k, l)| (k, l, false))
            }
            _ => None,
        };
        if let Some((key, line, peer)) = pair {
            self.0.entry(key).or_default().push((i, line, peer));
        }
    }
    pub(super) fn connect(self, fs: &mut [Function], counts: &BTreeMap<String, usize>) {
        if self.0.is_empty() {
            return;
        }
        let names: BTreeMap<_, _> = fs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i))
            .collect();
        for (key, group) in self.0 {
            let (kind, a, at, b, bt) = match (key, group.as_slice()) {
                (
                    Key::Field(..),
                    [(a, at, false), (b, bt, true)] | [(b, bt, true), (a, at, false)],
                ) => (Contrast::KeyIndex, *a, *at, *b, *bt),
                (Key::Producer(name), [(b, bt, true)]) => {
                    let Some(&a) = names.get(&name) else { continue };
                    if fs[a]
                        .signature
                        .as_ref()
                        .is_none_or(|sig| sig.parameters.len() != 1)
                        || fs[*b]
                            .signature
                            .as_ref()
                            .is_some_and(|sig| sig.parameters.contains(&name))
                        || fs[a].calls.iter().any(|c| c.name == fs[*b].name)
                    {
                        continue;
                    }
                    (Contrast::Memo, a, fs[a].start, *b, *bt)
                }
                _ => continue,
            };
            if a == b
                || fs[a].alternative.is_some()
                || [a, b].iter().any(|&idx| {
                    let f = &fs[idx];
                    f.signature.is_none()
                        || f.owner.is_some()
                        || f.is_test
                        || f.name.starts_with("test_")
                        || counts[&f.name] != 1
                })
            {
                continue;
            }
            fs[a].alternative = Some(Box::new(Alternative {
                kind,
                here: at,
                there: bt,
                peer: fs[b].name.clone(),
                start: fs[b].start,
                preparation: None,
            }));
        }
    }
}
