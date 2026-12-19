//! Bounded context for the first useful entry. One direction at a time
//! prevents a sibling of a caller from inheriting another path's decision.
use super::{
    catalog::{Catalog, Layout},
    contracts, focus, paths,
};
use crate::{
    graph::{Edge, Graph, Site},
    model::{AreaLabel, AreaLink, AreaRoute, BoundContract, Finding, MappedGoal, ProjectContext},
    query::routes,
    records::{self, Record},
    snapshot::Snapshot,
    terms::Task,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

struct Candidate {
    rank: u8,
    site: Site,
    direction: &'static str,
    steps: Vec<AreaLink>,
}
fn brief(area: &AreaLabel, selected: bool) -> AreaLabel {
    let mut label = area.clone();
    label.rules.truncate(1);
    if !selected {
        label.purpose = None;
        label.reasons.clear();
        label.forbids.clear();
    }
    label
}

struct Search<'a, 's> {
    graph: &'a Graph<'s>,
    layout: &'a Layout,
    memo: BTreeMap<String, String>,
    input: &'a Catalog,
    focus: &'a focus::Focus,
    goals: &'a [MappedGoal],
    routes: Vec<Candidate>,
    limited: bool,
}
impl Search<'_, '_> {
    fn relevant(&mut self, name: &str, area: &AreaLabel, local: bool) -> Vec<BoundContract> {
        // Resolve only the anchors of declarations that can reach this
        // answer. The map command retains the complete projection.
        let mut choices = Vec::new();
        let specific = self
            .input
            .contracts
            .iter()
            .filter(|d| {
                matches!(d.kind.as_str(), "operation" | "config" | "measure")
                    && contracts::matches(self.graph.snapshot, d, name)
            })
            .map(|d| d.id.as_str())
            .collect::<BTreeSet<_>>();
        for c in &self.input.contracts {
            let exact = contracts::matches(self.graph.snapshot, c, name);
            let conditioned = local
                && (c.when.iter().any(|g| specific.contains(g.config.as_str()))
                    || c.bounds
                        .iter()
                        .any(|b| specific.contains(b.measure.as_str())));
            let governs = local
                && c.kind == "decision"
                && c.relations
                    .iter()
                    .any(|edge| edge.kind == "governs" && specific.contains(edge.to.as_str()));
            let scoped = local
                && c.at.is_empty()
                && c.scope.contains(&area.id)
                && matches!(c.kind.as_str(), "decision" | "constraint" | "invariant");
            if exact || scoped || governs || conditioned {
                let rank = if exact && c.kind != "component" {
                    0
                } else if governs || conditioned {
                    1
                } else if exact || c.kind == "decision" {
                    2
                } else {
                    3
                };
                choices.push((rank, c));
            }
        }
        choices.sort_by_key(|(r, _)| *r);
        let mut items = Vec::new();
        for (rank, d) in choices {
            if rank == 3 && !items.is_empty() {
                continue;
            }
            if items.len() >= if local { 2 } else { 1 } {
                self.limited = true;
                break;
            }
            let mut bound = contracts::resolve(self.graph.snapshot, self.input, d, &mut self.memo);
            if contracts::matches(self.graph.snapshot, d, name)
                && !contracts::matches(self.graph.snapshot, &bound.declaration, name)
            {
                continue;
            }
            let c = &mut bound.declaration;
            if c.tests
                .iter()
                .any(|v| contracts::same(self.graph.snapshot, v, name))
            {
                c.at.truncate(2);
            } else {
                c.at.retain(|v| contracts::same(self.graph.snapshot, v, name));
            }
            c.tests
                .sort_by_key(|k| (*k != name, !bound.changed_refs.contains(k)));
            c.relations.retain(|v| v.kind == "forbids_effect");
            c.tests.truncate(2);
            c.purposes
                .retain(|k, _| c.tests.contains(k) || c.at.contains(k));
            c.gaps.truncate(1);
            c.alternatives.truncate(1);
            bound.changed_refs.truncate(3);
            items.push(bound);
        }
        items
    }

    fn consider(&mut self, site: Site, steps: &[AreaLink], incoming: bool) {
        let name = paths::anchor(self.graph, site);
        let area = self.layout.at(site.file);
        let crossing = area.id != self.layout.at(self.focus.file).id;
        let test = steps.first().is_some_and(|s| s.kind == "test");
        let edge = if incoming {
            steps.first()
        } else {
            steps.last()
        };
        let rank = if edge.is_some_and(|s| s.restricted) {
            0
        } else if self.goals.iter().any(|g| {
            g.active
                && g.entries
                    .iter()
                    .any(|v| contracts::same(self.graph.snapshot, v, &name))
        }) {
            1
        } else if !incoming
            && crossing
            && self
                .input
                .contracts
                .iter()
                .any(|d| contracts::matches(self.graph.snapshot, d, &name))
        {
            2
        } else if !incoming && crossing && !area.rules.is_empty() {
            3
        } else if steps.len() > 2 && crossing && !incoming {
            4
        } else {
            return;
        };
        let direction = if test {
            "test"
        } else if incoming {
            "upstream"
        } else {
            "downstream"
        };
        self.routes.push(Candidate {
            rank,
            site,
            direction,
            steps: steps.to_vec(),
        });
    }

    fn walk(&mut self, root: Site, incoming: bool) {
        let mut queue = VecDeque::from([(root, Vec::<AreaLink>::new())]);
        let mut seen = BTreeSet::from([root]);
        let mut budget = 256;
        while let Some((here, prior)) = queue.pop_front() {
            if !paths::eligible(self.graph, here) {
                continue;
            }
            if incoming && self.graph.test_only(here) {
                continue;
            }
            if prior.len() >= 8 {
                self.limited = true;
                continue;
            }
            let function = self.graph.function(here);
            let selected = |line: u32| {
                !prior.is_empty()
                    || self
                        .focus
                        .range
                        .is_none_or(|(lo, hi)| (lo..=hi).contains(&line))
            };
            let choices: Vec<Edge> = if incoming {
                if !selected(function.start) {
                    continue;
                }
                self.graph.nearby_callers(here).take(97).collect()
            } else {
                function
                    .calls
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| selected(c.line))
                    .take(97)
                    .map(|(index, _)| Edge { owner: here, index })
                    .collect()
            };
            if choices.len() > 96 {
                self.limited = true;
            }
            for edge in choices.into_iter().take(96) {
                if budget == 0 {
                    self.limited = true;
                    return;
                }
                budget -= 1;
                if incoming && !paths::eligible(self.graph, edge.owner) {
                    continue;
                }
                let Ok((dest, via)) = routes::trace(self.graph, edge) else {
                    continue;
                };
                if incoming && dest != here {
                    continue;
                }
                let next = if incoming { edge.owner } else { dest };
                let mut hop = paths::link(self.graph, self.layout, edge, dest);
                hop.via = via;
                let fresh = seen.insert(next);
                if !fresh && !hop.restricted {
                    continue;
                }
                let mut route = prior.clone();
                if incoming {
                    route.insert(0, hop);
                } else {
                    route.push(hop);
                }
                self.consider(next, &route, incoming);
                if fresh && seen.len() <= 64 {
                    queue.push_back((next, route));
                } else if fresh {
                    self.limited = true;
                }
            }
        }
    }
}

