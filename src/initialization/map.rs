//! Assemble and print the full, read-only project view. Saving a supplied
//! declaration is a separate, explicit operation under the project lock.
use super::{
    Target, catalog,
    review::{self, Reviews},
};
use crate::{
    graph::Graph,
    model::{AreaLabel, AreaLink, Coverage, Finding, MappedGoal, SCHEMA, compact},
    query::{
        atlas::{
            catalog::{Catalog, Layout},
            contracts::Bindings,
            paths,
        },
        reach,
    },
    records,
    snapshot::Snapshot,
    store::Project,
    terms::Scope,
    text, workspace,
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Args)]
pub(crate) struct Options {
    /// Focus on one component ID or inferred area shown by map.
    #[arg(long, conflicts_with = "path")]
    area: Option<String>,
    /// Select one project-relative file or directory.
    #[arg(long)]
    path: Option<String>,
    /// Show just the places that still need review.
    #[arg(long)]
    gaps: bool,
    /// Ignore local project state. Works without setup.
    #[arg(long, conflicts_with = "save")]
    stateless: bool,
    /// Preview supplied ownership and rules from a JSON file or - for stdin.
    #[arg(long, value_name = "FILE", conflicts_with = "serve")]
    from: Option<PathBuf>,
    /// Save supplied declarations locally on this exact snapshot.
    #[arg(long,requires_all=["from","snapshot"],conflicts_with_all=["area","path","gaps","serve","html"])]
    save: bool,
    #[arg(long, requires = "save")]
    snapshot: Option<String>,
    /// Confirm the current revision when changing an existing map.
    #[arg(long, requires = "save", value_name = "REVISION")]
    replace: Option<String>,
    /// Print only portable declarations as JSON. Never exports code, reviews or records.
    #[arg(long,conflicts_with_all=["save","area","path","gaps","html","serve"])]
    pub export: bool,
}

#[derive(Serialize)]
pub(crate) struct Summary {
    pub overview_only: bool,
    pub needs_refresh: bool,
    pub areas: usize,
    pub declared: usize,
    pub assigned_files: usize,
    pub dependencies: usize,
    pub contracts: usize,
    pub code_bindings: crate::query::atlas::contracts::BindingCounts,
    pub test_bindings: crate::query::atlas::contracts::BindingCounts,
    pub bound_tests: usize,
    pub changed_references: usize,
    pub missing_references: usize,
    pub omitted_bindings: usize,
    pub rules: usize,
    pub unbound_scopes: usize,
    pub unmatched_selectors: usize,
    pub ambiguous_owners: usize,
    pub revision: Option<String>,
    pub reviewed: usize,
    pub changed: usize,
    pub unconfirmed: usize,
    pub missing: usize,
    pub unreviewed: usize,
    pub available: bool,
}
impl Summary {
    fn new(
        s: &Snapshot,
        layout: &Layout,
        data: &Catalog,
        reviews: &Reviews,
        available: bool,
        bindings: &Bindings,
    ) -> Self {
        let (reviewed, changed, missing, unconfirmed) = reviews.counts(s);
        Self {
            areas: layout.labels.len(),
            needs_refresh: data.legacy_revision.is_some(),
            overview_only: data.overview_only,
            declared: data.components.len(),
            dependencies: data.components.iter().map(|c| c.uses.len()).sum(),
            rules: data.rules().count(),
            contracts: bindings
                .contracts
                .iter()
                .filter(|v| v.declaration.kind != "component")
                .count(),
            code_bindings: bindings.code_bindings,
            test_bindings: bindings.test_bindings,
            bound_tests: bindings.tests,
            changed_references: bindings.changed,
            missing_references: bindings.unresolved,
            omitted_bindings: data.omitted_bindings,
            assigned_files: layout
                .owners
                .iter()
                .enumerate()
                .filter(|(i, _)| layout.at(*i).basis == "reported")
                .count(),
            unbound_scopes: layout.unbound_scopes,
            unmatched_selectors: layout.unmatched,
            ambiguous_owners: layout.ambiguous,
            revision: data.revision(),
            reviewed,
            changed,
            missing,
            unconfirmed,
            unreviewed: s
                .files
                .len()
                .saturating_sub(reviewed + changed + unconfirmed),
            available: available && !reviews.unavailable,
        }
    }
}
pub(crate) fn summary(p: &Project, s: &Snapshot) -> Summary {
    let input = catalog::load(p);
    let ok = input.is_ok();
    let data = input.unwrap_or_default();
    let layout = Layout::new(s, &data);
    Summary::new(
        s,
        &layout,
        &data,
        &review::load(p, s),
        ok,
        &Bindings::new(s, &layout, &data),
    )
}
#[derive(Serialize)]
struct File {
    path: String,
    basis: &'static str,
    review: &'static str,
    anchor: String,
    functions: usize,
    tests: usize,
    calls: usize,
    assertions: usize,
    unavailable: usize,
    conditional: usize,
}
#[derive(Serialize)]
struct Next {
    anchor: String,
    reason: &'static str,
}
#[derive(Serialize)]
struct Area {
    #[serde(flatten)]
    label: AreaLabel,
    files: Vec<File>,
    reviewed: usize,
    changed: usize,
    incoming: usize,
    outgoing: usize,
    checks: usize,
    uses: Vec<String>,
    used_by: Vec<String>,
    pending: usize,
    goals: Vec<String>,
    contracts: Vec<String>,
    next: Option<Next>,
}
impl Area {
    fn new(label: AreaLabel) -> Self {
        Self {
            label,
            files: vec![],
            reviewed: 0,
            changed: 0,
            incoming: 0,
            outgoing: 0,
            checks: 0,
            uses: vec![],
            used_by: vec![],
            pending: 0,
            goals: vec![],
            contracts: vec![],
            next: None,
        }
    }
}
#[derive(Serialize)]
pub(crate) struct Map {
    schema: u8,
    snapshot: String,
    mode: &'static str,
    status: &'static str,
    coverage: Coverage,
    summary: Summary,
    areas: Vec<Area>,
    links: Vec<AreaLink>,
    unresolved: BTreeMap<String, usize>,
    skipped_calls: usize,
    goals: Vec<MappedGoal>,
    contracts: Vec<crate::model::BoundContract>,
    unresolved_goals: usize,
    opportunities: Vec<Finding>,
    focused: bool,
    gaps: bool,
}

