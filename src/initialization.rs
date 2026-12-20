//! Preparation, reported human/agent review and live host delivery are distinct.
pub(crate) mod catalog;
mod import;
pub mod instructions;
pub(crate) mod local_cli;
pub(crate) mod map;
pub(crate) mod review;
pub mod skills;
use crate::{graph::Graph, model::compact, records, snapshot::Snapshot, store::Project};
use anyhow::Result;
use serde::Serialize;

pub const GUIDE: &str = include_str!("../skills/weave-init/SKILL.md");
pub const PROMPT_REVISION: &str = "49-r2";
pub const UPDATE: &str = include_str!("../docs/migrations/49-r2/update.md");
pub const MIGRATE: &str = include_str!("../docs/migrations/49-r2/migrate.md");

#[derive(Serialize)]
pub struct Review {
    pub state: &'static str,
    pub record_count: Option<usize>,
    pub changed_records: usize,
    pub rechecked_records: usize,
    pub rechecks_unavailable: bool,
    pub unresolved_records: usize,
    pub reviewed_paths: usize,
    pub changed_paths: usize,
    pub unconfirmed_paths: usize,
    pub missing_paths: usize,
    pub guide: &'static str,
}

#[derive(Serialize, Clone)]
pub struct Target {
    pub path: String,
    pub anchor: String,
    pub basis: &'static str,
    pub line: u32,
    pub symbol: Option<String>,
    pub test_like: bool,
    pub calls: usize,
    pub conditions: usize,
}

pub(crate) fn candidates(graph: &Graph<'_>) -> Vec<Target> {
    let mut ranked = Vec::new();
    for (file, d) in graph.snapshot.files.iter().enumerate() {
        let Some(first) = d.text.lines().position(|line| !line.trim().is_empty()) else {
            // Empty files are still indexed, but have no line to follow.
            continue;
        };
        let line = first as u32 + 1;
        let name = d.path.to_ascii_lowercase();
        let test_path = name
            .split('/')
            .any(|s| matches!(s, "test" | "tests" | "spec" | "__tests__"))
            || name.rsplit('/').next().is_some_and(|n| {
                n.starts_with("test_") || n.contains("_test.") || n.contains(".test.")
            });
        let mut candidate = Target {
            path: d.path.clone(),
            anchor: format!("{}:{line}", d.path),
            basis: "text",
            line,
            symbol: None,
            test_like: test_path,
            calls: 0,
            conditions: 0,
        };
        let mut highest = (0, 0);
        if let Some(unit) = d.entry.syntax.cpp.as_deref()
            && let Some(f) = unit
                .functions
                .iter()
                .filter(|f| !f.incomplete || f.variants)
                .max_by_key(|f| {
                    (
                        f.checks.len().min(16),
                        f.calls.len().min(24),
                        std::cmp::Reverse(f.decl.start),
                    )
                })
        {
            let k = &f.decl;
            let unique = unit
                .functions
                .iter()
                .filter(|other| other.decl.name == k.name)
                .take(2)
                .count()
                == 1;
            candidate.anchor = if unique {
                format!("{}#{}", d.path, k.name)
            } else {
                format!("{}:{}-{}", d.path, k.start, k.end)
            };
            candidate.symbol = Some(compact(&k.name, 72));
            candidate.basis = if unit.test { "cpp_test" } else { "local_cpp" };
            candidate.test_like = unit.test;
            candidate.line = k.start;
            candidate.calls = f.calls.len();
            candidate.conditions = f.calls.iter().filter(|v| v.guarded || v.build).count();
            highest = (0, 1 + candidate.calls.min(10) + f.checks.len().min(8));
        }
        let fs = if d.text_only {
            d.focused_functions()
        } else {
            &d.entry.syntax.functions
        };
        for (function, f) in fs.iter().enumerate() {
            if d.entry.syntax.incomplete || d.text_only && f.pipeline.is_none() {
                continue;
            }
            let site = crate::graph::Site { file, function };
            let test = test_path || !d.text_only && graph.test_only(site);
            let links = if d.text_only || test {
                0
            } else {
                crate::query::trail::linked_files(graph, site)
            };
            let calls = f
                .pipeline
                .as_ref()
                .map_or(f.calls.len(), |p| p.calls.len() + p.external.len());
            let rank = (
                links,
                if test {
                    f.assertions.len().min(8) + 1
                } else {
                    usize::from(f.name == "main") * 30 + calls.min(10) + f.guards.len().min(5) + 1
                },
            );
            if rank > highest {
                highest = rank;
                candidate = Target {
                    path: d.path.clone(),
                    anchor: if f.name.len() <= 72
                        && fs
                            .iter()
                            .filter(|other| {
                                other.name == f.name
                                    && (f.owner.is_none() || other.owner == f.owner)
                            })
                            .take(2)
                            .count()
                            == 1
                    {
                        crate::query::trail::anchor(d, f)
                    } else {
                        format!("{}:{}", d.path, f.start)
                    },
                    basis: "syntax",
                    line: f.start,
                    symbol: Some(compact(&f.name, 72)),
                    test_like: test,
                    calls,
                    conditions: f
                        .guards
                        .iter()
                        .filter(|&&l| !d.text_only && graph.condition(site, l))
                        .count(),
                };
            }
        }
        if !crate::text::prose_or_data(&name) {
            highest.1 += 3
        }
        ranked.push((highest, candidate));
    }
    ranked.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    ranked.into_iter().map(|(_, item)| item).collect()
}

pub fn targets(graph: &Graph<'_>) -> Vec<Target> {
    let (sources, tests): (Vec<_>, Vec<_>) = candidates(graph)
        .into_iter()
        .partition(|item| !item.test_like);
    let max = 8usize.saturating_sub(tests.len().min(2));
    sources.into_iter().take(max).chain(tests).take(8).collect()
}

pub fn inspect(project: &Project, snapshot: &Snapshot) -> Review {
    let reviews = review::load(project, snapshot);
    let state = match &reviews.snapshot {
        _ if reviews.unavailable => "unavailable",
        None => "not_reported",
        Some(id) if *id == snapshot.id => "reported",
        _ => "earlier_snapshot",
    };
    let (reviewed_paths, changed_paths, missing_paths, unconfirmed_paths) =
        reviews.counts(snapshot);
    let records = records::storage::read(project).ok();
    let mut changed_records = 0;
    let mut rechecked_records = 0;
    let mut rechecks_unavailable = false;
    let mut unresolved_records = 0;
    for note in records.iter().flatten() {
        rechecks_unavailable |= note.history.unavailable;
        match note.state(snapshot).0 {
            "changed" => changed_records += 1,
            "rechecked" => rechecked_records += 1,
            "unresolved" => unresolved_records += 1,
            _ => (),
        }
    }
    Review {
        state,
        reviewed_paths,
        changed_paths,
        unconfirmed_paths,
        missing_paths,
        record_count: records.map(|v| v.len()),
        changed_records,
        rechecked_records,
        rechecks_unavailable,
        unresolved_records,
        guide: "weave guide",
    }
}

/// This is an explicit attestation by the caller. A matching snapshot and
/// eligible paths establish only what was available to inspect.
pub fn finish(
    project: &Project,
    snapshot: &Snapshot,
    expected: &str,
    paths: &[String],
) -> Result<Review> {
    review::save(project, snapshot, expected, paths)?;
    Ok(inspect(project, snapshot))
}
