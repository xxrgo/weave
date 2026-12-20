//! Follow a short delegation from a grounded entry to a stronger local finding.
use super::{
    Edge, Finding, Graph, Site, Task, compact, identifier_present, probe, repetition, reuse,
};
use crate::facts::Pack;
use crate::model::MAX_EVIDENCE;
use std::collections::VecDeque;

// A route can visit at most 4 + 4² callees. A leaf can do more work than a
// delegator. Do not search the first few edges of a large dispatch function.
const HOPS: usize = 2;
const DELEGATION_CALLS: usize = 4;
const LEAF_CALLS: usize = 16;
const SHARED: u8 = 5;
const PAIRED: u8 = 6;
const GROWTH: u8 = 7;

pub(super) fn eligible(g: &Graph<'_>, s: Site) -> bool {
    let f = g.function(s);
    let doc = g.doc(s);
    !doc.entry.syntax.incomplete
        && !doc.declarations_only
        && !g.test_only(s)
        && !f.name.starts_with("test_")
        && f.name.chars().count() <= 72
        && f.name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        && g.single_target(s, &f.name) == Some(s)
}

// Only simple declarations can corroborate a positional call. In particular
// an unqualified call cannot by itself pick a class method or a nested def.
pub(super) fn parameters<'a>(g: &Graph<'a>, site: Site) -> Option<&'a str> {
    let f = g.function(site);
    let head = g.doc(site).range(f.start, f.end.min(f.start + 6));
    if head.len() > 4096 || head.starts_with(char::is_whitespace) {
        return None;
    }
    let (before, after) = head.split_once(&format!(" {}", f.name))?;
    if before.contains(['{', '=', ';']) {
        return None;
    }
    let after = match before.split_whitespace().last()? {
        "def" | "fn" | "function" => after.trim_start(),
        "const" | "let" | "var" => {
            let rhs = after.trim_start().strip_prefix('=')?.trim_start();
            let args = rhs
                .strip_prefix("async ")
                .unwrap_or(rhs)
                .split_once("=>")?
                .0
                .trim();
            if !args.starts_with('(') {
                return Some(args);
            }
            args
        }
        _ => return None,
    };
    let args = after
        .strip_prefix('(')?
        .split_once(')')?
        .0
        .trim()
        .trim_end_matches(',');
    // Do not count a comma inside a type or pattern as a parameter boundary.
    (!args.contains(['(', '=', '*', '{'])
        && args
            .split(',')
            .all(|arg| arg.matches('<').count() == arg.matches('>').count()))
    .then_some(args)
}

fn parts(path: &str) -> (&str, &str, &str) {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    (dir, stem, ext)
}

// The shared graph checks full, top-level module origins. For an indirect
// finding, require an actual import before following an unqualified sibling.
fn local_binding(g: &Graph<'_>, edge: Edge, dest: Site) -> bool {
    let call = g.call(edge);
    let doc = g.doc(edge.owner);
    let target = g.doc(dest);
    let (dir, from, ext) = parts(&doc.path);
    let (parent, module, lang) = parts(&target.path);
    if dir != parent || ext != lang || !g.plausible_call(edge, dest) {
        return false;
    }
    if ext == "rs"
        && edge.owner.file != dest.file
        && !target.line(g.function(dest).start).starts_with("pub")
    {
        return false;
    }
    let imported = doc
        .entry
        .syntax
        .imports
        .iter()
        .filter(|binding| binding.local == call.name)
        .count();
    if let Some(prefix) = &call.receiver {
        // Rust field receivers and scoped paths have the same receiver fact.
        if ext != "rs"
            || !doc
                .line(call.line)
                .contains(&format!("{prefix}::{}", call.name))
        {
            return false;
        }
        if edge.owner.file == dest.file {
            return prefix == "self" || (prefix == "crate" && matches!(from, "lib" | "main"));
        }
        let declaration = format!("mod {module};");
        return prefix == &format!("crate::{module}")
            || (matches!(from, "lib" | "main" | "mod")
                && (prefix == module || prefix == &format!("self::{module}"))
                && doc
                    .range(1, 128)
                    .lines()
                    .any(|l| l.trim_end().trim_start_matches("pub ") == declaration));
    }
    if edge.owner.file == dest.file {
        return imported == 0;
    }
    imported == 1
}

