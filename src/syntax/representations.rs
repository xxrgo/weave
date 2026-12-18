//! An earlier Rust representation can expose the same read. Retain the
//! factory, conversion, preparation and both accessors as a single path.
use super::{
    Node,
    growth::{code, member, method, only, path, peel},
    setup::{associated, member_call},
    start_line,
    work::{callee, field},
};
use crate::facts::{Function, MemberCall, Relation};
use std::collections::BTreeMap;

struct Wrapper {
    entry: usize,
    from: String,
    factory: String,
    change: String,
    create: u32,
    convert: u32,
    propagated: bool,
}
struct Conversion {
    to: String,
    setup: MemberCall,
    fields: Vec<(String, String, u32)>,
}
struct Reader {
    source: String,
    ty: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    wrappers: Vec<Wrapper>,
    conversions: BTreeMap<usize, Conversion>,
    factories: BTreeMap<usize, Product>,
    readers: Vec<(usize, Reader)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Product {
    Direct,
    Result,
}

fn declared(node: Node, src: &str, owner: &str) -> Option<Product> {
    let ret = field(node, "return_type")?;
    let mut kind = Product::Direct;
    let ty = if ret.kind() == "generic_type" {
        let name = code(field(ret, "type")?, src);
        if name == owner {
            return Some(Product::Direct);
        }
        if name != "Result" {
            return None;
        }
        kind = Product::Result;
        field(ret, "type_arguments")?.named_child(0)?
    } else {
        ret
    };
    let name = code(ty, src);
    (name == "Self" || name == owner).then_some(kind)
}

// Keep the adjacent suffix visible after a short call prefix. Prefix
// effects, including possible mutations, still need independent checking.
fn tail<'s, 't>(stmts: &'s [Node<'t>], count: usize) -> Option<&'s [Node<'t>]> {
    let (earlier, tail) = stmts.split_at(stmts.len().checked_sub(count)?);
    (earlier.len() <= 2 && earlier.iter().all(|s| super::setup::call_statement(*s))).then_some(tail)
}

fn wrapper(id: usize, stmts: &[Node], arg: Node, src: &str, output: Product) -> Option<Wrapper> {
    let [binding, tail] = tail(stmts, 2)? else {
        return None;
    };
    if binding.kind() != "let_declaration" || field(*binding, "alternative").is_some() {
        return None;
    }
    let temp = path(field(*binding, "pattern")?, src)?;
    let mut init = field(*binding, "value")?;
    let propagated = init.kind() == "try_expression";
    if propagated {
        init = only(init)?;
    }
    let (from, factory) = associated(init, src)?;
    let param = path(field(arg, "pattern")?, src)?;
    if path(only(field(init, "arguments")?)?, src)? != param {
        return None;
    }
    let mut call = peel(*tail)?;
    let wraps = code(callee(call)?, src) == "Ok";
    if wraps != (output == Product::Result) {
        return None;
    }
    if wraps {
        call = only(field(call, "arguments")?)?;
    }
    let (receiver, change, args) = method(call, src)?;
    if receiver != temp || args.named_child_count() != 0 || change.len() > 72 {
        return None;
    }
    Some(Wrapper {
        entry: id,
        from: from.into(),
        factory: factory.into(),
        change: change.into(),
        create: start_line(field(callee(init)?, "name")?),
        convert: start_line(member(callee(call)?)?.1),
        propagated,
    })
}

fn self_field<'a>(expr: Node, src: &'a str) -> Option<&'a str> {
    let (object, key) = member(expr)?;
    if object.kind() != "self" || key.byte_range().len() > 72 {
        return None;
    }
    Some(code(key, src))
}

fn conversion(stmts: &[Node], src: &str) -> Option<Conversion> {
    let [setup, body] = tail(stmts, 2)? else {
        return None;
    };
    let (receiver, _, args) = method(peel(*setup)?, src)?;
    if receiver != "self" || args.named_child_count() != 0 || body.kind() != "struct_expression" {
        return None;
    }
    let name = field(*body, "name")?;
    if name.kind() != "type_identifier" || name.byte_range().len() > 72 {
        return None;
    }
    let slots = field(*body, "body")?;
    if slots.named_child_count() > 16 {
        return None;
    }
    let mut fields = Vec::new();
    let mut c = slots.walk();
    for item in slots.named_children(&mut c).filter(|n| !n.is_extra()) {
        if item.kind() != "field_initializer" {
            return None;
        }
        let target = code(field(item, "field")?, src);
        if target.len() > 72 || fields.iter().any(|(_, key, _)| key == target) {
            return None;
        }
        let input = self_field(field(item, "value")?, src)?;
        fields.push((input.to_owned(), target.to_owned(), start_line(item)));
    }
    Some(Conversion {
        to: code(name, src).into(),
        setup: member_call(peel(*setup)?, src)?,
        fields,
    })
}

