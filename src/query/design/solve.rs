//! Search explicit alternatives only. Each bit denotes one proposed
//! change, including ideas without a current implementation. The queue is
//! bounded by work, not path length. A cycle may need a joint experiment.
use super::{Design, Input};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::BTreeSet;

type Set = u128;
fn members(mut set: Set) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let n = set.trailing_zeros();
        set &= set - 1;
        Some(n as usize)
    })
}

#[derive(Serialize)]
pub(crate) struct Route {
    pub together: Vec<String>,
    pub cycles: Vec<Vec<String>>,
    pub also: Vec<Use>,
    pub closed: Vec<Closed>,
}

#[derive(Serialize)]
pub(crate) struct Closed {
    pub id: String,
    pub reason: &'static str,
    pub blocked_by: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Use {
    pub id: String,
    pub via: Vec<String>,
    pub needs: Vec<Vec<String>>,
    /// One extension preserving this exact route. None means search ran
    /// out of work before finding an example or proving a conflict.
    pub add: Option<Vec<String>>,
}

#[derive(Serialize, PartialOrd, Ord, PartialEq, Eq)]
pub(crate) struct Block {
    pub id: String,
    /// None means this proposal was explicitly marked fixed.
    pub conflicts_with: Option<String>,
}

struct Graph<'a> {
    input: &'a Input,
    needs: Vec<Vec<Set>>,
    fixed: Set,
    conflicts: Vec<Set>,
}

const BUDGET: usize = 1024;
#[derive(Default)]
struct Search {
    found: Vec<Set>,
    blocks: BTreeSet<Block>,
    limited: bool,
}

impl<'a> Graph<'a> {
    fn new(input: &'a Input) -> Result<Self> {
        let mut fixed = 0;
        let mut conflicts = vec![0; input.changes.len()];
        let mut needs = Vec::new();
        let mut links = 0;
        for (i, c) in input.changes.iter().enumerate() {
            let bit = 1 << i;
            if c.fixed {
                fixed |= bit;
            }
            let mut groups = Vec::new();
            for clause in &c.needs {
                let options = clause.options();
                ensure!(!options.is_empty(), "empty prerequisite group");
                let mut group = 0;
                for name in options {
                    group |= 1 << input.index(name)?;
                }
                groups.push(group);
                links += options.len();
            }
            needs.push(groups);
            for name in &c.excludes {
                let other = input.index(name)?;
                conflicts[i] |= 1 << other;
                conflicts[other] |= bit;
                links += 1;
            }
        }
        ensure!(links <= 512, "too many design links");
        Ok(Self {
            input,
            needs,
            fixed,
            conflicts,
        })
    }