fn files(
    g: &Graph<'_>,
    layout: &Layout,
    reviews: &Reviews,
    targets: Vec<Target>,
    filter: Option<&str>,
) -> BTreeMap<String, Area> {
    let ranked = targets
        .into_iter()
        .enumerate()
        .map(|(i, t)| (t.path, (i, t.anchor)))
        .collect::<BTreeMap<_, _>>();
    let mut best = BTreeMap::new();
    let mut areas = layout
        .labels
        .iter()
        .map(|(k, label)| (k.clone(), Area::new(label.clone())))
        .collect::<BTreeMap<_, _>>();
    for (i, d) in g.snapshot.files.iter().enumerate() {
        if filter.is_some_and(|p| !Scope::contains(p, &d.path)) {
            continue;
        }
        let area = areas.get_mut(&layout.owners[i]).unwrap();
        let review = reviews.state(&d.path, &d.entry.digest);
        area.reviewed += usize::from(review == "current");
        area.changed += usize::from(review == "changed");
        let count = d.entry.syntax.functions.len();
        let cpp = d.entry.syntax.cpp.as_deref();
        let bodies = cpp.map_or(0, |unit| {
            unit.functions
                .iter()
                .filter(|f| !f.incomplete || f.variants)
                .count()
        });
        let tests = (0..count)
            .filter(|&function| g.test_only(crate::graph::Site { file: i, function }))
            .count();
        let tests = tests
            + if cpp.is_some_and(|unit| unit.test) {
                bodies
            } else {
                0
            };
        let basis = if cpp.is_some_and(|unit| unit.partial)
            || d.entry.syntax.incomplete
            || cpp.is_some_and(|u| u.functions.iter().any(|f| f.incomplete && !f.variants))
        {
            "incomplete"
        } else if !d.text_only {
            if count > 0 && count == tests {
                "test"
            } else {
                "syntax"
            }
        } else if cpp.is_some_and(|unit| unit.test) && bodies > 0 {
            "cpp_test"
        } else if bodies > 0 {
            "local_cpp"
        } else if cpp.is_some_and(|unit| !unit.types.is_empty() || !unit.declarations.is_empty()) {
            "cpp_declaration"
        } else if let Some(kind @ ("data" | "wrapper" | "directives")) = cpp.map(|u| u.category()) {
            kind
        } else if text::prose_or_data(&d.path) {
            "document"
        } else {
            "text"
        };
        let (priority, anchor) = ranked
            .get(&d.path)
            .cloned()
            .unwrap_or_else(|| (usize::MAX, d.path.clone()));
        let needs = match review {
            "changed" => Some((0, "changed since review")),
            "earlier_snapshot" => Some((1, "earlier snapshot only")),
            "unreviewed" | "unavailable" => Some((1, "no current review")),
            _ if matches!(basis, "text" | "incomplete") => Some((2, "limited syntax coverage")),
            _ => None,
        };
        if let Some((kind, reason)) = needs {
            let rank = (kind, priority);
            let prev = best
                .entry(layout.owners[i].as_str())
                .or_insert((usize::MAX, usize::MAX));
            if rank < *prev {
                area.next = Some(Next {
                    anchor: anchor.clone(),
                    reason,
                });
                *prev = rank;
            }
        }
        area.files.push(File {
            path: d.path.clone(),
            basis,
            review,
            anchor,
            functions: count + bodies,
            tests,
            calls: cpp.map_or_else(
                || d.entry.syntax.functions.iter().map(|f| f.calls.len()).sum(),
                |u| u.functions.iter().map(|f| f.calls.len()).sum(),
            ),
            assertions: cpp.map_or_else(
                || {
                    d.entry
                        .syntax
                        .functions
                        .iter()
                        .map(|f| f.assertions.len())
                        .sum()
                },
                |u| u.functions.iter().map(|f| f.checks.len()).sum(),
            ),
            unavailable: cpp.map_or(0, |u| {
                u.functions
                    .iter()
                    .filter(|f| f.incomplete && !f.variants)
                    .count()
            }),
            conditional: cpp.map_or(0, |u| u.functions.iter().filter(|f| f.variants).count()),
        });
    }
    areas
}

