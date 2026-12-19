//! A single caller-scoped workload, supplied explicitly for this snapshot.
//! Counts are reports, never inferred from syntax or copied to a new snapshot.
use super::{
    Edge, Graph, Site, Task,
    experiment::{bind_call, fits, label, parallel},
    routes,
};
use crate::facts::Pack;
use crate::{
    facts::OutputUse,
    model::{Branch, Evidence, Observation, Reported, SerialTiming, Work},
    snapshot::Snapshot,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sample {
    snapshot: String,
    snapshots: Option<std::collections::BTreeMap<String, String>>,
    at: String,
    via: Option<String>,
    calls: u64,
    work: Option<Work>,
    branch: Option<Branch>,
    alternative: Option<String>,
    serial: Option<SerialTiming>,
}

pub(super) fn resolve(g: &Graph<'_>, t: &Task) -> Option<Site> {
    let (path, name) = t.source()?;
    let mut docs = g
        .snapshot
        .files
        .iter()
        .enumerate()
        .filter(|(_, d)| d.path.to_lowercase() == path);
    let (file, doc) = docs.next()?;
    if docs.next().is_some() || doc.text_only || doc.entry.syntax.incomplete {
        return None;
    }
    let range = t.location();
    let mut fs = doc
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            range.map_or_else(
                || f.selected_by(name),
                |(_, lo, hi)| lo >= f.start && hi >= lo && hi <= f.end,
            )
        });
    let (function, f) = fs.next()?;
    let site = Site { file, function };
    (fs.next().is_none() && label(&f.name) && routes::declared(g, site)).then_some(site)
}

/// Only coordinates resolved in this snapshot can appear in an experiment.
/// The measured edge, if present, remains separate from optional controls.
struct Route<'a> {
    selected: Site,
    site: Site,
    edge: Option<Edge>,
    projection: Option<&'a str>,
    reported_override: bool,
    reported_member: bool,
    evidence: Vec<Evidence>,
}

impl Sample {
    pub(crate) fn timing(&self, task: &Task) -> Option<(Task, SerialTiming)> {
        Some((task.selected(&self.at), self.serial?))
    }

    pub(crate) fn entry(&self) -> &str {
        self.via.as_deref().unwrap_or(&self.at)
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.via
            .iter()
            .chain([&self.at])
            .map(|key| super::atlas::contracts::path(key))
    }

