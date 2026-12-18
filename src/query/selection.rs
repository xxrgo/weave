//! First-page diversity and counterevidence for broad scans. A function
//! used as data by a verification driver can be intentionally inefficient.
//! Keep such leads available. A selected source always takes precedence.
use super::{Finding, Graph, Site, routes};
use std::collections::BTreeSet;

/// A file can contain production code next to self-checks. Limit the
/// discount to exact functions passed into the checks. A direct use by
/// another operation, even in the same file, cancels it.
pub(super) fn exercises(g: &Graph<'_>, file: usize) -> BTreeSet<usize> {
    let fs = &g.snapshot.files[file].entry.syntax.functions;
    let checks = || fs.iter().filter(|f| !f.is_test && !f.assertions.is_empty());
    if checks().take(2).count() < 2 {
        return BTreeSet::new();
    }
    let local = fs
        .iter()
        .filter(|f| !f.is_test && f.owner.is_none())
        .map(|f| f.name.as_str())
        .collect::<BTreeSet<_>>();
    let mut supplied = BTreeSet::new();
    let mut drivers = 0;
    for f in checks() {
        let args = f
            .calls
            .iter()
            .filter(|c| !c.deferred)
            .flat_map(|c| &c.args)
            .chain(&f.listed);
        let mut matched = false;
        for name in args {
            if local.contains(name.as_str())
                && !f.writes.iter().any(|(_, s)| s == name)
                && f.signature
                    .as_ref()
                    .is_none_or(|sig| !sig.parameters.contains(name))
            {
                matched = true;
                supplied.insert(name.as_str());
            }
        }
        drivers += usize::from(matched);
    }
    if drivers < 2 {
        return BTreeSet::new();
    }
    // A self-check can exercise a whole set of collaborating functions.
    // Restore the entire reachable subset when an independent caller
    // enters the group. Cycles internal to the example are not callers.
    let mut selected = fs
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            (f.owner.is_none()
                && supplied.contains(f.name.as_str())
                && g.callers.get(f.name.as_str()).is_none_or(|v| v.len() <= 64))
            .then_some(i)
        })
        .collect::<BTreeSet<_>>();
    let mut users = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    let mut restore = Vec::new();
    for &function in &selected {
        let site = Site { file, function };
        for edge in g.incoming(site) {
            if !g.function(edge.owner).assertions.is_empty()
                || !routes::eligible(g, edge.owner)
                || routes::resolve(g, edge) != Ok(site)
            {
                continue;
            }
            if edge.owner.file == file && selected.contains(&edge.owner.function) {
                users.entry(edge.owner.function).or_default().push(function);
            } else {
                restore.push(function);
                break;
            }
        }
    }
    while let Some(i) = restore.pop() {
        if selected.remove(&i)
            && let Some(callees) = users.remove(&i)
        {
            restore.extend(callees);
        }
    }
    selected
}

pub(super) fn represented(hit: &Finding, earlier: &[Finding], area_seen: bool) -> bool {
    // Copies in separate files can otherwise consume the entire first
    // page. Keep distinct decisions and give each requested area a turn.
    if let Some(outputs) = &hit.output_use {
        return area_seen
            && earlier.iter().any(|h| {
                h.output_use.as_ref().is_some_and(|seen| {
                    seen.width == outputs.width
                        && seen.tested == outputs.tested
                        && seen.used == outputs.used
                        && h.evidence.first() == hit.evidence.first()
                })
            });
    }
    if hit.kind != "alternative" {
        return false;
    }
    let mut implementations = hit
        .evidence
        .iter()
        .filter(|e| matches!(e.role.as_str(), "target" | "alternative_definition"));
    let (Some(first), Some(other)) = (implementations.next(), implementations.next()) else {
        return false;
    };
    earlier.iter().any(|h| {
        h.evidence
            .iter()
            .any(|e| e.role == "alternative_definition")
            && [first, other].into_iter().all(|item| {
                h.evidence
                    .iter()
                    .any(|p| p.path == item.path && p.symbol == item.symbol && p.line == item.line)
            })
    })
}
