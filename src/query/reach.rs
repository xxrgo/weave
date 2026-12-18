//! Discover a live intervention first. Attach independent, still-current
//! task checks to paths through it. No reported premise is created here.
use super::{Edge, Finding, Graph, Site, Task, boundary, growth, through};
use crate::{
    facts::ValueFlow,
    model::{Affected, MAX_EVIDENCE},
    snapshot::Snapshot,
};
use std::collections::{BTreeMap, BTreeSet};

type Entries<'a> = BTreeMap<Site, Vec<&'a Affected>>;
fn entries<'a>(g: &Graph<'_>, goals: &'a [Affected]) -> Entries<'a> {
    let mut out = Entries::new();
    for goal in goals {
        let e = &goal.entry;
        let Some(defs) = g.definitions.get(e.symbol.as_str()) else {
            continue;
        };
        if defs.len() > 16 {
            continue;
        }
        for &site in defs {
            if g.doc(site).path == e.path
                && g.function(site).start == e.line
                && super::routes::eligible(g, site)
            {
                out.entry(site).or_default().push(goal);
            }
        }
    }
    out
}

fn returned_target(g: &Graph<'_>, site: Site) -> Option<Site> {
    let f = g.function(site);
    let [c] = f.calls.as_slice() else { return None };
    if !(c.returned || c.assigned && !f.forwarding.is_empty())
        || c.deferred
        || c.loop_line.is_some()
        || c.choice.is_some()
        || !c.guards.is_empty()
        || !f.guards.is_empty()
        || !f.loops.is_empty()
        || !f.writes.is_empty() && f.forwarding.is_empty()
        || !super::routes::eligible(g, site)
    {
        return None;
    }
    super::routes::resolve(
        g,
        Edge {
            owner: site,
            index: 0,
        },
    )
    .ok()
}

/// Follow only a unique returned call in a simple adapter. A callback
/// registration, unresolved import or possible alternate arm stops the watch.
pub(crate) fn returned(
    snapshot: &Snapshot,
    path: &str,
    selector: &str,
    depth: u8,
) -> Option<(String, String)> {
    if !(1..=2).contains(&depth) {
        return None;
    }
    let g = Graph::new(snapshot);
    let file = snapshot
        .files
        .binary_search_by(|d| d.path.as_str().cmp(path))
        .ok()?;
    let mut functions = snapshot.files[file]
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| f.selected_by(selector));
    let mut site = Site {
        file,
        function: functions.next()?.0,
    };
    if functions.next().is_some() || !super::routes::eligible(&g, site) {
        return None;
    }
    let mut seen = BTreeSet::from([site]);
    for _ in 0..depth {
        site = returned_target(&g, site)?;
        if !seen.insert(site) {
            return None;
        }
    }
    let f = g.function(site);
    let name = f
        .owner
        .as_ref()
        .map_or_else(|| f.name.clone(), |o| format!("{o}::{}", f.name));
    Some((g.doc(site).path.clone(), name))
}

/// A prior option is user-supplied. Confirm that the proposed source
/// actually returns a call to that definition before asking about adoption.
pub(crate) fn proposed_use(
    before: &Snapshot,
    after: &Snapshot,
    notes: &crate::foundations::Foundations,
) -> Option<crate::model::ProposedUse> {
    let option = notes.reasoning.alternative_evidence.first()?;
    let old = Graph::new(before);
    let new = Graph::new(after);
    let locate = |e: &crate::model::Evidence| {
        if e.basis != "syntax" {
            return None;
        }
        let i = before
            .files
            .binary_search_by(|d| d.path.cmp(&e.path))
            .ok()?;
        let site = old.containing(i, e.line)?;
        let f = old.function(site);
        (f.start == e.line && f.name == e.symbol && super::routes::eligible(&old, site))
            .then_some(site)
    };
    let candidate = locate(option)?;
    notes.architecture.evidence.iter().find_map(|e| {
        let source = locate(e)?;
        if source == candidate || returned_target(&old, source) == Some(candidate) {
            return None;
        }
        let file = after.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
        if before.files[source.file].entry.digest == after.files[file].entry.digest {
            return None;
        }
        let f = old.function(source);
        let function = after.files[file]
            .entry
            .syntax
            .functions
            .iter()
            .position(|n| n.name == f.name && n.owner == f.owner)?;
        let owner = Site { file, function };
        let to = returned_target(&new, owner)?;
        let target = new.function(to);
        if new.doc(to).path != option.path
            || target.name != option.symbol
            || target.owner != old.function(candidate).owner
        {
            return None;
        }
        Some(crate::model::ProposedUse {
            call: new.cite(owner, new.function(owner).calls[0].line, "proposed_call"),
            target: new.cite(to, target.start, "reported_option"),
        })
    })
}

