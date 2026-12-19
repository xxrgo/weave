//! Explicit user or agent reports are separate from observed, reproducible facts.
//! The engine can reopen a check. It never promotes a claim to verified.
pub(crate) mod areas;
pub mod context;
pub mod impact;
pub mod links;
pub(crate) mod permission;
pub mod rechecks;
pub mod storage;
use crate::{
    facts::HandoffPart,
    model::{Coverage, Evidence, Finding, MAX_EVIDENCE, compact},
    query::{path_matches, text::occurrences},
    snapshot::{Document, Snapshot},
    terms::Task,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Anchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handoff: Option<HandoffPart>,
    path: String,
    selector: String,
    check: bool,
    digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Record {
    /// Loaded with, but never written into, the immutable original report.
    #[serde(skip)]
    pub(crate) history: rechecks::History,
    pub id: String,
    pub goal: String,
    pub blocker: String,
    pub check: String,
    pub snapshot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    declaration: Option<links::Declaration>,
    anchors: Vec<Anchor>,
}

fn valid(s: &str, cap: usize) -> bool {
    !s.trim().is_empty() && s == compact(s, cap)
}

fn select(doc: &Document, selector: &str) -> Option<(u32, u32, Evidence)> {
    if selector.is_empty() {
        return Some((1, u32::MAX, doc.cite_text(0, "file")));
    }
    if let Some(literal) = selector.strip_prefix('@') {
        if literal.is_empty() {
            return None;
        }
        let mut matches = occurrences(&doc.text, literal);
        let pos = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let e = doc.cite_text(pos, "occurrence");
        return Some((e.line, e.line, e));
    }
    if selector.starts_with(|c: char| c.is_ascii_digit()) {
        let (lo, hi) = selector.split_once('-').unwrap_or((selector, selector));
        let (lo, hi) = (lo.parse::<u32>().ok()?, hi.parse::<u32>().ok()?);
        if lo == 0 || hi < lo || hi as usize > doc.text.lines().count() {
            return None;
        }
        let mut e = doc.cite_text(0, "span");
        e.line = lo;
        e.end_line = Some(hi);
        return Some((lo, hi, e));
    }
    if doc.entry.syntax.incomplete {
        return None;
    }
    if let Some(item) = doc.named_item(selector).ok()? {
        let mut e = doc.cite(item.start, &item.name, "declaration");
        e.end_line = Some(item.end);
        return Some((item.start, item.end, e));
    }
    let fs = if doc.text_only {
        doc.focused_functions()
    } else {
        &doc.entry.syntax.functions
    };
    let mut functions = fs.iter().filter(|f| f.selected_by(selector));
    let f = functions.next()?;
    if functions.next().is_some() || (doc.text_only && f.pipeline.is_none()) {
        return None;
    }
    let mut e = doc.cite(f.start, &f.name, "definition");
    e.end_line = Some(f.end);
    Some((f.start, f.end, e))
}

fn bind(snapshot: &Snapshot, path: &str, selector: &str) -> Option<(Evidence, String)> {
    let i = snapshot
        .files
        .binary_search_by_key(&path, |d| d.path.as_str())
        .ok()?;
    let doc = &snapshot.files[i];
    let (start, end, evidence) = select(doc, selector)?;
    let digest = if end == u32::MAX {
        doc.entry.digest.clone()
    } else {
        blake3::hash(doc.range(start, end).as_bytes())
            .to_hex()
            .to_string()
    };
    Some((evidence, digest))
}

impl Anchor {
    fn handoff_role(&self) -> Option<&'static str> {
        Some(match self.handoff? {
            HandoffPart::Upstream => "upstream",
            HandoffPart::Producer => "producer",
            HandoffPart::Consumer => "consumer",
        })
    }

    /// Re-resolve the selected call position on this exact snapshot.
    /// Switching modules matters even when both bodies are byte-identical.
    fn current(&self, snapshot: &Snapshot) -> Option<(Evidence, String)> {
        let (path, name) = if let Some(part) = self.handoff {
            let (_, path, name) =
                crate::query::remaining::bindings(snapshot, &self.path, &self.selector)?
                    .into_iter()
                    .find(|(role, _, _)| *role == part)?;
            (path, name)
        } else if let Some(depth) = self.follow {
            crate::query::reach::returned(snapshot, &self.path, &self.selector, depth)?
        } else {
            return bind(snapshot, &self.path, &self.selector);
        };
        let (e, digest) = bind(snapshot, &path, &name)?;
        let key = serde_json::to_vec(&(path, name, digest)).ok()?;
        Some((e, blake3::hash(&key).to_hex().to_string()))
    }
}