fn assemble(
    g: &Graph<'_>,
    input: &Catalog,
    options: &Options,
    project: Option<&Project>,
    mut coverage: Coverage,
    available: bool,
) -> Result<Map> {
    let s = g.snapshot;
    input.note_limits(&mut coverage);
    let reviews = project.map(|p| review::load(p, s)).unwrap_or_default();
    if reviews.unavailable {
        coverage.note("review history unavailable");
    }
    let notes = project
        .map(records::storage::read)
        .transpose()
        .unwrap_or_else(|_| {
            coverage.note("retained records unavailable");
            None
        })
        .unwrap_or_default();
    records::rechecks::note_limits(&notes, &mut coverage);
    let (mut goals, unresolved_goals) = records::areas::project(&notes, s);
    if unresolved_goals != 0 {
        coverage.note("recorded anchor unresolved");
    }
    let layout = Layout::new(s, input);
    if layout.ambiguous > 0 {
        coverage.note("overlapping ownership patterns");
    }
    let mut bindings = Bindings::new(s, &layout, input);
    if input.omitted_bindings > 0 {
        coverage.note("external bindings omitted");
    }
    let summary = Summary::new(s, &layout, input, &reviews, available, &bindings);
    if bindings.unresolved > 0 {
        coverage.note("architecture reference unresolved");
    }
    let path = options.path.as_deref().map(|p| {
        p.replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned()
    });
    if let Some(p) = &path {
        ensure!(
            !p.is_empty() && p.split('/').all(workspace::safe_part),
            "provide one relative path"
        );
    }
    let selected = |key: &str| {
        path.as_deref()
            .is_none_or(|p| Scope::contains(p, crate::query::atlas::contracts::path(key)))
    };
    let mut areas = files(g, &layout, &reviews, super::candidates(g), path.as_deref());
    for c in &input.components {
        areas.get_mut(&c.id).unwrap().uses.clone_from(&c.uses);
        for dest in &c.uses {
            areas.get_mut(dest).unwrap().used_by.push(c.id.clone());
        }
    }
    let mut affected = BTreeSet::new();
    for (id, indices) in &bindings.areas {
        for &idx in indices {
            let contract = &bindings.contracts[idx];
            let declaration = &contract.declaration;
            if path.is_some()
                && !(input.contracts[idx].at.is_empty() && declaration.scope.contains(id))
                && !declaration
                    .at
                    .iter()
                    .chain(&declaration.tests)
                    .any(|reference| selected(reference))
            {
                continue;
            }
            if contract.missing > 0 || contract.changed > 0 {
                affected.insert(id.to_owned());
            }
            areas
                .get_mut(id)
                .unwrap()
                .contracts
                .push(contract.declaration.id.clone());
        }
    }
    // Project only directly declared relationships. A sibling operation
    // never inherits a decision merely because the owner is the same.
    let mut attached = BTreeMap::<&str, Vec<&str>>::new();
    for bound in &bindings.contracts {
        let d = &bound.declaration;
        for relation in &d.relations {
            match relation.kind.as_str() {
                "governs" | "steps" | "trigger" => {
                    attached.entry(&relation.to).or_default().push(&d.id)
                }
                "satisfies" | "preserves" => attached.entry(&d.id).or_default().push(&relation.to),
                _ => {}
            }
        }
    }
    let available_ids = bindings
        .contracts
        .iter()
        .map(|d| d.declaration.id.as_str())
        .collect::<BTreeSet<_>>();
    for a in areas.values_mut() {
        let mut related = a
            .contracts
            .iter()
            .filter_map(|id| attached.get(id.as_str()))
            .flatten()
            .filter(|id| available_ids.contains(**id))
            .copied()
            .collect::<BTreeSet<_>>();
        if !related.is_empty() {
            // Validation sorts direct declarations by ID. Filter against that
            // unchanged prefix before appending the sorted, unique neighbors.
            related.retain(|id| {
                a.contracts
                    .binary_search_by(|d| d.as_str().cmp(id))
                    .is_err()
            });
            a.contracts.extend(related.into_iter().map(str::to_owned));
        }
    }
    let selected_files = s
        .files
        .iter()
        .enumerate()
        .map(|(i, d)| {
            options
                .area
                .as_ref()
                .is_none_or(|id| *id == layout.owners[i])
                && path.as_deref().is_none_or(|p| Scope::contains(p, &d.path))
        })
        .collect::<Vec<_>>();
    let mut topology = paths::collect(g, &layout, &selected_files);
    if topology.skipped != 0 {
        coverage.note("map call budget reached");
    }
    for edge in &topology.links {
        if edge.kind == "test" {
            areas.get_mut(&edge.to_area).unwrap().checks += 1;
        } else if edge.from_area != edge.to_area {
            areas.get_mut(&edge.from_area).unwrap().outgoing += 1;
            areas.get_mut(&edge.to_area).unwrap().incoming += 1;
        }
    }
    for goal in &goals {
        for key in &goal.entries {
            if !selected(key) {
                continue;
            }
            let path = key.split(['#', ':']).next().unwrap_or_default();
            if let Ok(index) = s.files.binary_search_by_key(&path, |d| d.path.as_str()) {
                let a = areas.get_mut(&layout.owners[index]).unwrap();
                // All of this goal's anchors are visited consecutively.
                if a.goals.last() != Some(&goal.record_id) {
                    a.goals.push(goal.record_id.clone());
                    if goal.active && goal.state == "changed" {
                        a.pending += 1;
                    }
                }
            }
        }
    }
    let mut opportunities = reach::survey(g);
    let focused = options.area.is_some() || path.is_some();
    if focused {
        areas.retain(|key, a| {
            options.area.as_ref().is_some_and(|v| v == key)
                || path
                    .as_ref()
                    .is_some_and(|p| a.files.iter().any(|f| Scope::contains(p, &f.path)))
        });
        ensure!(
            !areas.is_empty(),
            "unknown area or unavailable path. Inspect weave map for current IDs"
        );
    }
    if options.gaps {
        areas.retain(|id, a| {
            a.next.is_some() || a.pending > 0 || a.files.is_empty() || affected.contains(id)
        });
    }
    if focused || options.gaps {
        topology.links.retain(|edge| {
            areas.contains_key(&edge.from_area)
                || areas.contains_key(&edge.to_area)
                || edge.via.iter().any(|step| {
                    s.files
                        .binary_search_by_key(&step.path.as_str(), |d| d.path.as_str())
                        .is_ok_and(|i| selected_files[i] && areas.contains_key(&layout.owners[i]))
                })
        });
        let ids = areas
            .values()
            .flat_map(|a| &a.goals)
            .collect::<BTreeSet<_>>();
        goals.retain(|r| ids.contains(&r.record_id));
        let contracts = areas
            .values()
            .flat_map(|a| &a.contracts)
            .collect::<BTreeSet<_>>();
        bindings
            .contracts
            .retain(|v| contracts.contains(&v.declaration.id));
        opportunities.retain(|f| {
            f.evidence.iter().any(|e| {
                selected(&e.path)
                    && s.files
                        .binary_search_by_key(&e.path.as_str(), |d| d.path.as_str())
                        .is_ok_and(|i| areas.contains_key(&layout.owners[i]))
            })
        });
    }
    let mut areas = areas.into_values().collect::<Vec<_>>();
    areas.sort_by_key(|a| {
        (
            a.changed == 0,
            a.next.is_none(),
            a.label.basis == "path",
            std::cmp::Reverse(a.incoming + a.outgoing),
        )
    });
    Ok(Map {
        schema: SCHEMA,
        snapshot: s.id.clone(),
        mode: if options.from.is_some() && !options.save {
            "preview"
        } else if project.is_some() {
            "project"
        } else {
            "stateless"
        },
        status: if coverage.reasons.is_empty() {
            "ready"
        } else {
            "partial"
        },
        coverage,
        summary,
        areas,
        links: topology.links,
        unresolved: topology.unresolved,
        skipped_calls: topology.skipped,
        goals,
        contracts: bindings.contracts,
        unresolved_goals,
        opportunities,
        focused,
        gaps: options.gaps,
    })
}