fn unshadowed(g: &Graph<'_>, edge: Edge, name: &str) -> bool {
    parameters(g, edge.owner).is_some_and(|args| !identifier_present(args, name))
        && (g.call(edge).name == name && g.call(edge).outside_binding
            || !g.function(edge.owner).writes.iter().any(|(_, n)| n == name))
}

pub(super) fn bound(g: &Graph<'_>, edge: Edge, dest: Site) -> bool {
    // These packs expose actual parameter and ownership facts. Parsing the
    // declaration line here would lose multiline signatures and typed methods.
    if matches!(
        g.pack(edge.owner),
        Pack::JavaScript | Pack::CSharp | Pack::Lua
    ) {
        return super::routes::resolve(g, edge) == Ok(dest);
    }
    let call = g.call(edge);
    !call.deferred
        && call.args.len() < 8
        && (call.named.is_none() || super::experiment::arguments_match(g, edge, dest))
        && !call
            .args
            .iter()
            .any(|a| a.starts_with('*') || a.starts_with("..."))
        && unshadowed(g, edge, &call.name)
        && parameters(g, dest)
            .is_some_and(|args| args.split_terminator(',').count() == call.args.len())
        && local_binding(g, edge, dest)
}

pub(super) fn can_delegate(c: &crate::facts::Call) -> bool {
    !c.deferred
        && c.loop_line.is_none()
        && (c.region == 0 || c.choice.is_some())
        && !reuse::common_name(&c.name)
}

// A returned call can be a rare guarded alternative. Ignore calls in callbacks,
// loops, nested arguments and side work beside the returned operation.
pub(super) fn delegates(g: &Graph<'_>, edge: Edge) -> bool {
    let f = g.function(edge.owner);
    let c = g.call(edge);
    if !can_delegate(c) || f.calls.iter().filter(|other| other.name == c.name).count() != 1 {
        return false;
    }
    let doc = g.doc(edge.owner);
    let line = doc.line(c.line);
    let name = match &c.receiver {
        Some(prefix) => format!("{prefix}::{}", c.name),
        None => c.name.clone(),
    };
    // The enclosing declaration can itself contain the callee name.
    let mut sites = line.match_indices(&name).filter(|(at, _)| {
        !line[..*at].ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
            && line[*at + name.len()..].trim_start().starts_with('(')
    });
    let Some((at, _)) = sites.next() else {
        return false;
    };
    if sites.next().is_some() {
        return false;
    }
    let prefix = line[..at].trim_end();
    let prefix = prefix.strip_suffix("await").unwrap_or(prefix).trim_end();
    if prefix.ends_with("return") || prefix.ends_with("=>") {
        return true;
    }
    let after = &line[at + name.len()..];
    let end = |text: &str| {
        text.chars()
            .all(|c| c.is_whitespace() || matches!(c, '}' | ';'))
    };
    (prefix.is_empty() || prefix.ends_with(['{', ':']))
        && end(doc.range(c.line + 1, f.end))
        && after.split_once(';').is_none_or(|(_, tail)| end(tail))
        && (f.calls.len() == 1 || (g.pack(edge.owner) == Pack::Rust && !after.contains(';')))
}