/// An ephemeral cost comparison must have a specific source. Do not
/// attach a measurement to the first result of a fuzzy search.
pub fn timed_source(
    snapshot: &Snapshot,
    task: &Task,
    timing: crate::model::SerialTiming,
) -> Result<Finding> {
    let (path, selector) = task
        .source()
        .context("a serial timing requires a file and exact symbol or line range")?;
    ensure!(!selector.is_empty(), "missing source selector");
    let mut docs = snapshot
        .files
        .iter()
        .filter(|d| d.path.to_lowercase() == path);
    let doc = docs.next().context("timed source absent or excluded")?;
    ensure!(docs.next().is_none(), "ambiguous timed path");
    let scoped = task.location().map(|(_, lo, hi)| format!("{lo}-{hi}"));
    let (_, _, mut e) = select(doc, scoped.as_deref().unwrap_or(selector))
        .context("timed source selector absent or ambiguous")?;
    e.role = "timed_source".into();
    let bound = timing.bound(0);
    Ok(Finding {
        kind: "bound".into(),
        standing: "reported".into(),
        time_bound: Some(bound),
        summary: bound.summary(),
        objection: crate::model::TimeBound::ASSUMPTION.into(),
        check: bound.check().into(),
        evidence: vec![e],
        ..Finding::default()
    }
    .finish())
}

pub fn capture(
    snapshot: &Snapshot,
    goal: &str,
    blocker: &str,
    check: &str,
    at: &[String],
    tests: &[String],
) -> Result<Record> {
    ensure!(
        valid(goal, 140)
            && (blocker.is_empty() || valid(blocker, 240))
            && (check.is_empty() || valid(check, 240)),
        "provide short single-line goal, blocker and check"
    );
    ensure!(
        !at.is_empty() && at.len() + tests.len() <= MAX_EVIDENCE,
        "provide one to eight source and check anchors"
    );
    let mut anchors = Vec::new();
    for (items, check) in [(at, false), (tests, true)] {
        for value in items {
            let (path, selector) = value.split_once(':').unwrap_or((value, ""));
            let path = path.replace('\\', "/");
            ensure!(
                selector.is_empty() || valid(selector, 160),
                "invalid selector"
            );
            let (_,digest)=bind(snapshot,&path,selector).context("anchor missing, excluded or ambiguous. Use path, path:line-line, path:@text or path:symbol")?;
            anchors.push(Anchor {
                follow: None,
                handoff: None,
                path,
                selector: selector.into(),
                check,
                digest,
            });
        }
    }
    anchors.sort_by(|a, b| (a.check, &a.path, &a.selector).cmp(&(b.check, &b.path, &b.selector)));
    anchors.dedup_by(|a, b| a.check == b.check && a.path == b.path && a.selector == b.selector);
    let mut note = Record {
        history: Default::default(),
        declaration: None,
        alternative: None,
        caveat: None,
        revisit: None,
        id: String::new(),
        goal: goal.into(),
        blocker: blocker.into(),
        check: check.into(),
        snapshot: snapshot.id.clone(),
        anchors,
    };
    note.id = note.fingerprint()?;
    Ok(note)
}

impl Record {
    /// Bind only an explicit, supported handoff. Reserve evidence for every
    /// stage or reject the whole watch before writing a partial record.
    pub fn watch_handoff(mut self, snapshot: &Snapshot) -> Result<Self> {
        let Some(owner) = self
            .declaration
            .as_ref()
            .and_then(|d| d.handoff_at.as_deref())
        else {
            return Ok(self);
        };
        let (path, selector) = owner
            .split_once(':')
            .context("watch one caller by file#symbol")?;
        let steps = crate::query::remaining::bindings(snapshot, path, selector)
            .context("cannot resolve this handoff. Select a caller passing a result directly to a reader or cite the inputs with --at")?;
        ensure!(
            self.anchors.len() + steps.len() <= MAX_EVIDENCE,
            "watch would exceed the eight evidence inputs"
        );
        for (part, _, _) in steps {
            let mut anchor = Anchor {
                path: path.into(),
                selector: selector.into(),
                handoff: Some(part),
                follow: None,
                check: false,
                digest: String::new(),
            };
            anchor.digest = anchor
                .current(snapshot)
                .context("unresolved handoff dependency")?
                .1;
            self.anchors.push(anchor);
        }
        self.id = self.fingerprint()?;
        ensure!(self.valid(), "invalid handoff evidence");
        Ok(self)
    }

