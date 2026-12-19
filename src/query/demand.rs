//! A sorted result might be needed in full but built twice. Check a
//! concrete call triangle before suggesting that a caller take a prefix.
use super::{Edge, Finding, Graph, Site, Task, routes, scan};
use crate::facts::Function;
use crate::facts::Pack;

fn read<'a>(f: &'a Function, arg: &'a str, line: u32) -> Option<(usize, &'a str, Option<u32>)> {
    let name = arg.strip_prefix('&').unwrap_or(arg).trim();
    let args = &f.signature.as_ref()?.parameters;
    let param = |name: &str| {
        args.iter()
            .position(|x| x == name)
            .filter(|_| !f.writes.iter().any(|(l, x)| *l <= line && x == name))
    };
    if let Some(i) = param(name) {
        return Some((i, "", None));
    }
    if let Some((base, _)) = name.split_once('.') {
        let suffix = &name[base.len()..];
        if suffix.ends_with(".borrow()") || suffix.ends_with(".as_ref()") {
            let (receiver, _) = name.rsplit_once('.')?;
            if receiver.split('.').all(|part| {
                !part.is_empty() && part.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            }) {
                return Some((param(base)?, suffix, None));
            }
        }
    }
    let alias = f.aliases.iter().find(|a| a.name == name && a.line < line)?;
    if f.writes
        .iter()
        .filter(|(l, x)| *l <= line && x == name)
        .count()
        != 1
    {
        return None;
    }
    Some((param(&alias.base)?, &alias.access, Some(alias.line)))
}

struct Route {
    first: Edge,
    via: Edge,
    second: Edge,
    direct_read: Option<u32>,
    helper_read: Option<u32>,
}

fn route(g: &Graph<'_>, target: Site, focus: Site, prior: Option<(Site, Site)>) -> Option<Route> {
    let calls = g
        .nearby_callers(target)
        .take(64)
        .filter(|e| {
            let c = g.call(*e);
            c.receiver.is_none()
                && (c.assigned || prior.is_some())
                && c.args.len() == 1
                && !c.deferred
                && routes::eligible(g, e.owner)
                && routes::resolve(g, *e) == Ok(target)
        })
        .collect::<Vec<_>>();
    for &first in &calls {
        let a = g.call(first);
        let from = g.function(first.owner);
        let Some((slot, access, l1)) = read(from, &a.args[0], a.line) else {
            continue;
        };
        for &second in &calls {
            if first.owner == second.owner
                || prior.is_some_and(|pair| pair != (first.owner, second.owner))
                || ![first.owner, second.owner, target].contains(&focus)
            {
                continue;
            }
            let b = g.call(second);
            let helper = g.function(second.owner);
            let Some((forwarded, access2, l2)) = read(helper, &b.args[0], b.line) else {
                continue;
            };
            if access != access2 {
                continue;
            }
            for (index, c) in from.calls.iter().enumerate().take(96) {
                if c.deferred
                    || c.receiver.is_some()
                    || c.line <= a.line
                    || a.region != 0 && a.region != c.region
                    || c.args.get(forwarded) != from.signature.as_ref()?.parameters.get(slot)
                    || from
                        .writes
                        .iter()
                        .any(|(line, name)| *line <= c.line && Some(name) == c.args.get(forwarded))
                    || routes::resolve(
                        g,
                        Edge {
                            owner: first.owner,
                            index,
                        },
                    ) != Ok(second.owner)
                {
                    continue;
                }
                return Some(Route {
                    first,
                    via: Edge {
                        owner: first.owner,
                        index,
                    },
                    second,
                    direct_read: l1,
                    helper_read: l2,
                });
            }
        }
    }
    None
}

