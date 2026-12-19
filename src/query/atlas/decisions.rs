//! A decision can name an alternative that does not exist in source.
//! Only follow explicit, directional declarations. Never infer that a
//! declared dependency caused the rejection, or that the option works.
use super::{catalog::Catalog, contracts};
use crate::{
    model::{Contract, Coverage, DecisionBranch, DecisionStep, Reconsider},
    snapshot::Snapshot,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

fn dependency(kind: &str) -> bool {
    matches!(
        kind,
        "calls" | "reads" | "writes" | "depends_on" | "uses" | "requires" | "steps" | "assumes"
    )
}

fn lookup<'a>(map: &'a Catalog, id: &str) -> Option<&'a Contract> {
    map.contracts
        .binary_search_by_key(&id, |c| c.id.as_str())
        .ok()
        .map(|i| &map.contracts[i])
}

fn choices(map: &Catalog) -> impl Iterator<Item = (&Contract, &Contract, &'static str)> {
    map.contracts
        .iter()
        .filter(|c| c.kind == "decision" && !c.alternatives.is_empty())
        .flat_map(move |d| {
            d.relations
                .iter()
                .filter(|r| r.kind == "governs")
                .filter_map(move |r| Some((d, lookup(map, &r.to)?, "governs")))
                .chain(d.when.iter().filter_map(move |gate| {
                    let cfg = lookup(map, &gate.config)?;
                    (cfg.kind == "config").then_some((d, cfg, "when"))
                }))
                .chain(d.bounds.iter().filter_map(move |bound| {
                    let measure = lookup(map, &bound.measure)?;
                    (measure.kind == "measure").then_some((d, measure, "bounds"))
                }))
        })
}

type Hop<'a> = (&'a Contract, &'a str);
struct Route<'a> {
    decision: &'a Contract,
    steps: Vec<Hop<'a>>,
    peer: Option<Hop<'a>>,
}

impl Route<'_> {
    fn checked(&self) -> bool {
        self.steps.len() > 1
            && self
                .steps
                .last()
                .into_iter()
                .chain(&self.peer)
                .any(|(c, _)| !c.at.is_empty() && !c.tests.is_empty())
    }
    fn diverges(&self, other: &Self) -> bool {
        self.decision.id == other.decision.id
            && (self
                .steps
                .iter()
                .zip(&other.steps)
                .any(|((x, _), (y, _))| x.id != y.id)
                || self.steps.len() == other.steps.len()
                    && self
                        .peer
                        .zip(other.peer)
                        .is_some_and(|((x, _), (y, _))| x.id != y.id))
    }
}

const LINKS: usize = 256;
const SHORTLIST: usize = 8;

#[derive(Default)]
struct Paths<'a> {
    items: Vec<Route<'a>>,
    limited: bool,
}

struct Index<'a> {
    governed: BTreeMap<&'a str, Vec<Hop<'a>>>,
    users: BTreeMap<&'a str, Vec<Hop<'a>>>,
}

impl<'a> Index<'a> {
    fn new(map: &'a Catalog) -> Option<Self> {
        let mut governed = BTreeMap::<_, Vec<_>>::new();
        for (decision, entry, kind) in choices(map) {
            let links = governed.entry(entry.id.as_str()).or_default();
            if links.last().is_none_or(|(d, _): &Hop| d.id != decision.id) {
                links.push((decision, kind));
            }
        }
        if governed.is_empty() {
            return None;
        }
        let mut users = BTreeMap::<_, Vec<_>>::new();
        for c in &map.contracts {
            for r in c.relations.iter().filter(|r| dependency(&r.kind)) {
                users
                    .entry(r.to.as_str())
                    .or_default()
                    .push((c, r.kind.as_str()));
            }
        }
        Some(Self { governed, users })
    }