    fn route<'a>(&self, g: &Graph<'a>, task: &Task) -> Result<Route<'a>> {
        let selected = resolve(g, task)
            .context("select one supported function by path and symbol or range")?;
        let target = task.selected(&self.at);
        let site = resolve(g, &target).context("unresolved observation target")?;
        let f = g.function(site);
        let mut evidence = vec![];
        let mut projection = None;
        let mut measured_edge = None;
        let mut reported_override = false;
        let mut reported_member = false;
        if let Some(via) = &self.via {
            let t = task.selected(via);
            let (_, line, end) = t.location().context("via needs one caller line")?;
            ensure!(
                line == end
                    && resolve(g, &t) == Some(selected)
                    && selected != site
                    && task
                        .location()
                        .is_none_or(|(_, a, b)| (a..=b).contains(&line)),
                "call outside selected entry"
            );
            let owner = g.function(selected);
            // A confirmed receiver, adapter or range constructor can
            // distinguish a measured outer call. Rebind the exact edge
            // below. An arbitrary second call remains ambiguous.
            let mut factory = Vec::new();
            let adapter = super::representations::adapter(g, selected, site, line, &mut factory);
            let range = super::inputs::range_edge(g, selected, site, line);
            let same_method = adapter.is_some()
                || g.pack(selected) == Pack::Rust
                    && selected.file == site.file
                    && f.owner.is_some()
                    && owner.owner == f.owner;
            let mut calls = owner
                .calls
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    c.line == line
                        && range.is_none_or(|e| e.index == *i)
                        && (!same_method || c.name == f.name)
                })
                .map(|(_, c)| c);
            let c = calls.next().context("missing call")?;
            ensure!(
                calls.next().is_none(),
                "unresolved call on line {line}. Multiple calls remain. To count the target alone, measure it separately and submit at without via or a caller anchor."
            );
            evidence.push(g.doc(selected).cite(line, &c.name, "reported_call"));
            let (edge, dest) = if let Some(e) = adapter {
                evidence.extend(factory);
                (e, site)
            } else if let Some((e, member)) = super::receivers::reported(g, selected, site, line) {
                evidence.extend(member);
                reported_member = true;
                (e, site)
            } else {
                bind_call(g, selected, &c.name, line, Some(&mut evidence), true)
                    .or_else(|| {
                        // Only use the extended keyword proof on a shared
                        // input path. A supplied target cannot settle a tie.
                        if evidence.len() != 1
                            || f.shared_reads.is_empty() && owner.shared_reads.is_empty()
                        {
                            return None;
                        }
                        super::joint::bind(g, selected, &c.name, line).filter(|(_, t)| *t == site)
                    })
                    .context("unresolved call, measure the target separately")?
            };
            if dest != site {
                let chain = super::overrides::chain(g, edge, dest, site)
                    .context("call and reported target disagree")?;
                evidence.push(g.cite(dest, g.function(dest).start, "base_method"));
                evidence.extend(chain);
                reported_override = true;
            }
            measured_edge = Some(edge);
            if let Some(h) = owner.handoff.as_ref()
                && h.producer.0 == c.name
                && h.producer.1 == line
                && let OutputUse::Member(field) = &h.output
                && label(field)
            {
                projection = Some(field.as_str());
                evidence.push(g.doc(selected).cite(h.line, field, "member_read"));
            }
        } else {
            ensure!(
                site == selected
                    && task
                        .location()
                        .zip(target.location())
                        .is_none_or(|((_, lo, hi), (_, a, b))| a <= hi && b >= lo),
                "observation outside selected entry"
            );
        }
        let mut at = g.cite(site, f.start, "reported_target");
        if let Some((_, lo, hi)) = target.location() {
            at.line = lo;
            at.end_line = Some(hi)
        }
        evidence.push(at);

        Ok(Route {
            selected,
            site,
            edge: measured_edge,
            projection,
            reported_override,
            reported_member,
            evidence,
        })
    }

    fn probe(&self, g: &Graph<'_>, task: &Task, path: &mut Route<'_>) -> Result<(String, bool)> {
        let site = path.site;
        let mut probe = String::new();
        let mut conflict = false;
        if let Some(b) = &self.branch {
            ensure!(
                task.selected(&self.at)
                    .location()
                    .is_none_or(|(_, lo, hi)| (lo..=hi).contains(&b.line))
                    && g.function(site)
                        .decisions
                        .iter()
                        .filter(|d| d.line == b.line)
                        .count()
                        == 1,
                "expected one if condition in the observed target"
            );
            path.evidence
                .push(g.cite(site, b.line, "reported_condition"));
            conflict = path
                .edge
                .and_then(|e| super::conditions::supplied(g, e, site, b.line))
                .is_some_and(|yes| if yes { b.no > 0 } else { b.yes > 0 });
            if b.yes > 0 && b.no > 0 {
                probe = format!("Replay both observed outcomes at line {}. ", b.line);
            } else if self.calls > 0 {
                probe = format!("Trace what constrained line {}. ", b.line);
            }
        }
        let next = match &self.branch {
            _ if conflict => None,
            None => super::conditions::next(g, site, 0, None),
            Some(b) if b.yes == 0 && b.no == 0 => {
                if self.calls > 0 {
                    probe = format!(
                        "No outcome was reported at line {}. Check earlier exits and the counter. ",
                        b.line
                    );
                }
                None
            }
            Some(b) if b.yes == 0 || b.no == 0 => {
                super::conditions::next(g, site, b.line, Some(b.yes > 0))
            }
            _ => None,
        };
        if self.calls > 0
            && path.evidence.len() + usize::from(self.alternative.is_some())
                < crate::model::MAX_EVIDENCE
            && let Some(n) = next
        {
            path.evidence.push(g.cite(site, n, "next_condition"));
            probe.push_str(&format!("Test which outcomes at line {n} are reachable. "));
        }
        if path.reported_override {
            probe.insert_str(
                0,
                "Verify the receiver and count the base method separately. ",
            );
        }
        if path.reported_member {
            probe.insert_str(
                0,
                "Verify the runtime receiver. A type annotation cannot confirm dispatch. ",
            );
        }

        Ok((probe, conflict))
    }

    fn summary(&self) -> String {
        let mut counts = format!(
            "Reported {} call{}",
            self.calls,
            if self.calls == 1 { "" } else { "s" }
        );
        if let Some(w) = &self.work {
            counts.push_str(&format!(", {} of {} units used", w.used, w.made))
        }
        if let Some(b) = &self.branch {
            counts.push_str(&format!(", line {} yes {} / no {}", b.line, b.yes, b.no))
        }

        counts
    }

    fn comparison(&self, discarded: bool) -> &'static str {
        match &self.work {
            _ if discarded => {
                "Omit just this call in isolation. Compare the timing of effects, failures and the next read or retry."
            }
            Some(w) if w.made > w.used && w.used == 0 => {
                "Omit the stage in isolation. Check effects and delayed errors on retry."
            }
            Some(w) if w.made > w.used => {
                "Locate the last needed unit. Force a failure in discarded work. Compare rejection, order and cleanup."
            }
            Some(w) if w.made > 0 => {
                "Every reported unit was used. Try a full-demand case with different inputs. Compare order, errors and effects."
            }
            _ => {
                "Replay the result without the stage. Compare rejection, effects and the next call."
            }
        }
    }

    pub(crate) fn join_design(
        mut self,
        s: &Snapshot,
        task: &Task,
        design: Option<&super::design::Design>,
    ) -> Result<(Reported, Observation)> {
        if let Some(d) = design.filter(|d| d.snapshots.len() > 1) {
            ensure!(
                self.snapshots.as_ref() == Some(&d.snapshots),
                "linked observation requires the complete design.snapshots from the measured selection. Restore that selection or measure again"
            );
            self.snapshots = None;
        }
        self.join(s, task)
    }

    pub(crate) fn join(self, s: &Snapshot, task: &Task) -> Result<(Reported, Observation)> {
        ensure!(
            self.snapshot == s.id
                && self
                    .snapshots
                    .as_ref()
                    .is_none_or(|v| v.len() == 1 && v.get("main") == Some(&s.id)),
            "observation snapshot changed. Restore the original selection or repeat the measurement"
        );
        ensure!(
            self.serial.is_none_or(|v| v.valid() && self.calls > 0),
            "a serial observation needs a reached target and valid non-overlapping times"
        );
        ensure!(
            self.work
                .as_ref()
                .is_none_or(|w| w.used <= w.made && (self.calls > 0 || w.made == 0))
                && self
                    .branch
                    .as_ref()
                    .is_none_or(|b| self.calls > 0 || (b.yes == 0 && b.no == 0)),
            "inconsistent observation counts"
        );
        let g = &Graph::new(s);

        let mut path = self.route(g, task)?;
        if self.calls > 0
            && self.branch.is_none()
            && self.work.as_ref().is_none_or(|w| w.used > 0)
            && self.alternative.is_none()
            && !path.reported_member
            && !path.reported_override
            && let Some(mut q) = (self.work.is_none() && self.serial.is_none())
                .then(|| {
                    super::remaining::counted(g, path.site, path.edge, &task.selected(&self.at))
                })
                .flatten()
                .or_else(|| {
                    let target = task.selected(&self.at);
                    super::choices::find(g, Some(path.site), path.edge, &target)
                        .filter(|q| {
                            self.serial.is_none()
                                || q.evidence.iter().any(|e| e.role == "other_reader")
                        })
                        .or_else(|| super::experiment::shortcut(g, path.site, path.edge, &target))
                })
        {
            let mut proof = path.evidence.clone();
            proof.extend(q.evidence.into_iter().filter(|e| {
                !path.evidence.iter().any(|seen| {
                    e.path == seen.path && e.line == seen.line && e.symbol == seen.symbol
                })
            }));
            let check = format!(
                "{} at {}. {}",
                self.summary(),
                g.function(path.site).name,
                q.check
            );
            if self.serial.is_some() {
                q.follow_up.push_str(" Measure the other work separately.");
                q.metric = "elapsed_time".into();
            }
            if fits(&check, &q.follow_up, &proof, 64) {
                q.check = check;
                q.evidence = proof;
                return Ok((
                    Reported {
                        calls: self.calls,
                        work: self.work,
                        branch: None,
                    },
                    q,
                ));
            }
        }
        if let Some(timing) = self.serial
            && self.work.is_none()
            && self.branch.is_none()
            && self.alternative.is_none()
            && !path.reported_member
            && !path.reported_override
            && let Some(mut question) =
                super::remaining::measured(g, path.site, Some((path.edge, self.calls)), timing)
        {
            // Preserve the exact observation and its order. A proposal
            // replay starts at the reported call, even for a middle stage.
            let mut proof = path.evidence.clone();
            proof.extend(
                question
                    .evidence
                    .into_iter()
                    .filter(|e| !matches!(e.role.as_str(), "reported_call" | "reported_target")),
            );
            if fits(&question.check, &question.follow_up, &proof, 64) {
                question.evidence = proof;
                return Ok((
                    Reported {
                        calls: self.calls,
                        work: None,
                        branch: None,
                    },
                    question,
                ));
            }
        }
        let (mut probe, conflict) = self.probe(g, task, &mut path)?;
        let mut alternative = None;
        if let Some(raw) = &self.alternative {
            let other = resolve(g, &task.selected(raw)).context("unresolved alternative")?;
            ensure!(
                other != path.site && other != path.selected && self.calls > 0,
                "need a distinct alternative and a reached target"
            );
            alternative = Some(other);
            path.evidence
                .push(g.cite(other, g.function(other).start, "suggested_alternative"));
        }
        let metric = task
            .scope
            .as_ref()
            .and_then(|s| s.metric)
            .unwrap_or("outcome");
        let f = g.function(path.site);
        let qualified = match (&f.owner, path.reported_override || path.reported_member) {
            (Some(owner), true) => format!("{owner}.{}", f.name),
            _ => f.name.clone(),
        };
        let label = if let Some(e) = path.edge {
            format!("{} → {qualified}", g.function(e.owner).name)
        } else {
            qualified
        };
        let demand = path
            .projection
            .map_or(String::new(), |d| format!(" for .{d}"));
        let counts = self.summary();
        // An observation can sharpen the same structural experiment. A
        // supplied alternative must participate. Only the target is measured.
        if self.calls > 0
            && self
                .work
                .as_ref()
                .is_none_or(|w| w.used > 0 && w.used < w.made)
            && self.branch.is_none()
            && !path.reported_override
            && !path.reported_member
            && let Some(q) = path.measured_comparison(
                g,
                task,
                &format!("{counts} on {label}. "),
                alternative,
                self.work.is_some(),
            )
        {
            return Ok((
                Reported {
                    calls: self.calls,
                    work: self.work,
                    branch: None,
                },
                q,
            ));
        }
        let view =
            if !conflict && self.calls > 0 && alternative.is_none() && !path.reported_override {
                path.edge.and_then(|e| super::views::peer(g, e, path.site))
            } else {
                None
            };
        let (check, follow_up) = if conflict {
            (format!("Did the measurement isolate {label}?"),
             "The caller's constant and the reported outcomes disagree. Verify the binding, input changes and counter scope. Isolate this invocation before comparing designs.".into())
        } else if self.calls == 0 {
            (
                format!("Where did this workload get its result if it missed {label}?"),
                format!(
                    "Verify instrumentation with a known hit. {probe}Trace the first divergence and measure the actual producer before tuning."
                ),
            )
        } else {
            let contrast = self.comparison(path.edge.is_some_and(|e| g.call(e).standalone));
            let question = |other: Option<Site>| match other {
                Some(o) => format!(
                    "Could {} replace the work on {label}{demand}?",
                    g.function(o).name
                ),
                None => format!("Can the work on {label}{demand} disappear?"),
            };
            let whole = match metric {
                "peak_bytes" => "Check peak live bytes, including overlap and setup.",
                "throughput" => "Compare completed units per second including setup.",
                "elapsed_time" => "Time the whole path, including setup and a losing case.",
                _ => {
                    "Compare local tuning and the original, including cold cost and a losing case."
                }
            };
            if alternative.is_none()
                && view.is_none()
                && !path.reported_override
                && path.projection.is_some()
                && let Some(edge) = path.edge
                && let Some((_, peer, sites)) = parallel(g, edge, path.site)
            {
                let mut evidence = path.evidence.clone();
                evidence.extend(sites);
                let note = "Check the field means the same thing. ";
                let check = format!("{counts}. {}", question(Some(peer)));
                if fits(
                    &check,
                    &format!("{probe}{note}{contrast} {whole}"),
                    &evidence,
                    64,
                ) {
                    alternative = Some(peer);
                    probe.push_str(note);
                    path.evidence = evidence;
                }
            }
            let mut check = question(alternative);
            let mut follow = format!("{probe}{contrast} {whole}");
            if let (Some(edge), Some(other)) = (path.edge, alternative)
                && !path.reported_override
                && !path.reported_member
                && let Some((reader, proof)) = super::consumers::reader(g, edge, path.site, other)
            {
                let reader = &g.function(reader).name;
                let candidate = format!(
                    "Could {} replace the work on {label} before {reader}?",
                    g.function(other).name
                );
                let extra = if self.work.is_some() {
                    contrast
                } else {
                    "Compare the next read or retry."
                };
                let test = format!(
                    "{probe}For the same input, which differences can {reader} accept? Try a wrong result that passes the first check. Replay both versions at {reader}. {extra} {whole}"
                );
                let count = path.evidence.len();
                path.evidence.extend(proof);
                if fits(&format!("{counts}. {candidate}"), &test, &path.evidence, 64) {
                    check = candidate;
                    follow = test;
                } else {
                    path.evidence.truncate(count);
                }
            }
            (check, follow)
        };
        let mut question = Observation {
            metric: metric.into(),
            check: format!("{counts}. {check}"),
            follow_up,
            evidence: std::mem::take(&mut path.evidence),
        };
        ensure!(
            fits(&question.check, &question.follow_up, &question.evidence, 64),
            "observation exceeds evidence budget, narrow the comparison"
        );
        if !conflict {
            path.controls(g, alternative, self.calls == 0, &mut question);
            if let Some(peer) = view {
                peer.add(&mut question, &format!("{counts}. "));
            }
        }
        Ok((
            Reported {
                calls: self.calls,
                work: self.work,
                branch: self.branch,
            },
            question,
        ))
    }
}