    fn id(&self, i: usize) -> String {
        self.input.changes[i].id.clone()
    }
    fn names(&self, mask: Set) -> Vec<String> {
        members(mask).map(|i| self.id(i)).collect()
    }
    fn missing(&self, i: usize, set: Set) -> impl Iterator<Item = Set> + '_ {
        self.needs[i].iter().copied().filter(move |n| set & n == 0)
    }
    fn problem(&self, i: usize, set: Set) -> Option<Block> {
        let blocked = set & self.conflicts[i];
        if self.fixed & (1 << i) == 0 && blocked == 0 {
            return None;
        }
        Some(Block {
            id: self.id(i),
            conflicts_with: members(blocked).next().map(|v| self.id(v)),
        })
    }

    /// Only a sole selected provider implies a necessary edge in this
    /// particular combination. Never force a cycle through an optional arm.
    fn cycles(&self, set: Set) -> Vec<Vec<String>> {
        let mut reached = vec![0; self.needs.len()];
        for i in members(set) {
            for group in &self.needs[i] {
                let via = group & set;
                if via.count_ones() == 1 {
                    reached[i] |= via;
                }
            }
        }
        for k in members(set) {
            for i in members(set) {
                if reached[i] & (1 << k) != 0 {
                    reached[i] |= reached[k];
                }
            }
        }
        let mut out = Vec::new();
        let mut seen = 0;
        for i in members(set) {
            let bit = 1 << i;
            if seen & bit != 0 || reached[i] & bit == 0 {
                continue;
            }
            let mut group = 0;
            for j in members(reached[i]) {
                if reached[j] & bit != 0 {
                    group |= 1 << j;
                }
            }
            seen |= group;
            out.push(self.names(group));
        }
        out
    }

    /// Removing a possible provider can rule out a second change. Only
    /// close a group when every alternative is unavailable. Unsupported
    /// cycles remain open for a joint test. This cheap filter does not
    /// prove that the remaining choices are mutually compatible.
    fn unavailable(&self, set: Set) -> Set {
        let mut excluded = members(set).fold(self.fixed, |m, i| m | self.conflicts[i]);
        loop {
            let before = excluded;
            for (i, groups) in self.needs.iter().enumerate() {
                let bit = 1 << i;
                if excluded & bit == 0
                    && (self.conflicts[i] & bit != 0 || groups.iter().any(|g| g & !excluded == 0))
                {
                    excluded |= bit;
                }
            }
            if before == excluded {
                return excluded;
            }
        }
    }

    fn route(
        &self,
        set: Set,
        blocks: &mut BTreeSet<Block>,
        remaining: &mut usize,
        partial: &mut bool,
    ) -> Route {
        let mut also = Vec::new();
        let mut closed = vec![];
        for (i, clauses) in self.needs.iter().enumerate() {
            if set & (1 << i) != 0 {
                continue;
            }
            let via = clauses.iter().fold(0, |v, n| v | (n & set));
            if via == 0 {
                continue;
            }
            if let Some(b) = self.problem(i, set | (1 << i)) {
                blocks.insert(b);
                continue;
            }
            let excluded = self.unavailable(set | (1 << i));
            if let Some(cause) = self.missing(i, set).find(|n| n & !excluded == 0) {
                closed.push(Closed {
                    id: self.id(i),
                    reason: "unavailable_provider",
                    blocked_by: self.names(cause),
                });
                continue;
            }
            // Two independently available prerequisites can conflict.
            // Keep all earlier choices fixed, including optional providers.
            let add = if self.missing(i, set).next().is_none() {
                Some(vec![self.id(i)])
            } else {
                let extra = self.search(set | (1 << i), remaining, true);
                if let Some(&extension) = extra.found.first() {
                    Some(self.names(extension & !set))
                } else if extra.limited {
                    *partial = true;
                    None
                } else {
                    let involved = extra
                        .blocks
                        .into_iter()
                        .flat_map(|b| std::iter::once(b.id).chain(b.conflicts_with))
                        .collect::<BTreeSet<_>>();
                    closed.push(Closed {
                        id: self.id(i),
                        reason: "incompatible_requirements",
                        blocked_by: involved.into_iter().collect(),
                    });
                    continue;
                }
            };
            also.push(Use {
                id: self.id(i),
                add,
                via: self.names(via),
                needs: self
                    .missing(i, set)
                    .map(|v| self.names(v & !excluded))
                    .collect(),
            });
        }
        Route {
            together: self.names(set),
            cycles: self.cycles(set),
            also,
            closed,
        }
    }

    /// Removing a provider may make a whole group redundant or
    /// unsupported. No subset can restore a missing positive prerequisite.
    /// Drop the dependent choices too, unless that would lose a required
    /// choice. This also removes redundant cycles as a unit.
    fn minimize(&self, mut set: Set, initial: Set) -> Set {
        for i in members(set & !initial) {
            let mut trial = set & !(1 << i);
            loop {
                let prior = trial;
                for j in members(prior) {
                    if self.missing(j, trial).next().is_some() {
                        trial &= !(1 << j);
                    }
                }
                if initial & !trial != 0 {
                    break;
                }
                if prior == trial {
                    set = trial;
                    break;
                }
            }
        }
        set
    }

    fn search(&self, initial: Set, remaining: &mut usize, one: bool) -> Search {
        if *remaining == 0 {
            return Search {
                limited: true,
                ..Default::default()
            };
        }
        let mut result = Search::default();
        let mut seen = BTreeSet::from([initial]);
        let mut pending = vec![initial];
        let found = &mut result.found;
        let blocks = &mut result.blocks;
        while let Some(set) = pending.pop() {
            if found.iter().any(|&earlier| earlier & !set == 0) {
                continue;
            }
            if let Some(b) = members(set).find_map(|i| self.problem(i, set)) {
                blocks.insert(b);
                continue;
            }
            // A fixed or conflicting provider is not an available choice.
            // Resolve empty and forced groups before spending work on
            // otherwise independent branches.
            let denied = members(set).fold(self.fixed, |v, i| v | self.conflicts[i]);
            let open = members(set)
                .flat_map(|i| self.missing(i, set))
                .min_by_key(|n| ((n & !denied).count_ones(), *n));
            if let Some(group) = open {
                let first = pending.len();
                for i in members(group) {
                    let next = set | (1 << i);
                    if let Some(b) = self.problem(i, next) {
                        blocks.insert(b);
                    } else if seen.contains(&next) {
                        continue;
                    } else if seen.len() >= *remaining {
                        result.limited = true;
                    } else if seen.insert(next) {
                        pending.push(next);
                    }
                }
                // Visit a shallow sibling before expanding a large subtree.
                pending[first..].sort_by_key(|&next| {
                    let i = (next & !set).trailing_zeros() as usize;
                    std::cmp::Reverse((self.missing(i, next).count(), i))
                });
            } else {
                let set = self.minimize(set, initial);
                found.retain(|other| set & !*other != 0);
                if found.len() == 8 {
                    result.limited = true;
                    break;
                }
                found.push(set);
                if one {
                    break;
                }
            }
        }
        *remaining -= seen.len();
        result
    }
}

