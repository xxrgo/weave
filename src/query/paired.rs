//! Compare the final operation on a returned local, or separate decisions
//! made while walking the same source. Neither comparison resolves identity.
use super::{Edge, Finding, Graph, Site, routes, scan};
use crate::{facts::Call, model::Evidence, snapshot::Snapshot};

fn terminal(g: &Graph<'_>, edge: Edge) -> bool {
    let c = g.call(edge);
    let Some(receiver) = c.receiver.as_deref() else {
        return false;
    };
    let f = g.function(edge.owner);
    if c.deferred
        || !c.guards.is_empty()
        || c.loop_line.is_some()
        || c.line >= f.end
        || c.args.len() < 2
        || !c.args.iter().all(|s| s.parse::<i64>().is_ok())
        || !receiver.chars().all(|x| x.is_alphanumeric() || x == '_')
    {
        return false;
    }
    let doc = g.doc(edge.owner);
    let Some((_, args)) = doc
        .line(c.line)
        .trim_end_matches(';')
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .filter(|(head, _)| *head == format!("{receiver}.{}", c.name))
    else {
        return false;
    };
    args.split(',')
        .map(str::trim)
        .eq(c.args.iter().map(String::as_str))
        && doc.line(c.line + 1).trim_end_matches(';') == format!("return {receiver}")
}
fn parallel(g: &Graph<'_>, s: Site) -> Option<Finding> {
    let f = g.function(s);
    let edge = Edge {
        owner: s,
        index: f.calls.len().checked_sub(1)?,
    };
    if !terminal(g, edge) {
        return None;
    }
    let c = g.call(edge);
    let mut proof = vec![g.cite(s, c.line, "call"), g.cite(s, c.line + 1, "result")];
    for &other in g.callers.get(&c.name)?.iter().take(256) {
        let t = other.owner;
        if t.file == s.file
            || g.family(t) != g.family(s)
            || g.call(other).args != c.args
            || g.doc(t).entry.syntax.incomplete
            || g.test_only(t)
            || !terminal(g, other)
        {
            continue;
        }
        proof.push(g.cite(t, g.call(other).line, "peer_call"));
        if proof.len() == 7 {
            break;
        }
    }
    if proof.len() == 2 {
        return None;
    }
    Some(scan::question(
        "parallel_result",
        format!(
            "{} and a function in another file call {} with the same numeric arguments immediately before returning the receiver.",
            f.name, c.name
        ),
        "Check whether the callers need the same boundary rule. Compare the other results before changing just one.",
        "Matching syntax can hide different receiver types, units or intended limits. The call may have effects beyond its result.",
        "Run the same boundary input through each path and a nearby control. Check identity, input mutation, errors and effect order.",
        proof,
    ))
}
fn passes(g: &Graph<'_>, s: Site) -> Option<Finding> {
    let f = g.function(s);
    let [a, b] = f.visits.as_slice() else {
        return None;
    };
    if a.input != b.input || a.line >= b.line {
        return None;
    }
    let action = |v: &crate::facts::Visit| -> Option<&Call> {
        let item = v.item.as_ref()?;
        f.calls
            .iter()
            .find(|c| c.loop_line == Some(v.line) && !c.deferred && c.args.contains(item))
    };
    let x = action(a)?;
    let y = action(b)?;
    if x.name == y.name || x.line >= b.line {
        return None;
    }
    let mut evidence = vec![
        g.cite(s, a.line, "outer_loop"),
        g.cite(s, x.line, "first_call"),
        g.cite(s, b.line, "second_loop"),
        g.cite(s, y.line, "second_call"),
    ];
    // Guards inside a loop can be stopping predicates. A guard outside
    // either loop can decide whether that traversal runs at all.
    if let Some(&line) = [(x, a.line), (y, b.line)]
        .into_iter()
        .find_map(|(call, start)| {
            call.guards
                .iter()
                .rev()
                .find(|&&at| at < start && g.condition(s, at))
        })
    {
        evidence.push(g.cite(s, line, "condition"));
        return Some(scan::question(
            "guarded_loops",
            format!(
                "{} has loops over the same expression. Check the condition at line {line} before assuming both run.",
                f.name
            ),
            &format!(
                "Trace {} and {} separately. For repeated requests, could the active path reuse a prepared input?",
                x.name, y.name
            ),
            "The loops may be alternatives. Preparation can cost more on one request or become invalid when inputs or policy change.",
            "Count calls on each route. Include construction, change one input, and compare ordered results and errors with a fresh run.",
            evidence,
        ));
    }
    Some(scan::question(
        "separate_passes",
        format!(
            "{} passes items from the same collection expression to {} and {} in separate loops.",
            f.name, x.name, y.name
        ),
        "Compare the two stopping rules before combining passes. Can an early decision skip the second operation entirely?",
        "The source may change. Combining predicates per item can change which items must pass, error timing and side effects.",
        "Try empty input, then two items where only one satisfies the second predicate. Reverse them and compare results, call order and retained memory.",
        evidence,
    ))
}
pub(super) fn find(g: &Graph<'_>, s: Site) -> Option<Finding> {
    if g.test_only(s) || g.doc(s).entry.syntax.incomplete {
        return None;
    }
    passes(g, s).or_else(|| parallel(g, s)).or_else(|| {
        let [c] = g.function(s).calls.as_slice() else {
            return None;
        };
        if c.deferred || !c.guards.is_empty() {
            return None;
        }
        let dest = routes::resolve(g, Edge { owner: s, index: 0 }).ok()?;
        if g.test_only(dest) || g.doc(dest).entry.syntax.incomplete {
            return None;
        }
        let mut hit = passes(g, dest)?;
        hit.evidence.insert(0, g.cite(s, c.line, "entry_call"));
        Some(hit.finish())
    })
}

pub(crate) fn remaining(old: &Snapshot, new: &Snapshot, h: &Finding) -> Vec<Evidence> {
    let unchanged = |e: &Evidence| {
        let get = |s: &Snapshot| s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok();
        get(old)
            .zip(get(new))
            .map(|(a, b)| old.files[a].text == new.files[b].text)
    };
    let mut out = vec![];
    if h.evidence
        .iter()
        .any(|e| matches!(e.role.as_str(), "call" | "peer_call") && unchanged(e) == Some(false))
    {
        for e in h.evidence.iter().filter(|e| {
            matches!(e.role.as_str(), "call" | "peer_call") && unchanged(e) == Some(true)
        }) {
            let mut other = e.clone();
            other.role = "unchanged_result".into();
            out.push(other)
        }
    }
    out
}
