//! Retained Rust storage. A push of the current length only matters here
//! when the same positions drive both a slice and an owned suffix.
use super::{
    MAX_FUNCTIONS, Node,
    growth::{code, member, only, peel},
    setup::member_call,
    start_line,
    work::field,
};
use crate::facts::{Function, MemberCall, Relation, SavedRange, TailUse};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Catalog {
    layouts: BTreeMap<String, Option<BTreeMap<String, Storage>>>,
    groups: BTreeMap<(String, String, String), Group>,
    full: bool,
}
#[derive(Clone, Copy)]
enum Storage {
    Text,
    Vector,
    Positions,
}
#[derive(Default)]
struct Group {
    saves: Vec<(usize, MemberCall, MemberCall)>,
    uses: Vec<(TailUse, bool, Option<String>)>,
}
fn storage(n: Node, src: &str) -> Option<Storage> {
    match n.kind() {
        "type_identifier" if code(n, src) == "String" => Some(Storage::Text),
        "generic_type" if code(field(n, "type")?, src) == "Vec" => {
            let item = only(field(n, "type_arguments")?)?;
            Some(if code(item, src) == "usize" {
                Storage::Positions
            } else {
                Storage::Vector
            })
        }
        _ => None,
    }
}
fn own_field<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    let (object, field) = member(n)?;
    (object.kind() == "self"
        && field.kind() == "field_identifier"
        && field.byte_range().len() <= 72)
        .then(|| code(field, src))
}
fn receiver<'a>(call: Node, src: &'a str, method: &str) -> Option<&'a str> {
    let (object, key) = member(field(call, "function")?)?;
    (code(key, src) == method).then_some(())?;
    own_field(object, src)
}
fn next(mut n: Node) -> Option<Node> {
    for _ in 0..8 {
        n = n.next_named_sibling()?;
        if !n.is_extra() {
            return Some(n);
        }
    }
    None
}
fn save<'a>(call: Node, src: &'a str) -> Option<(&'a str, MemberCall)> {
    let count = only(field(call, "arguments")?)?;
    let payload = receiver(count, src, "len")?;
    let stmt = call.parent()?;
    if field(count, "arguments")?.named_child_count() != 0
        || stmt.kind() != "expression_statement"
        || only(stmt) != Some(call)
        || stmt.parent()?.kind() != "block"
    {
        return None;
    }
    let add = peel(next(stmt)?)?;
    only(field(add, "arguments")?)?;
    let op = member_call(add, src)?;
    if receiver(add, src, &op.name)? != payload
        || !matches!(
            op.name.as_str(),
            "push_str" | "extend_from_slice" | "extend" | "push"
        )
    {
        return None;
    }
    Some((payload, op))
}
fn unwrap_pop<'t>(call: Node<'t>, src: &str) -> Option<Node<'t>> {
    let n = call.parent()?;
    if n.kind() == "try_expression" && only(n) == Some(call) {
        return Some(n);
    }
    let (base, key) = member(n)?;
    let outer = n.parent()?;
    (base == call
        && code(key, src) == "unwrap"
        && field(outer, "function") == Some(n)
        && field(outer, "arguments")?.named_child_count() == 0)
        .then_some(outer)
}

// Identify a single binding and its use in a match arm or the very next
// statement. Never cross a closure or take another arm's identifier.
fn local<'t>(pop: Node<'t>, src: &str) -> Option<(Node<'t>, Node<'t>)> {
    if let Some(value) = unwrap_pop(pop, src) {
        let stmt = value.parent()?;
        if stmt.kind() != "let_declaration" || field(stmt, "value") != Some(value) {
            return None;
        }
        return Some((field(stmt, "pattern")?, next(stmt)?));
    }
    let decision = pop.parent()?;
    if decision.kind() != "match_expression" || field(decision, "value") != Some(pop) {
        return None;
    }
    let body = field(decision, "body")?;
    if body.named_child_count() > 8 {
        return None;
    }
    let mut c = body.walk();
    for arm in body
        .named_children(&mut c)
        .filter(|n| n.kind() == "match_arm")
    {
        let pattern = only(field(arm, "pattern")?)?;
        if pattern.kind() == "tuple_struct_pattern"
            && pattern.named_child_count() == 2
            && code(field(pattern, "type")?, src) == "Some"
        {
            return Some((pattern.named_child(1)?, field(arm, "value")?));
        }
    }
    None
}
fn suffix<'a>(n: Node, src: &'a str, name: &str) -> Option<(&'a str, bool, u32)> {
    let same = |v: Node| v.kind() == "identifier" && code(v, src) == name;
    if n.kind() == "index_expression" {
        let range = n.named_child(1)?;
        if range.kind() == "range_expression"
            && range.child_count() == 2
            && same(range.child(0)?)
            && range.child(1)?.kind() == ".."
        {
            return Some((own_field(n.named_child(0)?, src)?, false, start_line(n)));
        }
    } else if n.kind() == "call_expression" && same(only(field(n, "arguments")?)?) {
        return Some((receiver(n, src, "split_off")?, true, start_line(n)));
    }
    None
}
fn use_of<'a>(pop: Node, src: &'a str) -> Option<(&'a str, bool, u32, Option<String>)> {
    if field(pop, "arguments")?.named_child_count() != 0 {
        return None;
    }
    if let Some(value) = unwrap_pop(pop, src)
        && let Some(args) = value
            .parent()
            .filter(|n| n.kind() == "arguments" && only(*n) == Some(value))
    {
        let take = args.parent()?;
        return Some((
            receiver(take, src, "split_off")?,
            true,
            start_line(take),
            None,
        ));
    }
    let (binding, block) = local(pop, src)?;
    if binding.kind() != "identifier" || binding.byte_range().len() > 72 {
        return None;
    }
    let name = code(binding, src);
    let mut c = block.walk();
    for _ in 0..256 {
        let n = c.node();
        if let Some((buffer, take, line)) = suffix(n, src, name) {
            return Some((buffer, take, line, Some(name.into())));
        }
        if !matches!(
            n.kind(),
            "closure_expression" | "function_item" | "async_block" | "macro_invocation"
        ) && c.goto_first_child()
        {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                return None;
            }
        }
    }
    None
}