    pub fn watch(mut self, snapshot: &Snapshot, depth: u8) -> Result<Self> {
        if depth == 0 {
            return Ok(self);
        }
        ensure!(
            depth <= 2 && self.anchors.len() + usize::from(depth) <= MAX_EVIDENCE,
            "watch would exceed the eight evidence inputs"
        );
        let index = self
            .alternative_index()
            .context("missing alternative source")?;
        for step in 1..=depth {
            let mut anchor = self.anchors[index].clone();
            anchor.follow = Some(step);
            let (_,digest)=anchor.current(snapshot).with_context(|| {
                format!("cannot resolve returned call {step} from the alternative. Select a simple forwarding function or reduce --watch-calls")
            })?;
            anchor.digest = digest;
            self.anchors.push(anchor);
        }
        self.id = self.fingerprint()?;
        ensure!(self.valid(), "invalid alternative evidence");
        Ok(self)
    }

    pub fn with_context(
        mut self,
        alternative: Option<String>,
        caveat: Option<String>,
        revisit: Option<String>,
    ) -> Result<Self> {
        self.alternative = alternative;
        self.caveat = caveat;
        self.revisit = revisit;
        self.id = self.fingerprint()?;
        ensure!(
            self.valid(),
            "alternative, caveat and revisit condition must be short single lines of at most 240 characters"
        );
        Ok(self)
    }

    fn fingerprint(&self) -> Result<String> {
        let mut bytes =
            serde_json::to_vec(&(&self.goal, &self.blocker, &self.check, &self.anchors))?;
        if self.alternative.is_some() || self.caveat.is_some() || self.revisit.is_some() {
            serde_json::to_writer(
                &mut bytes,
                &(&self.alternative, &self.caveat, &self.revisit),
            )?;
        }
        if let Some(d) = &self.declaration {
            serde_json::to_writer(&mut bytes, d)?;
        }
        Ok(blake3::hash(&bytes).to_hex()[..16].to_owned())
    }

    fn valid(&self) -> bool {
        [&self.alternative, &self.caveat, &self.revisit]
            .into_iter()
            .flatten()
            .all(|s| valid(s, 240))
            && valid(&self.goal, 140)
            && (self.blocker.is_empty() || valid(&self.blocker, 240))
            && (self.check.is_empty() || valid(&self.check, 240))
            && self.declaration.as_ref().is_none_or(|d| d.valid_for(self))
            && self.anchors.iter().enumerate().all(|(i, a)| {
                (a.handoff.is_none()
                    || (!a.check
                        && a.follow.is_none()
                        && self
                            .declaration
                            .as_ref()
                            .and_then(|d| d.handoff_at.as_deref())
                            .is_some_and(|value| {
                                value.split_once(':') == Some((&a.path, &a.selector))
                            })))
                    && a.follow.is_none_or(|depth| {
                        (1..=2).contains(&depth)
                            && !a.check
                            && self.alternative_index().is_some_and(|slot| {
                                let root = &self.anchors[slot];
                                slot < i && a.path == root.path && a.selector == root.selector
                            })
                    })
            })
            && !self.anchors.is_empty()
            && self.anchors.len() <= MAX_EVIDENCE
            && self
                .anchors
                .iter()
                .all(|a| valid(&a.path, 420) && (a.selector.is_empty() || valid(&a.selector, 160)))
            && self.fingerprint().is_ok_and(|s| s == self.id)
    }