    fn peers<'b>(&'b self, steps: &'b [Hop<'a>]) -> impl Iterator<Item = Hop<'a>> + 'b {
        self.users
            .get(steps.last().unwrap().0.id.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(|(c, _)| !c.at.is_empty() && !steps.iter().any(|(n, _)| c.id == n.id))
    }

    /// From a changed prerequisite, walk toward decisions that relied on
    /// its users. Keep the declared direction and label of every edge.
    /// Never attribute the rejection to the prerequisite itself.
    fn upstream(
        &self,
        seeds: impl IntoIterator<Item = &'a Contract>,
        budget: &mut usize,
    ) -> Paths<'a> {
        let mut paths = Paths::default();
        let mut pending = VecDeque::new();
        let mut seen = BTreeSet::new();
        for c in seeds {
            if seen.insert(&c.id) {
                pending.push_back((c, vec![]));
            }
        }
        while let Some((c, tail)) = pending.pop_front() {
            if let Some(decisions) = self.governed.get(c.id.as_str()) {
                for &(decision, relation) in decisions {
                    if paths.items.len() == SHORTLIST {
                        paths.limited = true;
                        return paths;
                    }
                    let mut steps = vec![(c, relation)];
                    steps.extend_from_slice(&tail);
                    let peer = self.peers(&steps).max_by_key(|(p, _)| !p.tests.is_empty());
                    paths.items.push(Route {
                        decision,
                        steps,
                        peer,
                    });
                }
            }
            for &(parent, kind) in self.users.get(c.id.as_str()).into_iter().flatten() {
                if *budget == 0 {
                    paths.limited = true;
                    return paths;
                }
                *budget -= 1;
                if seen.insert(&parent.id) {
                    let mut next = vec![(c, kind)];
                    next.extend_from_slice(&tail);
                    pending.push_back((parent, next));
                }
            }
        }
        paths
    }

    /// Keep competing incoming obligations long enough to check their
    /// anchors. Bound the number of candidates retained, not path depth.
    fn trace(&self, map: &'a Catalog, entry: &'a Contract) -> Paths<'a> {
        let Some(decisions) = self.governed.get(entry.id.as_str()) else {
            return Paths::default();
        };
        let mut paths = Paths {
            items: vec![],
            limited: decisions.len() > 1,
        };
        let mut pending = VecDeque::from([vec![(entry, decisions[0].1)]]);
        let mut seen = BTreeSet::from([&entry.id]);
        let mut budget = LINKS;
        let rank = |r: &Route| {
            let end = r.steps.last().unwrap().0;
            std::cmp::Reverse((
                r.peer.is_some(),
                r.peer.is_some_and(|(p, _)| !p.tests.is_empty()),
                !end.tests.is_empty(),
                !end.at.is_empty(),
                r.steps.len(),
            ))
        };
        'trace: while let Some(steps) = pending.pop_front() {
            let end = steps.last().unwrap().0;
            let mut consider = |peer| {
                let candidate = Route {
                    decision: decisions[0].0,
                    steps: steps.clone(),
                    peer,
                };
                let pos = paths.items.partition_point(|r| rank(r) <= rank(&candidate));
                if pos < SHORTLIST {
                    paths.items.insert(pos, candidate);
                    paths.items.truncate(SHORTLIST);
                }
            };
            let mut found = false;
            if steps.len() > 1 {
                for peer in self.peers(&steps) {
                    found = true;
                    consider(Some(peer));
                }
            }
            if !found {
                consider(None);
            }
            for link in end.relations.iter().filter(|r| dependency(&r.kind)) {
                if budget == 0 {
                    paths.limited = true;
                    break 'trace;
                }
                budget -= 1;
                if let Some(next) = lookup(map, &link.to)
                    && seen.insert(&next.id)
                {
                    let mut route = steps.clone();
                    route.push((next, &link.kind));
                    pending.push_back(route);
                }
            }
        }
        // A second branch may impose a separate obligation. Never
        // promote a shorter prefix of the same path as a second option.
        let first = paths.items.remove(0);
        paths.items.retain(|r| {
            first.peer.is_some() && r.peer.is_some() || r.checked() && first.diverges(r)
        });
        paths.items.insert(0, first);
        paths
    }

    fn routes(&self, map: &'a Catalog, targets: &[&'a Contract]) -> Paths<'a> {
        if let Some(&c) = targets
            .iter()
            .find(|c| self.governed.contains_key(c.id.as_str()))
        {
            self.trace(map, c)
        } else {
            let mut budget = LINKS;
            self.upstream(targets.iter().copied(), &mut budget)
        }
    }
}

pub(crate) fn needs_entry(map: &Catalog, task: &crate::terms::Task) -> bool {
    let Some((path, _, _)) = task.location() else {
        return false;
    };
    let mut matching = map
        .contracts
        .iter()
        .flat_map(|c| c.at.iter().chain(&c.tests))
        .filter(|key| contracts::path(key).to_lowercase() == path);
    matching
        .next()
        .is_some_and(|first| matching.any(|v| v != first))
}

