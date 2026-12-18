//! Compare a direct operation with a setup/reader pair. Join two
//! independent observations through the exact member written and read.
//! These keys are temporary. Only the three source sites survive extraction.
use super::{
    Node,
    growth::{code, first, member, method, only, pair, path, peel},
    start_line,
    work::{callee, field},
};
use crate::facts::{Alternative, Contrast, Function};
use std::collections::BTreeMap;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Input {
    Positions(String),
    Transform {
        source_type: String,
        field: String,
        constructor: String,
    },
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    Position,
    Apply {
        operation: String,
        argument_type: String,
    },
}
enum Part {
    Direct(Input, Use),
    Setup(Input, String),
    Read(String, Use),
}

#[derive(Default)]
pub(super) struct Catalog(Vec<(usize, u32, Part)>);

fn insert<K: Ord, V>(map: &mut BTreeMap<K, Option<V>>, key: K, item: V) {
    map.entry(key)
        .and_modify(|entry| *entry = None)
        .or_insert(Some(item));
}
impl Catalog {
    pub(super) fn observe(&mut self, index: usize, node: Node, src: &str) {
        if node.byte_range().len() > 32768 {
            return;
        }
        let part = match node.kind() {
            "function_item" => rust(node, src),
            "function_definition" => python(node, src),
            _ => None,
        };
        if let Some((line, p)) = part {
            self.0.push((index, line, p))
        }
    }
    pub(super) fn connect(self, functions: &mut [Function]) {
        if self.0.is_empty() {
            return;
        }
        // Overloads within the same owner are ambiguous. An unrelated
        // type with its own constructor is not a competing binding.
        let mut counts = BTreeMap::new();
        for f in functions.iter() {
            *counts
                .entry((f.owner.clone(), f.name.clone()))
                .or_insert(0usize) += 1;
        }
        let mut reads = BTreeMap::new();
        let mut setups = BTreeMap::new();
        let mut direct = Vec::new();
        for (i, line, part) in self.0 {
            let f = &functions[i];
            if f.is_test
                || f.name.starts_with("test_")
                || counts[&(f.owner.clone(), f.name.clone())] != 1
            {
                continue;
            }
            match part {
                Part::Direct(input, usage) => direct.push((i, line, input, usage)),
                Part::Setup(input, output) => {
                    let owner = matches!(input, Input::Positions(_))
                        .then(|| f.owner.clone())
                        .flatten();
                    insert(&mut setups, (owner, input), (i, line, output))
                }
                Part::Read(input, usage) => {
                    insert(&mut reads, (f.owner.clone(), input, usage), (i, line))
                }
            }
        }
        for (i, at, input, usage) in direct {
            let source = &functions[i];
            if source.alternative.is_some() {
                continue;
            }
            let kind = match input {
                Input::Positions(..) => Contrast::Positions,
                Input::Transform { .. } => Contrast::Prepared,
            };
            let key = (source.owner.clone(), input);
            let Some(Some((builder, line, member))) = setups.get(&key) else {
                continue;
            };
            let owner = functions[*builder].owner.clone();
            let Some(Some((reader, there))) = reads.get(&(owner, member.clone(), usage)) else {
                continue;
            };
            let peer = &functions[*reader];
            let existing = Alternative {
                kind,
                here: at,
                there: *there,
                peer: peer.name.clone(),
                start: peer.start,
                preparation: Some((functions[*builder].name.clone(), *line)),
            };
            functions[i].alternative = Some(Box::new(existing));
        }
    }
}

fn member_name(n: Node, src: &str, subject: &str) -> Option<String> {
    let (base, name) = member(n)?;
    if path(base, src)? != subject || name.byte_range().len() > 72 {
        return None;
    }
    Some(code(name, src).to_owned())
}