fn triangle(g: &Graph<'_>, target: Site, focus: Site, task: &Task) -> Option<Finding> {
    let builder = g.function(target);
    let order = builder.ordering.as_ref()?;
    let Route {
        first,
        via,
        second,
        direct_read: l1,
        helper_read: l2,
    } = route(g, target, focus, None)?;
    let (a, b, c) = (g.call(first), g.call(second), g.call(via));
    let (from, helper) = (g.function(first.owner), g.function(second.owner));
    let mut proof = vec![
        g.cite(target, order.collect, "materialization"),
        g.cite(target, order.sort, "ordering"),
        g.cite(target, order.project, "projection"),
        g.cite(first.owner, a.line, "first_call"),
        g.cite(first.owner, c.line, "via_call"),
        g.cite(second.owner, b.line, "second_call"),
    ];
    for (s, line) in [(first.owner, l1), (second.owner, l2)] {
        if let Some(line) = line {
            proof.push(g.cite(s, line, "read_binding"))
        }
    }
    if proof.len() == crate::model::MAX_EVIDENCE
        && let Some((_, lo, hi)) = task.location()
    {
        // Keep all three calls and both receiver bindings. The sort
        // and final projection still identify the ordered producer.
        let omit = if (lo..=hi).contains(&order.collect) && focus == target {
            2
        } else {
            0
        };
        proof.remove(omit);
    }
    Some(scan::question(
        "repeated_order",
        format!(
            "{} collects, sorts by key and projects an order. {} calls it before {} which can request it again from the same parameter path.",
            builder.name, from.name, helper.name
        ),
        "Build the order only in branches that need it. Pass it to the second operation if state is unchanged. For a small fixed key domain, compare stable buckets with sorting.",
        "The second read may need fresh state. A prefix can lose a later higher-priority item or a selection endpoint. Reusing a borrow across mutation can fail.",
        "Count full builds and key evaluations for a no-op, a range and all items. Change priorities without changing length. Compare selected identities, equal-key order and memory on small and large inputs.",
        proof,
    ))
}
fn matches(g: &Graph<'_>, focus: Site, task: &Task, hit: &Finding) -> bool {
    task.location().is_none_or(|(_, lo, hi)| {
        hit.evidence.iter().any(|e| {
            e.path == g.doc(focus).path
                && e.symbol == g.function(focus).name
                && (lo..=hi).contains(&e.line)
        })
    })
}
pub(super) fn find(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    if g.pack(s) != Pack::Rust || g.test_only(s) || g.doc(s).entry.syntax.incomplete {
        return None;
    }
    let f = g.function(s);
    if f.key_order.is_some()
        && let Some(hit) = alternate(g, s, task)
    {
        return Some(hit);
    }
    if let Some(p) = &f.partition {
        let proof = vec![
            g.cite(s, f.start, "target"),
            g.cite(s, p.outer, "outer_loop"),
            g.cite(s, p.filter, "key_match"),
            g.cite(s, p.collect, "materialization"),
        ];
        let hit = scan::question(
            "partitions",
            format!(
                "{} filters {} against the current outer key and collects a group inside the loop.",
                f.name, p.input
            ),
            "Can a single traversal populate stable buckets or a key index and leave the outer loop to choose presentation order?",
            "The input or key can change between groups. The predicate may have effects. Buckets retain memory and duplicate outer keys can repeat outputs.",
            "Vary group count and item count separately. Count predicate calls and compare empty groups, duplicate keys, order, selected identities and peak memory.",
            proof,
        );
        if matches(g, s, task, &hit) {
            return Some(hit);
        }
    }
    if !routes::eligible(g, s) {
        return None;
    }
    if let Some(order) = &f.ordering {
        if let Some(hit) = triangle(g, s, s, task)
            && matches(g, s, task, &hit)
        {
            return Some(hit);
        }
        let hit = scan::question(
            "ordered_projection",
            format!(
                "{} collects a vector, orders by a key and then projects a field.",
                f.name
            ),
            "Check whether another caller already prepares this order. For a small bounded key domain compare stable grouping in one pass.",
            "A full ordering or a tie rule can be required. Keys can change between reads.",
            "Count classifications, vary equal keys and mutate one priority at constant length. Compare the full projected sequence and memory.",
            vec![
                g.cite(s, f.start, "target"),
                g.cite(s, order.collect, "materialization"),
                g.cite(s, order.sort, "ordering"),
                g.cite(s, order.project, "projection"),
            ],
        );
        return matches(g, s, task, &hit).then_some(hit);
    }
    for (index, c) in f.calls.iter().enumerate().take(96) {
        if c.assigned
            && c.args.len() == 1
            && c.receiver.is_none()
            && let Ok(target) = routes::resolve(g, Edge { owner: s, index })
            && g.function(target).ordering.is_some()
            && let Some(hit) = triangle(g, target, s, task)
            && matches(g, s, task, &hit)
        {
            return Some(hit);
        }
    }
    None
}