    fn matches(&self, task: &Task) -> bool {
        if let Some(scope) = &task.scope
            && task.anchor.is_none()
        {
            return self
                .anchors
                .iter()
                .any(|a| !a.check && scope.includes(&a.path));
        }
        if let Some((file, selector)) = task.source() {
            let range = task.location().is_some();
            return self.anchors.iter().any(|a| {
                a.path.to_lowercase() == file
                    && (range || (!selector.is_empty() && a.selector == selector))
            });
        }
        if self.id == task.raw
            || self.intent_id().0 == task.raw
            || self.premise().is_some_and(|(p, _)| p.0 == task.raw)
        {
            return true;
        }
        if self.anchors.iter().any(|a| {
            path_matches(task, &a.path)
                || (!a.selector.is_empty() && task.exact(a.selector.trim_start_matches('@')))
        }) {
            return true;
        }
        if task.anchor.is_some() {
            return false;
        }
        let goal = crate::terms::words(&self.goal);
        let common = goal.intersection(&task.words).count();
        task.search().contains(&self.goal.to_lowercase())
            || (common > 0 && common >= goal.len().min(2))
    }

    pub fn state(&self, snapshot: &Snapshot) -> (&'static str, Vec<Evidence>) {
        let resolved = self.resolve(snapshot);
        (resolved.standing(), resolved.visible())
    }
}

/// Resolve supersession first. A quiet new report must still hide an older
/// changed one, including on the fallback path through recall.
pub(crate) fn retain_open(notes: &mut Vec<Record>, snapshot: &Snapshot) {
    let open = context::active(notes)
        .filter(|note| matches!(note.resolve(snapshot).standing(), "changed" | "unresolved"))
        .map(|note| note.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    notes.retain(|note| open.contains(&note.id));
}

pub fn recall(
    records: &[Record],
    snapshot: &Snapshot,
    task: &Task,
    coverage: &mut Coverage,
    limit: usize,
) -> Vec<Finding> {
    let matching = records
        .iter()
        .filter(|n| n.matches(task))
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return Vec::new();
    }
    let groups = impact::groups(records, snapshot);
    recall_grouped(matching, &groups, snapshot, task, coverage, limit)
}

/// Prefer the actionable counterexample to a derivative reminder.
pub(super) fn reminder_rank(standing: &str, r: Option<&crate::model::Recheck>) -> u8 {
    if standing != "recheck" {
        return 3;
    }
    match r {
        Some(r) if r.result == "failed" && r.state == "current" => 0,
        Some(r) if r.state == "historical" => 2,
        _ => 1,
    }
}

