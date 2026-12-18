//! Two local uses of a worker. Retain small, matched pairs, never a
//! claim that a sort is required or that two executions are equivalent.
use super::{
    Function, Lang, MAX_ARGS, Node,
    growth::{code, method, only, pair, peel},
    start_line,
    work::field,
};
use crate::facts::{RELATION_BUDGET, RangeInput, Relation, ResultBranch, Syntax};
use std::collections::BTreeMap;

type Location = (usize, usize); // function and call, in this file
const LIMIT: usize = 256;

#[derive(Default)]
pub(super) struct Catalog {
    generated: Vec<(Location, usize)>,
    ordered: Vec<Ordered>,
    unpacked: Vec<Unpack>,
    branches: Vec<ResultBranch>,
    // A global or nonlocal directive makes local unpack evidence ambiguous.
    pub(super) nonlocal: std::collections::BTreeSet<usize>,
}

struct Ordered {
    call: Location,
    slot: usize,
    sort: u32,
    keyed: Option<(u32, u32)>,
}

struct Unpack {
    location: Location,
    width: usize,
    // The following statement can share a line with another invocation.
    // Keep its exact callee until both operations have been matched.
    next: Option<(u32, String, usize)>,
}

fn identifier(n: Node) -> bool {
    n.kind() == "identifier" && n.byte_range().len() <= 72
}

fn unpack<'a>(call: Node, src: &'a str) -> Option<Vec<&'a str>> {
    let stmt = call.parent()?;
    let pattern = field(
        stmt,
        match stmt.kind() {
            "assignment" => "left",
            "let_declaration" if field(stmt, "alternative").is_none() => "pattern",
            "variable_declarator" => "name",
            _ => return None,
        },
    )?;
    if !matches!(
        pattern.kind(),
        "pattern_list" | "tuple_pattern" | "array_pattern"
    ) || !(2..=8).contains(&pattern.named_child_count())
        || pattern.child_count() > 19
    {
        return None;
    }
    let mut names = Vec::new();
    let mut gap = false;
    for i in 0..pattern.child_count() {
        let part = pattern.child(i)?;
        if part.kind() == "," {
            if gap || names.is_empty() {
                return None;
            }
            gap = true;
        } else if part.is_named() {
            if !identifier(part) || names.contains(&code(part, src)) {
                return None;
            }
            names.push(code(part, src));
            gap = false;
        }
    }
    (names.len() == pattern.named_child_count()).then_some(names)
}

fn statement(binding: Node) -> Option<Node> {
    let statement = match binding.kind() {
        "assignment" | "variable_declarator" => {
            let p = binding.parent()?;
            if only(p)? != binding
                || !matches!(p.kind(), "expression_statement" | "lexical_declaration")
            {
                return None;
            }
            p
        }
        _ => binding,
    };
    Some(statement)
}

fn pass_to_next(statement: Node, names: &[&str], src: &str) -> Option<(u32, String, usize)> {
    let next = peel(statement.next_named_sibling()?)?;
    let call = match next.kind() {
        "assignment" => field(next, "right")?,
        "let_declaration" => field(next, "value")?,
        "lexical_declaration" => field(only(next)?, "value")?,
        "return_statement" | "return_expression" => only(next)?,
        _ => next,
    };
    let callee = field(call, "function")?;
    let args = field(call, "arguments")?;
    if !identifier(callee) || args.named_child_count() >= MAX_ARGS {
        return None;
    }
    let mut position = None;
    for arg in super::named_args(args) {
        let key = if arg.kind() == "reference_expression" {
            only(arg)?
        } else {
            arg
        };
        if !identifier(key) {
            return None;
        }
        if let Some(i) = names.iter().position(|&item| item == code(key, src)) {
            if position.is_some() {
                return None;
            }
            position = Some(i);
        }
    }
    Some((start_line(callee), code(callee, src).to_owned(), position?))
}

fn simple_range(n: Node, src: &str) -> Option<RangeInput> {
    if code(field(n, "function")?, src) != "range" {
        return None;
    }
    let bound = only(field(n, "arguments")?)?;
    if identifier(bound) || bound.kind() == "integer" {
        return Some(RangeInput::Bound);
    }
    (bound.kind() == "call"
        && code(field(bound, "function")?, src) == "len"
        && identifier(only(field(bound, "arguments")?)?))
    .then_some(RangeInput::Length)
}