pub(crate) fn project(
    s: &Snapshot,
    task: &Task,
    hits: &[Finding],
    notes: &[Record],
    input: &Catalog,
    coverage: &mut crate::model::Coverage,
) -> Option<ProjectContext> {
    input.note_limits(coverage);
    let bare = input.components.is_empty() && input.contracts.is_empty() && notes.is_empty();
    if bare && (task.scope.is_none() || task.source().is_none()) {
        return None;
    }
    let graph = Graph::new(s);
    let focus = focus::resolve(&graph, task, hits)?;
    let layout = Layout::new(s, input);
    let (goals, _) = records::areas::project(notes, s);
    let area = brief(layout.at(focus.file), true);
    let mut search = Search {
        graph: &graph,
        layout: &layout,
        focus: &focus,
        memo: BTreeMap::new(),
        input,
        goals: &goals,
        routes: vec![],
        limited: false,
    };
    let contracts = search.relevant(&focus.name, &area, true);
    if let Some(site) = focus.site {
        search.walk(site, false);
        if !bare {
            search.walk(site, true);
        }
    }
    search.routes.sort_by_key(|r| {
        (
            r.rank,
            if r.rank == 4 {
                8 - r.steps.len()
            } else {
                r.steps.len()
            },
        )
    });
    let mut seen = BTreeSet::new();
    let mut routes = Vec::new();
    for candidate in std::mem::take(&mut search.routes) {
        let target = layout.at(candidate.site.file);
        if !seen.insert((candidate.direction, target.id.clone())) {
            continue;
        }
        if routes.len() >= if candidate.rank < 2 { 2 } else { 1 } {
            search.limited = true;
            break;
        }
        let name = paths::anchor(&graph, candidate.site);
        let goals = goals
            .iter()
            .filter(|g| g.active && g.entries.iter().any(|v| contracts::same(s, v, &name)))
            .take(2)
            .cloned()
            .collect();
        let mut linked = search.relevant(&name, target, false);
        linked.retain(|item| {
            !contracts
                .iter()
                .any(|d| d.declaration.id == item.declaration.id)
        });
        routes.push(AreaRoute {
            direction: candidate.direction.into(),
            steps: candidate.steps,
            area: brief(target, false),
            goals,
            contracts: linked,
        });
    }
    let reconsider =
        super::decisions::reconsider(s, input, &focus.name, coverage, &mut search.memo);
    if area.basis == "path" && routes.is_empty() && contracts.is_empty() && reconsider.is_none() {
        return None;
    }
    if contracts
        .iter()
        .chain(routes.iter().flat_map(|route| &route.contracts))
        .any(|c| c.missing > 0)
    {
        coverage.note("architecture reference unresolved");
    }
    Some(ProjectContext {
        transient: input.transient,
        entry: focus.name.clone(),
        area,
        revision: input.revision(),
        routes,
        contracts,
        reconsider,
        limited: search.limited,
    })
}