pub(super) fn solve(input: &Input, out: &mut Design) -> Result<()> {
    let graph = Graph::new(input)?;
    let mut selected = 1 << input.index(&input.focus)?;
    for name in &input.include {
        selected |= 1 << input.index(name)?;
    }
    out.selected = graph.names(selected);
    let mut remaining = BUDGET;
    let mut first = graph.search(selected, &mut remaining, false);
    out.search_limited = first.limited;
    // A wide primary search cannot spend the follow-up budget as well.
    // All follow-ups share a separate allowance across all routes.
    let mut follow = BUDGET;
    for set in first.found {
        out.routes
            .push(graph.route(set, &mut first.blocks, &mut follow, &mut out.search_limited));
    }
    out.limited = out.search_limited;
    out.blocked = first.blocks.into_iter().collect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // An independent truth table. Do not use the search's bit sets,
    // missing-clause logic, queue, ranking, or cycle detection as an oracle.
    #[test]
    fn compare_small_designs_with_enumeration_including_disjunctions_and_cycles() {
        let mut seed = 2882u64;
        let mut draw = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize
        };
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        for _ in 0..384 {
            let mut changes = Vec::new();
            for (i, &name) in names.iter().enumerate() {
                let mut needs = vec![];
                for _ in 0..(draw() % 3 + usize::from(i == 0)) {
                    needs.push(
                        (0..=draw() % 3)
                            .map(|_| names[draw() % 7])
                            .collect::<Vec<_>>(),
                    );
                }
                let excludes = if draw() % 4 == 0 {
                    vec![names[draw() % 7]]
                } else {
                    vec![]
                };
                changes.push(
                    json!({"id":name,"needs":needs,"excludes":excludes,"fixed":draw()%11==0}),
                );
            }
            let data = json!({"focus":"a","changes":changes});
            let input = Input::parse(&serde_json::to_vec(&data).unwrap(), None).unwrap();
            let out = input.search;
            let mut valid = vec![BTreeSet::from(["a"])];
            for name in names.iter().skip(1) {
                for i in 0..valid.len() {
                    let mut with = valid[i].clone();
                    with.insert(*name);
                    valid.push(with);
                }
            }
            valid.retain(|set| {
                changes.iter().all(|c| {
                    let in_set = |v: &serde_json::Value| set.contains(v.as_str().unwrap());
                    !in_set(&c["id"])
                        || c["fixed"] == false
                            && !c["excludes"].as_array().unwrap().iter().any(in_set)
                            && c["needs"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .all(|group| group.as_array().unwrap().iter().any(in_set))
                })
            });
            let expected = valid
                .iter()
                .filter(|s| !valid.iter().any(|o| o.len() < s.len() && o.is_subset(s)))
                .cloned()
                .collect::<BTreeSet<_>>();
            let got = out
                .routes
                .iter()
                .map(|r| {
                    r.together
                        .iter()
                        .map(String::as_str)
                        .collect::<BTreeSet<_>>()
                })
                .collect::<BTreeSet<_>>();
            assert!(got.is_subset(&expected), "nonminimal result in {data}");
            if !out.limited {
                assert_eq!(got, expected, "{data}");
            }
            for answer in got {
                assert!(valid.contains(&answer), "{data}");
            }
            for route in &out.routes {
                let base = route
                    .together
                    .iter()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>();
                for extension in &route.also {
                    let Some(add) = &extension.add else {
                        assert!(out.search_limited);
                        continue;
                    };
                    let whole = base
                        .iter()
                        .copied()
                        .chain(add.iter().map(String::as_str))
                        .collect::<BTreeSet<_>>();
                    assert!(
                        whole.contains(extension.id.as_str()) && valid.contains(&whole),
                        "{data}"
                    );
                    assert!(
                        !valid.iter().any(|v| v.len() < whole.len()
                            && base.is_subset(v)
                            && v.contains(extension.id.as_str())
                            && v.is_subset(&whole)),
                        "{data}"
                    );
                }
                for closed in &route.closed {
                    assert!(
                        !valid
                            .iter()
                            .any(|v| base.is_subset(v) && v.contains(closed.id.as_str())),
                        "{data}"
                    );
                }
            }
        }
    }

    #[test]
    fn redundant_or_impossible_subtrees_cannot_spend_the_entire_result_budget() {
        for blocked in [false, true] {
            let mut groups = vec![json!("relay")];
            let mut changes = vec![
                json!({"id":"ship","needs":[["client","relay"]]}),
                json!({"id":"relay"}),
            ];
            for i in 0..10 {
                let (a, b) = (format!("a{i}"), format!("b{i}"));
                groups.push(json!([a, b]));
                for key in [a, b] {
                    changes.push(json!({"id":key,"fixed":blocked && i==9}));
                }
            }
            if blocked {
                groups.remove(0);
            }
            changes.push(json!({"id":"client","needs":groups}));
            let mut data = json!({"focus":"ship","changes":changes});
            for _ in 0..2 {
                let input = Input::parse(&serde_json::to_vec(&data).unwrap(), None).unwrap();
                let out = input.search;
                assert_eq!(out.routes.len(), 1);
                assert_eq!(out.routes[0].together, ["relay", "ship"]);
                assert!(!out.limited);
                data["changes"].as_array_mut().unwrap().last_mut().unwrap()["needs"]
                    .as_array_mut()
                    .unwrap()
                    .reverse();
            }
        }
    }

    #[test]
    fn a_bounded_follow_up_neither_certifies_nor_dismisses_an_unexplored_choice() {
        // The conflict between the last two pairs is real. None of
        // their providers is fixed, and an exhaustive search is too big.
        let mut changes = vec![
            json!({"id":"start"}),
            json!({"id":"other","needs":["start"]}),
        ];
        let mut groups = vec![json!("start")];
        for i in 0..16 {
            let a = format!("pair{i:02}a");
            let b = format!("pair{i:02}b");
            groups.push(json!([a, b]));
            for id in [a, b] {
                let excludes = if i == 14 {
                    vec!["pair15a", "pair15b"]
                } else {
                    vec![]
                };
                changes.push(json!({"id":id,"excludes":excludes}));
            }
        }
        changes.push(json!({"id":"large","needs":groups}));
        let data = json!({"focus":"start","changes":changes});
        let output = Input::parse(&serde_json::to_vec(&data).unwrap(), None)
            .unwrap()
            .search;
        assert!(output.limited && output.search_limited);
        assert_eq!(output.routes[0].also[0].id, "large");
        assert!(output.routes[0].also[0].add.is_none());
        assert!(output.routes[0].closed.is_empty());
        assert_eq!(output.routes[0].also[1].add.as_deref().unwrap(), ["other"]);
    }

    #[test]
    fn long_routes_need_no_special_case_and_a_wide_search_exposes_the_limit() {
        let run = |changes: Vec<serde_json::Value>| {
            let data = json!({"focus":"c0","changes":changes});
            let input = Input::parse(&serde_json::to_vec(&data).unwrap(), None).unwrap();
            input.search
        };
        let deep = run((0..128)
            .map(|i| json!({"id":format!("c{i}"),"needs":[format!("c{}",(i+1)%128)]}))
            .collect());
        assert_eq!(deep.routes[0].cycles[0].len(), 128);
        assert!(!deep.limited);
        let mut changes = (1..=40)
            .map(|i| json!({"id":format!("c{i}")}))
            .collect::<Vec<_>>();
        changes.push(json!({"id":"c0","needs":(1..=20).map(|i|[format!("c{i}"),format!("c{}",20+i)]).collect::<Vec<_>>()}));
        let wide = run(changes);
        assert!(wide.limited);
        assert_eq!(wide.routes.len(), 8);
        assert!(wide.routes.iter().all(|r| r.together.len() == 21));
    }
}