// Array.from({length: n}, (_, i) => i). Check the actual second parameter.
fn js_indices(n: Node, src: &str) -> Option<()> {
    let ("Array", "from", args) = method(n, src)? else {
        return None;
    };
    if args.named_child_count() != 2 {
        return None;
    }
    let entry = only(args.named_child(0)?)?;
    if entry.kind() != "pair"
        || code(field(entry, "key")?, src) != "length"
        || !identifier(field(entry, "value")?)
    {
        return None;
    }
    let callback = args.named_child(1)?;
    let params = field(callback, "parameters")?;
    let result = field(callback, "body")?;
    let index = params.named_child(1)?;
    (callback.kind() == "arrow_function"
        && callback.child(0)?.kind() != "async"
        && params.named_child_count() == 2
        && params.named_children(&mut params.walk()).all(|p| {
            identifier(p) || p.kind() == "required_parameter" && only(p).is_some_and(identifier)
        })
        && identifier(result)
        && code(index, src) == code(result, src)
        && code(params.named_child(0)?, src) != code(index, src))
    .then_some(())
}

fn generated(n: Node, lang: Lang, src: &str) -> Option<RangeInput> {
    match (lang, n.kind()) {
        (Lang::Python, "call") => simple_range(n, src),
        (Lang::Rust, "range_expression") => (n.child_count() == 3
            && n.child(0).is_some_and(|v| code(v, src) == "0")
            && n.child(1).is_some_and(|op| op.kind() == "..")
            && n.child(2).is_some_and(|v| {
                identifier(v)
                    || matches!(method(v,src),Some((_, "len",args)) if args.named_child_count()==0)
            }))
        .then_some(RangeInput::Bound),
        (_, "call_expression") if lang.is_js() => js_indices(n, src).map(|_| RangeInput::Bound),
        _ => None,
    }
}

fn previous(n: Node) -> Option<Node> {
    let mut prev = n;
    for _ in 0..8 {
        prev = prev.prev_named_sibling()?;
        if !prev.is_extra() {
            return Some(prev);
        }
    }
    None
}

// A preceding order operation must be in the same block. A Python
// identity check can guard the call without transforming the input.
fn before(call: Node, lang: Lang) -> Option<Node> {
    let p = call.parent()?;
    let statement = match p.kind() {
        "return_statement" | "let_declaration" => p,
        "assignment" | "variable_declarator" | "return_expression" => p.parent()?,
        "block" if lang == Lang::Rust => call,
        _ => return None,
    };
    if let Some(prev) = previous(statement) {
        return peel(prev);
    }
    let block = statement.parent()?;
    if lang != Lang::Python || block.kind() != "block" || block.named_child(0) != Some(statement) {
        return None;
    }
    let guard = block.parent()?;
    if guard.kind() != "if_statement" || field(guard, "consequence")? != block {
        return None;
    }
    let (a, b) = pair(peel(field(guard, "condition")?)?, "is not")?;
    if !(identifier(a) && b.kind() == "none" || identifier(b) && a.kind() == "none") {
        return None;
    }
    peel(previous(guard)?)
}

fn ordered_name<'a>(prev: Node, lang: Lang, src: &'a str) -> Option<&'a str> {
    if lang == Lang::Python && prev.kind() == "assignment" {
        let left = field(prev, "left")?;
        let right = field(prev, "right")?;
        return (identifier(left)
            && right.kind() == "call"
            && code(field(right, "function")?, src) == "sorted"
            && identifier(only(field(right, "arguments")?)?))
        .then(|| code(left, src));
    }
    let (obj, name, args) = method(prev, src)?;
    if obj.contains('.') || obj.len() > 72 {
        return None;
    }
    if args.named_child_count() == 0
        && (name == "sort" || lang == Lang::Rust && name == "sort_unstable")
    {
        return Some(obj);
    }
    if !lang.is_js() || name != "sort" {
        return None;
    }
    let cmp = only(args)?;
    let params = field(cmp, "parameters")?;
    let (a, b) = pair(field(cmp, "body")?, "-")?;
    (cmp.kind() == "arrow_function"
        && cmp.child(0)?.kind() != "async"
        && params.named_child_count() == 2
        && identifier(a)
        && identifier(b)
        && code(a, src) != code(b, src)
        && code(a, src) == code(params.named_child(0)?, src)
        && code(b, src) == code(params.named_child(1)?, src))
    .then_some(obj)
}

fn ordered_arg<'a>(arg: Node, lang: Lang, src: &'a str) -> Option<&'a str> {
    if identifier(arg) {
        return Some(code(arg, src));
    }
    if lang != Lang::Rust
        || arg.kind() != "call_expression"
        || field(arg, "arguments")?.named_child_count() != 0
    {
        return None;
    }
    let func = field(arg, "function")?;
    if code(field(func, "field")?, src) != "copied" {
        return None;
    }
    let (object, "iter", args) = method(field(func, "value")?, src)? else {
        return None;
    };
    (args.named_child_count() == 0).then_some(object)
}

