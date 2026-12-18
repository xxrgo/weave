//! Distinguish positions consumed on different paths from a tuple shape
//! alone. Resolve the call independently for every reader, including aliases.
use super::{Edge, Finding, Graph, Site, Task, experiment, routes, scan};
use crate::facts::{BranchUse, RELATION_BUDGET, ResultBranch};
use crate::model::{Coverage, Evidence, OutputComparison, OutputReader};
use crate::snapshot::Snapshot;
use crate::terms::Scope;

#[derive(Clone, Copy)]
struct Reader<'a> {
    edge: Edge,
    branch: &'a ResultBranch,
}

fn reader<'a>(g: &Graph<'a>, edge: Edge) -> Option<Reader<'a>> {
    let branches = &g.doc(edge.owner).entry.syntax.result_branches;
    let i = branches
        .binary_search_by_key(&(edge.owner.function, edge.index), |b| b.site)
        .ok()?;
    Some(Reader {
        edge,
        branch: &branches[i],
    })
}

/// Resolve at most four first uses for an in-memory proposal. The ordinary
/// finding cites the spelling only. A bare call still needs a unique,
/// compatible declaration on this side of the comparison.
pub(crate) fn recipients(s: &Snapshot, hit: &Finding) -> Vec<(usize, Evidence)> {
    let Some(outputs) = &hit.output_use else {
        return Vec::new();
    };
    let g = Graph::new(s);
    let bind = |index: usize, action: &BranchUse| {
        let BranchUse::Pass(name) = action else {
            return None;
        };
        let e = hit.evidence.get(index)?;
        let file = s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
        let owner = g.containing(file, e.line)?;
        if g.function(owner).name != e.symbol {
            return None;
        }
        let (edge, dest) = experiment::bind_call(&g, owner, name, e.line, None, true)?;
        g.call(edge).receiver.is_none().then(|| {
            (
                index,
                g.cite(dest, g.function(dest).start, "changed_consumer"),
            )
        })
    };
    outputs
        .readers
        .iter()
        .flat_map(|r| {
            [
                bind(r.test_index + 1, &r.then_use),
                bind(r.test_index + 2, &r.other_use),
            ]
        })
        .flatten()
        .collect()
}

fn producer(g: &Graph<'_>, r: Reader<'_>) -> Option<Site> {
    let e = r.edge;
    if !routes::declared(g, e.owner) {
        return None;
    }
    let c = g.call(e);
    let (bound, source) = experiment::bind_call(g, e.owner, &c.name, c.line, None, true)?;
    (bound == e).then_some(source)
}

fn positions(used: &[usize]) -> String {
    match used {
        [one] => format!("output {one}"),
        [first @ .., last] => {
            let list = first
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!("outputs {list} and {last}")
        }
        [] => unreachable!("a result branch requires a common output"),
    }
}

