// Weave runs entirely on local evidence. Only explicit setup enables persisted facts.
mod branches;
mod facts;
mod foundations;
mod graph;
mod hook;
mod initialization;
mod model;
mod preview;
mod query;
mod records;
#[cfg(test)]
mod refresh_tests;
mod snapshot;
mod store;
mod syntax;
mod terms;
mod text;
mod view;
mod workspace;

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use model::{Coverage, Report, SCHEMA};
use serde::Serialize;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use terms::Task;

#[derive(Parser)]
#[command(
    version,
    about = "Trace callers and find a check that could rule out a code change",
    long_about = None,
    after_help = "Start in a checkout, with no setup\n  weave scan --stateless\n  weave scan --stateless --anchor \"file.py#function\"\n\nTry the bundled example from the extracted folder\n  weave scan --stateless --root examples/parcels --anchor \"batches.py#manifest\"\n  weave guide checks"
)]
struct Cli {
    /// Limit analysis to this tree. Defaults to the current directory.
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    /// Emit a single compact object on stdout.
    #[arg(long, global = true)]
    json: bool,
    /// Print a standalone Workbench page for map, scan, ask, impact or what-if.
    #[arg(long,global=true,conflicts_with_all=["json","serve"])]
    html: bool,
    /// Serve the Workbench on a private loopback URL until Ctrl+C.
    #[arg(long, global = true, conflicts_with = "json")]
    serve: bool,
    /// Embed short source excerpts in a scan or ask Workbench page. Keep the page private.
    #[arg(long, global = true)]
    include_source: bool,
    /// Preferred loopback port. Uses a free port by default or on collision.
    #[arg(long, global = true, requires = "serve")]
    port: Option<u16>,
    /// Stop serving after the first valid page request.
    #[arg(long, global = true, requires = "serve")]
    once: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Investigate a task using local source, calls and tests.
    Ask(Ask),
    /// Start from a checkout, file, symbol, line range or measured call.
    Scan(Scan),
    /// Map components, source paths, cross-component calls, tests and review gaps.
    Map(initialization::map::Options),
    /// Install project instructions and skills only. Leaves the index and hooks alone.
    Teach,
    /// List built-in language packs, source extensions and analysis limits.
    Languages,
    /// Print a skill, project instruction, checks guide or versioned update or migration prompt.
    Guide {
        #[arg(default_value="init",value_parser=["init","task","reframe","invent","systems","unblock","further","checks","project","update","migrate","migration"])]
        topic: String,
    },
    /// Inspect current input coverage, the initial investigation and local hook status.
    Status,
    /// Report an agent investigation for exact reviewed paths. Never grants trust.
    FinishInit {
        #[arg(long)]
        snapshot: String,
        #[arg(long, required = true)]
        path: Vec<String>,
    },
    /// Prepare a private, rebuildable graph for this checkout.
    Setup {
        /// Add only the project Codex prompt hook. Codex still requires trust review.
        #[arg(long)]
        codex: bool,
        /// Install project-scoped Weave skills without replacing local edits.
        #[arg(long)]
        skills: bool,
        /// Install Weave skills and add a short route to project instruction files.
        #[arg(long)]
        instructions: bool,
        /// Copy this executable into the private .weave directory. Never replaces a different copy.
        #[arg(long)]
        local_cli: bool,
    },
    /// Explore a design or compare source replacements in memory. Writes nothing.
    WhatIf(preview::Request),
    /// Record a grounded outcome and any known architecture, behavior or reasoning.
    Remember(Box<Remember>),
    /// Record a check already run against one report's source and test inputs.
    Recheck {
        /// Exact record ID from memories. Shared premises need one result per goal.
        id: String,
        /// Snapshot from status or scan, taken before running the check.
        #[arg(long)]
        snapshot: String,
        /// What passed. Weave records this observation and never executes it.
        #[arg(long, required_unless_present = "failed", conflicts_with = "failed")]
        passed: Option<String>,
        /// What failed. Keep the reminder open.
        #[arg(long, required_unless_present = "passed")]
        failed: Option<String>,
        /// Additional source dependencies to watch.
        #[arg(long)]
        at: Vec<String>,
        /// Additional test or workload reference. Required if none was recorded.
        #[arg(long)]
        test: Vec<String>,
        /// Replace previous extra references. Original inputs always remain required.
        #[arg(long)]
        replace_support: bool,
    },
    /// Compare shared premises and live decisions reached by distinct goals.
    Impact {
        #[arg(long,default_value_t=3,value_parser=clap::value_parser!(u8).range(1..=5))]
        limit: u8,
    },
    /// Inspect or review human authorization for this checkout.
    Memory {
        #[command(subcommand)]
        command: records::permission::Memory,
    },
    /// Inspect stored reports and their current anchor states.
    Memories,
    /// Delete one retained report by exact ID.
    Forget { id: String },
    /// Read one Codex UserPromptSubmit event on stdin.
    Hook {
        #[arg(long)]
        project: String,
    },
    /// Remove the unmodified Weave entry from project Codex hooks.
    Unhook,
}

#[derive(Args)]
struct Remember {
    /// Intended outcome.
    goal: String,
    /// One or more primary source locations. Supports path, path:lines, path:@unique_text or path:symbol.
    #[arg(long, required = true)]
    at: Vec<String>,
    #[arg(long)]
    intent_id: Option<String>,
    /// Optional evidence for the intent or guarantee.
    #[arg(long)]
    intent_at: Option<String>,
    #[arg(long)]
    must_hold: Option<String>,
    #[arg(long)]
    may_improve: Option<String>,
    /// A measure to observe, not an assertion that it was measured.
    #[arg(long)]
    measure: Option<String>,
    /// Report measured serial TOTAL,PART,TARGET in ms. Bind the workload with --test.
    #[arg(long, value_name = "TOTAL,PART,TARGET", requires = "test")]
    serial_ms: Option<String>,
    /// Report a serial total and part without a target. Bind the workload with --test.
    #[arg(
        long,
        value_name = "TOTAL,PART",
        requires = "test",
        conflicts_with = "serial_ms"
    )]
    split_ms: Option<String>,
    /// Refuse to save if the snapshot taken before measuring has changed.
    #[arg(long)]
    snapshot: Option<String>,
    /// Structure, ownership or boundary observed at --at.
    #[arg(long)]
    architecture: Option<String>,
    /// Operation, flow, configuration, effects or failure path.
    #[arg(long)]
    behavior: Option<String>,
    #[arg(long)]
    behavior_at: Option<String>,
    #[arg(long)]
    decision: Option<String>,
    #[arg(long)]
    because: Option<String>,
    /// A reported reference to an external decision and revision, never fetched.
    #[arg(long)]
    decision_ref: Option<String>,
    /// Stable checkout-local ID of one grounded assumption.
    #[arg(long)]
    premise: Option<String>,
    /// Dedicated premise location. Defaults to the sole --at input.
    #[arg(long, requires = "premise")]
    premise_at: Option<String>,
    #[arg(long)]
    blocker: Option<String>,
    #[arg(long)]
    alternative: Option<String>,
    /// Track one source for the proposed alternative (path:symbol or path:range).
    #[arg(long)]
    alternative_at: Option<String>,
    /// Also track this many single returned calls from the alternative (1 or 2).
    #[arg(long,requires="alternative_at",value_parser=clap::value_parser!(u8).range(1..=2))]
    watch_calls: Option<u8>,
    /// Watch the live producer, reader and any direct earlier input of this caller.
    #[arg(long, value_name = "FILE#CALLER", requires = "test")]
    watch_handoff: Option<String>,
    #[arg(long)]
    caveat: Option<String>,
    #[arg(long)]
    revisit: Option<String>,
    /// Optional source link to a check, never executed.
    #[arg(long)]
    test: Vec<String>,
    #[arg(long)]
    check: Option<String>,
}

impl Remember {
    fn record(mut self, snapshot: &snapshot::Snapshot) -> Result<records::Record> {
        ensure!(
            self.snapshot.as_ref().is_none_or(|id| *id == snapshot.id),
            "observation snapshot changed, repeat the measurement"
        );
        let serial =
            model::SerialTiming::supplied(self.serial_ms.as_deref(), self.split_ms.as_deref())
                .map_err(anyhow::Error::msg)?;
        // Keep a single on-disk spelling for equivalent tool references.
        for source in self
            .at
            .iter_mut()
            .chain(&mut self.test)
            .chain(&mut self.premise_at)
            .chain(&mut self.alternative_at)
            .chain(&mut self.watch_handoff)
            .chain(&mut self.intent_at)
            .chain(&mut self.behavior_at)
        {
            let parsed = Task::new("", Some(source));
            if let Some((path, selector)) = parsed.source() {
                ensure!(!selector.is_empty(), "empty source selector");
                let mut docs = snapshot
                    .files
                    .iter()
                    .filter(|d| d.path.to_lowercase() == path);
                let doc = docs.next().context("source anchor missing or excluded")?;
                ensure!(docs.next().is_none(), "ambiguous source path");
                *source = match parsed.location() {
                    Some((_, lo, hi)) if lo == hi => format!("{}:{lo}", doc.path),
                    Some((_, lo, hi)) => format!("{}:{lo}-{hi}", doc.path),
                    None => format!("{}:{selector}", doc.path),
                };
            }
        }
        ensure!(
            serial.is_none() || self.at.len() == 1,
            "a serial observation needs one timed source and at least one workload input"
        );
        let declaration = records::links::Declaration {
            serial,
            intent_id: self.intent_id.map(foundations::IntentId),
            structure: self.architecture,
            must_hold: self.must_hold,
            may_improve: self.may_improve,
            measure: self.measure,
            operation: self.behavior,
            decision: self.decision,
            why: self.because,
            decision_ref: self.decision_ref,
            premise: self.premise.map(foundations::PremiseId),
            premise_at: self.premise_at,
            alternative_at: self.alternative_at,
            handoff_at: self.watch_handoff,
            behavior_at: self.behavior_at,
            intent_at: self.intent_at,
            inputs: vec![],
        };
        let mut at = self.at.clone();
        at.extend(declaration.extra_sources().cloned());
        at.sort();
        at.dedup();
        records::capture(
            snapshot,
            &self.goal,
            self.blocker.as_deref().unwrap_or(""),
            self.check.as_deref().unwrap_or(""),
            &at,
            &self.test,
        )?
        .with_context(self.alternative, self.caveat, self.revisit)?
        .declare(declaration, &self.at)?
        .watch_handoff(snapshot)?
        .watch(snapshot, self.watch_calls.unwrap_or_default())
    }
}