// Optional evidence of how a consumer puts results back. The call may
// supply just one branch. Do not claim every value came from this arm.
fn keyed_write(call: Node, keys: &str, src: &str) -> Option<(u32, u32)> {
    let assignment = call.parent()?;
    if assignment.kind() != "assignment" {
        return None;
    }
    let result = field(assignment, "left")?;
    if !identifier(result) || code(result, src) == keys {
        return None;
    }
    let statement = assignment.parent()?;
    let block = statement.parent()?;
    let next = statement.next_named_sibling().or_else(|| {
        let test = block.parent()?;
        (test.kind() == "if_statement" && field(test, "consequence")? == block)
            .then(|| test.next_named_sibling())
            .flatten()
    })?;
    if next.kind() != "for_statement" {
        return None;
    }
    let pair = field(next, "right")?;
    if pair.kind() != "call" || code(field(pair, "function")?, src) != "zip" {
        return None;
    }
    let args = field(pair, "arguments")?;
    if !(2..=3).contains(&args.named_child_count())
        || code(args.named_child(0)?, src) != keys
        || code(args.named_child(1)?, src) != code(result, src)
    {
        return None;
    }
    if let Some(option) = args.named_child(2)
        && (option.kind() != "keyword_argument"
            || code(field(option, "name")?, src) != "strict"
            || field(option, "value")?.kind() != "true")
    {
        return None;
    }
    let pattern = field(next, "left")?;
    let (index, value) = (pattern.named_child(0)?, pattern.named_child(1)?);
    if pattern.named_child_count() != 2
        || !identifier(index)
        || !identifier(value)
        || code(index, src) == code(value, src)
    {
        return None;
    }
    let write = peel(only(field(next, "body")?)?)?;
    let left = field(write, "left")?;
    (write.kind() == "assignment"
        && left.kind() == "subscript"
        && left.named_child_count() == 2
        && identifier(field(left, "value")?)
        && code(field(left, "subscript")?, src) == code(index, src)
        && code(field(write, "right")?, src) == code(value, src))
    .then_some((start_line(next), start_line(write)))
}

impl Catalog {
    pub(super) fn observe(
        &mut self,
        lang: Lang,
        src: &str,
        call: Node,
        args: &[Node],
        i: usize,
        f: &Function,
    ) -> Option<RangeInput> {
        if args.len() >= MAX_ARGS || call.byte_range().len() > 1024 {
            return None;
        }
        let site = (i, f.calls.len());
        if let Some(names) = unpack(call, src) {
            let stmt = statement(call.parent()?);
            if let Some(stmt) = stmt
                && !self.nonlocal.contains(&i)
                && self.branches.len() <= RELATION_BUDGET
                && let Some(branch) = super::result_branches::observe(stmt, &names, src, site, lang)
            {
                self.branches.push(branch);
            }
            if !args.is_empty() && names.len() <= 4 && self.unpacked.len() < LIMIT {
                self.unpacked.push(Unpack {
                    location: site,
                    width: names.len(),
                    next: stmt.and_then(|stmt| pass_to_next(stmt, &names, src)),
                });
            }
        }
        if args.is_empty() || !field(call, "function").is_some_and(identifier) {
            return None;
        }
        let plain = |slot| {
            args.iter()
                .enumerate()
                .all(|(i, &arg)| i == slot || identifier(arg))
        };
        if let Some((slot, kind)) = args
            .iter()
            .enumerate()
            .find_map(|(i, &n)| generated(n, lang, src).map(|k| (i, k)))
            && plain(slot)
        {
            if self.generated.len() < LIMIT {
                self.generated.push((site, slot));
            }
            return (lang == Lang::Python).then_some(kind);
        }
        if self.ordered.len() < LIMIT
            && f.calls
                .last()
                .is_some_and(|c| matches!(c.name.as_str(), "sort" | "sort_unstable" | "sorted"))
            && let Some(prev) = before(call, lang)
            && let Some(key) = ordered_name(prev, lang, src)
        {
            let mut slots = args
                .iter()
                .enumerate()
                .filter(|(_, n)| ordered_arg(**n, lang, src) == Some(key));
            if let Some((slot, _)) = slots.next()
                && slots.next().is_none()
                && plain(slot)
            {
                let keyed = if lang == Lang::Python {
                    keyed_write(call, key, src)
                } else {
                    None
                };
                self.ordered.push(Ordered {
                    call: site,
                    slot,
                    sort: start_line(prev),
                    keyed,
                });
            }
        }
        None
    }