fn reader(node: Node, stmts: &[Node], src: &str) -> Option<Reader> {
    let [expr] = tail(stmts, 1)? else { return None };
    let v = if expr.kind() == "reference_expression" {
        field(*expr, "value")?
    } else {
        *expr
    };
    let source = self_field(v, src)?;
    let ty = code(field(node, "return_type")?, src);
    (ty.len() <= 96).then(|| Reader {
        source: source.into(),
        ty: ty.into(),
    })
}

impl Catalog {
    pub(super) fn observe(
        &mut self,
        node: Node,
        src: &str,
        id: usize,
        owner: &str,
        inherent: bool,
        stmts: &[Node],
    ) {
        let Some(p) = field(node, "parameters").and_then(only) else {
            return;
        };
        if p.kind() == "parameter"
            && let Some(output) = declared(node, src, owner)
        {
            if inherent {
                self.factories.insert(id, output);
            }
            if let Some(w) = wrapper(id, stmts, p, src, output) {
                self.wrappers.push(w);
            }
        }
        if inherent && p.kind() == "self_parameter" {
            if let Some(change) = conversion(stmts, src)
                && field(node, "return_type").is_some_and(|n| code(n, src) == change.to)
            {
                self.conversions.insert(id, change);
            }
            if let Some(read) = reader(node, stmts, src) {
                self.readers.push((id, read));
            }
        }
    }
    pub(super) fn finish(self, fs: &[Function]) -> Vec<Relation> {
        let mut results = Vec::new();
        if self.wrappers.is_empty() || self.conversions.is_empty() {
            return results;
        }
        let mut methods = BTreeMap::new();
        for (i, f) in fs.iter().enumerate() {
            if let Some(owner) = &f.owner {
                methods
                    .entry((owner.as_str(), f.name.as_str()))
                    .and_modify(|x| *x = None)
                    .or_insert(Some(i));
            }
        }
        let lookup = |owner: &str, name: &str| methods.get(&(owner, name)).copied().flatten();
        let reads: BTreeMap<_, _> = self.readers.iter().map(|(i, r)| (*i, r)).collect();
        let mut budget = 4096;
        for wrapper in self.wrappers {
            let Some(to) = fs[wrapper.entry].owner.as_deref() else {
                continue;
            };
            let Some(factory) = lookup(&wrapper.from, &wrapper.factory) else {
                continue;
            };
            let Some(converter) = lookup(&wrapper.from, &wrapper.change) else {
                continue;
            };
            let Some(change) = self.conversions.get(&converter) else {
                continue;
            };
            // Without propagation the receiver is the Result itself.
            // A same-named method can still exist there and do different work.
            let Some(product) = self.factories.get(&factory) else {
                continue;
            };
            if change.to != to
                || to == wrapper.from
                || wrapper.propagated != (*product == Product::Result)
            {
                continue;
            }
            for &(left, ref read) in &self.readers {
                if budget == 0 {
                    return results;
                }
                budget -= 1;
                let f = &fs[left];
                if f.owner.as_deref() != Some(&wrapper.from)
                    || lookup(&wrapper.from, &f.name) != Some(left)
                {
                    continue;
                }
                let Some(right) = lookup(to, &f.name) else {
                    continue;
                };
                let Some(other) = reads.get(&right) else {
                    continue;
                };
                if read.ty != other.ty {
                    continue;
                }
                let Some((_, _, line)) = change
                    .fields
                    .iter()
                    .find(|(from, to, _)| *from == read.source && *to == other.source)
                else {
                    continue;
                };
                results.push(Relation::Conversion {
                    entry: wrapper.entry,
                    create: wrapper.create,
                    factory,
                    convert: wrapper.convert,
                    converter,
                    setup: change.setup.clone(),
                    transfer: *line,
                    readers: [left, right],
                });
                break;
            }
        }
        results
    }
}