fn python(node: Node, src: &str) -> Option<(u32, Part)> {
    if node.parent()?.parent()?.kind() != "class_definition" {
        return None;
    }
    let body = field(node, "body")?;
    let params = field(node, "parameters")?;
    if params.named_child_count() != 2
        || path(params.named_child(0)?, src)? != "self"
        || body.named_child_count() > 16
    {
        return None;
    }
    let key = path(params.named_child(1)?, src)?;
    let mut c = body.walk();
    for s in body.named_children(&mut c) {
        let stmt = peel(s)?;
        if stmt.kind() == "assignment" {
            let expr = field(stmt, "right")?;
            if expr.kind() != "dictionary_comprehension" || expr.named_child_count() != 2 {
                continue;
            }
            let dest = member_name(field(stmt, "left")?, src, "self")?;
            let item = field(expr, "body")?;
            let iter = expr.named_child(1)?;
            let tuple = field(iter, "left")?;
            if tuple.named_child_count() != 2
                || path(field(item, "key")?, src)? != path(tuple.named_child(1)?, src)?
                || path(field(item, "value")?, src)? != path(tuple.named_child(0)?, src)?
            {
                return None;
            }
            let call = field(iter, "right")?;
            if code(callee(call)?, src) != "enumerate" {
                return None;
            }
            let source = member_name(only(field(call, "arguments")?)?, src, "self")?;
            if dest == source {
                return None;
            }
            return Some((
                start_line(stmt),
                Part::Setup(Input::Positions(source), dest),
            ));
        }
    }
    let stmt = body.named_child(0)?;
    if stmt.kind() == "if_statement" && body.named_child_count() == 2 {
        let (needle, items) = pair(field(stmt, "condition")?, "in")?;
        if path(needle, src)? != key {
            return None;
        }
        let name = member_name(items, src, "self")?;
        let ret = only(field(stmt, "consequence")?)?;
        let call = only(ret)?;
        let (seq, "index", args) = method(call, src)? else {
            return None;
        };
        if ret.kind() == "return_statement"
            && seq == code(items, src)
            && path(only(args)?, src)? == key
        {
            return Some((
                start_line(call),
                Part::Direct(Input::Positions(name), Use::Position),
            ));
        }
    } else if stmt.kind() == "return_statement" && body.named_child_count() == 1 {
        let call = only(stmt)?;
        let (_, "get", args) = method(call, src)? else {
            return None;
        };
        if matches!(args.named_child_count(), 1 | 2) && path(args.named_child(0)?, src)? == key {
            let name = member_name(member(callee(call)?)?.0, src, "self")?;
            return Some((start_line(call), Part::Read(name, Use::Position)));
        }
    }
    None
}

