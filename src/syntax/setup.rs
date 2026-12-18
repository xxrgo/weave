//! Compare stages using complete Rust statements in one module. Temporary
//! names and grouping hashes are discarded before the file is indexed.
use super::{
    Node,
    growth::{code, iteration, member, method, only, path, peel},
    start_line,
    work::{callee, field},
};
use crate::facts::{Function, GuardedCall, MemberCall, Relation};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Catalog {
    starts: BTreeMap<(String, [u8; 32]), Vec<GuardedCall>>,
    rebuilds: Vec<Rebuild>,
    copies: BTreeMap<String, (usize, Vec<u32>)>,
    writers: BTreeMap<(String, String), Option<usize>>,
    conversions: super::representations::Catalog,
}

struct Rebuild {
    method: usize,
    create: u32,
    visit: u32,
    insert: MemberCall,
    replace: u32,
}

pub(super) fn member_call(expr: Node, src: &str) -> Option<MemberCall> {
    let (_, token) = member(callee(expr)?)?;
    let name = code(token, src);
    let column = token.start_position().column;
    if name.len() > 72 || column > 4096 {
        return None;
    }
    let line_start = token.start_byte().checked_sub(column)?;
    Some(MemberCall {
        name: name.into(),
        line: start_line(token),
        column: src[line_start..token.start_byte()].chars().count() as u32 + 1,
    })
}

// Hash a bounded token sequence. Whitespace between tokens and comments
// are irrelevant, but changing text inside a string must break the pair.
fn guard_key(n: Node, src: &str) -> Option<[u8; 32]> {
    let mut h = blake3::Hasher::new();
    let mut walk = n.walk();
    for _ in 0..256 {
        let v = walk.node();
        if !v.is_extra() {
            if walk.goto_first_child() {
                continue;
            }
            h.update(&v.kind_id().to_le_bytes());
            h.update(&(v.byte_range().len() as u32).to_le_bytes());
            h.update(code(v, src).as_bytes());
        }
        while !walk.goto_next_sibling() {
            if !walk.goto_parent() {
                return Some(*h.finalize().as_bytes());
            }
        }
    }
    None
}

pub(super) fn statements(body: Node) -> Option<Vec<Node>> {
    if body.named_child_count() > super::MAX_TAIL_SCAN {
        return None;
    }
    let mut c = body.walk();
    let nodes: Vec<_> = body
        .named_children(&mut c)
        .filter(|v| !v.is_extra())
        .take(17)
        .collect();
    (nodes.len() <= 16).then_some(nodes)
}

pub(super) fn associated<'a>(value: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    let func = callee(value)?;
    if func.kind() != "scoped_identifier" {
        return None;
    }
    let ty = field(func, "path")?;
    let name = field(func, "name")?;
    (ty.kind() == "identifier" && name.kind() == "identifier" && func.byte_range().len() <= 144)
        .then(|| (code(ty, src), code(name, src)))
}

fn built<'a>(stmt: Node, src: &'a str, owner: &str) -> Option<&'a str> {
    if stmt.kind() != "let_declaration" || field(stmt, "alternative").is_some() {
        return None;
    }
    let (ty, _) = associated(field(stmt, "value")?, src)?;
    let local = field(stmt, "pattern")?;
    (local.kind() == "identifier" && (ty == owner || ty == "Self")).then(|| code(local, src))
}

fn rebuild(method_id: usize, stmts: &[Node], src: &str, owner: &str) -> Option<Rebuild> {
    let (last, before) = stmts.split_last()?;
    let assign = peel(*last)?;
    if assign.kind() != "assignment_expression" || code(field(assign, "left")?, src) != "*self" {
        return None;
    }
    let temp = path(field(assign, "right")?, src)?;
    let (loop_stmt, prior) = before.split_last()?;
    let each = peel(*loop_stmt)?;
    let (item, receiver) = iteration(each, src)?;
    let push = peel(only(field(each, "body")?)?)?;
    let (obj, _, args) = method(push, src)?;
    let value = only(args)?;
    let input = if let Some((receiver, _, arguments)) = method(value, src) {
        if arguments.named_child_count() != 0 {
            return None;
        }
        receiver
    } else if callee(value).is_some_and(|f| f.kind() == "identifier") {
        path(only(field(value, "arguments")?)?, src)?
    } else {
        path(value, src)?
    };
    if input != item || item == temp || obj != temp || receiver != "self" {
        return None;
    }
    // Allow setup calls on the new value, never a reassignment.
    for stmt in prior.iter().rev().take(4) {
        if built(*stmt, src, owner) == Some(temp) {
            let mut cursor = stmt.walk();
            if !stmt
                .named_children(&mut cursor)
                .any(|child| child.kind() == "mutable_specifier")
            {
                return None;
            }
            return Some(Rebuild {
                method: method_id,
                create: start_line(*stmt),
                visit: start_line(each),
                insert: member_call(push, src)?,
                replace: start_line(assign),
            });
        }
        if method(peel(*stmt)?, src)?.0 != temp {
            return None;
        }
    }
    None
}