impl Route<'_> {
    fn measured_comparison(
        &self,
        g: &Graph<'_>,
        task: &Task,
        prefix: &str,
        alternative: Option<Site>,
        partial: bool,
    ) -> Option<Observation> {
        let inputs = if super::inputs::present(g.snapshot, task, Some(self.selected)) {
            // A broader --anchor does not move a sample to the first
            // invocation of the same worker. route() checked membership.
            let caller = self.edge.map(|edge| {
                task.selected(&format!("{}:{}", g.doc(edge.owner).path, g.call(edge).line))
            });
            super::inputs::find(
                g,
                caller.as_ref().unwrap_or(task),
                Some(self.selected),
                alternative.map(|a| (self.site, a)),
            )
        } else {
            None
        };
        let mut q = if let Some(question) = inputs {
            question
        } else {
            if partial {
                return None;
            }
            super::representations::observation(
                g,
                task,
                Some(self.selected),
                alternative.map(|a| (self.site, a)),
            )?
        };
        // A receiver may be measured from a caller with several operations.
        // Only reuse the comparison when both measured ends participate.
        let target = g.function(self.site);
        let path = &g.doc(self.site).path;
        if !q
            .evidence
            .iter()
            .any(|e| &e.path == path && (target.start..=target.end).contains(&e.line))
        {
            return None;
        }
        let mut proof = Vec::new();
        for e in self.evidence.iter().filter(|e| e.role != "next_condition") {
            let mut hit = e.clone();
            let same = |a: &Evidence| a.path == e.path && a.line == e.line && a.symbol == e.symbol;
            if let Some(index) = q.evidence.iter().position(same) {
                hit.column = q.evidence.remove(index).column;
            } else if e.role == "reported_call" {
                return None;
            }
            proof.push(hit);
        }
        proof.extend(q.evidence);
        q.evidence = proof;
        q.check.insert_str(0, prefix);
        // The literal at the producer is optional. Keep both measured
        // endpoints, calls and component uses before spending a slot on it.
        if !fits(&q.check, &q.follow_up, &q.evidence, 64) {
            q.evidence.retain(|e| e.role != "result_value");
        }
        fits(&q.check, &q.follow_up, &q.evidence, 64).then_some(q)
    }

    fn controls(&self, g: &Graph<'_>, alternative: Option<Site>, miss: bool, q: &mut Observation) {
        if let Some(e) = self.edge {
            if miss
                && !self.reported_override
                && let Some((method, proof)) = super::overrides::control(g, e, self.site)
            {
                super::consumers::extend(
                    q,
                    &format!("Check the receiver. Did {method} run instead?"),
                    &proof,
                );
            } else if !miss {
                super::consumers::contrast(g, e, self.site, q);
                super::representations::contrast(g, e, self.site, q);
            }
        }
        if alternative.is_none() && (!miss || self.edge.is_none()) {
            return;
        }
        // A sibling can account for an aggregate hit. An alternative can
        // itself call the measured stage. In either case count separately.
        let mut controls: Vec<_> = g
            .nearby_callers(self.site)
            .take(routes::BREADTH)
            .filter(|&e| {
                let c = g.call(e);
                e.owner != self.selected
                    && alternative.is_none_or(|other| other == e.owner)
                    && routes::eligible(g, e.owner)
                    && label(&g.function(e.owner).name)
                    && bind_call(g, e.owner, &c.name, c.line, None, true) == Some((e, self.site))
            })
            .take(if alternative.is_some() { 1 } else { 3 })
            .map(|e| {
                let role = if alternative.is_some() {
                    "alternative_call"
                } else {
                    "control_call"
                };
                g.cite(e.owner, g.call(e).line, role)
            })
            .collect();
        while !controls.is_empty() {
            let labels = controls
                .iter()
                .map(|e| format!("{}:{}", e.symbol, e.line))
                .collect::<Vec<_>>()
                .join(", ");
            let note = format!(
                "Count calls to {} separately from {labels}.",
                g.function(self.site).name
            );
            if super::consumers::extend(q, &note, &controls) {
                break;
            }
            controls.pop();
        }
    }
}