fn typed<'a>(param: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    let name = path(field(param, "pattern")?, src)?;
    let mut ty = field(param, "type")?;
    if ty.kind() == "reference_type" {
        ty = field(ty, "type")?
    }
    if !matches!(ty.kind(), "type_identifier" | "primitive_type") || ty.byte_range().len() > 80 {
        return None;
    }
    Some((name, code(ty, src)))
}
fn operation<'a, 't>(n: Node<'t>, src: &'a str) -> Option<(Node<'t>, &'a str, Node<'t>)> {
    let (value, member) = member(callee(n)?)?;
    Some((value, code(member, src), field(n, "arguments")?))
}
fn bound(pattern: Node, value: &str, src: &str) -> bool {
    if pattern.kind() == "identifier" {
        return code(pattern, src) == value;
    }
    if !matches!(pattern.kind(), "tuple_pattern" | "closure_parameters") {
        return false;
    }
    let mut c = pattern.walk();
    pattern
        .named_children(&mut c)
        .take(8)
        .any(|p| p.kind() == "identifier" && code(p, src) == value)
}
fn transform(call: Node, src: &str, ty: &str, field_name: String, pattern: Node) -> Option<Input> {
    let factory = callee(call)?;
    if factory.kind() != "scoped_identifier"
        || factory.byte_range().len() > 128
        || !bound(pattern, path(only(field(call, "arguments")?)?, src)?, src)
    {
        return None;
    }
    Some(Input::Transform {
        source_type: ty.into(),
        field: field_name,
        constructor: code(factory, src).into(),
    })
}
fn apply(call: Node, src: &str, param: (&str, &str)) -> Option<Use> {
    let (_, op, args) = method(call, src)?;
    if path(only(args)?, src)? != param.0 || op.len() > 72 {
        return None;
    }
    Some(Use::Apply {
        operation: op.into(),
        argument_type: param.1.into(),
    })
}
fn rust(node: Node, src: &str) -> Option<(u32, Part)> {
    let params = field(node, "parameters")?;
    if !(1..=2).contains(&params.named_child_count()) {
        return None;
    }
    let body = field(node, "body")?;
    let head = params.named_child(0)?;
    if node.parent()?.kind() == "source_file" {
        let (input, ty) = typed(head, src)?;
        let second = typed(params.named_child(1)?, src)?;
        let each = first(body)?;
        if each.kind() != "for_expression" {
            return None;
        }
        let seq = field(each, "value")?;
        let seq = if seq.kind() == "reference_expression" {
            field(seq, "value")?
        } else {
            seq
        };
        let name = member_name(seq, src, input)?;
        let block = field(each, "body")?;
        let binding = block.named_child(0)?;
        if binding.kind() != "let_declaration" {
            return None;
        }
        let factory = field(binding, "value")?;
        let init = transform(factory, src, ty, name, field(each, "pattern")?)?;
        let consume = peel(block.named_child(1)?)?;
        let check = if consume.kind() == "if_expression" {
            field(consume, "condition")?
        } else {
            consume
        };
        if method(check, src)?.0 != path(field(binding, "pattern")?, src)? {
            return None;
        }
        return Some((
            start_line(factory),
            Part::Direct(init, apply(check, src, second)?),
        ));
    }
    let owner = node.parent()?.parent()?;
    if owner.kind() != "impl_item"
        || field(owner, "trait").is_some()
        || owner.parent()?.kind() != "source_file"
    {
        return None;
    }
    if head.kind() == "self_parameter" {
        let param = typed(params.named_child(1)?, src)?;
        let mut expr = only(body)?;
        for _ in 0..5 {
            let (base, name, args) = operation(expr, src)?;
            if matches!(name, "any" | "all" | "find" | "position" | "filter" | "map")
                && let Some((items, "iter", iter_args)) = operation(base, src)
                && iter_args.named_child_count() == 0
            {
                let closure = only(args)?;
                let test = field(closure, "body")?;
                let pat = only(field(closure, "parameters")?)?;
                if !bound(pat, method(test, src)?.0, src) {
                    return None;
                }
                return Some((
                    start_line(test),
                    Part::Read(member_name(items, src, "self")?, apply(test, src, param)?),
                ));
            }
            expr = base;
        }
        return None;
    }
    if params.named_child_count() != 1 || body.named_child_count() != 2 {
        return None;
    }
    let ty = code(field(node, "return_type")?, src);
    if ty != "Self" && ty != code(field(owner, "type")?, src) {
        return None;
    }
    let (argument, input_type) = typed(head, src)?;
    let binding = body.named_child(0)?;
    let init = body.named_child(1)?;
    let name = path(field(binding, "pattern")?, src)?;
    if init.kind() != "struct_expression"
        || code(field(init, "name")?, src) != ty
        || code(only(field(init, "body")?)?, src) != name
    {
        return None;
    }
    let (map, "collect", args) = operation(field(binding, "value")?, src)? else {
        return None;
    };
    if args.named_child_count() != 0 {
        return None;
    }
    let (iter, "map", args) = operation(map, src)? else {
        return None;
    };
    let (items, "iter", zero) = operation(iter, src)? else {
        return None;
    };
    if zero.named_child_count() != 0 {
        return None;
    }
    let closure = only(args)?;
    let pat = only(field(closure, "parameters")?)?;
    let action = field(closure, "body")?;
    let factory = if action.kind() == "tuple_expression" {
        let mut c = action.walk();
        let mut calls = action
            .named_children(&mut c)
            .filter(|n| callee(*n).is_some_and(|f| f.kind() == "scoped_identifier"));
        let call = calls.next()?;
        if calls.next().is_some() {
            return None;
        }
        call
    } else {
        action
    };
    let value = transform(
        factory,
        src,
        input_type,
        member_name(items, src, argument)?,
        pat,
    )?;
    Some((start_line(factory), Part::Setup(value, name.to_owned())))
}