    pub(super) fn finish(self, s: &mut Syntax, lang: Lang) {
        if !s.incomplete {
            s.result_branch_limit = self.branches.len() > RELATION_BUDGET;
            s.result_branches = self.branches;
            s.result_branches.truncate(RELATION_BUDGET);
            s.result_branches.sort_unstable_by_key(|b| b.site);
        }
        if s.incomplete
            || (self.generated.is_empty() || self.ordered.is_empty()) && self.unpacked.len() < 2
        {
            return;
        }
        let mut defs = BTreeMap::new();
        for (idx, f) in s
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.owner.is_none())
        {
            defs.entry(f.name.as_str())
                .and_modify(|entry| *entry = None)
                .or_insert(Some(idx));
        }
        let builtin = |f: &Function, name: &str| {
            !s.masked.contains(name)
                && !defs.contains_key(name)
                && !s.imports.iter().any(|x| x.local == name)
                && !f.writes.iter().any(|(_, n)| n == name)
                && f.signature
                    .as_ref()
                    .is_some_and(|sig| !sig.parameters.iter().any(|n| n == name))
        };
        for &(generated, slot) in &self.generated {
            let full = &s.functions[generated.0];
            let source = &full.calls[generated.1];
            let Some(&Some(producer)) = defs.get(source.name.as_str()) else {
                continue;
            };
            let worker = &s.functions[producer];
            let Some(arg) = worker
                .signature
                .as_ref()
                .and_then(|sig| sig.parameters.get(slot))
            else {
                continue;
            };
            let Some(visit) = worker.visits.iter().find(|v| &v.input == arg) else {
                continue;
            };
            if worker
                .writes
                .iter()
                .any(|(line, n)| n == arg && *line <= visit.line)
                || lang == Lang::Python
                    && (!builtin(full, "range")
                        || source.range_input == Some(RangeInput::Length) && !builtin(full, "len"))
                || lang.is_js() && !builtin(full, "Array")
            {
                continue;
            }
            for &Ordered {
                call: ordered,
                slot: other,
                sort,
                keyed,
            } in &self.ordered
            {
                if s.relations.len() >= RELATION_BUDGET {
                    return;
                }
                if slot != other || generated.0 == ordered.0 {
                    continue;
                }
                let peer = &s.functions[ordered.0];
                if peer.calls[ordered.1].name != source.name
                    || peer
                        .calls
                        .iter()
                        .filter(|c| c.name == source.name)
                        .take(2)
                        .count()
                        != 1
                    || peer.calls[ordered.1 - 1].name == "sorted" && !builtin(peer, "sorted")
                {
                    continue;
                }
                s.relations.push(Relation::InputOrder {
                    generated,
                    ordered,
                    sort,
                    slot,
                    producer,
                    visit: visit.line,
                    keyed: keyed.filter(|_| builtin(peer, "zip")),
                });
            }
        }
        // A later call in the other arm of an if/else cannot connect two
        // computations on this path. Never infer the origin from names here.
        let mut budget = LIMIT * 4;
        for prep in &self.unpacked {
            let first = prep.location;
            let width = prep.width;
            let owner = &s.functions[first.0];
            let a = &owner.calls[first.1];
            for (link, c) in owner.calls.iter().enumerate().skip(first.1 + 1) {
                if budget == 0 || s.relations.len() >= RELATION_BUDGET {
                    return;
                }
                budget -= 1;
                if c.deferred
                    || c.receiver.is_some()
                    || !c.assigned && !c.returned
                    || c.line <= a.line
                    || c.region != 0 && a.region != 0 && a.region != c.region
                {
                    continue;
                }
                let Some(&Some(peer)) = defs.get(c.name.as_str()) else {
                    continue;
                };
                if peer == first.0 {
                    continue;
                }
                for partner in &self.unpacked {
                    let second = partner.location;
                    if second.0 != peer || width != partner.width {
                        continue;
                    }
                    let b = &s.functions[peer].calls[second.1];
                    if a.name == b.name
                        && a.receiver == b.receiver
                        && a.args.len() == b.args.len()
                        && a.keywords().is_some()
                        && a.keywords() == b.keywords()
                    {
                        if s.relations.len() >= RELATION_BUDGET {
                            return;
                        }
                        s.relations.push(Relation::Composed {
                            first,
                            second,
                            link,
                            width,
                            passed: prep
                                .next
                                .as_ref()
                                .filter(|(line, name, _)| *line == c.line && *name == c.name)
                                .map(|(_, _, slot)| *slot),
                        });
                    }
                }
            }
        }
    }
}