fn recall_grouped(
    matching: Vec<&Record>,
    groups: &[impact::Group],
    snapshot: &Snapshot,
    task: &Task,
    coverage: &mut Coverage,
    limit: usize,
) -> Vec<Finding> {
    let mut results = Vec::new();
    let mut grouped = std::collections::BTreeSet::new();
    if task.anchor.is_none()
        && task
            .scope
            .as_ref()
            .is_some_and(|scope| scope.paths.is_empty())
    {
        for hit in impact::rechecks(groups) {
            if let Some(shared) = &hit.shared {
                grouped.extend(shared.goals.iter().map(|goal| goal.record_id.clone()));
            }
            results.push(hit)
        }
    }
    // Measurements are append-only. The newest observation is current
    // for the same intent, selected source and workload. Exact record
    // lookups can still retrieve earlier observations.
    let mut timed = std::collections::BTreeSet::new();
    for note in matching.into_iter().rev() {
        if grouped.contains(&note.id) {
            continue;
        }
        if let Some(d) = note.declaration.as_ref().filter(|d| d.serial.is_some()) {
            let inputs = note
                .anchors
                .iter()
                .map(|a| (&a.path, &a.selector, a.check, a.handoff_role()))
                .collect::<Vec<_>>();
            if !timed.insert((note.intent_id().0, &d.inputs, &d.measure, inputs))
                && !note.history.failed()
            {
                continue;
            }
        }
        let resolved = note.resolve(snapshot);
        let state = resolved.standing();
        let evidence = resolved.visible();
        if state == "rechecked" && task.scope.is_some() {
            // Active scans retain live connections but do not turn a
            // successfully rechecked report into a standalone reminder.
            continue;
        }
        if state == "unresolved" {
            coverage.note("recorded anchor unresolved");
            continue;
        }
        if let Some((path, lo, hi)) = task.location() {
            let Some(d) = snapshot
                .files
                .iter()
                .find(|d| d.path.to_lowercase() == path)
            else {
                continue;
            };
            if lo == 0 || hi < lo || hi as usize > d.text.lines().count() {
                coverage.note("span outside source");
                continue;
            }
            if !note.anchors.iter().zip(&evidence).any(|(a, e)| {
                a.path.to_lowercase() == path
                    && (a.selector.is_empty()
                        || (e.line <= hi && lo <= e.end_line.unwrap_or(e.line)))
            }) {
                continue;
            }
        }
        let foundations = resolved.foundations(note);
        let changed = state == "changed";
        let (kind, standing, mut summary, alternative) = if state == "rechecked" {
            (
                "record",
                "reported",
                format!(
                    "A pass was reported for the cited check of “{}” on matching inputs.",
                    note.goal
                ),
                "Inspect the reported result and test references before relying on it.",
            )
        } else if changed {
            (
                "reopen",
                "recheck",
                format!("A recorded input changed for “{}”.", note.goal),
                "Revisit the earlier experiment. Changed evidence does not establish success.",
            )
        } else {
            (
                "record",
                "reported",
                format!("The recorded inputs still match for “{}”.", note.goal),
                "Review the reported result before repeating the investigation. Unrecorded dependencies remain unknown.",
            )
        };
        if let Some(attempt) = resolved.recheck.as_ref().filter(|_| changed) {
            let reason = match attempt.state.as_str() {
                "historical" => {
                    "this historical pass covers only its own check. Test the full outcome again"
                }
                "unresolved" => {
                    coverage.note("recheck evidence unresolved");
                    "supporting evidence is unavailable"
                }
                "changed" if attempt.evidence.iter().any(|e| e.role == "changed_check") => {
                    "the cited check changed"
                }
                "changed" => "a cited input changed",
                _ => "the latest reported check failed",
            };
            summary = format!("Recheck “{}” because {reason}.", note.goal);
        } else if changed {
            use crate::foundations::State::Changed;
            let mut affected = Vec::new();
            if foundations
                .reasoning
                .alternative_evidence
                .iter()
                .any(|e| e.role.starts_with("changed_"))
            {
                affected.push("alternative")
            }
            if foundations.intent.state == Changed {
                affected.push("intent")
            }
            if foundations.architecture.state == Changed {
                affected.push("architecture")
            }
            if foundations.behavior.state == Changed {
                affected.push("behavior")
            }
            if foundations.behavior.check_state == Changed {
                affected.push("check")
            }
            if foundations.dependency().is_some_and(|p| p.state == Changed) {
                affected.push("premise")
            }
            if !affected.is_empty() {
                summary = format!(
                    "Recheck “{}” after a change to the {} evidence.",
                    note.goal,
                    affected.join(" and ")
                );
            }
        }
        let alternative = note.alternative.as_deref().unwrap_or(alternative);
        let mut objection = if note.blocker.is_empty() {
            String::new()
        } else {
            format!("Reported blocker — {}", note.blocker)
        };
        let mut append = |part: &str| {
            if !objection.is_empty() {
                if !objection.ends_with(['.', '?', '!']) {
                    objection.push('.');
                }
                objection.push(' ');
            }
            objection.push_str(part);
        };
        if let Some(caveat) = &note.caveat {
            append(caveat);
        }
        if let Some(condition) = &note.revisit {
            append(&format!("Revisit when {}", condition));
            if !objection.ends_with(['.', '?', '!']) {
                objection.push('.');
            }
        }
        let shared = impact::related(groups, note);
        let alternative = if let Some(group) = &shared {
            format!("{} {alternative}", impact::summary(group))
        } else {
            alternative.to_string()
        };
        let mut alternative = alternative;
        if let Some(guarantee) = &foundations.intent.must_hold {
            let action = if foundations.intent.state == crate::foundations::State::Changed {
                "Reconfirm"
            } else {
                "Preserve"
            };
            alternative.push_str(&format!(" {action} “{guarantee}”."));
        }
        let timing = note
            .declaration
            .as_ref()
            .and_then(|d| Some(d.serial?.bound(*d.inputs.first()?)));
        let stale_timing =
            note.history.unavailable || changed || resolved.original_state() != "unchanged";
        if note.history.unavailable && timing.is_some() {
            objection.push_str(
                " Recheck history is unavailable. Re-establish the timing before relying on it.",
            );
        } else if timing.is_some()
            && resolved
                .recheck
                .as_ref()
                .is_some_and(|r| r.state == "historical")
        {
            objection.push_str(" Re-establish the timing when checking the complete outcome.");
        } else if stale_timing && timing.is_some() {
            objection.push_str(
                " A timing input changed. Re-establish the baseline before using the prior bound.",
            );
        }
        results.push(
            Finding {
                time_bound: timing.filter(|_| !stale_timing),
                recheck: resolved.recheck,
                foundations: Some(Box::new(foundations)),
                shared,
                kind: kind.into(),
                standing: standing.into(),
                record_id: Some(note.id.clone()),
                summary,
                alternative,
                objection,
                check: note.check.clone(),
                evidence,
                ..Finding::default()
            }
            .finish(),
        );
    }
    results.sort_by_key(|hit| {
        (
            reminder_rank(&hit.standing, hit.recheck.as_ref()),
            hit.record_id.clone(),
        )
    });
    results.truncate(limit);
    results
}