fn project(root: &Path, options: &Options) -> Result<Option<Project>> {
    if options.stateless {
        Ok(None)
    } else {
        Project::open(root)
    }
}
pub(crate) fn export(root: &Path, options: &Options) -> Result<Catalog> {
    if let Some(path) = &options.from {
        return catalog::supplied(path);
    }
    catalog::load(&project(root, options)?.context("no prepared project")?)
}

pub(crate) fn build(root: &Path, options: &Options) -> Result<Map> {
    let project = project(root, options)?;
    let mut input = options.from.as_deref().map(catalog::supplied).transpose()?;
    let cache = project
        .as_ref()
        .map(Project::load)
        .transpose()?
        .unwrap_or_default();
    let s = workspace::analyze(root, workspace::DEFAULT_FILES, cache);
    let mut coverage = s.coverage.clone();
    let mut available = true;
    if options.save {
        let p = project
            .as_ref()
            .context("run weave setup before saving an architecture map")?;
        let data = input.take().context("supply a map with --from")?;
        return catalog::save(
            p,
            root,
            &s,
            data,
            options.snapshot.as_deref().unwrap_or_default(),
            options.replace.as_deref(),
            |data| assemble(&Graph::new(&s), data, options, Some(p), coverage, true),
        );
    }
    if let Some(preview) = &mut input {
        preview.captured = crate::query::atlas::contracts::capture(&s, preview);
    }
    let input = input.unwrap_or_else(|| {
        project
            .as_ref()
            .map(catalog::load)
            .transpose()
            .unwrap_or_else(|_| {
                coverage.note("architecture map unavailable");
                available = false;
                None
            })
            .unwrap_or_default()
    });
    let report = assemble(
        &Graph::new(&s),
        &input,
        options,
        project.as_ref(),
        coverage,
        available,
    )?;
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, &s),
        "sources changed while mapping. Retry with a stable checkout"
    );
    Ok(report)
}