pub(super) fn cyclic(g: &Graph<'_>, site: Site, path: &[Edge]) -> bool {
    g.function(site).calls.iter().enumerate().any(|(index, c)| {
        let same = c.name == g.function(site).name
            || path.iter().any(|e| c.name == g.function(e.owner).name);
        if !same {
            return false;
        }
        if (c.qualified && g.pack(site) == Pack::Rust || g.pack(site) == Pack::Lua)
            && let Ok((dest, _)) = super::routes::trace(g, Edge { owner: site, index })
            && dest != site
            && path.iter().all(|e| e.owner != dest)
        {
            return false;
        }
        // A wrapper can use the same exported spelling as an explicitly
        // imported module. Keep actual self calls and ambiguous roots blocked.
        if g.pack(site) == Pack::Python
            && let Some(receiver) = &c.receiver
        {
            let doc = g.doc(site);
            let mut imports = doc
                .entry
                .syntax
                .imports
                .iter()
                .filter(|i| &i.local == receiver);
            if let Some(module) = imports.next().and_then(|i| i.namespace.as_deref())
                && imports.next().is_none()
                && !doc.entry.syntax.masked.contains(receiver)
                && !doc.entry.syntax.masked.contains("*")
                && g.function(site)
                    .lexical_params
                    .as_ref()
                    .is_some_and(|v| !v.contains(receiver))
                && !g.function(site).writes.iter().any(|(_, n)| n == receiver)
                && let Ok(file) = super::routes::unique_module(g, doc, module)
                && file.is_none_or(|file| {
                    file != site.file && path.iter().all(|e| e.owner.file != file)
                })
            {
                return false;
            }
        }
        true
    })
}

fn strength(hit: &Finding) -> u8 {
    let has = |role| hit.evidence.iter().any(|e| e.role == role);
    match hit.kind.as_str() {
        _ if hit.work_experiment() => GROWTH,
        "repeat" | "contrast" | "interaction" => PAIRED,
        "probe" if has("batch_call") || has("avoidable_call") => PAIRED,
        "reuse" => SHARED,
        "probe" if has("loop") => 4,
        "probe" if has("later_guard") => 3,
        "probe" if has("materialization") => 2,
        "probe" if has("dependency_loop") => 1,
        _ => 0,
    }
}

// Only the probe engine can supply a boundary with no local definition, for
// example a built-in materializer. A receiver is not a module binding.
fn external_probe(g: &Graph<'_>, edge: Edge) -> bool {
    let call = g.call(edge);
    if g.definitions.contains_key(call.name.as_str()) {
        return false;
    }
    let name = match (g.pack(edge.owner), call.receiver.as_deref()) {
        (_, None) => &call.name,
        (Pack::JavaScript, Some("Array")) if call.name == "from" => "Array",
        (Pack::Rust, Some(_)) => {
            return matches!(call.name.as_str(), "collect" | "to_vec" | "read_to_end");
        }
        _ => return false,
    };
    unshadowed(g, edge, name)
        && !g
            .doc(edge.owner)
            .entry
            .syntax
            .imports
            .iter()
            .any(|binding| binding.local == name)
}

// Both structural engines may search *incoming* calls. Check the owner of
// the proof and every join it uses, not just the presence of a path symbol.
fn connected(g: &Graph<'_>, site: Site, path: &[Edge], hit: &mut Finding) -> Option<()> {
    let proof = &hit.evidence;
    let first = proof.first()?;
    if first.symbol != g.function(site).name || first.path != g.doc(site).path {
        return None;
    }
    let role = |name| proof.iter().find(|e| e.role == name);
    let resolve = |name: &str| {
        let s = g.single_target(site, name)?;
        (eligible(g, s)
            && !path.iter().any(|e| e.owner == s)
            && !cyclic(g, s, path)
            && !g
                .function(s)
                .calls
                .iter()
                .any(|c| c.name == g.function(site).name))
        .then_some(s)
    };
    let mut left = None;
    for e in proof {
        let (owner, name) = match e.role.as_str() {
            "first_call" | "second_call" | "alternative_call" | "call" | "peer_call" => {
                (resolve(&e.symbol)?, &role("candidate_definition")?.symbol)
            }
            "forwarding_call" => (site, &role("second_call")?.symbol),
            "boundary_call" | "batch_call" | "avoidable_call" => (site, &e.symbol),
            // Prefer the actual materializer at the next hop, with its own
            // route check, to a probe's extra unvalidated name join.
            "materialization" if role("boundary_call").is_some() => return None,
            "materialization" => (site, &e.symbol),
            _ => continue,
        };
        if g.doc(owner).path != e.path {
            return None;
        }
        let mut matched = None;
        for (index, c) in g.function(owner).calls.iter().enumerate() {
            if c.line != e.line || c.name != *name {
                continue;
            }
            let edge = Edge { owner, index };
            if c.region != 0 && c.choice.is_none() && c.loop_line.is_none() {
                // The sites may be inside a deferred anonymous function.
                return None;
            }
            if role("dependency_loop").is_some()
                && (path.len() >= HOPS
                    || g.function(owner).calls.len() > DELEGATION_CALLS
                    || !delegates(g, edge))
            {
                return None;
            }
            if let Some(dest) = resolve(name) {
                if dest == owner || e.role == "materialization" || !bound(g, edge, dest) {
                    return None;
                }
            } else if hit.kind != "probe" || !external_probe(g, edge) {
                return None;
            }
            matched = Some(c);
        }
        let call = matched?;
        if e.role == "call" {
            left = Some(call);
        } else if e.role == "peer_call" {
            // Keep the concrete difference, without copying guard or argument text.
            let a = left?;
            let mut why = Vec::new();
            if role("guard").is_some() {
                why.push("A guard may change when the shared call runs.".to_string());
            }
            if let Some(i) = a.args.iter().zip(&call.args).position(|(x, y)| x != y) {
                why.push(format!("Argument {} differs between the sites.", i + 1));
            }
            if a.loop_line.is_some() != call.loop_line.is_some() {
                why.push("Only one site is inside a loop.".into());
            }
            if !why.is_empty() {
                hit.objection = why.join(" ");
            }
        }
    }
    Some(())
}