#[derive(Args, Clone)]
struct Selection {
    /// Candidate files per root for this query only. Does not change the default index.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..=150000))]
    max_files: Option<u32>,
    /// Source MiB per root for this query only. Larger scopes can use substantial memory.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..=512))]
    max_mib: Option<u32>,
    /// Read one snapshot-bound JSON observation on stdin (snapshot, at, calls,
    /// optional via, work {made,used}, branch {line,yes,no}, alternative, serial {total_us,part_us}).
    /// With --also include snapshots for every measured root.
    #[arg(long, conflicts_with_all = ["serve", "paths"])]
    observe: bool,
    /// Restrict entry points to a relative file or directory. Repeat to compare areas.
    #[arg(long = "path", value_name = "PATH", conflicts_with = "anchor")]
    paths: Vec<String>,
    /// Distinguish whole-operation time, peak memory and throughput.
    #[arg(long,value_parser=["time","memory","throughput"])]
    metric: Option<String>,
}
impl Selection {
    fn bytes(&self) -> usize {
        self.max_mib
            .map_or(workspace::MAX_BYTES, |n| (n as usize) << 20)
    }
    fn observation(
        &self,
        from: Option<&Path>,
        linked: usize,
    ) -> Result<Option<query::observed::Sample>> {
        use std::io::{IsTerminal, Read};
        if !self.observe {
            return Ok(None);
        }
        ensure!(
            from != Some(Path::new("-")) && !io::stdin().is_terminal(),
            "reserve stdin for one JSON observation"
        );
        let mut bytes = Vec::new();
        // Leave the ordinary allowance intact, including when each named
        // project contributes a full ID and digest to the measured state.
        let limit = 4096 + if linked == 0 { 0 } else { 160 * (linked + 1) };
        io::stdin().take(limit as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= limit, "observation exceeds {limit} bytes");
        // Serde can also read a struct from a positional array. Only named
        // counts are meaningful here. Keep the typed parse to reject duplicates.
        let shape: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("expected a JSON observation object"))?;
        ensure!(
            shape.is_object()
                && ["work", "branch", "serial"]
                    .iter()
                    .all(|k| shape.get(*k).is_none_or(|v| v.is_object() || v.is_null())),
            "use named fields for the observation and its counts"
        );
        // Parser diagnostics can include arbitrary untrusted field names.
        let sample = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("invalid observation, expected snapshot, at and calls with optional via, work, branch, alternative or serial")
        })?;
        Ok(Some(sample))
    }
    fn scope(&self) -> Result<terms::Scope> {
        ensure!(self.paths.len() <= 16, "select at most 16 areas");
        let mut paths = Vec::new();
        for raw in &self.paths {
            let path = raw.replace('\\', "/");
            let path = path.trim_start_matches("./").trim_end_matches('/');
            ensure!(
                !raw.starts_with(['/', '\\'])
                    && !path.is_empty()
                    && path.len() <= 512
                    && !path.contains([':', '#', '*', '?'])
                    && !path.split('/').any(|s| matches!(s, "" | ".." | ".")),
                "select a project-relative file or directory"
            );
            if !paths.iter().any(|p| p == path) {
                paths.push(path.to_owned())
            }
        }
        let metric = self.metric.as_deref().map(|m| match m {
            "memory" => "peak_bytes",
            "throughput" => "throughput",
            _ => "elapsed_time",
        });
        Ok(terms::Scope { paths, metric })
    }
}
#[derive(Args)]
struct Scan {
    /// Limit notebook context to open rechecks and unresolved inputs.
    #[arg(long, requires = "anchor", conflicts_with = "stateless")]
    revisit: bool,
    /// Experimental. Read one externally reported C++ call from stdin with a 64-hex configuration digest.
    /// JSON fields: version (1), compiler, config, snapshot, source, line, column,
    /// target, start, end. Use exact project paths and one-based byte columns.
    /// This external claim stays separate from standalone source candidates.
    #[arg(long, requires = "anchor", conflicts_with_all = ["observe", "serve", "from"])]
    cpp_config: Option<String>,
    /// Use declarations from a JSON file or - for stdin, without saving them.
    #[arg(long, value_name = "FILE", conflicts_with = "serve")]
    from: Option<PathBuf>,
    #[command(flatten)]
    selection: Selection,
    /// Select one exact source symbol, line range or file.
    #[arg(long)]
    anchor: Option<String>,
    /// Skip project storage, including saved observations.
    #[arg(long)]
    stateless: bool,
    /// Read existing project evidence without publishing a new graph.
    #[arg(long, conflicts_with = "stateless")]
    no_refresh: bool,
    /// Maximum independent findings.
    #[arg(long,default_value_t=3,value_parser=clap::value_parser!(u8).range(1..=5))]
    limit: u8,
    /// Optional measured serial total, step and target milliseconds.
    #[arg(
        long,
        value_name = "TOTAL,PART,TARGET",
        requires = "anchor",
        conflicts_with_all = ["serve","observe"]
    )]
    serial_ms: Option<String>,
    /// Report non-overlapping serial total and step times in ms without a target.
    #[arg(long, value_name = "TOTAL,PART", requires = "anchor",
          conflicts_with_all = ["serve", "observe", "serial_ms"])]
    split_ms: Option<String>,
}
impl From<Scan> for Ask {
    fn from(scan: Scan) -> Self {
        Self {
            task: String::new(),
            max_files: scan
                .selection
                .max_files
                .unwrap_or(workspace::DEFAULT_FILES as u32),
            scope: Some(scan.selection),
            cpp_config: scan.cpp_config,
            from: scan.from,
            anchor: scan.anchor,
            revisit: scan.revisit,
            stateless: scan.stateless,
            no_refresh: scan.no_refresh,
            serial_ms: scan.serial_ms,
            split_ms: scan.split_ms,
            limit: scan.limit,
            branches: false,
            no_branches: true,
        }
    }
}

#[derive(Args)]
struct Ask {
    #[arg(skip)]
    revisit: bool,
    /// Use a supplied architecture map for this query only.
    #[arg(long, value_name = "FILE", conflicts_with = "serve")]
    from: Option<PathBuf>,
    #[arg(skip)]
    scope: Option<Selection>,
    #[arg(skip)]
    cpp_config: Option<String>,
    /// Optional with --anchor. Describes the task or performance measure.
    #[arg(default_value = "")]
    task: String,
    /// A source reference (file#symbol, file:symbol, file:line-line), symbol, path or diagnostic.
    #[arg(long)]
    anchor: Option<String>,
    /// Optional measured serial times in ms for the selected source and this request only.
    #[arg(
        long,
        value_name = "TOTAL,PART,TARGET",
        requires = "anchor",
        conflicts_with = "serve"
    )]
    serial_ms: Option<String>,
    /// Report non-overlapping serial total and step times in ms without a target.
    #[arg(long, value_name = "TOTAL,PART", requires = "anchor",
          conflicts_with_all = ["serve", "serial_ms"])]
    split_ms: Option<String>,
    /// Keep all analysis in memory, bypassing any existing project index.
    #[arg(long)]
    stateless: bool,
    /// Read existing project evidence without publishing a new graph.
    #[arg(long, conflicts_with = "stateless")]
    no_refresh: bool,
    /// Include changed code at local branch tips, even without setup.
    #[arg(long, conflicts_with = "no_branches")]
    branches: bool,
    /// Skip branch comparisons for a prepared checkout.
    #[arg(long)]
    no_branches: bool,
    /// Maximum independent findings.
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u8).range(1..=5))]
    limit: u8,
    /// Stop after reading this many source files.
    #[arg(long,default_value_t=workspace::DEFAULT_FILES as u32,value_parser=clap::value_parser!(u32).range(1..=150000))]
    max_files: u32,
}

#[derive(Serialize)]
struct Setup {
    schema: u8,
    status: &'static str,
    snapshot: String,
    coverage: Coverage,
    functions: usize,
    calls: usize,
    reused: usize,
    index_current: bool,
    memory: &'static str,
    agent_initialization: initialization::Review,
    project_map: initialization::map::Summary,
    task_guide: &'static str,
    project_skills: &'static str,
    skill_review: initialization::skills::Review,
    project_instructions: initialization::instructions::Routing,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_cli: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instruction_files_updated: Option<usize>,
    review_targets: Vec<initialization::Target>,
    opportunities: Vec<model::Finding>,
    delivery: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex: Option<&'static str>,
}

fn print_skill_review(
    out: &mut impl io::Write,
    review: &initialization::skills::Review,
) -> io::Result<()> {
    for path in &review.additional_entries {
        writeln!(out, "Review {path} · ownership unknown, left untouched")?;
    }
    if review.incomplete {
        writeln!(
            out,
            "Skill inventory incomplete. Inspect both host skill directories before cleanup."
        )?;
    }
    Ok(())
}

fn prepare(root: &Path) -> Result<Setup> {
    let project = store::Project::setup(root)?;
    let snapshot = workspace::analyze(root, workspace::DEFAULT_FILES, project.load()?);
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, &snapshot),
        "sources changed during setup, repeat setup to prepare a consistent view"
    );
    if snapshot.changed || !project.dir.join("graph.v1").is_file() {
        project.publish(&snapshot)?;
    }
    Ok(status(root, &project, snapshot, true))
}