fn qualified(
    statement: &str,
    when: &[crate::model::Condition],
    bounds: &[crate::model::RuleBound],
) -> String {
    let mut parts = Vec::new();
    if !when.is_empty() {
        let gates = when
            .iter()
            .map(|gate| format!("{} in [{}]", gate.config, gate.any_of.join(", ")))
            .collect::<Vec<_>>();
        parts.push(format!("When {}", gates.join(" and ")));
    }
    parts.push(statement.to_owned());
    for limit in bounds {
        parts.push(format!(
            "{} {} {} {}",
            limit.measure, limit.op, limit.limit, limit.unit
        ));
    }
    parts.join(" · ")
}
fn describe_contract(d: &crate::model::Contract) -> String {
    qualified(&d.statement, &d.when, &d.bounds)
}
fn describe_rule(r: &crate::model::AreaRule) -> String {
    qualified(&r.statement, &r.when, &r.bounds)
}
impl Map {
    pub fn print(&self, out: &mut impl Write) -> io::Result<()> {
        let n = &self.summary;
        writeln!(
            out,
            "Project map · {} files · {} areas ({} declared) · {} reviewed · {} changed · {} unreviewed",
            self.coverage.files, n.areas, n.declared, n.reviewed, n.changed, n.unreviewed
        )?;
        writeln!(
            out,
            "Snapshot {} · {}{}",
            self.snapshot,
            self.mode,
            n.revision
                .as_ref()
                .map_or(String::new(), |id| format!(" · reported map {id}"))
        )?;
        if let Some(c) = &self.coverage.cpp {
            let native = self.links.iter().filter(|l| l.cpp.is_some()).count();
            let tests = self
                .links
                .iter()
                .filter(|l| l.cpp.is_some() && l.kind == "test")
                .count();
            writeln!(
                out,
                "C++ · {} definitions · {} call expressions · {native} source links in this map ({tests} from test sources)",
                c.definitions, c.call_sites
            )?;
            writeln!(
                out,
                "  {} test files · {} test-source definitions · {} assertion sites · execution unverified",
                c.test_files, c.test_definitions, c.assertion_sites
            )?;
        }
        if !self.coverage.reasons.is_empty() {
            writeln!(out, "Partial · {}", self.coverage.reasons.join(", "))?;
        }
        if n.unconfirmed > 0 {
            writeln!(
                out,
                "Earlier snapshot only · {} files without individual review fingerprints",
                n.unconfirmed
            )?;
        }
        if n.omitted_bindings > 0 {
            writeln!(
                out,
                "{} excluded or unsupported external bindings omitted",
                n.omitted_bindings
            )?;
        }
        if n.missing != 0 || n.unmatched_selectors != 0 || n.unbound_scopes != 0 {
            writeln!(
                out,
                "Gaps · {} missing reviewed files · {} unmatched selectors · {} scopes outside the component map",
                n.missing, n.unmatched_selectors, n.unbound_scopes
            )?;
        }
        let unresolved: usize = self.unresolved.values().sum();
        if n.ambiguous_owners > 0 {
            writeln!(out, "{} ambiguous file owners withheld", n.ambiguous_owners)?;
        }
        for (name, b) in [("Source", n.code_bindings), ("Test", n.test_bindings)] {
            if b.missing > 0 {
                writeln!(
                    out,
                    "{name} gaps · {} on unavailable files, {} selectors unresolved inside admitted files",
                    b.file_unavailable, b.selector_unresolved
                )?;
            }
            if b.total > 0 {
                writeln!(
                    out,
                    "{name} bindings · {}/{} resolved · {} changed · {} missing · {} omitted",
                    b.resolved, b.total, b.changed, b.missing, b.omitted
                )?;
            }
        }
        if n.contracts > 0 {
            writeln!(
                out,
                "{} reported contracts · {} distinct bound tests · {} changed and {} missing references",
                n.contracts, n.bound_tests, n.changed_references, n.missing_references
            )?;
        }
        writeln!(
            out,
            "{} syntax links in view · {} unresolved calls in scope · {} outside budget",
            self.links.len(),
            unresolved,
            self.skipped_calls
        )?;
        if self.areas.is_empty() && self.gaps {
            writeln!(out, "No further file review targets in this selection.")?;
        }
        for a in self.areas.iter().take(32) {
            writeln!(
                out,
                "{} · {} · {}/{} reviewed · {} in / {} out · {} test calls · {} reports",
                a.label.id,
                a.label.basis,
                a.reviewed,
                a.files.len(),
                a.incoming,
                a.outgoing,
                a.checks,
                a.goals.len()
            )?;
            if let Some(next) = &a.next {
                writeln!(out, "  {} · {}", next.anchor, next.reason)?;
            }
            if a.pending > 0 {
                writeln!(out, "  {} pending rechecks · weave impact", a.pending)?;
            }
            if a.files.is_empty() {
                writeln!(out, "  No admitted source for this declaration.")?;
            }
            if !self.focused {
                continue;
            }
            if let Some(ref purpose) = a.label.purpose {
                writeln!(out, "  Purpose  {purpose}")?;
            }
            if let Some(parent) = &a.label.parent {
                writeln!(out, "  Parent  {parent}")?;
            }
            for (target, ancestor) in &a.label.inherited {
                writeln!(out, "  Restriction on {target} inherited from {ancestor}")?;
            }
            if !a.uses.is_empty() {
                writeln!(out, "  Declared dependencies  {}", a.uses.join(", "))?;
            }
            if !a.used_by.is_empty() {
                writeln!(out, "  Declared users  {}", a.used_by.join(", "))?;
            }
            if !a.label.forbids.is_empty() {
                writeln!(
                    out,
                    "  Restricted dependencies  {}",
                    a.label.forbids.join(", ")
                )?;
            }
            for (id, why) in &a.label.reasons {
                writeln!(out, "    {id}  {why}")?;
            }
            for r in &a.label.rules {
                writeln!(out, "  {}  {}", r.entity, describe_rule(r))?;
                if let Some(description) = &r.description {
                    writeln!(out, "    {description}")?;
                }
            }
            for f in &a.files {
                writeln!(out, "  {} · {} · {}", f.anchor, f.basis, f.review)?;
            }
        }
        if self.areas.len() > 32 {
            writeln!(
                out,
                "{} more areas available with --json or select --path",
                self.areas.len() - 32
            )?;
        }
        if self.focused {
            for item in &self.contracts {
                let d = &item.declaration;
                writeln!(out, "  {}  {}", d.id, describe_contract(d))?;
                if let Some(description) = &d.description {
                    writeln!(out, "    {description}")?;
                }
                for pre in &d.pre {
                    writeln!(out, "    Before  {pre}")?;
                }
                for post in &d.post {
                    writeln!(out, "    After  {post}")?;
                }
                for (name, behavior) in &d.errors {
                    writeln!(out, "    On {name}  {behavior}")?;
                }
                for link in &d.relations {
                    writeln!(out, "    {}  {}", link.kind, link.to)?;
                }
                if let Some(why) = &d.because {
                    writeln!(out, "    Why  {why}")?;
                }
                for alt in &d.alternatives {
                    writeln!(out, "    Considered  {alt}")?;
                }
                for entry in &d.at {
                    writeln!(out, "    At  {entry}")?;
                    if let Some(purpose) = d.purposes.get(entry) {
                        writeln!(out, "      {purpose}")?;
                    }
                }
                for t in &d.tests {
                    writeln!(out, "    Test reference  {t}")?;
                    if let Some(purpose) = d.purposes.get(t) {
                        writeln!(out, "      {purpose}")?;
                    }
                }
                for gap in &d.gaps {
                    writeln!(out, "    Gap  {gap}")?;
                }
                if item.missing + item.changed > 0 {
                    writeln!(
                        out,
                        "    Revisit · {} changed, {} missing inputs",
                        item.changed, item.missing
                    )?;
                }
            }
            for l in self
                .links
                .iter()
                .filter(|l| l.restricted)
                .chain(self.links.iter().filter(|l| !l.restricted))
                .take(20)
            {
                writeln!(
                    out,
                    "  {}  {} (line {}) → {}{}",
                    l.kind,
                    l.from,
                    l.line,
                    l.to,
                    if l.restricted {
                        " · check reported restriction"
                    } else {
                        ""
                    }
                )?;
                for step in &l.via {
                    writeln!(
                        out,
                        "    {}  {}:{}  {}",
                        step.role, step.path, step.line, step.symbol
                    )?;
                }
                if let Some(c) = &l.cpp {
                    writeln!(
                        out,
                        "    C++ column {} · {}{}{}{}",
                        c.column,
                        c.basis,
                        if c.deferred { " · deferred" } else { "" },
                        if c.guarded { " · guarded" } else { "" },
                        c.build_guard
                            .as_ref()
                            .map_or(String::new(), |v| format!(" · {v}"))
                    )?;
                }
            }
            if self.links.len() > 20 {
                writeln!(out, "  {} more links in --json", self.links.len() - 20)?;
            }
            for g in &self.goals {
                writeln!(out, "  {} · {} · {}", g.record_id, g.state, g.goal)?;
                if let Some(v) = &g.must_hold {
                    writeln!(out, "    Preserve  {v}")?;
                }
                if let Some(v) = &g.reason {
                    writeln!(out, "    Why  {v}")?;
                }
                if let Some(v) = &g.alternative {
                    writeln!(out, "    Alternative  {v}")?;
                }
                if let Some(v) = &g.revisit {
                    writeln!(out, "    Revisit when  {v}")?;
                }
                if !g.check.is_empty() {
                    writeln!(out, "    Check  {}", g.check)?;
                }
            }
        }
        for opportunity in &self.opportunities {
            writeln!(out, "  Question  {}", compact(&opportunity.summary, 180))?;
        }
        writeln!(
            out,
            "Use weave map --area ID for details or weave scan --anchor REF to investigate. Verify call bindings."
        )
    }
}

