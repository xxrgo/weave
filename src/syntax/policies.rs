//! Relate independent consumers of a receiver's collection. Pair only
//! complete key -> input -> check paths, or a selected member with a loop
//! over the corresponding member. Names of the loop variables may differ.
use super::{
    Node,
    growth::{code, member, method, only, peel},
    setup::statements,
    start_line,
    work::field,
};
use crate::facts::{Function, PolicyUse, Relation};
use std::collections::BTreeMap;

#[derive(Ord, PartialOrd, Eq, PartialEq)]
struct Policy {
    owner: String,
    source: String,
    access: String,
    lookup: String,
    check: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    rules: BTreeMap<Policy, Vec<PolicyUse>>,
    selectors: BTreeMap<(String, String), Vec<Pick>>,
    reads: Vec<Read>,
    traversals: BTreeMap<(String, String, String), Vec<Visit>>,
}
struct Pick {
    function: usize,
    collection: String,
    visit: u32,
    choose: u32,
}
struct Read {
    function: usize,
    operation: String,
    call: u32,
    member: String,
    line: u32,
}
struct Visit {
    function: usize,
    collection: u32,
    member: u32,
}

fn identifier<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    (n.kind() == "identifier" && n.byte_range().len() <= 72).then(|| code(n, src))
}
fn assignment<'a, 't>(n: Node<'t>, src: &'a str) -> Option<(&'a str, Node<'t>)> {
    let stmt = peel(n)?;
    if stmt.kind() != "assignment" {
        return None;
    }
    Some((
        identifier(field(stmt, "left")?, src)?,
        field(stmt, "right")?,
    ))
}
fn returned(n: Node) -> Option<Node> {
    let r = only(field(n, "consequence")?)?;
    (r.kind() == "return_statement" && field(n, "alternative").is_none()).then_some(())?;
    only(r)
}
fn member_of<'a>(n: Node, object: &str, src: &'a str) -> Option<&'a str> {
    let (obj, key) = member(n)?;
    (identifier(obj, src)? == object).then_some(())?;
    identifier(key, src)
}
fn condition(n: Node) -> Option<Node> {
    let test = peel(field(n, "condition")?)?;
    if test.kind() == "not_operator" {
        only(test)
    } else {
        Some(test)
    }
}

// A truth test may replace the binding it appears to be testing. Stay
// inside this condition. An unrelated assignment expression is harmless.
fn preserves(guard: Node, name: &str, src: &str) -> bool {
    let Some(test) = field(guard, "condition") else {
        return false;
    };
    let mut cursor = test.walk();
    for _ in 0..256 {
        let n = cursor.node();
        if n.kind() == "named_expression"
            && field(n, "name").and_then(|v| identifier(v, src)) == Some(name)
        {
            return false;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
        }
    }
    false
}

/// A single fallback for an absent input still leaves a path from a
/// supplied object. Preserve that site so the experiment can distinguish it.
fn default_line(n: Node, input: &str, src: &str) -> Option<u32> {
    if n.kind() != "if_statement" || field(n, "alternative").is_some() {
        return None;
    }
    let test = peel(field(n, "condition")?)?;
    if test.kind() != "comparison_operator"
        || test.child_count() != 3
        || test.child(1)?.kind() != "is"
        || identifier(test.child(0)?, src)? != input
        || test.child(2)?.kind() != "none"
    {
        return None;
    }
    let stmt = only(field(n, "consequence")?)?;
    let (target, _) = assignment(stmt, src)?;
    (target == input).then_some(start_line(stmt))
}

fn supplied(f: &Function, row: &PolicyUse) -> bool {
    let mut changes = f.writes.iter().filter(|(_, name)| name == &row.input);
    changes.next().map(|(line, _)| *line) == row.fallback && changes.next().is_none()
}

// The first loop variable selects a value from the parameter. The second
// must be passed together with that value to a method on this receiver.
fn policy(
    n: Node,
    rows: &[Node],
    src: &str,
    i: usize,
    f: &Function,
) -> Option<(Policy, PolicyUse)> {
    let iter = field(n, "right")?;
    let (source, access, args) = method(iter, src)?;
    if !source.starts_with("self.") || args.named_child_count() != 0 {
        return None;
    }
    let values = field(n, "left")?;
    if !matches!(values.kind(), "pattern_list" | "tuple_pattern") || values.named_child_count() != 2
    {
        return None;
    }
    let key = identifier(values.named_child(0)?, src)?;
    let rule = identifier(values.named_child(1)?, src)?;
    let (local, lookup) = assignment(*rows.first()?, src)?;
    let (param, get, arguments) = method(lookup, src)?;
    let sig = f.signature.as_ref()?;
    if !sig.parameters.iter().any(|p| p == param)
        || [local, rule, key, "self"].contains(&param)
        || local == rule
        || local == key
        || key == rule
        || arguments.named_child_count() > 2
        || identifier(arguments.named_child(0)?, src)? != key
        || arguments.named_child(1).is_some_and(|v| v.kind() != "none")
    {
        return None;
    }
    let next = *rows.get(1)?;
    let call = if next.kind() == "if_statement" {
        condition(next)?
    } else {
        let (answer, call) = assignment(next, src)?;
        if identifier(condition(*rows.get(2)?)?, src)? != answer {
            return None;
        }
        call
    };
    let (receiver, name, inputs) = method(call, src)?;
    if receiver != "self"
        || inputs.named_child_count() != 2
        || identifier(inputs.named_child(0)?, src)? != local
        || identifier(inputs.named_child(1)?, src)? != rule
        || [access, get, name].iter().any(|s| s.len() > 72)
    {
        return None;
    }
    Some((
        Policy {
            owner: f.owner.clone()?,
            source: source.into(),
            access: access.into(),
            lookup: get.into(),
            check: name.into(),
        },
        PolicyUse {
            function: i,
            collection: start_line(n),
            input: param.into(),
            fallback: None,
            read: start_line(lookup),
            call: start_line(call),
        },
    ))
}