fn reserve(paths: &mut Vec<String>, key: &str) {
    let path = contracts::path(key);
    if paths.len() < 32 && !paths.iter().any(|p| p == path) {
        paths.push(path.to_owned());
    }
}

/// Keep the same declared endpoints in play on a large, capped checkout.
/// This list schedules ordinary admission only. No selector becomes a fact.
pub(crate) fn prioritize(
    map: &Catalog,
    task: &crate::terms::Task,
    paths: &mut Vec<String>,
    entry: Option<&Snapshot>,
) {
    if paths.is_empty() || paths.len() >= 32 || map.contracts.is_empty() {
        return;
    }
    // An exact declaration wins over a different symbol in the same
    // file. When the entry is a range, resolution still requires source.
    let resolved =
        entry.and_then(|s| super::focus::resolve(&crate::graph::Graph::new(s), task, &[]));
    let score = |key: &str| {
        let path = contracts::path(key);
        if let Some((p, selector)) = task.source() {
            if p != path.to_lowercase() {
                return None;
            }
            if let (Some(s), Some(focus)) = (entry, &resolved)
                && contracts::same(s, key, &focus.name)
            {
                return Some(0);
            }
            if key
                .split_once(['#', ':'])
                .is_some_and(|(_, s)| s == selector)
            {
                return Some(0);
            }
            return (task.location().is_some() && resolved.is_none()).then_some(1);
        }
        paths.iter().position(|p| p == path)
    };
    let mut seeds = map
        .contracts
        .iter()
        .filter_map(|c| {
            let order = c.at.iter().chain(&c.tests).filter_map(|v| score(v)).min()?;
            Some(((order, c.kind != "operation"), c))
        })
        .collect::<Vec<_>>();
    seeds.sort_by_key(|(order, _)| *order);
    let mut queue = VecDeque::new();
    for (_, c) in seeds.into_iter().take(8) {
        queue.push_back(c);
    }
    // Reserve one connected comparison before wide fan-out spends every
    // slot on the immediate neighbors of the entry. Keep spare readers
    // for the live binding check if a declaration has gone stale.
    if let Some(index) = Index::new(map) {
        for route in index.routes(map, queue.make_contiguous()).items {
            // Keep both endpoints and their checks visible on long routes.
            let points = route
                .steps
                .first()
                .into_iter()
                .chain(route.steps.last())
                .chain(&route.peer)
                .chain(&route.steps);
            for (c, _) in points.clone() {
                if let Some(key) = c.at.first() {
                    reserve(paths, key);
                }
            }
            for (c, _) in points {
                if let Some(key) = c.tests.first() {
                    reserve(paths, key);
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(c) = queue.pop_front() {
        if paths.len() >= 32 || seen.len() >= 64 {
            break;
        }
        if !seen.insert(c.id.as_str()) {
            continue;
        }
        for key in c.tests.iter().take(2).chain(c.at.iter().take(2)) {
            reserve(paths, key);
        }
        for r in &c.relations {
            if (dependency(&r.kind)
                || matches!(
                    r.kind.as_str(),
                    "preserves" | "satisfies" | "when" | "bounds"
                ))
                && let Some(next) = lookup(map, &r.to)
                && queue.len() < 128
            {
                queue.push_back(next);
            }
        }
    }
}

pub(super) fn reconsider(
    s: &Snapshot,
    map: &Catalog,
    name: &str,
    coverage: &mut Coverage,
    memo: &mut BTreeMap<String, String>,
) -> Option<Reconsider> {
    let index = Index::new(map)?;
    let matches = |c: &Contract| {
        contracts::matches(s, c, name) || c.at.iter().any(|a| contracts::path(a) == name)
    };
    let targets = map
        .contracts
        .iter()
        .filter(|c| matches(c))
        .filter(|c| matches(&contracts::resolve(s, map, c, memo).declaration))
        .collect::<Vec<_>>();
    let paths = index.routes(map, &targets);
    if paths.limited {
        coverage.note("architecture dependency search limit");
    }
    let mut ranked = paths
        .items
        .iter()
        .map(|route| {
            let mut missing = 0;
            let mut changed = 0;
            for (c, _) in route.steps.iter().chain(&route.peer) {
                let b = contracts::resolve(s, map, c, memo);
                missing += b.missing + c.omitted_code + c.omitted_tests;
                changed += b.changed;
            }
            if missing > 0 {
                coverage.note("architecture reference unresolved");
            }
            ((missing, route.peer.is_none(), changed == 0), route)
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(key, _)| *key);
    let (_, path) = *ranked.first()?;
    let other = ranked
        .iter()
        .skip(1)
        .find(|(rank, r)| rank.0 == 0 && r.checked() && path.diverges(r))
        .map(|(_, r)| explain(s, map, name, r, false, coverage, memo))
        .map(|r| DecisionBranch {
            steps: r.steps,
            peer: r.peer,
        });
    let mut question = explain(
        s,
        map,
        name,
        path,
        paths.limited || paths.items.len() > 1 + usize::from(other.is_some()),
        coverage,
        memo,
    );
    question.other = other;
    Some(question)
}

fn explain(
    s: &Snapshot,
    map: &Catalog,
    name: &str,
    path: &Route,
    limited: bool,
    coverage: &mut Coverage,
    memo: &mut BTreeMap<String, String>,
) -> Reconsider {
    let decision = path.decision;
    let mut step = |(contract, relation): Hop| {
        let bound = contracts::resolve(s, map, contract, memo);
        let d = &bound.declaration;
        let state = if bound.missing != 0 || d.omitted_code + d.omitted_tests != 0 {
            coverage.note("architecture reference unresolved");
            "unresolved"
        } else if bound.changed != 0 {
            "changed"
        } else if d.at.is_empty() && d.tests.is_empty() {
            "unbound"
        } else {
            "reported"
        };
        let pick = |keys: &[String]| {
            keys.iter()
                .find(|key| bound.changed_refs.contains(key))
                .or_else(|| keys.iter().find(|key| contracts::same(s, key, name)))
                .or_else(|| keys.first())
                .cloned()
        };
        DecisionStep {
            id: d.id.clone(),
            relation: relation.into(),
            state: state.into(),
            at: pick(&d.at),
            test: pick(&d.tests),
            conditional: !d.when.is_empty() || !d.bounds.is_empty(),
        }
    };
    let steps = path
        .steps
        .iter()
        .copied()
        .map(&mut step)
        .collect::<Vec<_>>();
    Reconsider {
        decision: decision.id.clone(),
        alternative: decision.alternatives[0].clone(),
        when: decision.when.clone(),
        bounds: decision.bounds.clone(),
        steps,
        peer: path.peer.map(step),
        other: None,
        limited: limited || decision.alternatives.len() > 1,
    }
}

#[derive(serde::Serialize)]
pub(crate) struct Objection {
    pub change: Rc<str>,
    #[serde(flatten)]
    pub question: Reconsider,
}

/// Start only at located references of the submitted changes. A route
/// remains a baseline declaration, even if the caller supplies new code.
pub(crate) fn objections<'b>(
    s: &Snapshot,
    map: &Catalog,
    changes: impl Iterator<Item = (&'b str, &'b str)>,
    limited: &mut bool,
) -> Vec<Objection> {
    let Some(index) = Index::new(map) else {
        return vec![];
    };
    let mut budget = LINKS;
    let mut memo = BTreeMap::new();
    let mut coverage = Coverage::default();
    let mut out = Vec::new();
    for (change, key) in changes {
        let enclosing = contracts::enclosing(s, key);
        // A display limit on local facts must not hide a dependency.
        let targets = map.contracts.iter().filter(|c| {
            c.at.iter().any(|a| {
                contracts::same(s, a, key)
                    || enclosing
                        .as_ref()
                        .is_some_and(|name| contracts::same(s, a, name))
            })
        });
        let paths = index.upstream(targets, &mut budget);
        *limited |= paths.limited;
        // Share one label across this change's routes. A change with no
        // displayed route needs no allocation, even at the display limit.
        let mut label = None;
        for route in &paths.items {
            if out.len() == SHORTLIST {
                *limited = true;
                return out;
            }
            let question = explain(s, map, key, route, paths.limited, &mut coverage, &mut memo);
            out.push(Objection {
                change: Rc::clone(label.get_or_insert_with(|| Rc::from(change))),
                question,
            });
        }
    }
    *limited |= !coverage.reasons.is_empty();
    out
}