/// Keep the whole declared route in JSON. In compact text keep the
/// endpoints, the independent reader and a visible count of omissions.
pub(crate) fn print_objection(
    out: &mut impl Write,
    q: &crate::model::Reconsider,
    change: Option<&str>,
    entry: Option<&str>,
) -> io::Result<()> {
    let at = change.map_or(String::new(), |key| format!("{key} · "));
    let message = qualified(
        &format!(
            "{} set aside “{}”",
            q.decision,
            compact(&q.alternative, 156)
        ),
        &q.when,
        &q.bounds,
    );
    writeln!(out, "  Revisit  {at}{}", compact(&message, 480))?;
    let mut chain = q.decision.clone();
    let count = q.steps.len();
    for (i, step) in q.steps.iter().enumerate() {
        if count > 6 && i == 3 {
            chain.push_str(&format!(" … {} links …", count - 5));
        }
        if count <= 6 || i < 3 || i + 2 >= count {
            chain.push_str(&format!(" {} {}", step.relation, step.id));
        }
    }
    if let Some(peer) = &q.peer {
        chain.push_str(&format!(" ← {} ({})", peer.id, peer.relation));
    }
    writeln!(out, "    Declared  {}", compact(&chain, 420))?;
    let warnings = q
        .steps
        .iter()
        .chain(&q.peer)
        .filter(|v| v.state != "reported" || v.conditional)
        .collect::<Vec<_>>();
    for point in warnings.iter().take(4) {
        writeln!(
            out,
            "    Verify  {} · {}{}",
            point.id,
            point.state,
            if point.conditional {
                " · check active conditions"
            } else {
                ""
            }
        )?;
    }
    if warnings.len() > 4
        || count > 6
        || message.chars().count() > 480
        || chain.chars().count() > 420
    {
        writeln!(
            out,
            "    See --json for all {} steps and {} checks or gaps.",
            count,
            warnings.len()
        )?;
    }
    for point in q
        .steps
        .first()
        .filter(|p| count > 1 && p.at.as_deref() != entry)
        .into_iter()
        .chain(q.steps.last())
        .chain(&q.peer)
    {
        if let Some(at) = &point.at {
            write!(out, "    Inspect  {at}")?;
        } else if point.test.is_some() {
            write!(out, "    Inspect  {}", point.id)?;
        } else {
            continue;
        }
        if let Some(test) = &point.test {
            write!(out, " · test {test}")?;
        }
        writeln!(out)?;
    }
    if let Some(other) = &q.other {
        let links = other
            .steps
            .iter()
            .map(|step| step.id.as_str())
            .collect::<Vec<_>>();
        write!(out, "    Also verify  {}", compact(&links.join(" → "), 120))?;
        if other
            .steps
            .iter()
            .chain(&other.peer)
            .any(|step| step.state == "changed")
        {
            write!(out, " · changed")?;
        }
        if other
            .steps
            .iter()
            .chain(&other.peer)
            .any(|step| step.conditional)
        {
            write!(out, " · check active conditions")?;
        }
        for point in other.steps.last().into_iter().chain(&other.peer) {
            if let Some(at) = &point.at {
                write!(out, " · {at}")?;
            }
            if let Some(test) = &point.test {
                write!(out, " · test {test}")?;
            }
        }
        writeln!(out)?;
    }
    if change.is_none() {
        writeln!(
            out,
            "    Does this dependency explain the rejection? If so, keep the guarantee fixed and test changing both. Replay the original failure and check other readers."
        )?;
    }
    if q.limited {
        writeln!(
            out,
            "    Selected route only. Inspect the decision and remaining dependencies in the map."
        )?;
    }
    Ok(())
}