// Re-resolve both declarations by identity after an edit. Do not transfer a
// line number, call count or branch outcome into the replacement.
pub(crate) fn proposal(
    base: &Snapshot,
    proposed: &Snapshot,
    task: &Task,
    original: &Observation,
) -> Option<Observation> {
    let call = original
        .evidence
        .first()
        .filter(|e| e.role == "reported_call")?;
    let target = original
        .evidence
        .iter()
        .find(|e| e.role == "reported_target")?;
    let old = &Graph::new(base);
    let g = &Graph::new(proposed);
    let rebind = |e: &crate::model::Evidence| {
        let site = resolve(old, &task.selected(&format!("{}:{}", e.path, e.line)))?;
        let name = super::trail::anchor(old.doc(site), old.function(site));
        let next = resolve(g, &task.selected(&name))?;
        (g.doc(next).path == e.path && g.function(next).owner == old.function(site).owner)
            .then_some(next)
    };
    let root = rebind(call)?;
    let stage = rebind(target)?;
    let mut queue = std::collections::VecDeque::from([(root, Vec::new())]);
    let mut budget = 64usize;
    while let Some((owner, path)) = queue.pop_front() {
        for c in &g.function(owner).calls {
            budget = budget.checked_sub(1)?;
            let mut evidence = path.clone();
            evidence.push(g.doc(owner).cite(c.line, &c.name, "proposed_call"));
            let Some((edge, dest)) =
                bind_call(g, owner, &c.name, c.line, Some(&mut evidence), true).or_else(|| {
                    if c.name != g.function(stage).name {
                        return None;
                    }
                    if let Some((edge, member)) =
                        super::receivers::reported(g, owner, stage, c.line)
                    {
                        evidence.extend(member);
                        return Some((edge, stage));
                    }
                    Some((
                        super::representations::adapter(g, owner, stage, c.line, &mut evidence)?,
                        stage,
                    ))
                })
            else {
                continue;
            };
            if dest == root {
                continue;
            }
            evidence.push(g.cite(dest, g.function(dest).start, "proposed_definition"));
            let indirect = super::overrides::chain(g, edge, dest, stage);
            if dest == stage || indirect.is_some() {
                if let Some(chain) = indirect {
                    evidence.extend(chain);
                    evidence.push(g.cite(stage, g.function(stage).start, "proposed_override"));
                }
                let check = format!(
                    "Does the proposed path from {} still run {}?",
                    g.function(root).name,
                    g.function(stage).name
                );
                let follow_up = "Verify these bindings. Count work on a hit and a fallback, including any deferred calls. Compare output, order and effects on retry.";
                return fits(&check, follow_up, &evidence, 64).then(|| Observation {
                    check,
                    follow_up: follow_up.into(),
                    metric: original.metric.clone(),
                    evidence,
                });
            }
            if owner == root {
                queue.push_back((dest, evidence))
            }
        }
    }
    None
}