/// Resolve only the newest account of an intent. Never substitute an old
/// observation when the newer source or a cited check has become stale.
/// The discovery engine independently proves the call paths.
pub fn current_entries(records: &[Record], snapshot: &Snapshot) -> Vec<crate::model::Affected> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for r in records.iter().rev() {
        if !seen.insert(r.intent_id()) {
            continue;
        }
        let resolution = r.resolve(snapshot);
        // Closing a reminder does not retire the goal or its guarantees.
        // A live opportunity must still prove each path in today's code.
        if !matches!(resolution.standing(), "unchanged" | "rechecked") {
            continue;
        }
        let facts = resolution.foundations(r);
        for entry in facts
            .architecture
            .evidence
            .iter()
            .chain(&facts.behavior.evidence)
        {
            if entry.basis != "syntax" || entry.symbol.is_empty() {
                continue;
            }
            out.push(crate::model::Affected {
                record_id: r.id.clone(),
                intent_id: facts.intent.id.clone(),
                goal: r.goal.clone(),
                reason: facts
                    .reasoning
                    .why
                    .clone()
                    .unwrap_or_else(|| r.blocker.clone()),
                must_hold: facts.intent.must_hold.clone(),
                check: r.check.clone(),
                entry: entry.clone(),
                alternative: r.alternative.clone(),
                caveat: r.caveat.clone(),
                revisit: r.revisit.clone(),
                tests: resolution.recheck.as_ref().map_or_else(
                    || facts.behavior.checks.clone(),
                    |r| {
                        r.evidence
                            .iter()
                            .filter(|e| e.role == "rechecked_check")
                            .cloned()
                            .collect()
                    },
                ),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::fixture;

    #[test]
    fn whole_file_and_span_are_distinct_dependencies_without_a_parser() {
        let before = fixture(&[("a.sketch", "line one\nline two\n"), ("b.txt", "one input")]);
        let after = fixture(&[("a.sketch", "changed\nline two\n"), ("b.txt", "one input")]);
        let mk = |at: &str| {
            capture(
                &before,
                "render frame",
                "empty result",
                "compare outputs",
                &[at.into()],
                &["b.txt".into()],
            )
            .unwrap()
        };
        assert_eq!(mk("a.sketch").state(&after).0, "changed");
        assert_eq!(mk("a.sketch:2").state(&after).0, "unchanged");
        assert_eq!(mk("a.sketch:@one").state(&after).0, "unresolved");
        assert!(capture(&before, "x", "no", "try", &["a.sketch:0".into()], &[]).is_err());
    }

    #[test]
    fn malformed_or_ambiguous_symbols_do_not_silently_rebind() {
        let before = fixture(&[("a.py", "def paint(): return 1")]);
        let note = capture(
            &before,
            "render frame",
            "failed",
            "compare",
            &["a.py:paint".into()],
            &[],
        )
        .unwrap();
        for changed in [
            "def paint(): return 1\ndef paint(): return 2",
            "def paint(:",
            "def display(): return 1",
        ] {
            assert_eq!(note.state(&fixture(&[("a.py", changed)])).0, "unresolved");
        }
    }
}
