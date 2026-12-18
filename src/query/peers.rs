//! Existing implementations matter most beside the work they could
//! replace. Never attach a peer solely because its name resembles a goal.
use super::{Edge, Finding, Graph, Site, Task, routes, scan};
use crate::model::MAX_EVIDENCE;

fn branch(g: &Graph<'_>, owner: Site, focus: Option<Site>) -> Option<Finding> {
    let f = g.function(owner);
    if !routes::eligible(g, owner) || !(2..=16).contains(&f.calls.len()) {
        return None;
    }
    let params = &f.signature.as_ref()?.parameters;
    for (i, a) in f.calls.iter().enumerate() {
        let Some(choice) = a.choice else { continue };
        if a.deferred
            || a.args.is_empty()
            || a.args
                .iter()
                .any(|v| !params.contains(v) || f.writes.iter().any(|(_, w)| w == v))
        {
            continue;
        }
        let first = Edge { owner, index: i };
        if !a.returned || a.loop_line.is_some() {
            continue;
        }
        let Ok(mut left) = routes::resolve(g, first) else {
            continue;
        };
        for (j, b) in f.calls.iter().enumerate().skip(i + 1) {
            if b.choice != Some(choice) || b.region == a.region || b.args != a.args {
                continue;
            }
            let second = Edge { owner, index: j };
            if !b.returned || b.loop_line.is_some() {
                continue;
            }
            let Ok(mut right) = routes::resolve(g, second) else {
                continue;
            };
            if left == right || focus.is_some_and(|s| s != left && s != right) {
                continue;
            }
            let (mut x, mut y) = (a.line, b.line);
            if focus == Some(right) {
                std::mem::swap(&mut left, &mut right);
                std::mem::swap(&mut x, &mut y);
            }
            let l = g.function(left);
            let r = g.function(right);
            let guard = *a.guards.last()?;
            let summary = format!(
                "{} returns {} or {} on opposite branches, passing the same named arguments.",
                f.name, l.name, r.name
            );
            let evidence = vec![
                g.cite(left, l.start, "target"),
                g.cite(right, r.start, "alternative_definition"),
                g.cite(owner, x, "call"),
                g.cite(owner, y, "peer_call"),
                g.cite(owner, guard, "guard"),
            ];
            return Some(scan::question(
                "alternative",
                summary,
                "Compare both implementations before adding a path. Identify what each one alone provides.",
                "The guard can enforce incompatible contracts. Equal argument names do not establish equal values or equivalent behavior.",
                "Exercise each branch with the same input. Verify the guard, outputs, persistent effects and failures before redirecting a caller.",
                evidence,
            ));
        }
    }
    None
}

pub(super) fn choice(g: &Graph<'_>, site: Site) -> Option<Finding> {
    branch(g, site, None)
}
pub(super) fn selected(g: &Graph<'_>, site: Site, task: &Task) -> Option<Finding> {
    task.scope.as_ref()?;
    choice(g, site).or_else(|| {
        g.nearby_callers(site)
            .take(32)
            .filter(|e| g.call(*e).choice.is_some())
            .find_map(|e| branch(g, e.owner, Some(site)))
    })
}

// If a loop already motivates the investigation, retain that evidence and
// its rankings. Only add a comparison when the current binding is known.
pub(super) fn enrich(g: &Graph<'_>, mut hit: Finding) -> Finding {
    if !matches!(
        hit.kind.as_str(),
        "amplification" | "batch" | "area" | "selection" | "growth" | "demand"
    ) || hit
        .evidence
        .iter()
        .any(|e| e.role == "alternative_definition")
    {
        return hit;
    }
    let Some((site, alternative)) = provider(g, &hit) else {
        return hit;
    };
    let peer = &alternative.evidence[1];
    if hit
        .evidence
        .iter()
        .any(|e| e.path == peer.path && e.symbol == peer.symbol)
    {
        return hit;
    }
    let mut extra = Vec::new();
    if !hit.evidence.iter().any(|e| {
        e.path == g.doc(site).path
            && e.symbol == g.function(site).name
            && e.line == g.function(site).start
    }) {
        extra.push(g.cite(site, g.function(site).start, "candidate_definition"));
    }
    extra.push(peer.clone());
    if let Some(setup) = alternative
        .evidence
        .iter()
        .find(|e| e.role == "preparation")
    {
        extra.push(setup.clone())
    }
    if hit.evidence.len() + extra.len() > MAX_EVIDENCE {
        return hit;
    }
    for e in &alternative.evidence[2..] {
        if hit.evidence.len() + extra.len() < MAX_EVIDENCE
            && !hit
                .evidence
                .iter()
                .chain(extra.iter())
                .any(|c| c.path == e.path && c.line == e.line && c.symbol == e.symbol)
        {
            extra.push(e.clone())
        }
    }
    if alternative.evidence.iter().any(|e| e.role == "peer_call") {
        hit.objection = format!("{} {}", hit.objection, alternative.objection);
    }
    hit.evidence.extend(extra);
    hit.alternative = format!("{} {}", alternative.summary, alternative.alternative);
    hit.check = format!("{} {}", alternative.check, hit.check);
    hit.finish()
}

fn provider(g: &Graph<'_>, hit: &Finding) -> Option<(Site, Finding)> {
    for e in &hit.evidence {
        if !matches!(
            e.role.as_str(),
            "candidate_definition"
                | "per_item_definition"
                | "producer"
                | "target"
                | "wait"
                | "per_item"
        ) {
            continue;
        }
        let i = g
            .snapshot
            .files
            .binary_search_by(|d| d.path.cmp(&e.path))
            .ok()?;
        let Some(mut site) = g.containing(i, e.line) else {
            continue;
        };
        if matches!(e.role.as_str(), "wait" | "per_item") {
            if hit
                .evidence
                .iter()
                .filter(|e| e.role == "via_call" || e.role == "callback_call")
                .count()
                >= 2
            {
                continue;
            }
            let f = g.function(site);
            let Some(name) = f.work.iter().find_map(|work| match work {
                crate::facts::Work::Loop { line, subject, .. } if *line == e.line => Some(subject),
                _ => None,
            }) else {
                continue;
            };
            let mut edges = f
                .calls
                .iter()
                .enumerate()
                .filter(|(_, c)| c.line == e.line && &c.name == name);
            let Some((index, _)) = edges.next() else {
                continue;
            };
            if edges.next().is_some() || !routes::eligible(g, site) {
                continue;
            }
            let Ok(dest) = routes::resolve(g, Edge { owner: site, index }) else {
                continue;
            };
            site = dest;
        } else if g.function(site).name != e.symbol || g.function(site).start != e.line {
            continue;
        }
        if let Some(other) = scan::alternative(g.doc(site), g.function(site)) {
            return Some((site, other));
        }
        // A concrete alternate arm is stronger than a generic rewrite.
        // Include the entire decision or leave the original question intact.
        if !hit.evidence.iter().any(|e| e.role == "span") {
            for edge in g.nearby_callers(site).take(24) {
                if g.call(edge).choice.is_none() {
                    continue;
                }
                if let Some(other) = branch(g, edge.owner, Some(site))
                    && other.evidence.len() - 1 + hit.evidence.len() <= MAX_EVIDENCE
                {
                    return Some((site, other));
                }
            }
        }
    }
    None
}
