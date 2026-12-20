use super::catalog::Layout;
use crate::{
    graph::{Edge, Graph, Site},
    model::AreaLink,
    query::{routes, trail},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(crate) fn anchor(g: &Graph<'_>, site: Site) -> String {
    trail::anchor(g.doc(site), g.function(site))
}

pub(crate) fn eligible(g: &Graph<'_>, site: Site) -> bool {
    let f = g.function(site);
    if g.doc(site).entry.syntax.incomplete || f.signature.is_none() || f.name.len() > 72 {
        return false;
    }
    if !g.test_only(site) {
        return routes::eligible(g, site);
    }
    // Test helpers and assertions can support a path. Never infer that a
    // production entry calls a test or that a test actually ran.
    let sites = &g.definitions[&f.name];
    let lo = sites.partition_point(|s| s.file < site.file);
    let hi = sites.partition_point(|s| s.file <= site.file);
    let mut names = sites[lo..hi]
        .iter()
        .filter(|s| g.function(**s).owner == f.owner);
    names.next().is_some() && names.next().is_none()
}

pub(crate) fn link(g: &Graph<'_>, layout: &Layout, edge: Edge, to: Site) -> AreaLink {
    let source = layout.at(edge.owner.file);
    let dest = layout.at(to.file);
    let test = g.test_only(edge.owner);
    AreaLink {
        via: Vec::new(),
        cpp: None,
        from_area: source.id.clone(),
        to_area: dest.id.clone(),
        from: anchor(g, edge.owner),
        line: g.call(edge).line,
        to: anchor(g, to),
        kind: if test { "test" } else { "call" }.into(),
        restricted: !test && layout.restricts(source, dest),
    }
}

#[derive(Default)]
pub(crate) struct Topology {
    pub links: Vec<AreaLink>,
    pub unresolved: BTreeMap<String, usize>,
    pub skipped: usize,
}
/// Give each area a turn before revisiting large functions. A scoped map
/// considers outgoing calls and possible incoming calls to selected names.
/// A name only schedules work. It never establishes a link.
pub(crate) fn collect(g: &Graph<'_>, areas: &Layout, selected: &[bool]) -> Topology {
    collect_with_limits(g, areas, selected, 1_048_576, 262_144)
}

fn collect_with_limits(
    g: &Graph<'_>,
    areas: &Layout,
    selected: &[bool],
    mut budget: usize,
    links: usize,
) -> Topology {
    let mut topology = Topology::default();
    let all = selected.iter().all(|v| *v);
    let mut targets = BTreeSet::new();
    let mut forwarders = BTreeSet::new();
    if !all {
        for (file, d) in g
            .snapshot
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| selected[*i])
        {
            for f in &d.entry.syntax.functions {
                targets.insert(f.name.as_str());
            }
            // A selected index module may expose names while defining no
            // functions itself. Schedule the leaf, then verify the path.
            let sy = &d.entry.syntax;
            if !sy.reexports.is_empty() {
                forwarders.insert(d.path.as_str());
                for binding in sy.reexports.iter().chain(&sy.imports) {
                    if let Some(name) = Graph::js_remote(g.snapshot, file, binding) {
                        targets.insert(name.as_str());
                    }
                }
            }
        }
    }
    // A selected target may have been imported under a different name.
    // Only schedule that candidate here. Trace its full binding below.
    let renamed = targets
        .iter()
        .filter_map(|name| g.renamed.get(*name))
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    let interested = |site: Site, index: usize| {
        selected[site.file]
            || targets.contains(g.function(site).calls[index].name.as_str())
            || renamed.contains(&Edge { owner: site, index })
    };
    let mut groups = BTreeMap::new();
    for (file, d) in g.snapshot.files.iter().enumerate() {
        for (function, f) in d.entry.syntax.functions.iter().enumerate() {
            let owner = Site { file, function };
            let Some(first) = (0..f.calls.len()).find(|&i| interested(owner, i)) else {
                continue;
            };
            if !eligible(g, owner) {
                if selected[file] {
                    *topology
                        .unresolved
                        .entry("unsupported caller".into())
                        .or_default() += f.calls.len();
                }
                continue;
            }
            groups
                .entry(areas.owners[file].as_str())
                .or_insert_with(VecDeque::new)
                .push_back((owner, first));
        }
    }
    // The queue gives each area and then each function a turn. A large
    // function may use the remaining work once smaller callers finish.
    let mut queue = groups.into_values().collect::<VecDeque<_>>();
    while let Some(mut group) = queue.pop_front() {
        let (owner, index) = group.pop_front().expect("only queued active groups");
        let count = g.function(owner).calls.len();
        if budget == 0 || topology.links.len() >= links {
            topology.skipped += (index..count).filter(|&i| interested(owner, i)).count();
        } else {
            budget -= 1;
            let edge = Edge { owner, index };
            match routes::trace(g, edge) {
                Ok((to, via))
                    if selected[owner.file]
                        || selected[to.file]
                        || via
                            .iter()
                            .any(|step| forwarders.contains(step.path.as_str())) =>
                {
                    let mut connection = link(g, areas, edge, to);
                    connection.via = via;
                    topology.links.push(connection)
                }
                Err(reason) if selected[owner.file] => {
                    let reason = match reason {
                        routes::Stop::Missing => "no local definition",
                        routes::Stop::Origin => "module",
                        routes::Stop::Multiple => "ambiguous",
                        routes::Stop::Receiver => "receiver",
                        routes::Stop::Shadow => "shadow",
                        routes::Stop::Deferred => "deferred",
                        routes::Stop::Limit => "candidate limit",
                        routes::Stop::Incomplete => "incomplete",
                        routes::Stop::Signature => "signature",
                    };
                    *topology.unresolved.entry(reason.into()).or_default() += 1;
                }
                _ => {}
            }
            if let Some(next) = (index + 1..count).find(|&i| interested(owner, i)) {
                group.push_back((owner, next));
            }
        }
        if !group.is_empty() {
            queue.push_back(group);
        }
    }
    crate::query::cpp_index::map(g.snapshot, areas, selected, &mut topology);
    topology
        .links
        .sort_by(|a, b| (&a.from, a.line, &a.to).cmp(&(&b.from, b.line, &b.to)));
    topology
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_exhaustion_paths_give_later_areas_a_turn_and_count_omissions() {
        let snapshot = crate::snapshot::fixture(&[
            (
                "a/first.py",
                "def run():\n    ping()\n    ping()\n    ping()\ndef ping(): pass\n",
            ),
            (
                "z/last.py",
                "def check(): return rate()\ndef rate(): return 2\n",
            ),
        ]);
        let graph = Graph::new(&snapshot);
        let layout = Layout::new(&snapshot, &Default::default());
        for (work, links) in [(2, 10), (10, 2)] {
            let result = collect_with_limits(&graph, &layout, &[true, true], work, links);
            assert_eq!(result.links.len(), 2);
            assert_eq!(result.skipped, 2);
            assert!(result.links.iter().any(|x| x.from == "z/last.py#check"));
        }
    }
}