fn copied(stmts: &[Node], owner: &str, src: &str) -> Option<Vec<u32>> {
    let (first, rest) = stmts.split_first()?;
    let temp = built(*first, src, owner)?;
    let (tail, body) = rest.split_last()?;
    if path(*tail, src)? != temp {
        return None;
    }
    let mut clones = Vec::new();
    for stmt in body {
        let assignment = peel(*stmt)?;
        if assignment.kind() != "assignment_expression" {
            return None;
        }
        let field_path = path(field(assignment, "left")?, src)?
            .strip_prefix(temp)?
            .strip_prefix('.')?;
        let rhs = field(assignment, "right")?;
        if let Some((object, "clone", args)) = method(rhs, src)
            && args.named_child_count() == 0
            && object.strip_prefix("self.") == Some(field_path)
        {
            clones.push(start_line(rhs));
        }
    }
    (!clones.is_empty()).then_some(clones)
}

fn contains_read(node: Node, src: &str, want: &str) -> bool {
    let mut c = node.walk();
    for _ in 0..128 {
        let n = c.node();
        if n.kind() == "field_expression" && path(n, src) == Some(want) {
            return true;
        }
        if !c.goto_first_child() {
            while !c.goto_next_sibling() {
                if !c.goto_parent() {
                    return false;
                }
            }
        }
    }
    false
}

pub(super) fn call_statement(stmt: Node) -> bool {
    stmt.kind() == "expression_statement"
        && only(stmt).is_some_and(|v| matches!(v.kind(), "macro_invocation" | "call_expression"))
}

fn guarded(stmts: &[Node], src: &str, id: usize) -> Option<([u8; 32], GuardedCall)> {
    let prefix = stmts
        .iter()
        .take(2)
        .take_while(|n| call_statement(**n))
        .count();
    let (first, rest) = stmts[prefix..].split_first()?;
    let gate = peel(*first)?;
    if gate.kind() != "if_expression"
        || field(gate, "alternative").is_some()
        || gate.byte_range().len() > 2048
    {
        return None;
    }
    let condition = field(gate, "condition")?;
    let receiver = method(condition, src)
        .map(|m| m.0)
        .or_else(|| path(condition, src))?;
    if !receiver.starts_with("self.") {
        return None;
    }
    let action = peel(*statements(field(gate, "consequence")?)?.last()?)?;
    if method(action, src)?.0 != "self" || !rest.iter().any(|n| contains_read(*n, src, receiver)) {
        return None;
    }
    Some((
        guard_key(gate, src)?,
        GuardedCall {
            function: id,
            guard: start_line(gate),
            call: member_call(action, src)?,
        },
    ))
}

impl Catalog {
    pub(super) fn observe(&mut self, node: Node, src: &str, id: usize, f: &Function) {
        let Some(owner) = f.owner.as_ref().filter(|v| !v.contains("::") && !f.is_test) else {
            return;
        };
        let Some(imp) = node.parent().and_then(|p| p.parent()).filter(|n| {
            n.kind() == "impl_item" && n.parent().is_some_and(|p| p.kind() == "source_file")
        }) else {
            return;
        };
        let inherent = field(imp, "trait").is_none();
        if inherent
            && f.signature
                .as_ref()
                .is_some_and(|sig| sig.instance && sig.parameters.len() == 1)
            && let Some(receiver) = field(node, "parameters").and_then(|p| p.named_child(0))
            && receiver.kind() == "self_parameter"
            && receiver.child(0).is_some_and(|t| t.kind() == "&")
            && receiver
                .named_child(0)
                .is_some_and(|t| t.kind() == "mutable_specifier")
        {
            self.writers
                .entry((owner.clone(), f.name.clone()))
                .and_modify(|e| *e = None)
                .or_insert(Some(id));
        }
        let Some(stmts) = field(node, "body").and_then(statements) else {
            return;
        };
        self.conversions
            .observe(node, src, id, owner, inherent, &stmts);
        if !inherent
            || !f
                .signature
                .as_ref()
                .is_some_and(|s| s.instance && s.parameters.is_empty())
        {
            return;
        }
        if let Some(v) = rebuild(id, &stmts, src, owner) {
            self.rebuilds.push(v);
        }
        if let Some(x) = copied(&stmts, owner, src) {
            self.copies.entry(owner.clone()).or_insert((id, x));
        }
        if let Some((hash, call)) = guarded(&stmts, src, id) {
            self.starts
                .entry((owner.clone(), hash))
                .or_default()
                .push(call);
        }
    }

    pub(super) fn finish(self, fs: &[Function]) -> Vec<Relation> {
        let mut out = self.conversions.finish(fs);
        for item in self.rebuilds {
            let Some(owner) = fs[item.method].owner.as_ref() else {
                continue;
            };
            let Some((copy, cloned)) = self.copies.get(owner) else {
                continue;
            };
            let Some(&Some(destination)) =
                self.writers.get(&(owner.clone(), item.insert.name.clone()))
            else {
                continue;
            };
            out.push(Relation::Rebuild {
                method: item.method,
                create: item.create,
                visit: item.visit,
                insert: item.insert,
                destination,
                replace: item.replace,
                copy: *copy,
                cloned: cloned.clone(),
            });
        }
        for group in self.starts.into_values() {
            // A third reader should neither erase the first pair nor
            // require all pairs. Every reader can be an entry point.
            let Some((a, more)) = group.split_first() else {
                continue;
            };
            for b in more {
                out.push(Relation::SharedStart {
                    readers: [a.clone(), b.clone()],
                });
            }
        }
        out
    }
}