fn status(
    root: &Path,
    project: &store::Project,
    snapshot: snapshot::Snapshot,
    published: bool,
) -> Setup {
    let g = graph::Graph::new(&snapshot);
    let native = snapshot.coverage.cpp.as_ref();
    let functions =
        g.definitions.values().map(Vec::len).sum::<usize>() + native.map_or(0, |c| c.definitions);
    let calls =
        g.callers.values().map(Vec::len).sum::<usize>() + native.map_or(0, |c| c.call_sites);
    Setup {
        schema: SCHEMA,
        index_current: published || !snapshot.changed,
        memory: records::permission::status(project).unwrap_or("unavailable"),
        agent_initialization: initialization::inspect(project, &snapshot),
        project_map: initialization::map::summary(project, &snapshot),
        task_guide: "weave guide task",
        project_skills: initialization::skills::status(root),
        skill_review: initialization::skills::review(root),
        project_instructions: initialization::instructions::status(root),
        local_cli: None,
        instruction_files_updated: None,
        review_targets: initialization::targets(&g),
        opportunities: query::reach::survey(&g),
        delivery: serde_json::json!({"status":hook::installation(root),"verified":false}),
        status: if snapshot.files.is_empty() && snapshot.coverage.reasons.is_empty() {
            "empty"
        } else if snapshot.coverage.reasons.is_empty() {
            "ready"
        } else {
            "partial"
        },
        snapshot: snapshot.id,
        coverage: snapshot.coverage,
        functions,
        calls,
        reused: snapshot.reused,
        codex: None,
    }
}

fn investigate_snapshot(
    snapshot: &snapshot::Snapshot,
    task: &Task,
    limit: usize,
    notes: &[records::Record],
    coverage: &mut Coverage,
) -> Vec<model::Finding> {
    records::rechecks::note_limits(notes, coverage);
    if let Some(scope) = &task.scope {
        let mut findings = query::discover(snapshot, task, limit, coverage);
        if !notes.is_empty() {
            records::context::connect(&mut findings, notes, snapshot, coverage);
            let remaining = |hits: &[model::Finding], coverage: &mut Coverage| {
                let (targets, missing) = records::context::remaining(notes, snapshot, hits);
                if task.source().is_some()
                    && !missing.is_empty()
                    && query::reach::reported(snapshot, task, &missing).is_some()
                {
                    coverage.note("linked record has an unresolved input");
                }
                targets
            };
            if task.source().is_some()
                && findings.first().is_some_and(|f| {
                    !matches!(
                        f.kind.as_str(),
                        "lookup" | "file" | "area" | "probe" | "route"
                    ) && f.connections.len() < 3
                })
            {
                let targets = remaining(&findings, coverage);
                let mut candidate = findings[0].clone();
                query::reach::attach_returned(snapshot, task, &mut candidate, &targets);
                if candidate.id != findings[0].id {
                    records::context::connect(
                        std::slice::from_mut(&mut candidate),
                        notes,
                        snapshot,
                        coverage,
                    );
                    if candidate.connections.len() > findings[0].connections.len() {
                        findings[0] = candidate;
                    }
                }
            }
            let slot = findings
                .iter()
                .position(|h| {
                    h.connections.is_empty()
                        && matches!(
                            h.kind.as_str(),
                            "file" | "lookup" | "area" | "probe" | "route"
                        )
                })
                .unwrap_or(findings.len());
            if slot < limit && (task.anchor.is_some() || !scope.paths.is_empty()) {
                let targets = remaining(&findings, coverage);
                if let Some(mut path) = query::reach::reported(snapshot, task, &targets) {
                    records::context::connect(
                        std::slice::from_mut(&mut path),
                        notes,
                        snapshot,
                        coverage,
                    );
                    if !path.connections.is_empty() {
                        if findings
                            .get(slot)
                            .is_some_and(|h| matches!(h.kind.as_str(), "file" | "lookup"))
                        {
                            findings.remove(slot);
                        }
                        findings.insert(slot, path);
                        findings.truncate(limit);
                    }
                }
            } else if slot < limit
                && !findings.is_empty()
                && task.anchor.is_none()
                && scope.paths.is_empty()
            {
                // A project-wide recheck remains separate from unrelated
                // live work. Do not infer that the finding caused the change.
                if let Some(prior) = records::recall(notes, snapshot, task, coverage, limit)
                    .into_iter()
                    .find(|f| {
                        f.standing == "recheck"
                            && (f.shared.as_ref().is_some_and(|s| {
                                s.goals.iter().any(|goal| {
                                    !records::context::linked(&findings, &goal.record_id)
                                })
                            }) || f
                                .record_id
                                .as_deref()
                                .is_some_and(|id| !records::context::linked(&findings, id)))
                    })
                {
                    findings.insert(slot, prior);
                    findings.truncate(limit);
                }
            }
            if findings.is_empty() {
                // A reported design decision can be worth revisiting without
                // any matching structural pattern. Keep its reported standing.
                findings = records::recall(notes, snapshot, task, coverage, limit);
            }
        }
        return findings;
    }
    if task.lookup {
        return query::discover(snapshot, task, limit, coverage);
    }
    let mut results = records::recall(notes, snapshot, task, coverage, limit);
    if !notes.is_empty()
        && task.location().is_none()
        && let Some(hit) = query::reach::discover(
            snapshot,
            Some(task),
            &records::current_entries(notes, snapshot),
            &results,
            1,
        )
        .pop()
    {
        results.insert(0, hit);
        results.truncate(limit);
        return results;
    }
    if results.len() < limit {
        results.extend(query::discover(
            snapshot,
            task,
            limit - results.len(),
            coverage,
        ));
    }
    results
}

fn prepared(root: &Path) -> Result<store::Project> {
    store::Project::open(root)?.context("run weave setup before retaining project records")
}

fn current(root: &Path, project: &store::Project) -> Result<snapshot::Snapshot> {
    let s = workspace::analyze(root, workspace::DEFAULT_FILES, project.load()?);
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, &s),
        "source changed while reading records"
    );
    Ok(s)
}

fn validate(ask: &Ask) -> Result<()> {
    ensure!(
        (ask.scope.is_some() || !ask.task.trim().is_empty() || ask.anchor.is_some())
            && ask.task.len() <= 16_384,
        "provide a task of at most 16384 bytes or an explicit --anchor"
    );
    ensure!(
        ask.anchor
            .as_ref()
            .is_none_or(|s| !s.trim().is_empty() && s.len() <= 512),
        "provide an anchor between 1 and 512 bytes"
    );
    Ok(())
}

fn investigate(root: &Path, ask: &Ask) -> Result<Report> {
    investigate_again(root, ask, &mut None)
}

// Use the same selection for one-shot queries and the real side of a
// preview. A target-free split leaves competing structural checks in play.
fn lead_with_bound(findings: &mut Vec<model::Finding>, bound: model::Finding, limit: u8) {
    let look_elsewhere = bound.time_bound.is_some_and(|b| {
        b.timing
            .target_us
            .is_some_and(|goal| b.timing.total_us <= goal || b.floor_us > goal)
    });
    findings.retain(|f| {
        !(matches!(f.kind.as_str(), "lookup" | "file")
            || look_elsewhere
                && (f.work_experiment()
                    || f.kind == "area"
                    || (f.kind == "opportunity"
                        && f.evidence.iter().any(|e| e.role == "outer_loop"))))
    });
    findings.insert(0, bound);
    findings.truncate(limit as usize);
}

struct Resident {
    key: blake3::Hash,
    snapshot: snapshot::Snapshot,
}

fn investigate_again(root: &Path, ask: &Ask, previous: &mut Option<Resident>) -> Result<Report> {
    investigate_with_context(root, ask, previous, None)
}

