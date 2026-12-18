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
    let mut topology = Topology::default();
    let all = selected.iter().all(|v| *v);
    let mut targets = BTreeSet::new();
    if !all {
        for (_, d) in g
            .snapshot
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| selected[*i])
        {
            for f in &d.entry.syntax.functions {
                targets.insert(f.name.as_str());
            }
        }
    }
    let interested = |site: Site, index: usize| {
        selected[site.file] || targets.contains(g.function(site).calls[index].name.as_str())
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
                .push_back((owner, first, 256usize));
        }
    }
    let mut budget = 131072usize;
    let mut queue = groups.into_values().collect::<VecDeque<_>>();
    while let Some(mut group) = queue.pop_front() {
        let (owner, index, remaining) = group.pop_front().expect("only queued active groups");
        let count = g.function(owner).calls.len();
        if budget == 0 || topology.links.len() >= 8192 || remaining == 0 {
            topology.skipped += (index..count).filter(|&i| interested(owner, i)).count();
        } else {
            budget -= 1;
            let edge = Edge { owner, index };
            match routes::resolve(g, edge) {
                Ok(to) if selected[owner.file] || selected[to.file] => {
                    topology.links.push(link(g, areas, edge, to))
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
                group.push_back((owner, next, remaining - 1));
            }
        }
        if !group.is_empty() {
            queue.push_back(group);
        }
    }
    topology
        .links
        .sort_by(|a, b| (&a.from, a.line, &a.to).cmp(&(&b.from, b.line, &b.to)));
    topology
}