/// Rebind both sides independently. A disappearing question alone is
/// insufficient, as is a call to a namesake in another module.
pub(crate) fn branch_change(
    before: &Snapshot,
    after: &Snapshot,
    hit: &Finding,
) -> Option<crate::model::BranchChange> {
    let peer = hit.evidence.iter().find(|e| e.role == "peer_call")?;
    let guard = hit
        .evidence
        .iter()
        .find(|e| e.role == "guard" && e.path == peer.path && e.symbol == peer.symbol)?;
    let old = Graph::new(before);
    let new = Graph::new(after);
    let file = before
        .files
        .binary_search_by(|d| d.path.cmp(&peer.path))
        .ok()?;
    let site = old.containing(file, peer.line)?;
    let f = old.function(site);
    if f.name != peer.symbol
        || f.calls.len() != 2
        || !super::peers::choice(&old, site)?.evidence.contains(guard)
    {
        return None;
    }
    let next_file = after
        .files
        .binary_search_by(|d| d.path.cmp(&peer.path))
        .ok()?;
    let function = after.files[next_file]
        .entry
        .syntax
        .functions
        .iter()
        .position(|n| n.name == f.name && n.owner == f.owner)?;
    let caller = Site {
        file: next_file,
        function,
    };
    let next = new.function(caller);
    let [call] = next.calls.as_slice() else {
        return None;
    };
    if !super::routes::eligible(&new, caller)
        || !call.returned
        || call.deferred
        || call.choice.is_some()
        || !next.guards.is_empty()
        || !next.loops.is_empty()
        || !next.writes.is_empty()
        || next.signature != f.signature
        || call.args != f.calls[0].args
    {
        return None;
    }
    let selected = super::routes::resolve(
        &new,
        Edge {
            owner: caller,
            index: 0,
        },
    )
    .ok()?;
    let endpoints = [
        super::routes::resolve(
            &old,
            Edge {
                owner: site,
                index: 0,
            },
        )
        .ok()?,
        super::routes::resolve(
            &old,
            Edge {
                owner: site,
                index: 1,
            },
        )
        .ok()?,
    ];
    let kept = endpoints.iter().position(|&s| {
        old.doc(s).path == new.doc(selected).path
            && old.function(s).owner == new.function(selected).owner
            && old.function(s).name == new.function(selected).name
    })?;
    let lost = endpoints[1 - kept];
    Some(crate::model::BranchChange {
        guard: guard.clone(),
        displaced: old.cite(lost, old.function(lost).start, "displaced_definition"),
        proposed_call: new.cite(caller, call.line, "proposed_call"),
        selected: new.cite(
            selected,
            new.function(selected).start,
            "selected_definition",
        ),
    })
}

fn requested(g: &Graph<'_>, task: &Task) -> Option<Site> {
    if let Some((path, name)) = task.source() {
        let mut files = g
            .snapshot
            .files
            .iter()
            .enumerate()
            .filter(|(_, d)| d.path.to_lowercase() == path);
        let (file, doc) = files.next()?;
        if files.next().is_some() {
            return None;
        }
        let mut matching = doc
            .entry
            .syntax
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                task.location().map_or_else(
                    || f.selected_by(name),
                    |(_, lo, hi)| lo > 0 && lo <= hi && f.start <= lo && hi <= f.end,
                )
            });
        let (function, _) = matching.next()?;
        return matching.next().is_none().then_some(Site { file, function });
    }
    if task.scope.is_some() {
        let [site] = g.definitions.get(task.raw.as_str())?.as_slice() else {
            return None;
        };
        return Some(*site);
    }
    let mut matching = g
        .definitions
        .iter()
        .filter(|(name, _)| task.exact(name))
        .flat_map(|(_, v)| v)
        .filter(|&&s| !g.test_only(s));
    let s = *matching.next()?;
    matching.next().is_none().then_some(s)
}