impl Catalog {
    pub(super) fn layout(&mut self, n: Node, src: &str) {
        let (Some(name), Some(body)) = (field(n, "name"), field(n, "body")) else {
            return;
        };
        if n.parent().is_none_or(|p| p.kind() != "source_file") || name.byte_range().len() > 72 {
            return;
        }
        if self.layouts.len() >= MAX_FUNCTIONS {
            self.full = true;
            return;
        }
        let entry = self.layouts.entry(code(name, src).into());
        let std::collections::btree_map::Entry::Vacant(slot) = entry else {
            entry.and_modify(|v| *v = None);
            return;
        };
        let slot = slot.insert(None);
        if body.named_child_count() > 128 {
            return;
        }
        let mut c = body.walk();
        let mut fields = BTreeMap::new();
        for item in body.named_children(&mut c) {
            let (Some(key), Some(ty)) = (field(item, "name"), field(item, "type")) else {
                continue;
            };
            if key.byte_range().len() <= 72
                && let Some(kind) = storage(ty, src)
                && fields.insert(code(key, src).into(), kind).is_some()
            {
                return;
            }
        }
        if fields.values().any(|s| matches!(s, Storage::Positions)) {
            *slot = Some(fields);
        }
    }

    pub(super) fn observe(&mut self, node: Node, src: &str, id: usize, f: &Function, op: &str) {
        let Some(owner) = &f.owner else { return };
        if f.is_test || !f.signature.as_ref().is_some_and(|s| s.instance) {
            return;
        }
        let Some(positions) = receiver(node, src, op) else {
            return;
        };
        let Some(site) = member_call(node, src) else {
            return;
        };
        if self.groups.len() >= MAX_FUNCTIONS {
            self.full = true;
            return;
        }
        let key = |buffer: &str| (owner.clone(), positions.to_owned(), buffer.to_owned());
        if op == "push" {
            if let Some((buffer, add)) = save(node, src) {
                let g = self.groups.entry(key(buffer)).or_default();
                if g.saves.len() < 3 {
                    g.saves.push((id, site, add));
                }
            }
        } else if let Some((buffer, take, use_at, name)) = use_of(node, src) {
            let g = self.groups.entry(key(buffer)).or_default();
            if g.uses.len() < 3 {
                g.uses.push((
                    TailUse {
                        function: id,
                        pop: site,
                        use_at,
                    },
                    take,
                    name,
                ));
            }
        }
    }

    pub(super) fn finish(self, fs: &[Function], out: &mut Vec<Relation>) {
        if self.full {
            return;
        }
        for ((owner, positions, storage), g) in self.groups {
            let Some(Some(fields)) = self.layouts.get(&owner) else {
                continue;
            };
            let Some(kind) = fields.get(&storage) else {
                continue;
            };
            if storage == positions
                || !matches!(fields.get(&positions), Some(Storage::Positions))
                || !(1..=2).contains(&g.saves.len())
                || g.uses.len() != 2
            {
                continue;
            }
            let writer = g.saves[0].0;
            if g.saves.iter().any(|(id, _, add)| {
                *id != writer
                    || match kind {
                        Storage::Text => add.name != "push_str",
                        _ => add.name == "push_str",
                    }
            }) {
                continue;
            }
            let mut uses = g.uses;
            uses.sort_by_key(|u| u.1);
            let [(read, false, _), (take, true, _)] = uses.as_slice() else {
                continue;
            };
            if read.function == take.function
                || uses.iter().any(|(site, _, local)| {
                    site.function == writer
                        || local.as_ref().is_some_and(|key| {
                            fs[site.function]
                                .writes
                                .iter()
                                .filter(|(_, n)| n == key)
                                .count()
                                != 1
                        })
                })
            {
                continue;
            }
            out.push(Relation::SavedRange(Box::new(SavedRange {
                writer,
                positions,
                storage,
                saves: g.saves.into_iter().map(|(_, a, b)| (a, b)).collect(),
                read: read.clone(),
                take: take.clone(),
            })));
        }
    }
}