/// The map has the full declarations. Ordinary tasks get a decision, the
/// most useful check and one reason to follow the path further.
pub(crate) fn print_context(
    out: &mut impl Write,
    c: &crate::model::ProjectContext,
) -> io::Result<()> {
    let a = &c.area;
    if a.basis == "reported" {
        write!(
            out,
            "Reported · weave map {}--area {}",
            if c.transient { "--from - " } else { "" },
            a.id
        )?;
        if let Some(parent) = &a.parent {
            write!(out, " · parent {parent}")?;
        }
        if !a.forbids.is_empty() {
            write!(
                out,
                " · restricted dependencies {}",
                compact(&a.forbids.join(", "), 80)
            )?;
        }
        writeln!(out)?;
    }
    let mut facts = Vec::new();
    let add = |list: &mut Vec<String>, text: &str| {
        let text = compact(text, 142);
        if !list.contains(&text) {
            list.push(text);
        }
    };
    for v in &c.contracts {
        if !v.declaration.when.is_empty() || !v.declaration.bounds.is_empty() {
            add(&mut facts, &describe_contract(&v.declaration));
        }
        for e in v
            .declaration
            .relations
            .iter()
            .filter(|e| e.kind == "forbids_effect")
            .take(4)
        {
            writeln!(
                out,
                "  {}",
                qualified(
                    &format!("Restricted effect  {}", e.to),
                    &v.declaration.when,
                    &[]
                )
            )?;
        }
        if v.changed + v.missing > 0 {
            writeln!(
                out,
                "  {} · {} changed, {} missing references",
                v.declaration.id, v.changed, v.missing
            )?;
        }
        if let Some(why) = &v.declaration.because {
            add(&mut facts, &qualified(why, &v.declaration.when, &[]));
        }
    }
    for v in a.reasons.values() {
        add(&mut facts, v);
    }
    for r in &a.rules {
        add(&mut facts, &describe_rule(r));
    }
    if facts.is_empty() {
        if let Some(d) = c.contracts.first() {
            add(&mut facts, &describe_contract(&d.declaration));
        } else if let Some(v) = &a.purpose {
            add(&mut facts, v);
        }
    }
    for fact in facts.iter().take(2) {
        writeln!(out, "  {fact}")?;
    }
    if let Some(target) = c
        .contracts
        .iter()
        .find(|v| v.declaration.tests.contains(&c.entry))
        .and_then(|v| v.declaration.at.first())
    {
        writeln!(out, "  Declared target  {target}")?;
    } else if let Some(test) = c.contracts.iter().find_map(|v| v.declaration.tests.first()) {
        writeln!(out, "  Declared test  {test}")?;
    }
    if let Some(q) = &c.reconsider {
        print_objection(out, q, None, Some(&c.entry))?;
    }
    for route in &c.routes {
        let restricted = route.steps.iter().any(|e| e.restricted);
        if route.goals.is_empty() && !restricted && route.steps.len() < 2 && !a.rules.is_empty() {
            continue;
        }
        let Some(first) = route.steps.first() else {
            continue;
        };
        write!(out, "  {}  {}", route.direction, first.from)?;
        for edge in &route.steps {
            write!(out, " L{} → {}", edge.line, edge.to)?;
        }
        writeln!(out)?;
        if restricted {
            writeln!(out, "    Check the reported dependency restriction.")?;
        }
        if route.goals.is_empty() {
            if let Some(rule) = route.area.rules.first() {
                writeln!(
                    out,
                    "    {}  {}",
                    route.area.id,
                    compact(&describe_rule(rule), 124)
                )?;
            } else if let Some(bound) = route.contracts.first() {
                writeln!(
                    out,
                    "    {}  {}",
                    bound.declaration.id,
                    compact(&describe_contract(&bound.declaration), 124)
                )?;
            }
        }
        for g in &route.goals {
            writeln!(
                out,
                "    {} · {} · {}",
                g.record_id,
                g.state,
                compact(g.must_hold.as_deref().unwrap_or(&g.goal), 116)
            )?;
        }
    }
    Ok(())
}