/// An optimization at the entry must preserve the policy that consumes
/// its result. Carry the returned path beside the local question even if
/// the caller requested a single finding. A side call does not qualify.
pub(crate) fn attach_returned(
    snapshot: &Snapshot,
    task: &Task,
    hit: &mut Finding,
    targets: &BTreeSet<(String, u32, String)>,
) {
    if targets.is_empty()
        || task.source().is_none()
        || hit.evidence.len() + 2 > MAX_EVIDENCE
        || hit.evidence.iter().any(|e| {
            matches!(
                e.role.as_str(),
                "via_call" | "entry_call" | "callback_call" | "peer_call"
            )
        })
    {
        return;
    }
    let g = Graph::new(snapshot);
    let Some(root) = requested(&g, task) else {
        return;
    };
    if !hit.evidence.iter().any(|e| {
        e.role == "target"
            && e.path == g.doc(root).path
            && e.line == g.function(root).start
            && e.symbol == g.function(root).name
    }) {
        return;
    }
    for (dest, path) in super::routes::walk(&g, root, task).reached {
        let f = g.function(dest);
        if !targets.contains(&(g.doc(dest).path.clone(), f.start, f.name.clone()))
            || hit.evidence.len() + path.len() + 1 > MAX_EVIDENCE
            || path.iter().any(|&e| {
                let c = g.call(e);
                !c.returned
                    || !super::routes::support(&g, e).is_empty()
                    || c.choice.is_some()
                    || c.loop_line.is_some()
                    || !c.guards.is_empty()
                    || c.construction.is_some()
                    || g.function(e.owner)
                        .calls
                        .iter()
                        .filter(|c| c.returned)
                        .count()
                        != 1
            })
        {
            continue;
        }
        hit.evidence.extend(
            path.iter()
                .map(|&e| g.cite(e.owner, g.call(e).line, "returned_call")),
        );
        hit.evidence
            .push(g.cite(dest, f.start, "returned_definition"));
        hit.check
            .insert_str(0, "Verify the returned path against the recorded checks. ");
        *hit = std::mem::take(hit).finish();
        return;
    }
}

/// Revisit a recorded operation only when the selected live entry
/// supplies every hop. The caller independently resolves each record.
pub(crate) fn reported(
    snapshot: &Snapshot,
    task: &Task,
    targets: &BTreeSet<(String, u32, String)>,
) -> Option<Finding> {
    let scope = task.scope.as_ref()?;
    if targets.is_empty() || (task.anchor.is_none() && scope.paths.is_empty()) {
        return None;
    }
    let g = Graph::new(snapshot);
    let mut roots = Vec::new();
    let file_anchor = task.anchor.is_some() && snapshot.files.iter().any(|d| d.path == task.raw);
    if task.anchor.is_some() && !file_anchor {
        roots.push(requested(&g, task)?)
    } else {
        'files: for (file, d) in snapshot.files.iter().enumerate() {
            if file_anchor && d.path != task.raw || !scope.includes(&d.path) {
                continue;
            }
            for (function, f) in d.entry.syntax.functions.iter().enumerate() {
                if !f.calls.is_empty() {
                    roots.push(Site { file, function })
                }
                if roots.len() == 96 {
                    break 'files;
                }
            }
        }
    }
    for root in roots {
        for (dest, path) in super::routes::walk(&g, root, task).reached {
            let f = g.function(dest);
            if !targets.contains(&(g.doc(dest).path.clone(), f.start, f.name.clone())) {
                continue;
            }
            let mut evidence = vec![g.cite(root, g.function(root).start, "target")];
            let mut chain = vec![];
            for (i, edge) in path.iter().enumerate() {
                chain.push(g.function(edge.owner).name.as_str());
                evidence.extend(super::routes::support(&g, *edge));
                evidence.push(g.cite(
                    edge.owner,
                    g.call(*edge).line,
                    if i == 0 {
                        "entry_call"
                    } else {
                        "intermediate_call"
                    },
                ));
            }
            chain.push(&f.name);
            evidence.push(g.cite(dest, f.start, "candidate_definition"));
            if let Some((_, lo, hi)) = task.location() {
                let mut span = g.cite(root, lo, "span");
                span.end_line = Some(hi);
                evidence.push(span);
            }
            if evidence.len() > MAX_EVIDENCE {
                continue;
            }
            return Some(super::scan::question(
                "route",
                format!(
                    "Possible path {} reaches a recorded operation.",
                    chain.join(" -> ")
                ),
                "Inspect the earlier decision and the conditions for revisiting it before changing this path.",
                "Confirm the workload reaches this operation and that the earlier assumptions still hold.",
                "Verify the calls on this workload. Recheck the recorded guarantees independently on current inputs.",
                evidence,
            ));
        }
    }
    None
}