fn attach(g: &Graph<'_>, site: Site, path: &[Edge], mut hit: Finding) -> Option<Finding> {
    if strength(&hit) == 0 {
        return None;
    }
    if let Some(step) = hit
        .evidence
        .iter()
        .find(|e| e.role == "per_item_definition")
        && (path.len() >= HOPS
            || g.single_target(site, &step.symbol).is_none_or(|helper| {
                path.iter().any(|e| e.owner == helper) || cyclic(g, helper, path)
            }))
    {
        return None;
    }
    connected(g, site, path, &mut hit)?;
    // The first assertion may be named in the check. Only redundant trailing
    // assertions can yield their slots to the route.
    let keep = MAX_EVIDENCE.checked_sub(path.len())?;
    if hit.evidence.len() > keep {
        let (core, surplus) = hit.evidence.split_at(keep);
        if !core.iter().any(|e| e.role == "assertion")
            || surplus.iter().any(|e| e.role != "assertion")
        {
            return None;
        }
        hit.evidence.truncate(keep);
    }
    let label = |s| compact(&g.function(s).name, 48);
    if hit.kind == "repeat" {
        let symbol = |role| {
            hit.evidence
                .iter()
                .find(|e| e.role == role)
                .map(|e| compact(&e.symbol, 48))
        };
        let work = symbol("candidate_definition")?;
        let second = symbol("second_call")?;
        let route = if second == label(site) {
            "at two sites".to_owned()
        } else {
            format!("directly and via {second}")
        };
        hit.summary = format!("The arguments to {work} match by spelling {route}.");
    }
    let mut chain = Vec::new();
    for &edge in path {
        chain.push(label(edge.owner));
        hit.evidence
            .push(g.cite(edge.owner, g.call(edge).line, "via_call"));
    }
    chain.push(label(site));
    hit.summary = format!("Possible path {}. {}", chain.join(" → "), hit.summary);
    hit.check = format!(
        "Confirm the bindings and trace this path from {}. {}",
        chain[0], hit.check
    );
    Some(hit.finish())
}