fn investigate_with_context(
    root: &Path,
    ask: &Ask,
    previous: &mut Option<Resident>,
    excerpts: Option<&mut Vec<view::Excerpt>>,
) -> Result<Report> {
    validate(ask)?;
    let direct = model::SerialTiming::supplied(ask.serial_ms.as_deref(), ask.split_ms.as_deref())
        .map_err(anyhow::Error::msg)?;
    let supplied_build = if let Some(config) = ask.cpp_config.as_deref() {
        use std::io::{IsTerminal, Read};
        ensure!(
            !io::stdin().is_terminal(),
            "expected one compiler observation on stdin for a stable snapshot"
        );
        let mut bytes = Vec::new();
        io::stdin().take(4097).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 4096 && bytes.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'{'),
            "expected one compiler observation object (4096 bytes maximum)"
        );
        let build = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid compiler observation"))?;
        Some((config, build))
    } else {
        None
    };
    let sample = ask
        .scope
        .as_ref()
        .map(|s| s.observation(ask.from.as_deref(), 0))
        .transpose()?
        .flatten();
    let task = match &ask.scope {
        Some(s) => Task::structured(
            ask.anchor
                .as_deref()
                .or_else(|| sample.as_ref().map(query::observed::Sample::entry)),
            s.scope()?,
        ),
        None => Task::new(&ask.task, ask.anchor.as_deref()),
    };
    if task.quiet() {
        return Ok(query::probe::missing(
            Report::new("bypass", "", Coverage::default(), Vec::new()),
            &task,
        ));
    }
    let mut warnings = Vec::new();
    let project = if ask.stateless {
        None
    } else {
        store::Project::open(root).unwrap_or_else(|_| {
            warnings.push("project index unavailable");
            None
        })
    };
    let generation = match &project {
        None => store::Generation::default(),
        Some(p) => p.generation().unwrap_or_else(|_| {
            warnings.push("index format unavailable");
            store::Generation::default()
        }),
    };
    let mut key = generation.key();
    let max_files = ask.max_files as usize;
    let max_bytes = ask
        .scope
        .as_ref()
        .map_or(workspace::MAX_BYTES, Selection::bytes);
    let prepared = project.as_ref().filter(|_| {
        warnings.is_empty()
            && max_files == workspace::DEFAULT_FILES
            && max_bytes == workspace::MAX_BYTES
    });
    let mut supplied = if let Some(path) = &ask.from {
        let mut map = initialization::catalog::supplied(path)?;
        map.transient = true;
        Some(map)
    } else {
        project.as_ref().map(|p| {
            initialization::catalog::load(p).unwrap_or_else(|_| {
                warnings.push("architecture map unavailable");
                Default::default()
            })
        })
    };
    let mut priority = investigation_paths(&task, sample.as_ref());
    if let Some(map) = &supplied {
        map_paths(root, map, &task, &mut priority);
    }
    let resident = previous
        .take()
        .filter(|v| prepared.is_some() && v.snapshot.priority == priority);
    let evaluate_current = |s: &snapshot::Snapshot| {
        if let Some(map) = supplied.as_mut().filter(|m| m.transient) {
            map.captured = query::atlas::contracts::capture(s, map);
        }
        evaluate(root, ask, &task, project.as_ref(), s, supplied.as_ref())
    };
    let (snapshot, result) = if priority.is_empty() && max_bytes == workspace::MAX_BYTES {
        checked_query(root, max_files, generation, resident, evaluate_current)
    } else {
        checked_selection(
            root,
            max_files,
            max_bytes,
            generation,
            resident,
            &priority,
            evaluate_current,
        )
    };
    let valid = result.is_some();
    // The selected entry can be the caller. The measured part belongs to
    // the reported target, never the first call found near the entry.
    let measured = sample.as_ref().and_then(|s| s.timing(&task));
    let observed = sample
        .map(|v| {
            ensure!(valid, "sources changed during observation");
            v.join(&snapshot, &task)
        })
        .transpose()?;
    let (mut coverage, mut findings, context) = result.unwrap_or_else(|| {
        let mut coverage = snapshot.coverage.clone();
        coverage.note("sources changed during query");
        (coverage, Vec::new(), None)
    });
    if valid && let Some(timing) = direct.or_else(|| measured.as_ref().map(|(_, t)| *t)) {
        let timed = measured.as_ref().map_or(&task, |(t, _)| t);
        let bound = records::timed_source(&snapshot, timed, timing)?;
        lead_with_bound(&mut findings, bound, ask.limit);
    }
    if valid
        && !ask.no_refresh
        && snapshot.changed
        && !snapshot.limited
        && ask.from.is_none()
        && let Some(p) = prepared
    {
        key = match p.publish_generation(&snapshot) {
            Ok(key) => Some(key),
            Err(_) => {
                coverage.note("index update deferred");
                None
            }
        };
    }
    for warning in warnings {
        coverage.note(warning);
    }
    let mode = if project.is_some() {
        "project"
    } else {
        "stateless"
    };
    let mut report = Report::new(mode, &snapshot.id, coverage, findings);
    if let Some((config, build)) = supplied_build {
        ensure!(
            valid && query::cpp_data::validate(&snapshot, &task, &build, config),
            "stale, ambiguous or inconsistent compiler observation"
        );
        report.cpp_build = Some(Box::new(model::ReportedBuild {
            verified: false,
            claim: build,
        }));
    }
    report.context = context;
    if valid {
        report = query::trail::attach(report, &snapshot, &task);
        if let Some((counts, question)) = observed {
            report.reported = Some(counts);
            report.investigation = Some(question);
        } else if let Some(question) = query::remaining::timed(&snapshot, &task, &report) {
            report.investigation = Some(question);
        }
    }
    if valid && let Some(out) = excerpts {
        capture_excerpts(&snapshot, &report, out);
    }
    if valid
        && prepared.is_some()
        && snapshot.coverage.skipped == 0
        && !snapshot.limited
        && let Some(key) = key
    {
        *previous = Some(Resident { key, snapshot });
    }
    Ok(query::probe::missing(report, &task))
}

/// A resident snapshot is only a candidate. Always read fresh records and
/// branches, then verify the whole live selection *after* making the decision.
/// On a miss, discard the candidate and give normal reconciliation one attempt.
fn checked_query<T>(
    root: &Path,
    max_files: usize,
    generation: store::Generation,
    previous: Option<Resident>,
    evaluate: impl FnMut(&snapshot::Snapshot) -> T,
) -> (snapshot::Snapshot, Option<T>) {
    checked_selection(
        root,
        max_files,
        workspace::MAX_BYTES,
        generation,
        previous,
        &[],
        evaluate,
    )
}

fn investigation_paths(task: &Task, sample: Option<&query::observed::Sample>) -> Vec<String> {
    let mut paths = selected_paths(task);
    for path in sample.into_iter().flat_map(query::observed::Sample::paths) {
        if !paths.iter().any(|p| p == path) {
            paths.push(path.to_owned());
        }
    }
    paths
}

fn map_paths(
    root: &Path,
    map: &query::atlas::catalog::Catalog,
    task: &Task,
    paths: &mut Vec<String>,
) {
    use query::atlas::decisions;
    // A preliminary read only orders optional hints. Every finding and
    // reported count still binds against the validated final selection.
    let entry = paths
        .first()
        .filter(|_| paths.len() < 32 && decisions::needs_entry(map, task))
        .map(|path| {
            workspace::focused(root, 1, snapshot::Cache::new(), std::slice::from_ref(path)).0
        });
    decisions::prioritize(map, task, paths, entry.as_ref());
}

fn selected_paths(task: &Task) -> Vec<String> {
    if task.source().is_some()
        && let Some((path, _)) = task.raw.split_once(['#', ':'])
    {
        return vec![path.to_owned()];
    }
    if task.scope.is_some()
        && task.anchor.is_some()
        && task.raw.contains('.')
        && workspace::allowed_path(&task.raw)
    {
        return vec![task.raw.clone()];
    }
    task.scope
        .as_ref()
        .map(|s| s.paths.clone())
        .unwrap_or_default()
}

fn checked_selection<T>(
    root: &Path,
    max_files: usize,
    max_bytes: usize,
    generation: store::Generation,
    previous: Option<Resident>,
    priority: &[String],
    mut evaluate: impl FnMut(&snapshot::Snapshot) -> T,
) -> (snapshot::Snapshot, Option<T>) {
    let updated = if let Some(prior) = previous.filter(|s| Some(s.key) == generation.key()) {
        let result = evaluate(&prior.snapshot);
        match workspace::refresh(root, max_files, prior.snapshot) {
            Some(snapshot) if !snapshot.changed => return (snapshot, Some(result)),
            changed => changed,
        }
    } else {
        None
    };
    let current = updated.unwrap_or_else(|| {
        if max_bytes != workspace::MAX_BYTES {
            workspace::budgeted(root, max_files, max_bytes, generation.entries(), priority).0
        } else if priority.is_empty() {
            workspace::analyze(root, max_files, generation.entries())
        } else {
            workspace::focused(root, max_files, generation.entries(), priority).0
        }
    });
    let result = evaluate(&current);
    let verified = workspace::consistent(root, max_files, &current);
    (current, verified.then_some(result))
}

#[cfg(test)]
fn evidence(
    root: &Path,
    ask: &Ask,
    task: &Task,
    project: Option<&store::Project>,
    snapshot: &snapshot::Snapshot,
) -> (Coverage, Vec<model::Finding>) {
    let (coverage, findings, _) = evaluate(root, ask, task, project, snapshot, None);
    (coverage, findings)
}

fn evaluate(
    root: &Path,
    ask: &Ask,
    task: &Task,
    project: Option<&store::Project>,
    snapshot: &snapshot::Snapshot,
    supplied: Option<&query::atlas::catalog::Catalog>,
) -> (Coverage, Vec<model::Finding>, Option<model::ProjectContext>) {
    let mut coverage = snapshot.coverage.clone();
    let mut notes = project
        .map(records::storage::read)
        .transpose()
        .unwrap_or_else(|_| {
            coverage.note("retained records unavailable");
            None
        })
        .unwrap_or_default();
    if ask.revisit {
        records::rechecks::note_limits(&notes, &mut coverage);
        records::retain_open(&mut notes, snapshot);
    }
    let mut findings =
        investigate_snapshot(snapshot, task, ask.limit as usize, &notes, &mut coverage);
    let compare = ask.branches || (project.is_some() && !ask.no_branches && !task.lookup);
    if ask.branches && task.location().is_some() {
        coverage.note("branch comparison for spans unavailable");
    }
    if compare
        && task.location().is_none()
        && (root.join(".git").symlink_metadata().is_ok() || ask.branches)
    {
        match branches::investigate(root, snapshot, task, &mut coverage) {
            Ok(Some(hit)) => {
                let position = if findings.first().is_some_and(|f| f.kind != "lookup") {
                    1
                } else {
                    0
                };
                findings.insert(position, hit);
                findings.truncate(ask.limit as usize);
            }
            Ok(None) => (),
            Err(_) => coverage.note("local branch comparison unavailable"),
        }
    }
    let declarations = project
        .filter(|_| supplied.is_none())
        .map(initialization::catalog::load)
        .transpose()
        .unwrap_or_else(|_| {
            coverage.note("architecture map unavailable");
            None
        })
        .unwrap_or_default();
    let context = query::atlas::context::project(
        snapshot,
        task,
        &findings,
        &notes,
        supplied.unwrap_or(&declarations),
        &mut coverage,
    );
    (coverage, findings, context)
}

fn print_foundations(out: &mut impl Write, graph: &foundations::Foundations) -> io::Result<()> {
    let intent = &graph.intent;
    let why = &graph.reasoning;
    writeln!(out, "  Intent  {} · {}", intent.id.0, intent.outcome)?;
    for (label, value) in [
        ("Protect", &intent.must_hold),
        ("Improve", &intent.may_improve),
        ("Measure", &intent.measure),
        ("Structure", &graph.architecture.structure),
        ("Operation", &graph.behavior.operation),
        ("Decision", &why.decision),
        ("Reason", &why.why),
        ("Reference", &why.decision_ref),
    ] {
        if let Some(s) = value {
            writeln!(out, "  {label:<10} {s}")?;
        }
    }
    if let Some(premise) = &why.premise {
        writeln!(out, "  Premise    {} · {:?}", premise.id.0, premise.state)?;
    }
    Ok(())
}