fn alternate(g: &Graph<'_>, site: Site, task: &Task) -> Option<Finding> {
    let f = g.function(site);
    let left = f.key_order.as_ref()?;
    if task.location().is_some_and(|(_, lo, hi)| {
        ![left.build, left.sort, left.output]
            .iter()
            .any(|l| (lo..=hi).contains(l))
    }) {
        return None;
    }
    let mut found = None;
    for (file, d) in g.snapshot.files.iter().enumerate() {
        if !d.path.ends_with(".rs") || d.entry.syntax.incomplete {
            continue;
        }
        for (function, other) in d.entry.syntax.functions.iter().enumerate() {
            let Some(right) = other.key_order.as_ref() else {
                continue;
            };
            let peer = Site { file, function };
            if left.signature != right.signature
                || left.cached == right.cached
                || f.name == other.name
                || g.test_only(peer)
            {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(peer)
        }
    }
    let peer = found?;
    let other = g.function(peer);
    let right = other.key_order.as_ref()?;
    let (cached, ordinary) = if left.cached { (f, other) } else { (other, f) };
    Some(scan::question(
        "ordering_policy",
        format!(
            "{} and {} build a vector from the same input position and return its iterator. {} uses cached keys.",
            f.name, other.name, cached.name
        ),
        "Compare both existing ordering policies before adding a cache. Measure calls to the key function separately from the full sort.",
        "Caching keys changes call count and can change effect order or failure timing. It costs memory and may lose on small or cheap inputs.",
        &format!(
            "Compare {} with {} on equal keys, empty inputs and expensive keys. Verify exact order and callback traces, then measure peak memory and elapsed time.",
            ordinary.name, cached.name
        ),
        [
            g.cite(site, f.start, "target"),
            g.cite(site, left.build, "materialization"),
            g.cite(site, left.sort, "ordering"),
            g.cite(site, left.output, "projection"),
            g.cite(peer, other.start, "alternative_definition"),
            g.cite(peer, right.build, "peer_materialization"),
            g.cite(peer, right.sort, "peer_operation"),
            g.cite(peer, right.output, "peer_output"),
        ]
        .into_iter()
        .skip(usize::from(task.location().is_some()))
        .collect(),
    ))
}

/// A proposal may replace sorting with another algorithm or pass a prepared
/// result to a fallback path. Rebind the specific callers even if the sort
/// observation is gone. Surviving syntax does not prove the fallback runs.
pub(crate) fn changed(
    before: &crate::snapshot::Snapshot,
    after: &crate::snapshot::Snapshot,
    hit: &Finding,
) -> Option<Vec<crate::model::Evidence>> {
    let old = Graph::new(before);
    let g = Graph::new(after);
    let mut changed = false;
    let mut locate = |role: &str| {
        let e = hit.evidence.iter().find(|e| e.role == role)?;
        let file = before
            .files
            .binary_search_by(|d| d.path.cmp(&e.path))
            .ok()?;
        let former = old.containing(file, e.line)?;
        let f = old.function(former);
        if f.name != e.symbol {
            return None;
        }
        let mut matches = g
            .definitions
            .get(f.name.as_str())?
            .iter()
            .copied()
            .filter(|&t| g.doc(t).path == e.path && g.function(t).owner == f.owner);
        let current = matches.next()?;
        if matches.next().is_some() || !routes::eligible(&g, current) {
            return None;
        }
        let new = g.function(current);
        changed |=
            old.doc(former).range(f.start, f.end) != g.doc(current).range(new.start, new.end);
        Some(current)
    };
    let target = locate("ordering")?;
    let caller = locate("first_call")?;
    let helper = locate("second_call")?;
    if !changed {
        return None;
    }
    let r = route(&g, target, caller, Some((caller, helper)))?;
    let last = g.call(r.second);
    let mut evidence = vec![
        g.cite(caller, g.call(r.first).line, "proposed_first_call"),
        g.cite(caller, g.call(r.via).line, "proposed_handoff"),
        g.cite(helper, last.line, "proposed_second_call"),
        g.cite(target, g.function(target).start, "proposed_builder"),
    ];
    for (s, line) in [(caller, r.direct_read), (helper, r.helper_read)] {
        if let Some(line) = line {
            evidence.push(g.cite(s, line, "proposed_read"))
        }
    }
    if let Some(&guard) = last.guards.last() {
        evidence.push(g.cite(helper, guard, "check_guard"))
    }
    Some(evidence)
}