// Direct calls and one intervening returned call only. Do not equate
// callers of a widely shared utility with an engineering opportunity.
pub(super) fn caller_count(g: &Graph<'_>, name: &str) -> usize {
    g.callers.get(name).map_or(0, Vec::len) + g.renamed.get(name).map_or(0, Vec::len)
}

pub(super) fn callers(g: &Graph<'_>, dest: Site) -> Vec<Edge> {
    let f = g.function(dest);
    if caller_count(g, &f.name) > 24 || !super::routes::eligible(g, dest) {
        return vec![];
    }
    let qualifies = |edge: Edge| {
        let s = edge.owner;
        let owner = g.function(s);
        if s == dest
            || owner.calls.len() != 1
            || !super::routes::eligible(g, s)
            || super::routes::resolve(g, edge) != Ok(dest)
            || (s.file == dest.file && !through::bound(g, edge, dest))
            || !through::delegates(g, edge)
            || through::cyclic(g, dest, &[edge])
        {
            return false;
        }
        if matches!(
            f.flow.as_deref(),
            Some(ValueFlow::Default { .. } | ValueFlow::Forward { .. })
        ) {
            return matches!(owner.flow.as_deref(), Some(ValueFlow::Forward { target }) if target == &g.call(edge).name);
        }
        true
    };
    g.nearby_callers(dest)
        .filter(|&edge| qualifies(edge))
        .collect()
}

fn candidate(
    g: &Graph<'_>,
    target: Site,
    goals: &Entries<'_>,
    active: Option<Site>,
    impact: bool,
) -> Option<Finding> {
    let f = g.function(target);
    let mut hit =
        boundary::decision(g, target).or_else(|| growth::local(g.doc(target), f, None))?;
    let mut paths = Vec::new();
    for direct in callers(g, target) {
        paths.push((direct, None));
        for other in callers(g, direct.owner) {
            if other.owner != target
                && (goals.contains_key(&other.owner) || Some(other.owner) == active)
            {
                paths.push((other, Some(direct)))
            }
        }
    }
    if !impact && active != Some(target) && !paths.iter().any(|(e, _)| Some(e.owner) == active) {
        return None;
    }
    paths.sort_by_key(|(e, via)| {
        (
            Some(e.owner) != active,
            !goals.contains_key(&e.owner),
            via.is_some(),
            *e,
        )
    });
    let mut branches = BTreeSet::new();
    let mut roots = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut names = Vec::new();
    let mut evidence = Vec::new();
    for (edge, via) in paths {
        let site = edge.owner;
        if names.len() >= 3
            || hit.evidence.len() + evidence.len() + 1 + usize::from(via.is_some()) > MAX_EVIDENCE
        {
            continue;
        }
        if !roots.insert(site) || !branches.insert(via.unwrap_or(edge).owner) {
            continue;
        }
        names.push(g.function(site).name.as_str());
        evidence.push(g.cite(site, g.call(edge).line, "entry_call"));
        if let Some(e) = via {
            evidence.push(g.cite(e.owner, g.call(e).line, "intermediate_call"))
        }
        if let Some(goal) = goals
            .get(&site)
            .and_then(|v| v.iter().find(|n| !ids.contains(&n.intent_id)))
        {
            ids.insert(goal.intent_id.clone());
            hit.affected.push((*goal).clone());
        }
    }
    if names.len() < 2 || (impact && hit.affected.len() < 2) {
        return None;
    }

    let label = names.join(", ");
    hit.kind = "opportunity".into();
    hit.summary = format!("{} Check the paths from {label}.", hit.summary);
    if hit.evidence.iter().any(|e| e.role == "decision") {
        hit.objection="These paths may need different defaults. Confirm what each can receive and what it promises.".into();
    }
    hit.check = format!("{} Replay each path separately.", hit.check);
    if hit
        .affected
        .iter()
        .any(|a| a.caveat.is_some() || a.revisit.is_some())
    {
        hit.check.insert_str(
            0,
            "Review the earlier objection and retry condition first. ",
        );
    }
    hit.evidence.extend(evidence);
    Some(hit.finish())
}