fn print_recheck(out: &mut impl Write, result: &model::Recheck) -> io::Result<()> {
    writeln!(
        out,
        "  Reported {} · {} · {} · {}",
        result.result, result.id, result.state, result.observation
    )?;
    if result.state == "historical" {
        writeln!(
            out,
            "    Only the cited check passed. Recheck the complete outcome."
        )?;
    }
    for missing in &result.missing {
        writeln!(out, "    Unavailable  {missing}")?;
    }
    for e in &result.evidence {
        if e.role.starts_with("changed_") || e.role == "rechecked_check" {
            writeln!(out, "    {}:{}  {}  {}", e.path, e.line, e.role, e.symbol)?;
        }
    }
    Ok(())
}

fn print_report(out: &mut impl Write, report: &Report) -> io::Result<()> {
    let experiment = report
        .investigation
        .as_ref()
        .filter(|s| !s.evidence.is_empty());
    if let Some(context) = &report.context {
        initialization::map::print_context(out, context)?;
    }
    if report.status == "partial" {
        writeln!(
            out,
            "Partial coverage · {}",
            report.coverage.reasons.join(", ")
        )?;
    }
    if report.findings.is_empty()
        && report.follow.is_empty()
        && report.status == "no_match"
        && experiment.is_none()
    {
        writeln!(out, "No grounded match.")?;
    }
    if let Some(need) = &report.next_observation {
        writeln!(
            out,
            "Missing baseline · {}\n  {} {}",
            need.metric, need.check, need.follow_up
        )?;
    }
    if let Some(scope) = &report.coverage.scope
        && (!report.coverage.reasons.is_empty() || scope.entry.is_some() || !scope.stops.is_empty())
    {
        let entry = scope
            .entry
            .as_deref()
            .map(|status| format!(", entry {status}"))
            .unwrap_or_default();
        writeln!(
            out,
            "Scope  {} general syntax, {} local C++, {} C++ test sources, {} incomplete, {} text only, {} documents{entry}",
            scope.intact,
            scope.local_cpp,
            scope.test_source_files,
            scope.incomplete,
            scope.unparsed,
            scope.documents
        )?;
        if scope.test_source_files > 0 {
            writeln!(
                out,
                "  C++ tests · {} files · {} definitions · {} calls · {} assertion sites · execution unverified",
                scope.test_source_files,
                scope.test_definitions,
                scope.test_call_sites,
                scope.assertion_sites
            )?;
        }
        if scope.declaration_files > 0 {
            writeln!(
                out,
                "  C++ · {} files with declarations or directives only",
                scope.declaration_files
            )?;
        }
        if scope.conditional_functions > 0 {
            writeln!(
                out,
                "  C++ · {} functions checked across build variants",
                scope.conditional_functions
            )?;
        }
        if let Some(gap) = scope.gaps.first()
            && scope
                .entry
                .as_deref()
                .is_none_or(|kind| !matches!(kind, "syntax" | "local_cpp"))
        {
            let at = gap.line.map(|line| format!(":{line}")).unwrap_or_default();
            writeln!(
                out,
                "  Gap  {}{} ({})  {}",
                model::compact(&gap.path, 128),
                at,
                gap.reason,
                gap.next
            )?;
        }
        if let Some(next) = &scope.next {
            writeln!(out, "  Next  {next}")?;
        }
        if let Some(stop) = scope.stops.first().filter(|stop| {
            // A bounded keyword comparison can resolve both ends even
            // where general traversal stops. Keep the complete list in JSON.
            stop.reason != "signature"
                || !experiment.is_some_and(|q| {
                    q.evidence.iter().any(|e| e.role == "consumer")
                        && q.evidence.iter().any(|e| {
                            e.path == stop.at.path
                                && e.line == stop.at.line
                                && matches!(
                                    e.role.as_str(),
                                    "entry_call" | "first_use" | "input_again" | "reported_call"
                                )
                        })
                })
        }) && (report.findings.iter().all(|f| {
            matches!(
                f.kind.as_str(),
                "file" | "lookup" | "area" | "probe" | "route"
            )
        }) || stop.reason == "limit")
        {
            writeln!(
                out,
                "  Stopped at {}:{}  {}",
                model::compact(&stop.at.path, 128),
                stop.at.line,
                stop.next
            )?;
        }
    }
    if let Some(scan) = experiment {
        writeln!(out, "Experiment · {}  {}", scan.metric, scan.check)?;
        write!(out, "  Verify")?;
        for (i, e) in scan.evidence.iter().enumerate() {
            if i > 0 {
                write!(out, " ·")?;
            }
            let label = match e.role.as_str() {
                "producer_condition" | "next_condition" | "reported_condition" => "condition",
                "producer_loop" => "loop",
                "index_read" => "index",
                _ => &e.symbol,
            };
            write!(out, " {}:{} {label}", e.path, e.line)?;
        }
        writeln!(out, "\n  Check   {}", scan.follow_up)?;
    } else if let Some(scan) = &report.investigation
        && !report.findings.iter().any(|f| f.kind == "bound")
        && report
            .findings
            .iter()
            .any(|f| !matches!(f.kind.as_str(), "lookup" | "file"))
    {
        writeln!(out, "Investigation · {}  {}", scan.metric, scan.check)?;
    }
    if report.mode == "project"
        && report.findings.iter().any(|f| {
            f.standing == "recheck" || f.connections.iter().any(|c| c.standing == "recheck")
        })
    {
        writeln!(out, "Snapshot for recheck  {}", report.snapshot)?;
        writeln!(
            out,
            "With permission, save each tested result with weave recheck. See weave guide checks."
        )?;
    }
    for (i, f) in report.findings.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        writeln!(out, "{} · {} · {}", f.standing, f.id, f.summary)?;
        if let Some(id) = &f.record_id {
            writeln!(out, "  Record  {id}")?;
        }
        if let Some(result) = &f.recheck {
            print_recheck(out, result)?;
        }
        if let Some(bound) = f.time_bound
            && f.kind != "bound"
        {
            writeln!(out, "  Serial  {}", bound.summary())?;
            writeln!(out, "  Assumption  {}", model::TimeBound::ASSUMPTION)?;
            writeln!(out, "  Check   {}", bound.check())?;
        }
        if !f.alternative.is_empty() {
            writeln!(out, "  {}", f.alternative)?;
        }
        if !f.objection.is_empty() {
            writeln!(out, "  Caveat  {}", f.objection)?;
        }
        if !f.check.is_empty() && f.kind != "shared" {
            writeln!(out, "  Check   {}", f.check)?;
        }
        if let Some(graph) = &f.foundations {
            print_foundations(out, graph)?;
        }
        for c in &f.connections {
            let graph = &c.foundations;
            writeln!(
                out,
                "  {}  {} ({})",
                if c.standing == "recheck" {
                    "Recheck"
                } else {
                    "Reported"
                },
                model::compact(&graph.intent.outcome, 85),
                c.record_id
            )?;
            if let Some(result) = &c.recheck {
                print_recheck(out, result)?;
            }
            if c.standing == "recheck" && c.recheck.is_none() {
                let changed = c
                    .evidence
                    .iter()
                    .filter(|e| e.role.starts_with("changed_"))
                    .map(|e| {
                        format!(
                            "{} {}:{}",
                            e.role.trim_start_matches("changed_"),
                            e.path,
                            e.line
                        )
                    })
                    .collect::<Vec<_>>();
                writeln!(out, "    Changed  {}", changed.join(", "))?;
            }
            if let Some(guard) = &graph.intent.must_hold {
                writeln!(
                    out,
                    "    {}  {}",
                    if graph.intent.state == foundations::State::Changed {
                        "Reconfirm"
                    } else {
                        "Keep"
                    },
                    model::compact(guard, 104)
                )?;
            }
            if let Some(value) = &graph.reasoning.alternative {
                writeln!(out, "    Prior option  {}", model::compact(value, 140))?;
            }
            if !graph.reasoning.alternative_evidence.is_empty() {
                let path = graph
                    .reasoning
                    .alternative_evidence
                    .iter()
                    .map(|e| format!("{}:{}", e.path, e.line))
                    .collect::<Vec<_>>()
                    .join(" -> ");
                writeln!(out, "    Compare  {path}")?;
            }
            if let Some(risk) = &graph.reasoning.caveat {
                writeln!(out, "    Risk  {}", model::compact(risk, 120))?;
            }
            if let Some(why) = graph
                .reasoning
                .why
                .as_ref()
                .or(graph.reasoning.blocker.as_ref())
            {
                writeln!(out, "    Reason  {}", model::compact(why, 108))?;
            }
            if let Some(condition) = &graph.reasoning.revisit {
                writeln!(out, "    Retry if  {}", model::compact(condition, 96))?;
            }
            if let Some(bound) = c.time_bound {
                writeln!(out, "    Reported workload  {}", bound.summary())?;
                writeln!(out, "    Assumption  {}", model::TimeBound::ASSUMPTION)?;
            }
            if !c.check.is_empty() {
                writeln!(out, "    Check  {}", model::compact(&c.check, 128))?;
            }
        }
        for goal in &f.affected {
            writeln!(
                out,
                "  {}  {} ({})",
                goal.entry.symbol,
                model::compact(&goal.goal, 80),
                goal.record_id
            )?;
            for (label, value) in [
                ("Prior", &goal.alternative),
                ("Risk", &goal.caveat),
                ("Retry if", &goal.revisit),
            ] {
                if let Some(text) = value {
                    writeln!(out, "    {label}  {}", model::compact(text, 110))?;
                }
            }
            if let Some(guard) = &goal.must_hold
                && guard != &goal.check
            {
                writeln!(out, "    Guard  {}", model::compact(guard, 96))?;
            }
            let test = goal
                .tests
                .first()
                .map(|e| format!(" · {}:{}", e.path, e.line))
                .unwrap_or_default();
            writeln!(out, "    Check  {}{test}", model::compact(&goal.check, 116))?;
        }
        if f.kind == "shared"
            && let Some(group) = &f.shared
        {
            for goal in &group.goals {
                writeln!(
                    out,
                    "    {} · {} · {}",
                    goal.intent_id.0, goal.goal, goal.record_id
                )?;
                if let Some(guard) = &goal.must_hold {
                    writeln!(out, "      Preserve  {guard}")?;
                }
                if goal.other_input_changed || goal.check_changed {
                    let what = match (goal.other_input_changed, goal.check_changed) {
                        (true, true) => "other inputs and check",
                        (true, _) => "other inputs",
                        _ => "check",
                    };
                    writeln!(out, "      Also changed  {what}")?;
                }
                if !goal.reason.is_empty() {
                    writeln!(out, "      {}", goal.reason)?;
                }
                if !goal.check.is_empty() {
                    writeln!(out, "      Check  {}", goal.check)?;
                }
            }
        }
        for e in &f.evidence {
            let rev = e
                .revision
                .as_deref()
                .map(|r| format!(" @ {}", &r[..12.min(r.len())]))
                .unwrap_or_default();
            let suffix = if let Some(last) = e.end_line.filter(|v| *v > e.line) {
                format!("-{last}")
            } else if let Some(column) = e.column.filter(|n| *n > 1) {
                format!(":{column}")
            } else {
                String::new()
            };
            writeln!(
                out,
                "    {}:{}{}{}  {}  {}",
                e.path, e.line, suffix, rev, e.role, e.symbol
            )?;
        }
    }
    if let Some(build) = &report.cpp_build {
        let b = &build.claim;
        writeln!(
            out,
            "Unverified external claim · {} for {}  {}:{}:{} -> {}:{}-{} (check compiler and build inputs)",
            b.compiler,
            b.config,
            model::compact(&b.source, 256),
            b.line,
            b.column,
            model::compact(&b.target, 256),
            b.start,
            b.end
        )?;
    }
    if let Some(data) = &report.cpp_data {
        writeln!(
            out,
            "C++ {}  {}{}",
            data.category,
            data.basis,
            if data.limited {
                " Partial results."
            } else {
                ""
            }
        )?;
        for v in &data.sites {
            writeln!(
                out,
                "  {}:{}  {} {}{}{}  {}",
                model::compact(&v.path, 256),
                v.line,
                v.kind,
                v.name,
                v.guard
                    .map(|line| format!(
                        " (guard at {line} {})",
                        v.condition.as_deref().unwrap_or_default()
                    ))
                    .unwrap_or_default(),
                if v.test { " (test source)" } else { "" },
                v.preview
            )?;
        }
    }
    if let Some(native) = report.cpp.as_deref() {
        if !native.overloads.is_empty() {
            writeln!(out, "C++ · ambiguous selector. Use one of these ranges")?;
            for anchor in &native.overloads {
                writeln!(out, "  {anchor}")?;
            }
        } else {
            writeln!(
                out,
                "C++ source candidates · {} incoming · {} outgoing · check the active build",
                native.callers.len(),
                native.callees.len()
            )?;
            for (kind, rows) in [("Caller", &native.callers), ("Callee", &native.callees)] {
                for e in rows.iter().take(4) {
                    let p = &e.proof;
                    let other = if kind == "Caller" { &e.from } else { &e.to };
                    writeln!(
                        out,
                        "  {kind}  {other}  · call at {}:{} · {}{}{}{}",
                        e.line,
                        p.column,
                        p.basis,
                        if p.test { " · test source" } else { "" },
                        if p.deferred {
                            " · deferred callback"
                        } else {
                            ""
                        },
                        if p.guarded { " · guarded" } else { "" }
                    )?;
                    if let Some(guard) = &p.build_guard {
                        writeln!(
                            out,
                            "    Build  {guard} · line {}",
                            p.guard_line.unwrap_or(0)
                        )?;
                    }
                    if let Some(at) = &p.receiver_declaration {
                        writeln!(out, "    Receiver  {at}")?;
                    }
                    if let Some(at) = &p.declaration {
                        writeln!(out, "    Declaration  {at}")?;
                    }
                    if !p.checks.is_empty() {
                        writeln!(
                            out,
                            "    {} checks  {} · execution unverified",
                            p.checks[0].kind,
                            p.checks
                                .iter()
                                .map(|v| format!("{} L{}", v.name, v.line))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )?;
                    }
                }
            }
            if !native.unresolved.is_empty() {
                writeln!(
                    out,
                    "  Unresolved here  {}",
                    native
                        .unresolved
                        .iter()
                        .map(|(k, v)| format!("{k} ({v})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )?;
            }
            for s in native
                .unresolved_sites
                .iter()
                .filter(|s| s.reason.contains("ambiguous") || s.reason == "conditional build")
                .take(3)
            {
                writeln!(
                    out,
                    "    {} at {}:{} · {}",
                    s.name, s.line, s.column, s.reason
                )?;
            }
            if native.callers.len() > 4 || native.callees.len() > 4 {
                writeln!(out, "  More source locations in --json")?;
            }
        }
        if native.omitted > 0 {
            writeln!(
                out,
                "  {} more sites beyond the navigation budget",
                native.omitted
            )?;
        }
    }
    if !report.follow.is_empty() {
        writeln!(out, "Follow with scan --anchor (verify bindings)")?;
        for link in &report.follow {
            let other = link
                .also_from
                .as_ref()
                .map(|e| format!(", {}:{}", e.path, e.line))
                .unwrap_or_default();
            writeln!(
                out,
                "  {}  {}  ({}:{}{other})",
                link.relation,
                model::compact(&link.anchor, 512),
                link.from.path,
                link.from.line
            )?;
            // The short report has already printed complete finding evidence.
            // Keep each JSON link independently usable.
            if report
                .findings
                .iter()
                .any(|f| link.via.iter().all(|step| f.evidence.contains(step)))
            {
                continue;
            }
            for step in &link.via {
                writeln!(
                    out,
                    "    {}  {}:{}  {}",
                    step.role, step.path, step.line, step.symbol
                )?;
            }
        }
    }
    Ok(())
}

fn emit(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, value).context("could not encode answer")?;
    writeln!(out)?;
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    ensure!(
        !cli.include_source
            || ((cli.serve || cli.html)
                && matches!(cli.command, Command::Scan(_) | Command::Ask(_))),
        "--include-source requires scan or ask with --serve or --html"
    );
    ensure!(
        !(cli.html || cli.serve)
            || matches!(
                cli.command,
                Command::Map(_)
                    | Command::Ask(_)
                    | Command::Scan(_)
                    | Command::WhatIf(_)
                    | Command::Impact { .. }
            ),
        "the Workbench requires map, scan, ask, impact or what-if"
    );
    let root = workspace::root(&cli.root)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    if matches!(
        &cli.command,
        Command::Remember(_)
            | Command::Recheck { .. }
            | Command::Memories
            | Command::Forget { .. }
            | Command::Impact { .. }
    ) {
        records::permission::require(&prepared(&root)?)?;
    }
    match cli.command {
        Command::Memory { command } => match store::Project::open(&root)? {
            Some(p) => records::permission::manage(&p, command, cli.json, &mut out)?,
            None if matches!(command, records::permission::Memory::Status) => {
                if cli.json {
                    emit(
                        &mut out,
                        &serde_json::json!({"schema":1,"project":root,"scope":"off","prepared":false,"read":false,"recheck":false,"forget":"each","export":"each"}),
                    )?;
                } else {
                    writeln!(out, "Project {root:?}\nMemory off · project not prepared")?;
                }
            }
            None => anyhow::bail!("prepare this checkout before requesting approval"),
        },
        Command::Map(options) => {
            if options.export {
                emit(&mut out, &initialization::map::export(&root, &options)?)?;
            } else if cli.serve {
                return view::serve(cli.port.unwrap_or_default(), cli.once, || {
                    view::project_map(&initialization::map::build(&root, &options)?)
                });
            } else {
                let report = initialization::map::build(&root, &options)?;
                if cli.html {
                    out.write_all(view::project_map(&report)?.as_bytes())?;
                } else if cli.json {
                    emit(&mut out, &report)?;
                } else {
                    report.print(&mut out)?;
                }
            }
        }
        cmd @ (Command::Ask(_) | Command::Scan(_)) => {
            let ask = match cmd {
                Command::Ask(a) => a,
                Command::Scan(s) => s.into(),
                _ => unreachable!(),
            };
            if cli.serve || cli.html {
                validate(&ask)?;
                let mut previous = None;
                let mut page = || {
                    let mut excerpts = Vec::new();
                    let report = investigate_with_context(
                        &root,
                        &ask,
                        &mut previous,
                        cli.include_source.then_some(&mut excerpts),
                    )?;
                    view::current(&report, &excerpts)
                };
                if cli.serve {
                    return view::serve(cli.port.unwrap_or_default(), cli.once, page);
                }
                out.write_all(page()?.as_bytes())?;
            } else {
                let report = investigate(&root, &ask)?;
                if cli.json {
                    emit(&mut out, &report)?;
                } else {
                    print_report(&mut out, &report)?;
                }
            }
        }
        Command::WhatIf(request) => {
            let comparison = preview::compare(&root, request)?;
            let render = || {
                let mut reports = vec![("Current checkout", &comparison.before)];
                if !comparison.path.is_empty() {
                    reports.push(("Proposed replacement", &comparison.after));
                }
                view::with_challenges(
                    &reports,
                    &comparison.challenges,
                    comparison.replay_experiment.as_ref().map(|r| r.next),
                    &comparison.design,
                )
            };
            if cli.serve {
                return view::serve(cli.port.unwrap_or_default(), cli.once, render);
            }
            if cli.html {
                out.write_all(render()?.as_bytes())?;
            } else if cli.json {
                emit(&mut out, &comparison)?;
            } else {
                if let Some(design) = &comparison.design {
                    preview::print_design(&mut out, design)?;
                    if comparison.before.coverage.scope.is_none() && comparison.path.is_empty() {
                        return Ok(());
                    }
                }
                writeln!(out, "Current checkout")?;
                print_report(&mut out, &comparison.before)?;
                if comparison.path.is_empty() {
                    return Ok(());
                }
                writeln!(out, "\nHypothetical replacement · {}", comparison.path)?;
                print_report(&mut out, &comparison.after)?;
                writeln!(
                    out,
                    "\n{} findings withdrawn · {} added · no files changed",
                    comparison.withdrawn.len(),
                    comparison.added.len()
                )?;
                if let Some(replay) = &comparison.replay_experiment {
                    if let Some(at) = comparison
                        .before
                        .investigation
                        .as_ref()
                        .and_then(|o| o.evidence.first())
                    {
                        write!(
                            out,
                            "Original experiment  {}:{}  ",
                            model::compact(&at.path, 128),
                            at.line
                        )?;
                    }
                    writeln!(out, "{}", replay.next)?;
                }
                for c in &comparison.challenges {
                    writeln!(
                        out,
                        "Challenge  {}:{}  {}",
                        model::compact(&c.at.path, 128),
                        c.at.line,
                        c.next
                    )?;
                    for e in &c.stages {
                        writeln!(out, "  {}  {}:{}  {}", e.role, e.path, e.line, e.symbol)?;
                    }
                    if let Some(branch) = &c.branch {
                        for (label, e) in [
                            ("Original guard", &branch.guard),
                            ("Displaced", &branch.displaced),
                            ("Proposed call", &branch.proposed_call),
                            ("Selected", &branch.selected),
                        ] {
                            writeln!(out, "  {label}  {}:{}  {}", e.path, e.line, e.symbol)?;
                        }
                    }
                    if !c.check.is_empty() {
                        writeln!(out, "  Original check  {}", c.check)?;
                    }
                    for g in &c.obligations {
                        for (label, value) in [
                            ("Prior option", &g.alternative),
                            ("Blocker", &g.blocker),
                            ("Risk", &g.caveat),
                            ("Retry if", &g.revisit),
                        ] {
                            if let Some(value) = value {
                                writeln!(out, "  {label}  {}", model::compact(value, 200))?;
                            }
                        }
                        if let Some(usage) = &g.proposed_use {
                            writeln!(
                                out,
                                "  Proposed call  {}:{} -> {}:{}  {}",
                                usage.call.path,
                                usage.call.line,
                                usage.target.path,
                                usage.target.line,
                                usage.target.symbol
                            )?;
                        }
                        for site in &g.changed {
                            writeln!(
                                out,
                                "  Proposed change  {}:{}  {}",
                                site.path, site.line, site.symbol
                            )?;
                        }
                        if let Some(need) = &g.must_hold {
                            writeln!(out, "  Preserve  {}", model::compact(need, 200))?;
                        }
                        writeln!(
                            out,
                            "  Recheck  {}  {}",
                            model::compact(&g.record_id, 72),
                            model::compact(&g.check, 260)
                        )?;
                    }
                }
            }
        }
        Command::Remember(args) => {
            let project = prepared(&root)?;
            let snapshot = current(&root, &project)?;
            let note = args.record(&snapshot)?;
            let id = note.id.clone();
            records::storage::change(&project, Some(note), None)?;
            if cli.json {
                emit(
                    &mut out,
                    &serde_json::json!({"schema":SCHEMA,"id":id,"standing":"reported"}),
                )?
            } else {
                writeln!(out, "Recorded {id} · reported blocker")?;
            }
        }
        Command::Recheck {
            id,
            snapshot: expected,
            passed,
            failed,
            at,
            test,
            replace_support,
        } => {
            let project = prepared(&root)?;
            let snapshot = current(&root, &project)?;
            let request = records::rechecks::Request {
                record_id: &id,
                expected: &expected,
                passed: passed.is_some(),
                observation: passed
                    .as_deref()
                    .or(failed.as_deref())
                    .context("supply the observed result")?,
                sources: &at,
                tests: &test,
                replace_support,
            };
            let result = records::rechecks::record(&project, &root, &snapshot, request)?;
            if cli.json {
                emit(&mut out, &result)?;
            } else {
                writeln!(
                    out,
                    "Record {id} · {}",
                    if result.result == "passed" {
                        "recheck closed for these inputs"
                    } else {
                        "recheck remains open"
                    }
                )?;
                print_recheck(&mut out, &result)?;
            }
        }
        Command::Impact { limit } => {
            let inspect = || -> Result<Report> {
                let project = prepared(&root)?;
                let snapshot = current(&root, &project)?;
                let notes = records::storage::read(&project)?;
                let mut coverage = snapshot.coverage.clone();
                let mut findings =
                    records::impact::inspect(&notes, &snapshot, limit as usize, &mut coverage);
                let remaining = (limit as usize).saturating_sub(findings.len());
                findings.extend(query::reach::discover(
                    &snapshot,
                    None,
                    &records::current_entries(&notes, &snapshot),
                    &[],
                    remaining,
                ));
                Ok(Report::new("project", &snapshot.id, coverage, findings))
            };
            if cli.serve {
                return view::serve(cli.port.unwrap_or_default(), cli.once, || {
                    view::render(&[("Project opportunities", &inspect()?)])
                });
            }
            let report = inspect()?;
            if cli.html {
                out.write_all(view::render(&[("Project opportunities", &report)])?.as_bytes())?
            } else if cli.json {
                emit(&mut out, &report)?;
            } else {
                print_report(&mut out, &report)?;
            }
        }
        Command::Memories => {
            let project = prepared(&root)?;
            let snapshot = current(&root, &project)?;
            let mut items = Vec::new();
            for record in records::storage::read(&project)? {
                let resolved = record.resolve(&snapshot);
                let state = resolved.standing();
                let graph = resolved.foundations(&record);
                let history = record.history.reports(&snapshot);
                if cli.json {
                    items.push(serde_json::json!({"state":state,"record":record,"evidence":resolved.indexed(),"standing":"reported","foundations":graph,
                        "original_state":resolved.original_state(),"rechecks":history,"rechecks_available":!record.history.unavailable}));
                } else {
                    writeln!(out, "{} · {state} · {}", record.id, record.goal)?;
                    if !history.is_empty() {
                        writeln!(out, "  Original inputs  {}", resolved.original_state())?;
                    }
                    writeln!(
                        out,
                        "  Blocker  {}\n  Check    {}",
                        record.blocker, record.check
                    )?;
                    print_foundations(&mut out, &graph)?;
                    for e in resolved.visible() {
                        writeln!(out, "    {}:{}  {}", e.path, e.line, e.role)?;
                    }
                    if record.history.unavailable {
                        writeln!(out, "  Recheck history unavailable")?;
                    }
                    for result in &history {
                        print_recheck(&mut out, result)?;
                    }
                }
            }
            if cli.json {
                emit(
                    &mut out,
                    &serde_json::json!({"schema":SCHEMA,"records":items}),
                )?
            }
        }
        Command::Forget { id } => {
            let project = prepared(&root)?;
            records::storage::change(&project, None, Some(&id))?;
            if cli.json {
                emit(&mut out, &serde_json::json!({"schema":SCHEMA,"removed":id}))?
            } else {
                writeln!(out, "Removed record {id}")?;
            }
        }
        Command::Hook { project } => {
            if let Ok(Some(response)) = hook::submit(&root, &project, |dir, prompt| {
                investigate(
                    dir,
                    &Ask {
                        revisit: false,
                        task: prompt.into(),
                        from: None,
                        scope: None,
                        cpp_config: None,
                        anchor: None,
                        serial_ms: None,
                        split_ms: None,
                        limit: 1,
                        max_files: workspace::DEFAULT_FILES as u32,
                        stateless: false,
                        no_refresh: false,
                        branches: false,
                        no_branches: false,
                    },
                )
            }) {
                emit(&mut out, &response)?;
            }
        }
        Command::Unhook => {
            let status = hook::configure(&root, false)?;
            if cli.json {
                emit(&mut out, &serde_json::json!({"codex":status}))?
            } else {
                writeln!(out, "Codex project hook {status}")?;
            }
        }
        Command::Teach => {
            let updated = initialization::instructions::install(&root)?;
            let review = initialization::skills::review(&root);
            if cli.json {
                emit(
                    &mut out,
                    &serde_json::json!({
                        "schema": SCHEMA, "instruction_files_updated": updated,
                        "project_instructions": initialization::instructions::status(&root),
                        "project_skills": initialization::skills::status(&root),
                        "skill_review": review,
                        "delivery": {"verified": false},
                        "index": "untouched"
                    }),
                )?;
            } else {
                writeln!(
                    out,
                    "Weave skills installed. Project instruction files updated: {updated}. Index and hooks untouched. Host delivery unverified."
                )?;
                print_skill_review(&mut out, &review)?;
            }
        }
        Command::Languages => {
            let packs = syntax::packs::PACKS;
            if cli.json {
                emit(
                    &mut out,
                    &serde_json::json!({
                        "schema": SCHEMA, "extractor": snapshot::EXTRACTOR, "packs": packs,
                        "fallback": "text"
                    }),
                )?;
            } else {
                for pack in packs {
                    writeln!(out, "{}  .{}", pack.name, pack.extensions.join(" ."))?;
                    writeln!(out, "  {}. {}", pack.capabilities.join(", "), pack.limits)?;
                }
                writeln!(out, "Other eligible files retain text and path evidence.")?;
            }
        }
        Command::Guide { topic } => {
            let guide = match topic.as_str() {
                "project" => initialization::instructions::ROUTE,
                "checks" => initialization::skills::CHECKS,
                "update" => initialization::UPDATE,
                "migrate" | "migration" => initialization::MIGRATE,
                _ => initialization::skills::guide(&topic).context("unknown skill")?,
            };
            if cli.json {
                emit(
                    &mut out,
                    &serde_json::json!({"schema":SCHEMA,"topic":topic,"guide":guide,
                        "prompt_revision":initialization::PROMPT_REVISION,
                        "extractor":snapshot::EXTRACTOR,"read_only_scan":true,
                        "limits":{"files":workspace::DEFAULT_FILES,"file_bytes":workspace::MAX_FILE_BYTES,
                            "bytes":workspace::MAX_BYTES,"graph_bytes":store::MAX_INDEX}}),
                )?;
            } else {
                out.write_all(guide.as_bytes())?;
            }
        }
        Command::FinishInit {
            snapshot: expected,
            path,
        } => {
            let project = prepared(&root)?;
            let snapshot = current(&root, &project)?;
            let review = initialization::finish(&project, &snapshot, &expected, &path)?;
            if cli.json {
                emit(&mut out, &review)?;
            } else {
                writeln!(
                    out,
                    "Agent investigation reported for {} paths. Delivery remains unverified.",
                    review.reviewed_paths
                )?;
            }
        }
        Command::Status | Command::Setup { .. } => {
            let s = match cli.command {
                Command::Setup {
                    codex,
                    skills,
                    instructions,
                    local_cli,
                } => {
                    // If existing edits block the requested workflow, the
                    // previous executable must still be able to open its index.
                    if instructions {
                        initialization::instructions::preflight(&root)?;
                    }
                    if skills || instructions {
                        initialization::skills::preflight(&root)?;
                    }
                    if local_cli {
                        initialization::local_cli::preflight(&root)?;
                    }
                    let mut s = prepare(&root)?;
                    if local_cli {
                        s.local_cli = Some(initialization::local_cli::install(&root)?);
                    }
                    if instructions {
                        s.instruction_files_updated =
                            Some(initialization::instructions::install(&root)?);
                        s.project_instructions = initialization::instructions::status(&root);
                    } else if skills {
                        initialization::skills::install(&root)?;
                    }
                    s.project_skills = initialization::skills::status(&root);
                    if instructions || skills {
                        s.skill_review = initialization::skills::review(&root);
                    }
                    if codex {
                        s.codex = Some(hook::configure(&root, true)?);
                        s.delivery["status"] = serde_json::json!(hook::installation(&root));
                    }
                    s
                }
                _ => {
                    let project = prepared(&root)?;
                    let snapshot = current(&root, &project)?;
                    status(&root, &project, snapshot, false)
                }
            };
            if cli.json {
                emit(&mut out, &s)?;
            } else {
                writeln!(
                    out,
                    "Weave index {} · {} files ({} parsed, {} text only) · {} functions, {} calls, {} files reused",
                    s.status,
                    s.coverage.files,
                    s.coverage.syntax_files,
                    s.coverage.text_files,
                    s.functions,
                    s.calls,
                    s.reused
                )?;
                if let Some(c) = &s.coverage.cpp {
                    writeln!(
                        out,
                        "C++ file kinds  {}",
                        c.file_kinds
                            .iter()
                            .map(|(kind, count)| format!("{kind} {count}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )?;
                    writeln!(
                        out,
                        "C++ · {}/{} files parsed · {} definitions · {} call expressions · {} variant-aware · {} unavailable bodies · {} unsupported signatures",
                        c.syntax_files,
                        c.files,
                        c.definitions,
                        c.call_sites,
                        c.variant_functions,
                        c.unavailable,
                        c.unsupported_declarators
                    )?;
                    writeln!(
                        out,
                        "C++ tests · {} files · {} definitions · {} calls · {} assertion sites · execution unverified",
                        c.test_files, c.test_definitions, c.test_call_sites, c.assertion_sites
                    )?;
                }
                if let Some(c) = s.coverage.cpp.as_ref()
                    && c.data_limited_files > 0
                {
                    writeln!(
                        out,
                        "  C++ data references truncated in {} files. Source syntax is checked separately.",
                        c.data_limited_files
                    )?;
                }
                for reason in s.coverage.reasons {
                    writeln!(out, "  {reason}")?;
                }
                writeln!(out, "Snapshot {}", s.snapshot)?;
                writeln!(out, "Project memory {} · weave memory status", s.memory)?;
                writeln!(out, "Private graph in .weave/ · automatic refresh on query")?;
                writeln!(
                    out,
                    "Project map · {} areas, {} declared · {} files reviewed, {} changed · weave map --gaps",
                    s.project_map.areas,
                    s.project_map.declared,
                    s.project_map.reviewed,
                    s.project_map.changed
                )?;
                if !s.project_map.available {
                    writeln!(out, "Project map or review history unavailable")?;
                }
                if s.project_map.needs_refresh {
                    writeln!(
                        out,
                        "Earlier architecture format · review a fresh export before relying on rules"
                    )?;
                }
                writeln!(
                    out,
                    "Agent investigation {} · {} records changed, {} unresolved",
                    s.agent_initialization.state,
                    s.agent_initialization.changed_records,
                    s.agent_initialization.unresolved_records
                )?;
                if s.agent_initialization.rechecked_records != 0 {
                    writeln!(
                        out,
                        "Reported passes on matching inputs · {}",
                        s.agent_initialization.rechecked_records
                    )?;
                }
                if s.agent_initialization.rechecks_unavailable {
                    writeln!(
                        out,
                        "Recheck history unavailable · original reminders retained"
                    )?;
                }
                writeln!(
                    out,
                    "Project hook {} · host delivery unverified",
                    s.codex
                        .unwrap_or_else(|| s.delivery["status"].as_str().unwrap_or("unknown"))
                )?;
                if s.agent_initialization.state != "reported" {
                    writeln!(
                        out,
                        "For an optional project investigation, see weave guide init. Check delivery on a fresh task."
                    )?;
                }
                writeln!(
                    out,
                    "Ordinary tasks · {} · project skills {}",
                    s.task_guide, s.project_skills
                )?;
                print_skill_review(&mut out, &s.skill_review)?;
                writeln!(
                    out,
                    "Project instructions · Codex {} · Claude {} · host use unverified",
                    s.project_instructions.codex, s.project_instructions.claude
                )?;
                if let Some(n) = s.instruction_files_updated {
                    writeln!(out, "Project instruction files updated · {n}")?;
                }
                if let Some(path) = s.local_cli {
                    writeln!(out, "Project copy · ./{path} · host use unverified")?;
                }
                for choice in s.opportunities {
                    if let Some(entry) = choice.evidence.first() {
                        writeln!(
                            out,
                            "  Investigate {}#{}  {}",
                            entry.path, entry.symbol, choice.summary
                        )?;
                    }
                }
                for target in s.review_targets {
                    writeln!(
                        out,
                        "  {}  {}",
                        model::compact(&target.anchor, 512),
                        target.basis
                    )?;
                }
            }
        }
    }
    out.flush()?;
    Ok(())
}

// Use only the immutable documents admitted by this query. In particular,
// never reopen a path supplied by evidence, a branch or an earlier record.
fn capture_excerpts(snapshot: &snapshot::Snapshot, report: &Report, out: &mut Vec<view::Excerpt>) {
    if report.snapshot != snapshot.id {
        return;
    }
    for (finding, e) in report
        .findings
        .iter()
        .flat_map(|finding| finding.evidence.iter().map(move |e| (finding, e)))
    {
        if out.len() >= 64 {
            break;
        }
        if e.line == 0 || e.revision.is_some() || e.branch.is_some() || e.basis != "syntax" {
            continue;
        }
        let Ok(index) = snapshot.files.binary_search_by(|d| d.path.cmp(&e.path)) else {
            continue;
        };
        let doc = &snapshot.files[index];
        if doc.entry.digest != e.digest
            || out.iter().any(|item| {
                item.path == e.path
                    && e.line >= item.start
                    && (e.line - item.start) < item.lines.len() as u32
            })
        {
            continue;
        }
        // Start at the closest cited guard when it fits in the local window.
        // Avoid pulling in the previous function or unrelated documentation.
        let start = finding
            .evidence
            .iter()
            .filter(|other| {
                other.role == "guard"
                    && other.symbol == e.symbol
                    && other.path == e.path
                    && other.digest == e.digest
                    && other.revision.is_none()
                    && other.branch.is_none()
                    && other.line > 0
                    && other.line < e.line
                    && e.line - other.line <= 3
            })
            .map(|other| other.line)
            .max()
            .unwrap_or_else(|| e.line.saturating_sub(1).max(1));
        let text = doc.range(start, e.line.saturating_add(2));
        if text.len() > 2048 {
            continue;
        }
        let lines: Vec<_> = text.lines().collect();
        if lines.len() <= (e.line - start) as usize || lines.iter().any(|line| line.len() > 320) {
            continue;
        }
        out.push(view::Excerpt {
            path: e.path.clone(),
            digest: e.digest.clone(),
            snapshot: snapshot.id.clone(),
            language: doc.language_name(),
            start,
            lines: lines.into_iter().map(String::from).collect(),
        });
    }
}

fn main() -> ExitCode {
    // Cargo runs the harness-free fixture with no command or a test filter.
    #[cfg(test)]
    if std::env::args_os().len() <= 2 && Cli::try_parse().is_err() {
        return ExitCode::SUCCESS;
    }
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|io| io.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(e) if e.is::<records::permission::Denied>() => {
            eprintln!("weave: {e:#}");
            ExitCode::from(3)
        }
        Err(e) => {
            eprintln!("weave: {e:#}");
            ExitCode::FAILURE
        }
    }
}
