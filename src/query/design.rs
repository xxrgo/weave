//! A caller supplies the proposed changes and their dependencies. Source
//! can identify other users and tests. It cannot establish the proposal,
//! feasibility, measured benefit, or even that a declared edge is real.
mod solve;

use super::{
    Edge, Graph, Site,
    atlas::{catalog::Catalog, contracts, decisions},
    observed, routes,
};
use crate::{
    model::Evidence,
    records::{Record, areas},
    snapshot::Snapshot,
    terms::{Scope, Task},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Need {
    One(String),
    Any(Vec<String>),
}
impl Need {
    fn options(&self) -> &[String] {
        match self {
            Self::One(v) => std::slice::from_ref(v),
            Self::Any(v) => v,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: String,
    project: Option<String>,
    at: Option<String>,
    test: Option<String>,
    #[serde(default)]
    needs: Vec<Need>,
    #[serde(default)]
    fixed: bool,
    #[serde(default)]
    excludes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    focus: String,
    changes: Vec<Change>,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    expect: BTreeMap<String, String>,
    #[serde(skip)]
    search: Design,
}

pub(crate) fn identifier(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Default, Serialize)]
pub(crate) struct Design {
    pub origin: &'static str,
    pub focus: String,
    pub selected: Vec<String>,
    pub routes: Vec<solve::Route>,
    pub blocked: Vec<solve::Block>,
    pub changes: Vec<Review>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub objections: Vec<decisions::Objection>,
    pub unresolved: Vec<String>,
    pub limited: bool,
    pub search_limited: bool,
    pub trial: String,
    pub snapshots: BTreeMap<String, String>,
    pub proposed_snapshots: BTreeMap<String, String>,
    pub changed_projects: Vec<String>,
    pub coverage: BTreeMap<String, RootCoverage>,
    pub check: &'static str,
}

#[derive(Serialize)]
pub(crate) struct RootCoverage {
    pub file_limit: Option<usize>,
    pub byte_limit: Option<usize>,
    pub current: crate::model::Coverage,
    pub proposed: crate::model::Coverage,
}

#[derive(Serialize)]
pub(crate) struct Review {
    pub id: String,
    pub project: String,
    pub state: &'static str,
    pub needs: Vec<Vec<String>>,
    pub fixed: bool,
    pub excludes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed_test: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_state: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_binding: Option<TestBinding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub callers: Vec<Evidence>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposed_callers: Vec<Evidence>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revisit: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct TestBinding {
    call: Evidence,
    pub before: Option<Evidence>,
    pub after: Option<Evidence>,
}

/// A stable assertion can import a different implementation. Compare
/// direct targets in the selected body, ignoring line movement and
/// unrelated tests. An import alone is not a resolved call.
fn test_binding(
    base: &Snapshot,
    next: &Snapshot,
    old: &Evidence,
    new: &Evidence,
    limited: &mut bool,
) -> Option<TestBinding> {
    fn owner(g: &Graph<'_>, e: &Evidence) -> Option<Site> {
        let file = g
            .snapshot
            .files
            .binary_search_by(|d| d.path.cmp(&e.path))
            .ok()?;
        let mut sites = g.snapshot.files[file]
            .entry
            .syntax
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.start <= e.line && f.end >= e.end_line.unwrap_or(e.line));
        let (function, _) = sites.next()?;
        sites.next().is_none().then_some(Site { file, function })
    }
    let a = Graph::new(base);
    let b = Graph::new(next);
    let (from, to) = (owner(&a, old)?, owner(&b, new)?);
    let calls = |g: &Graph<'_>, site: Site, e: &Evidence| {
        g.function(site)
            .calls
            .iter()
            .enumerate()
            .filter(|(_, call)| (e.line..=e.end_line.unwrap_or(e.line)).contains(&call.line))
            .take(65)
            .map(|(index, _)| Edge { owner: site, index })
            .collect::<Vec<_>>()
    };
    let left = calls(&a, from, old);
    let right = calls(&b, to, new);
    if left.len() != right.len() || left.len() > 64 {
        *limited = true;
        return None;
    }
    for (l, r) in left.into_iter().zip(right) {
        let target = |g: &Graph<'_>, edge: Edge| {
            let dest = routes::resolve(g, edge).ok()?;
            Some((
                super::atlas::paths::anchor(g, dest),
                g.cite(dest, g.function(dest).start, "test_target"),
            ))
        };
        let before = target(&a, l);
        let after = target(&b, r);
        let imports = |g: &Graph<'_>, edge: Edge| {
            let call = g.call(edge);
            g.doc(edge.owner)
                .entry
                .syntax
                .imports
                .iter()
                .filter(|i| i.local == call.name || Some(&i.local) == call.receiver.as_ref())
                .map(|i| (&i.origin, &i.remote, &i.namespace))
                .map(|(origin, remote, namespace)| {
                    (origin.clone(), remote.clone(), namespace.clone())
                })
                .collect::<Vec<_>>()
        };
        if before.as_ref().map(|p| &p.0) != after.as_ref().map(|p| &p.0)
            || before.is_none() && imports(&a, l) != imports(&b, r)
        {
            return Some(TestBinding {
                call: a.cite(from, a.call(l).line, "check_call"),
                before: before.map(|p| p.1),
                after: after.map(|p| p.1),
            });
        }
    }
    None
}