fn describe(g: &Graph<'_>, source: Site, a: Reader<'_>) -> Finding {
    let b = g
        .nearby_callers(source)
        .take(routes::BREADTH)
        .filter(|e| e.owner != a.edge.owner)
        .filter_map(|e| reader(g, e))
        .filter(|b| {
            b.branch.width == a.branch.width
                && b.branch.tested == a.branch.tested
                && b.branch.shared == a.branch.shared
                && producer(g, *b) == Some(source)
        })
        // Prefer a different use over the first copy of the same adapter.
        .min_by_key(|b| a.branch.yes.1 == b.branch.yes.1 && a.branch.other.1 == b.branch.other.1);
    let name = &g.function(source).name;
    let mut proof = vec![g.cite(source, g.function(source).start, "producer_origin")];
    let gate = a.branch.tested + 1;
    let used = (0..8)
        .filter(|i| a.branch.shared & (1 << i) != 0)
        .map(|i| i + 1)
        .collect::<Vec<_>>();
    let outputs = positions(&used);
    let pronoun = if a.branch.shared.count_ones() == 1 {
        "it"
    } else {
        "them"
    };
    let usage = |u: &BranchUse| match u {
        BranchUse::Return => format!("returns {pronoun} directly"),
        BranchUse::Assign => format!("assigns {pronoun} directly"),
        BranchUse::Pass(dest) => format!("passes {pronoun} to {dest}"),
    };
    let mut names = Vec::new();
    let mut readers = Vec::new();
    for r in [Some(a), b].into_iter().flatten() {
        let site = r.edge.owner;
        let f = &g.function(site).name;
        let branch = r.branch;
        // One span from unpack to test leaves room for both uses per
        // reader, the producer and an exact user-supplied source range.
        let mut test = g.cite(site, g.call(r.edge).line, "unpack_test");
        test.end_line = Some(branch.condition);
        readers.push(OutputReader {
            test_index: proof.len(),
            then_use: branch.yes.1.clone(),
            other_use: branch.other.1.clone(),
        });
        proof.push(test);
        proof.push(g.cite(site, branch.yes.0, "then_use"));
        proof.push(g.cite(site, branch.other.0, "other_use"));
        names.push(f.as_str());
    }
    let comparison = OutputComparison {
        width: a.branch.width,
        tested: gate,
        used,
        readers,
    };
    let who = names.join(" and ");
    if b.is_some() && !comparison.different_uses() {
        names = vec!["Each caller"];
    }
    let mut details = Vec::new();
    for (f, r) in names.iter().zip(&comparison.readers) {
        details.push(match (&r.then_use, &r.other_use) {
            (BranchUse::Pass(left), BranchUse::Pass(right)) => {
                format!("{f} passes {pronoun} to {left} or {right}.")
            }
            (left, right) => format!("{f} {} or {}.", usage(left), usage(right)),
        });
    }
    let verb = if b.is_some() { "branch" } else { "branches" };
    let mut hit = scan::question(
        "result_branch",
        format!("{who} {verb} on output {gate} of {name} before using {outputs}."),
        &details.join(" "),
        &format!(
            "The meaning of {outputs} may depend on output {gate}. Check what {name} returns on each path before reusing it."
        ),
        &format!(
            "Exercise both branches on output {gate} with the same visible result. Compare {outputs} at each use. Which differences can the next reader accept?"
        ),
        proof,
    );
    hit.output_use = Some(Box::new(comparison));
    hit
}

/// An area can contain only the producer. Join the sparse branch facts
/// outside the area back to their verified definitions, never by name alone.
pub(super) fn external(
    g: &Graph<'_>,
    paths: &[String],
    coverage: &mut Coverage,
) -> Vec<(Site, usize, Finding)> {
    let mut result = Vec::new();
    let area = |path: &str| paths.iter().position(|p| Scope::contains(p, path));
    let mut budget = RELATION_BUDGET;
    for (file, d) in g.snapshot.files.iter().enumerate() {
        let branches = &d.entry.syntax.result_branches;
        if branches.is_empty() || area(&d.path).is_some() {
            continue;
        }
        for branch in branches {
            if budget == 0 {
                coverage.note("result branch comparison limit");
                return result;
            }
            budget -= 1;
            let owner = Site {
                file,
                function: branch.site.0,
            };
            let edge = Edge {
                owner,
                index: branch.site.1,
            };
            let r = Reader { edge, branch };
            if let Some(source) = producer(g, r)
                && let Some(index) = area(&g.doc(source).path)
            {
                result.push((source, index, describe(g, source, r)));
            }
        }
    }
    result
}

/// A survey visits each reader once. Only an explicit producer selection
/// needs the reverse search. A range must cite a call, test or first use.
pub(super) fn find(g: &Graph<'_>, site: Site, task: &Task, incoming: bool) -> Option<Finding> {
    let branches = &g.doc(site).entry.syntax.result_branches;
    let start = branches.partition_point(|b| b.site.0 < site.function);
    let (lo, hi) = experiment::selection(g, site, task);
    for branch in branches[start..]
        .iter()
        .take_while(|b| b.site.0 == site.function)
    {
        let edge = Edge {
            owner: site,
            index: branch.site.1,
        };
        if ![
            g.call(edge).line,
            branch.condition,
            branch.yes.0,
            branch.other.0,
        ]
        .iter()
        .any(|line| (lo..=hi).contains(line))
        {
            continue;
        }
        let r = Reader { edge, branch };
        if let Some(source) = producer(g, r) {
            return Some(describe(g, source, r));
        }
    }
    if !incoming || !(lo..=hi).contains(&g.function(site).start) {
        return None;
    }
    g.nearby_callers(site)
        .take(routes::BREADTH)
        .filter_map(|e| reader(g, e))
        .find(|r| producer(g, *r) == Some(site))
        .map(|r| describe(g, site, r))
}