pub(super) fn find(g: &Graph<'_>, root: Site, task: &Task) -> Option<Finding> {
    let entry = &g.function(root).name;
    if task.lookup
        || task.quiet()
        || task.location().is_some()
        || task.text.trim_matches(['`', '?', '.', '(', ')']) == entry.to_lowercase()
        || !eligible(g, root)
        || cyclic(g, root, &[])
    {
        return None;
    }
    let mut best = None;
    let mut score = 0;
    let mut queue = VecDeque::from([(root, Vec::new())]);
    while let Some((owner, path)) = queue.pop_front() {
        let f = g.function(owner);
        if f.calls.len() > DELEGATION_CALLS {
            continue;
        }
        for (index, call) in f.calls.iter().enumerate() {
            let edge = Edge { owner, index };
            if !delegates(g, edge) {
                continue;
            }
            let Some(site) = g.single_target(owner, &call.name) else {
                continue;
            };
            let leaf = g.function(site);
            if (leaf.calls.is_empty() && leaf.growth.is_empty() && leaf.work.is_empty())
                || leaf.calls.len() > LEAF_CALLS
                || !eligible(g, site)
                || !bound(g, edge, site)
            {
                continue;
            }
            let mut via = path.clone();
            via.push(edge);
            if cyclic(g, site, &via) {
                continue;
            }
            let join = |hit| attach(g, site, &via, hit);
            // One call cannot be a local pair. An unbounded incoming list is
            // unnecessary for finding an outgoing peer.
            let candidate = super::growth::find(g, site)
                .or_else(|| super::scan::strong(g, site))
                .and_then(join)
                .or_else(|| {
                    (leaf.calls.len() >= 2)
                        .then(|| repetition::find(g, site, task))
                        .flatten()
                        .and_then(join)
                })
                .or_else(|| super::avoid::local(g, site).and_then(join))
                .or_else(|| super::interaction::find(g, site).and_then(join))
                .or_else(|| {
                    if g.callers.get(leaf.name.as_str())?.len() > 32 {
                        return None;
                    }
                    reuse::find(g, site, task).and_then(join)
                })
                .or_else(|| {
                    task.metric()?;
                    let local = task.selected(&leaf.name);
                    probe::find(g, site, &local).and_then(join)
                });
            if let Some(hit) = candidate
                && strength(&hit) > score
            {
                score = strength(&hit);
                if score == GROWTH {
                    return Some(hit);
                }
                best = Some(hit);
            }
            if via.len() < HOPS {
                queue.push_back((site, via));
            }
        }
    }
    if score != 0
        && score < SHARED
        && probe::find(g, root, task).is_some_and(|hit| strength(&hit) >= score)
    {
        return None;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::MAX_EVIDENCE, snapshot::fixture};

    fn ask(files: &[(&str, &str)], root: &str, task: &str) -> Option<Finding> {
        let snapshot = fixture(files);
        let g = Graph::new(&snapshot);
        find(&g, g.definitions[root][0], &Task::new(task, Some(root)))
    }

    fn roles(hit: &Finding) -> Vec<(&str, &str, u32)> {
        hit.evidence
            .iter()
            .map(|e| (e.role.as_str(), e.symbol.as_str(), e.line))
            .collect()
    }

    const PAIR: &str = "def decode(frame): return frame
def assemble(frame, other):
    left = decode(frame)
    return left, decode(frame)
";

    #[test]
    fn a_rare_return_route_keeps_both_calls_and_the_ordered_path() {
        let source = format!(
            "{PAIR}def hydrate(packet): return assemble(packet, packet)
def regular(packet): return packet
def receive(packet, retry):
    if retry:
        return hydrate(packet)
    return regular(packet)
"
        );
        let check = |text: &str| ask(&[("net.py", text)], "receive", "Investigate retries");
        let hit = check(&source).unwrap();
        assert_eq!(
            (hit.kind.as_str(), hit.standing.as_str()),
            ("repeat", "hypothesis")
        );
        assert_eq!(
            roles(&hit),
            [
                ("first_call", "assemble", 3),
                ("second_call", "assemble", 4),
                ("candidate_definition", "decode", 1),
                ("via_call", "receive", 9),
                ("via_call", "hydrate", 5),
            ]
        );
        assert!(hit.summary.contains("receive") && hit.summary.contains("hydrate"));
        assert!(hit.check.contains("receive") && hit.objection.contains("fresh"));
        assert_eq!(hit.id, hit.clone().finish().id);
        assert_ne!(
            hit.id,
            check(&source.replace("if retry:", "if not retry:"))
                .unwrap()
                .id
        );
        for changed in [
            source.replace("left, decode(frame)", "left, decode(other)"),
            source.replace("return left", "frame = other\n    return left"),
            source.replace("return hydrate(packet)", "return packet"),
        ] {
            assert!(check(&changed).is_none(), "{changed}");
        }
    }

    #[test]
    fn the_first_hop_is_a_live_input_even_when_the_core_is_unchanged() {
        let entry = "from .decode import assemble\ndef receive(frame):\n    return assemble(frame, frame)\n";
        let check = |text: &str| {
            ask(
                &[("pkg/decode.py", PAIR), ("pkg/api.py", text)],
                "receive",
                "Repair packets",
            )
        };
        let hit = check(entry).unwrap();
        let changed = check(&entry.replace("return assemble", "\n    return assemble")).unwrap();
        assert_ne!(hit.id, changed.id);
        assert_eq!(&hit.evidence[..3], &changed.evidence[..3]);
        assert_eq!(roles(&changed)[3], ("via_call", "receive", 4));
        assert_eq!(changed.evidence[3].path, "pkg/api.py");
        assert_eq!(hit, check(entry).unwrap());
    }

    #[test]
    fn opposite_arms_remain_a_contrast_across_languages() {
        for (file, source) in [
            (
                "code.ts",
                "function decode(x:number){return x}
function assemble(x:number){return x ? decode(x) : decode(x)}
export function receive(x:number){return assemble(x)}",
            ),
            (
                "code.js",
                "function decode(x){return x}
function assemble(x){if(x){return decode(x)}else{return decode(x)}}
const receive = (x) => assemble(x);",
            ),
            (
                "code.rs",
                "fn decode(x:i32)->i32{x}
fn assemble(x:i32)->i32{if x>0 {decode(x)} else {decode(x)}}
pub fn receive(x:i32)->i32{assemble(x)}",
            ),
        ] {
            let hit = ask(&[(file, source)], "receive", "Review routing")
                .unwrap_or_else(|| panic!("{file}"));
            assert_eq!(hit.kind, "contrast");
            assert_eq!(
                roles(&hit),
                [
                    ("condition", "assemble", 2),
                    ("alternative_call", "assemble", 2),
                    ("alternative_call", "assemble", 2),
                    ("candidate_definition", "decode", 1),
                    ("via_call", "receive", 3),
                ]
            );
        }
    }

    #[test]
    fn a_peer_must_share_the_reached_operations_own_call() {
        let text = "def convert(item, strict): return item
def package(item):
    if private_policy(item):
        return convert(item, True)
def preview(item): return convert(item, False)
def send(item): return package(item)
";
        let hit = ask(&[("codec.py", text)], "send", "Review sending").unwrap();
        assert_eq!(hit.kind, "reuse");
        assert_eq!(
            roles(&hit),
            [
                ("call", "package", 4),
                ("peer_call", "preview", 5),
                ("candidate_definition", "convert", 1),
                ("guard", "package", 3),
                ("via_call", "send", 6),
            ]
        );
        assert!(
            !serde_json::to_string(&hit)
                .unwrap()
                .contains("private_policy")
        );
        assert!(hit.objection.to_lowercase().contains("argument"));
        let unrelated = "def package(x): return external(x)
def send(x): return package(x)
def other(x):
    tmp = package(x)
    return package(x)
def backup(x): return package(x)
";
        assert!(ask(&[("codec.py", unrelated)], "send", "Review sending").is_none());
    }

    #[test]
    fn performance_questions_need_a_concrete_boundary_and_the_metric() {
        let source = "def fetch(key): return key
def assemble(keys):
    for key in keys:
        fetch(key)
def receive(keys): return assemble(keys)
";
        let check = |text: &str, task: &str| ask(&[("work.py", text)], "receive", task);
        let hit = check(source, "Reduce latency").unwrap();
        assert_eq!(
            (hit.kind.as_str(), hit.standing.as_str()),
            ("probe", "question")
        );
        assert_eq!(
            roles(&hit),
            [
                ("target", "assemble", 2),
                ("boundary_call", "fetch", 4),
                ("loop", "assemble", 3),
                ("candidate_definition", "fetch", 1),
                ("via_call", "receive", 5),
            ]
        );
        assert!(check(source, "Review").is_none());
        let materialize = "def read_all(xs): return list(xs)
def unpack(xs): return read_all(xs)
def receive(xs): return unpack(xs)
";
        let hit = check(materialize, "Reduce memory usage").unwrap();
        assert_eq!(
            roles(&hit),
            [
                ("target", "read_all", 1),
                ("materialization", "list", 1),
                ("via_call", "receive", 3),
                ("via_call", "unpack", 2),
            ]
        );
        assert!(
            check(
                &materialize.replace("list(xs)", "opaque(xs)"),
                "Reduce latency"
            )
            .is_none()
        );
        for fake in [
            materialize.replace("list(xs)", "custom.list(xs)"),
            materialize.replace("return list(xs)", "list = external\n    return list(xs)"),
            format!("from custom import list\n{materialize}"),
            format!("def list(data): return 1\n{materialize}"),
        ] {
            assert!(check(&fake, "Reduce memory usage").is_none(), "{fake}");
        }
        assert!(
            check(
                &materialize.replace("return unpack(xs)", "return read_all(xs)"),
                "Reduce latency"
            )
            .is_none()
        );
    }

    #[test]
    fn a_deferred_body_is_not_the_reached_operations_own_work() {
        let source = "function convert(x){return x}
function build(x){
    return () => {
        const first = convert(x);
        return convert(x);
    }
}
function receive(x){return build(x)}";
        assert!(ask(&[("app.js", source)], "receive", "Review").is_none());
    }

    #[test]
    fn proof_has_priority_over_extra_assertions_at_the_evidence_limit() {
        let source = "def convert(item, strict): return item
def package(item):
    if item: return convert(item, True)
def preview(item):
    if not item: return convert(item, False)
def prepare(item): return package(item)
def send(item): return prepare(item)";
        let tests = "def test_package(): assert package(1)
def test_preview(): assert preview(0)
def test_convert(): assert convert(1, True)";
        let hit = ask(
            &[("codec.py", source), ("tests/test_codec.py", tests)],
            "send",
            "Review packaging",
        )
        .unwrap();
        assert_eq!(hit.evidence.len(), MAX_EVIDENCE);
        assert_eq!(
            hit.evidence
                .iter()
                .map(|e| e.role.as_str())
                .collect::<Vec<_>>(),
            [
                "call",
                "peer_call",
                "candidate_definition",
                "guard",
                "guard",
                "assertion",
                "via_call",
                "via_call"
            ]
        );
        assert!(hit.check.contains(&hit.evidence[5].symbol));
    }

    #[test]
    fn no_navigation_cycles_deferred_callbacks_unrelated_siblings_or_wide_fanout() {
        let direct = "def receive(x): return assemble(x, x)";
        for prompt in ["Where is receive?", "receive", "Locate receive"] {
            assert!(ask(&[("lib.py", &format!("{PAIR}{direct}"))], "receive", prompt).is_none());
        }
        for wrapper in [
            "def receive(x): return lambda: assemble(x, x)",
            "def receive(x):\n    if x:\n        return lambda: assemble(x, x)",
            "def receive(x): assemble(x,x); return 0",
            "def receive(x): return other.assemble(x, x)",
            "def receive(x, assemble): return assemble(x, x)",
            "def receive(x):\n    assemble = external\n    return assemble(x, x)",
            "def receive(x): return assemble(x)",
            "def receive(x):\n    assemble(x, x)\n    return unrelated(x)",
            "def receive(x):\n    stage1(x)\n    stage2(x)\n    stage3(x)\n    stage4(x)\n    return assemble(x,x)",
            "def receive(x): return next_step(x)\ndef next_step(x): return step_three(x)\ndef step_three(x): return assemble(x, x)",
            "def receive(x): return assemble(x,x)\ndef assemble(x,y): return x",
            "def receive(x): return assemble(x,x)\ndef broken(",
        ] {
            let source = format!("{PAIR}{wrapper}");
            assert!(
                ask(&[("lib.py", &source)], "receive", "Review").is_none(),
                "{wrapper}"
            );
        }
        for cycle in ["receive(frame)", "assemble(frame, other)"] {
            let source = format!(
                "{}{direct}",
                PAIR.replace("left =", &format!("{cycle}\n    left ="))
            );
            assert!(ask(&[("lib.py", &source)], "receive", "Review").is_none());
        }
    }

    #[test]
    fn a_later_two_hop_repeat_outranks_nearer_reuse_and_keeps_forwarding() {
        let source = "def compress(data): return data
def compare(original, source): return compress(source)
def store(source):
    saved = compress(source)
    return compare(saved, source)
def retry_store(source): return store(source)
def send(source):
    for chunk in source:
        compress(chunk)
def deliver(source, retry):
    if not retry:
        return send(source)
    return retry_store(source)";
        let hit = ask(&[("io.py", source)], "deliver", "Improve throughput").unwrap();
        assert_eq!(hit.kind, "repeat");
        assert_eq!(
            roles(&hit),
            [
                ("first_call", "store", 4),
                ("forwarding_call", "store", 5),
                ("second_call", "compare", 2),
                ("candidate_definition", "compress", 1),
                ("via_call", "deliver", 13),
                ("via_call", "retry_store", 6),
            ]
        );
    }

    #[test]
    fn distinguish_local_imports_from_foreign_modules_and_method_receivers() {
        let ts = "function parse(x:number){return x}
export function compile(x:number){
    const saved = parse(x);
    return parse(x);
}";
        let ts_entry = "import { compile } from './codec';
export function render(x:number){return compile(x)}";
        let check = |path: &str, entry: &str| {
            ask(&[("src/page.ts", entry), (path, ts)], "render", "Review")
        };
        assert_eq!(check("src/codec.ts", ts_entry).unwrap().kind, "repeat");
        assert!(check("src/codec.ts", &ts_entry.replace("./codec", "remote/codec")).is_none());
        assert!(
            check(
                "src/codec.ts",
                &ts_entry.replace("return compile", "return this.compile")
            )
            .is_none()
        );
        assert!(check("src/codec.js", ts_entry).is_none());

        let rs = "fn parse(x:u8)->u8{x}
pub fn compile(x:u8)->u8{
    let _ = parse(x);
    parse(x)
}";
        let check_rs = |receiver: &str| {
            let entry = format!("mod codec;\npub fn render(x:u8)->u8{{{receiver}compile(x)}}");
            ask(
                &[("src/lib.rs", &entry), ("src/codec.rs", rs)],
                "render",
                "Review",
            )
        };
        assert_eq!(check_rs("codec::").unwrap().kind, "repeat");
        assert_eq!(check_rs("crate::codec::").unwrap().kind, "repeat");
        for invalid in ["foreign::codec::", "codec.", ""] {
            assert!(check_rs(invalid).is_none());
        }
    }

    #[test]
    fn check_the_binding_of_the_work_as_well_as_the_wrapper() {
        let core = "def decode(frame): return frame";
        let api = "from .frames import decode
def convert(frame):
    saved = decode(frame)
    return decode(frame)
def receive(frame): return convert(frame)";
        let check = |path: &str, source: &str| {
            ask(&[("api.py", source), (path, core)], "receive", "Review")
        };
        assert_eq!(check("frames.py", api).unwrap().kind, "repeat");
        assert!(check("other/frames.py", api).is_none());
        assert!(check("frames.py", &api.replace(".frames", "remote.frames")).is_none());
        assert!(
            check(
                "frames.py",
                &api.replace("saved =", "decode = external\n    saved =")
            )
            .is_none()
        );
        assert!(
            check(
                "frames.py",
                &api.replace("saved =", "receive(frame)\n    saved =")
            )
            .is_none()
        );
    }

    #[test]
    fn a_same_named_function_in_another_module_does_not_establish_a_route() {
        for (path, import) in [
            ("app/core.py", ""),
            ("app/core.py", "from remote.core import assemble"),
            ("app/core.py", "from .core import other as assemble"),
            ("remote/core.py", "from remote.core import assemble"),
            ("app/test_core.py", "from .test_core import assemble"),
            ("app/core.py", "from .elsewhere import assemble"),
        ] {
            let entry = format!("{import}\ndef receive(x): return assemble(x,x)");
            assert!(
                ask(&[("app/api.py", &entry), (path, PAIR)], "receive", "Review").is_none(),
                "{path} {import}"
            );
        }
    }
}