fn binding(
    before: &Snapshot,
    after: &Snapshot,
    reference: Option<&str>,
) -> (Option<Evidence>, Option<Evidence>, &'static str) {
    let Some(key) = reference else {
        return (None, None, "idea");
    };
    let original = areas::reference(before, key);
    let proposed = (before.id != after.id)
        .then(|| areas::reference(after, key))
        .flatten();
    let files = &after.files;
    let broken = files
        .binary_search_by(|d| d.path.as_str().cmp(contracts::path(key)))
        .ok()
        .is_some_and(|i| {
            let sy = &files[i].entry.syntax;
            sy.incomplete || sy.cpp_partial
        });
    let state = match (&original, &proposed) {
        _ if broken => "incomplete",
        (None, None) => "unresolved",
        (None, Some(_)) => "proposed_only",
        (Some(_), None) if before.id != after.id => "missing_in_proposal",
        (Some(_), Some(_)) if areas::fingerprint(before, key) != areas::fingerprint(after, key) => {
            "changed"
        }
        _ => "located",
    };
    (original, proposed, state)
}

fn callers(s: &Snapshot, key: &str, limited: &mut bool) -> Vec<Evidence> {
    let mut out = Vec::new();
    let task = Task::structured(
        Some(key),
        Scope {
            metric: None,
            paths: vec![],
        },
    );
    if task.source().is_none() {
        return out;
    }
    let g = Graph::new(s);
    let Some(site) = observed::resolve(&g, &task) else {
        return out;
    };
    for (n, edge) in g.nearby_callers(site).take(65).enumerate() {
        if n == 64 {
            *limited = true;
            break;
        }
        if routes::eligible(&g, edge.owner) && routes::resolve(&g, edge) == Ok(site) {
            if out.len() >= 3 {
                *limited = true;
                break;
            }
            out.push(g.cite(edge.owner, g.call(edge).line, "caller"));
        }
    }
    out
}