fn selected(rows: &[Node], i: usize, src: &str) -> Option<Read> {
    let [first, guard] = rows else {
        return None;
    };
    let (name, request) = assignment(*first, src)?;
    let (receiver, method, _) = method(request, src)?;
    if receiver != "self"
        || method.len() > 72
        || name == "self"
        || guard.kind() != "if_statement"
        || !preserves(*guard, name, src)
    {
        return None;
    }
    let read = returned(*guard)?;
    Some(Read {
        function: i,
        operation: method.into(),
        call: start_line(request),
        member: member_of(read, name, src)?.into(),
        line: start_line(read),
    })
}

impl Catalog {
    pub(super) fn observe(&mut self, node: Node, src: &str, i: usize, f: &Function) {
        let (Some(owner), Some(sig)) = (&f.owner, &f.signature) else {
            return;
        };
        if !sig.instance || f.is_test || node.byte_range().len() > 32768 {
            return;
        }
        let Some(block) = field(node, "body").and_then(statements) else {
            return;
        };
        for (at, &n) in block
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind() == "for_statement")
        {
            let Some(rows) = field(n, "body").and_then(statements) else {
                continue;
            };
            if let Some((key, mut use_site)) = policy(n, &rows, src, i, f) {
                use_site.fallback = block[..at]
                    .iter()
                    .find_map(|&s| default_line(s, &use_site.input, src));
                self.rules.entry(key).or_default().push(use_site);
            }
            if let Some(read) = selected(&rows, i, src) {
                self.reads.push(read);
            }
            let Some(collection) = field(n, "right").and_then(|v| member_of(v, "self", src)) else {
                continue;
            };
            let Some(item) = field(n, "left")
                .and_then(|v| identifier(v, src))
                .filter(|s| *s != "self")
            else {
                continue;
            };
            let [first] = rows.as_slice() else {
                continue;
            };
            if first.kind() == "if_statement" && !preserves(*first, item, src) {
                continue;
            }
            if first.kind() == "if_statement"
                && let Some(ret) = returned(*first)
                && identifier(ret, src) == Some(item)
            {
                self.selectors
                    .entry((owner.clone(), f.name.clone()))
                    .or_default()
                    .push(Pick {
                        function: i,
                        collection: collection.into(),
                        visit: start_line(n),
                        choose: start_line(ret),
                    });
            }
            let inner = if first.kind() == "if_statement" {
                field(*first, "consequence").and_then(only)
            } else {
                Some(*first)
            };
            let Some(nested) = inner.filter(|s| s.kind() == "for_statement") else {
                continue;
            };
            let Some(iter) = field(nested, "right") else {
                continue;
            };
            let source = if let Some((_, _, args)) = method(iter, src) {
                if args.named_child_count() != 0 {
                    continue;
                }
                field(iter, "function").and_then(member).map(|(obj, _)| obj)
            } else {
                Some(iter)
            };
            if let Some(key) = source.and_then(|v| member_of(v, item, src)) {
                self.traversals
                    .entry((owner.clone(), collection.into(), key.into()))
                    .or_default()
                    .push(Visit {
                        function: i,
                        collection: start_line(n),
                        member: start_line(iter),
                    });
            }
        }
    }
    pub(super) fn finish(self, fs: &[Function]) -> Vec<Relation> {
        let mut out = Vec::new();
        for (policy, uses) in self.rules {
            let [a, b] = uses.as_slice() else {
                continue;
            };
            if a.function != b.function
                && supplied(&fs[a.function], a)
                && supplied(&fs[b.function], b)
            {
                out.push(Relation::Policy {
                    readers: [a.clone(), b.clone()],
                    check: policy.check,
                });
            }
        }
        for caller in self.reads {
            let Some(owner) = &fs[caller.function].owner else {
                continue;
            };
            let Some([first]) = self
                .selectors
                .get(&(owner.clone(), caller.operation))
                .map(Vec::as_slice)
            else {
                continue;
            };
            let Some([other]) = self
                .traversals
                .get(&(
                    owner.clone(),
                    first.collection.clone(),
                    caller.member.clone(),
                ))
                .map(Vec::as_slice)
            else {
                continue;
            };
            if first.function == other.function
                || caller.function == other.function
                || first.function == caller.function
            {
                continue;
            }
            out.push(Relation::Selection {
                selector: first.function,
                visit: first.visit,
                choose: first.choose,
                caller: caller.function,
                call: caller.call,
                read: caller.line,
                other: other.function,
                collection: other.collection,
                traverse: other.member,
                member: caller.member,
            });
        }
        out
    }
}