/// A bounded first look at independently reachable policies. No report
/// is created and no caller is presented as a user goal.
pub(crate) fn survey(g: &Graph<'_>) -> Vec<Finding> {
    let empty = Entries::new();
    let mut choices = Vec::new();
    let mut budget = 64;
    for (file, doc) in g.snapshot.files.iter().enumerate() {
        if doc.entry.syntax.incomplete {
            continue;
        }
        let exercises = super::selection::exercises(g, file);
        for (function, f) in doc.entry.syntax.functions.iter().enumerate() {
            if (f.growth.is_empty()
                && !matches!(f.flow.as_deref(), Some(ValueFlow::Default { .. })))
                || !(2..=24).contains(&caller_count(g, &f.name))
            {
                continue;
            }
            let site = Site { file, function };
            if exercises.contains(&function) {
                continue;
            }
            if let Some(hit) = candidate(g, site, &empty, Some(site), false) {
                choices.push(hit);
            }
            budget -= 1;
            if budget == 0 {
                break;
            }
        }
        if budget == 0 {
            break;
        }
    }
    choices.sort_by_key(|h| {
        std::cmp::Reverse((
            h.evidence.iter().filter(|e| e.role == "entry_call").count(),
            h.evidence.iter().any(|e| e.role == "outer_loop"),
        ))
    });
    choices.truncate(2);
    choices
}

// This walk only proposes a possible destination. The reverse walk
// still has to prove every edge from the requested entry.
fn destination(g: &Graph<'_>, start: Site) -> Option<Site> {
    let mut s = start;
    for _ in 0..=2 {
        let f = g.function(s);
        if matches!(f.flow.as_deref(), Some(ValueFlow::Default { .. })) || !f.growth.is_empty() {
            return Some(s);
        }
        if f.calls.len() != 1 {
            return None;
        }
        s = super::routes::resolve(g, Edge { owner: s, index: 0 }).ok()?;
    }
    None
}
pub(super) fn local(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let target = destination(g, site)?;
    if caller_count(g, &g.function(target).name) < 2 {
        return None;
    }
    candidate(g, target, &Entries::new(), Some(site), false)
}

pub(crate) fn discover(
    snapshot: &Snapshot,
    task: Option<&Task>,
    goals: &[Affected],
    recalled: &[Finding],
    limit: usize,
) -> Vec<Finding> {
    if goals.is_empty()
        || limit == 0
        || task.is_some_and(|t| t.quiet() || t.lookup || t.location().is_some())
        || task.is_none() && goals.len() < 2
        || (task.is_some()
            && recalled
                .iter()
                .any(|r| r.kind == "reopen" || r.shared.is_some() || r.time_bound.is_some()))
        || !snapshot.files.iter().any(|d| {
            d.entry.syntax.functions.iter().any(|f| {
                matches!(f.flow.as_deref(), Some(ValueFlow::Default { .. }))
                    || (!goals.is_empty() && !f.growth.is_empty())
            })
        })
    {
        return vec![];
    }
    let g = Graph::new(snapshot);
    let entries = entries(&g, goals);
    let active = if let Some(t) = task {
        let site = requested(&g, t).or_else(|| {
            if t.anchor.is_some() || recalled.len() != 1 {
                return None;
            }
            let id = recalled.first()?.record_id.as_deref()?;
            if id == t.raw {
                return None;
            }
            let mut matched = entries
                .iter()
                .filter(|(_, gs)| gs.iter().any(|a| a.record_id == id));
            let s = *matched.next()?.0;
            matched.next().is_none().then_some(s)
        });
        let Some(site) = site else { return vec![] };
        Some(site)
    } else {
        None
    };
    let mut targets = BTreeSet::new();
    for start in active
        .into_iter()
        .chain(entries.keys().copied().filter(|_| task.is_none()))
    {
        if let Some(target) = destination(&g, start) {
            targets.insert(target);
        }
    }
    let mut hits: Vec<_> = targets
        .into_iter()
        .filter_map(|s| candidate(&g, s, &entries, active, task.is_none()))
        .collect();
    if task.is_some() {
        hits.retain(|h| {
            h.affected.len() >= 2
                || h.affected.iter().any(|a| {
                    active.is_some_and(|site| {
                        a.entry.path != g.doc(site).path || a.entry.line != g.function(site).start
                    })
                })
        });
    }
    hits.sort_by_key(|f| std::cmp::Reverse(f.affected.len()));
    hits.truncate(limit);
    hits
}