impl Input {
    pub(crate) fn parse(bytes: &[u8], focus: Option<String>) -> Result<Self> {
        let bytes = bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes);
        let shape: serde_json::Value = serde_json::from_slice(bytes)
            .ok()
            .context("expected design JSON")?;
        ensure!(
            shape.is_object()
                && shape
                    .get("changes")
                    .and_then(|v| v.as_array())
                    .is_some_and(|a| a.iter().all(|v| v.is_object())),
            "use named design fields"
        );
        let mut input:Self=serde_json::from_slice(bytes).ok().context("expected focus and changes with id, optional at, project, test, needs, fixed and excludes")?;
        ensure!(
            (1..=128).contains(&input.changes.len()) && input.include.len() <= 128,
            "provide one to 128 changes"
        );
        if let Some(id) = focus {
            input.focus = id;
        }
        input.changes.sort_by(|a, b| a.id.cmp(&b.id));
        ensure!(
            input.changes.iter().all(|c| identifier(&c.id)
                && c.project
                    .as_deref()
                    .is_none_or(|v| v != "main" && identifier(v)))
                && input.changes.windows(2).all(|w| w[0].id != w[1].id),
            "use unique short design IDs and explicit project names"
        );
        input.index(&input.focus)?;
        for c in &mut input.changes {
            for at in c.at.iter_mut().chain(&mut c.test) {
                *at = at.replace('\\', "/");
                ensure!(
                    at.len() <= 512
                        && !at.is_empty()
                        && crate::model::compact(at, 512) == *at
                        && at
                            .split_once(['#', ':'])
                            .is_none_or(|(_, v)| !v.is_empty() && !v.starts_with('@')),
                    "use relative paths, symbols or line ranges in a design"
                );
                let t = Task::structured(
                    Some(at),
                    Scope {
                        paths: vec![],
                        metric: None,
                    },
                );
                if let Some((_, lo, hi)) = t.location() {
                    let path = contracts::path(at);
                    *at = if lo == hi {
                        format!("{path}:{lo}")
                    } else {
                        format!("{path}:{lo}-{hi}")
                    };
                }
            }
        }
        // Plan once before choosing files, so an unrelated old alternative
        // cannot take the place of a prerequisite of the chosen experiment.
        let mut search = Design::default();
        solve::solve(&input, &mut search)?;
        input.search = search;
        Ok(input)
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.changes
            .binary_search_by_key(&id, |c| c.id.as_str())
            .ok()
            .context("unknown design ID. Declare missing proposals by ID alone")
    }

    pub(crate) fn focus(&self) -> Option<&str> {
        let c = &self.changes[self.index(&self.focus).ok()?];
        c.at.as_deref().filter(|_| c.project.is_none())
    }

    pub(crate) fn projects(&self) -> BTreeSet<&str> {
        self.changes
            .iter()
            .filter_map(|c| c.project.as_deref())
            .collect()
    }

    pub(crate) fn paths<'a>(&'a self, project: &'a str) -> impl Iterator<Item = &'a str> {
        let mut changes = self
            .changes
            .iter()
            .filter(move |c| c.project.as_deref().unwrap_or("main") == project)
            .collect::<Vec<_>>();
        changes.sort_by_cached_key(|c| {
            (
                c.id != self.focus,
                !self.include.contains(&c.id),
                c.fixed,
                self.search
                    .routes
                    .iter()
                    .position(|r| r.together.contains(&c.id))
                    .unwrap_or(usize::MAX),
            )
        });
        changes
            .into_iter()
            .flat_map(|c| c.at.iter().chain(&c.test))
            .map(|k| contracts::path(k))
    }

    pub(crate) fn review(
        self,
        base: &Snapshot,
        proposal: &Snapshot,
        others: &BTreeMap<String, (Snapshot, Option<Snapshot>)>,
        records: &[Record],
        map: Option<&Catalog>,
    ) -> Result<Design> {
        let mut output = Design {
            origin: "proposed",
            focus: self.focus.clone(),
            check: "Keep the original and the local fix as controls. Reproduce the blocker. Test feasible steps, partial combinations and the exact set together. Try a false pass and a valid variation at the next read or retry. Count setup, shifted costs and a losing case. Stop if the result cannot change the choice.",
            ..self.search
        };
        for (id, current, proposed) in std::iter::once(("main", base, proposal)).chain(
            others
                .iter()
                .map(|(id, (s, next))| (id.as_str(), s, next.as_ref().unwrap_or(s))),
        ) {
            output.limited |= [current, proposed]
                .iter()
                .any(|s| s.limited || s.coverage.skipped != 0 || !s.coverage.reasons.is_empty());
            output.coverage.insert(
                id.to_owned(),
                RootCoverage {
                    file_limit: current.file_limit,
                    byte_limit: current.byte_limit,
                    current: current.coverage.clone(),
                    proposed: proposed.coverage.clone(),
                },
            );
        }
        let notes = areas::References::collect(records, base);
        output.snapshots.insert("main".into(), base.id.clone());
        output
            .proposed_snapshots
            .insert("main".into(), proposal.id.clone());
        for (id, (s, next)) in others {
            output.snapshots.insert(id.clone(), s.id.clone());
            output
                .proposed_snapshots
                .insert(id.clone(), next.as_ref().unwrap_or(s).id.clone());
        }
        for (id, expected) in &self.expect {
            ensure!(
                expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
                "expected one Weave snapshot per named project"
            );
            let actual = output
                .snapshots
                .get(id)
                .context("unknown project snapshot")?;
            if !actual.eq_ignore_ascii_case(expected) {
                output.changed_projects.push(id.clone());
            }
        }
        for c in &self.changes {
            let project = c.project.as_deref().unwrap_or("main");
            let (before, after) = if c.project.is_none() {
                (base, proposal)
            } else {
                let (s, next) = others
                    .get(project)
                    .context("supply each project explicitly with --also NAME=DIR")?;
                (s, next.as_ref().unwrap_or(s))
            };
            let key = c.at.as_deref().unwrap_or("");
            let (at, proposed, state) = binding(before, after, c.at.as_deref());
            let (test, proposed_test, mut test_state) = binding(before, after, c.test.as_deref());
            let test_binding = if test_state == "located"
                && let (Some(a), Some(b)) = (&test, &proposed_test)
            {
                test_binding(before, after, a, b, &mut output.limited)
            } else {
                None
            };
            if let Some(change) = &test_binding {
                test_state = if change.before.is_some() && change.after.is_some() {
                    "redirected"
                } else {
                    "binding_unknown"
                };
            }
            if matches!(state, "unresolved" | "incomplete")
                || test_state == "incomplete"
                || matches!(
                    test_state,
                    "missing_in_proposal" | "unresolved" | "binding_unknown"
                )
            {
                output.unresolved.push(c.id.clone());
            }
            let mut contracts = Vec::new();
            let mut revisit = Vec::new();
            if c.project.is_none() {
                if let Some(m) = map {
                    let enclosing = at.as_ref().and_then(|_| contracts::enclosing(base, key));
                    for d in m
                        .contracts
                        .iter()
                        .filter(|d| {
                            at.is_some() && contracts::matches(base, d, key)
                                || enclosing
                                    .as_ref()
                                    .is_some_and(|name| contracts::matches(base, d, name))
                                || test.is_some()
                                    && c.test
                                        .as_ref()
                                        .is_some_and(|k| contracts::matches(base, d, k))
                        })
                        .take(5)
                    {
                        if contracts.len() == 4 {
                            output.limited = true;
                            break;
                        }
                        contracts.push(d.id.clone());
                    }
                }
                for id in at.iter().chain(&test).flat_map(|e| notes.at(e)) {
                    if revisit.contains(id) {
                        continue;
                    }
                    if revisit.len() == 4 {
                        output.limited = true;
                        break;
                    }
                    revisit.push(id.clone());
                }
            }
            output.changes.push(Review {
                id: c.id.clone(),
                project: project.into(),
                state,
                needs: c.needs.iter().map(|n| n.options().to_vec()).collect(),
                fixed: c.fixed,
                excludes: c.excludes.clone(),
                callers: if at.is_some() {
                    callers(before, key, &mut output.limited)
                } else {
                    vec![]
                },
                proposed_callers: if proposed.is_some() {
                    callers(after, key, &mut output.limited)
                } else {
                    vec![]
                },
                at,
                proposed,
                test,
                proposed_test,
                test_binding,
                test_state: c.test.as_ref().map(|_| test_state),
                contracts,
                revisit,
            });
        }
        if let Some(m) = map {
            let active = self
                .changes
                .iter()
                .zip(&output.changes)
                .filter(|(c, r)| {
                    c.project.is_none()
                        && r.at.is_some()
                        && !c.fixed
                        && (output.selected.contains(&c.id)
                            || output.routes.iter().any(|v| v.together.contains(&c.id)))
                })
                .filter_map(|(c, _)| Some((c.id.as_str(), c.at.as_deref()?)));
            output.objections = decisions::objections(base, m, active, &mut output.limited);
        }
        // A handle for an independent replay, never a result or an
        // instruction to run code. Keep the procedure and selected set in it.
        let revision = map.and_then(Catalog::revision);
        let identity = serde_json::to_vec(&(
            &output.snapshots,
            &output.proposed_snapshots,
            &output.selected,
            &self.changes,
            revision,
        ))?;
        output.trial = blake3::hash(&identity).to_hex().to_string();
        Ok(output)
    }
}
