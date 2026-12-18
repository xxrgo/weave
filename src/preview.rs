//! A replacement exists in one in-memory snapshot only. No publication, record
//! writes or branch updates. Both answers use the same selected observations.
use crate::{
    model::{Challenge, Coverage, Obligation, Report, SCHEMA},
    records,
    snapshot::{Cache, Snapshot},
    store::Project,
    terms::Task,
    text, workspace,
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::{
    borrow::Cow,
    io::{self, IsTerminal, Read},
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Request {
    /// Preview an architecture map as well. With --from -, supply --with FILE.
    #[arg(long, value_name = "FILE")]
    from: Option<PathBuf>,
    /// Recompute a structured scan on both inputs.
    #[arg(long, conflicts_with = "task")]
    scan: bool,
    #[command(flatten)]
    selection: super::Selection,
    /// The same question to ask of both snapshots. Optional with --anchor.
    #[arg(default_value = "")]
    task: String,
    /// Existing, eligible project-relative source path.
    #[arg(long)]
    replace: String,
    /// Read replacement bytes from this explicit file instead of stdin.
    #[arg(long)]
    with: Option<PathBuf>,
    #[arg(long)]
    anchor: Option<String>,
    #[arg(long)]
    stateless: bool,
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u8).range(1..=5))]
    limit: u8,
}

#[derive(Serialize)]
pub struct Comparison {
    schema: u8,
    pub path: String,
    pub before: Report,
    pub after: Report,
    pub withdrawn: Vec<String>,
    pub added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub challenges: Vec<Challenge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_experiment: Option<ExperimentReplay>,
}

/// A reminder about before.investigation, independent of finding IDs.
/// The original coordinates refer to the baseline, never to the proposal.
#[derive(Serialize)]
pub struct ExperimentReplay {
    reason: &'static str,
    pub next: &'static str,
}

fn enclosing_body<'a>(s: &'a Snapshot, e: &crate::model::Evidence) -> Option<&'a str> {
    let i = s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
    let doc = &s.files[i];
    let f = doc
        .entry
        .syntax
        .functions
        .iter()
        .filter(|f| (f.start..=f.end).contains(&e.line))
        .min_by_key(|f| f.end - f.start)?;
    Some(doc.range(f.start, f.end))
}

// For a source comparison, ignore a checkout's LF/CRLF convention.
// Snapshot identity and the scope of measurements remain byte-exact.
fn same_body(left: &str, right: &str) -> bool {
    left == right || left.lines().eq(right.lines())
}

fn replay_experiment(
    before: &Report,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Option<ExperimentReplay> {
    let original = before.investigation.as_ref()?;
    if original.evidence.is_empty() || before.snapshot == after.snapshot {
        return None;
    }
    if before.reported.is_some() {
        return Some(ExperimentReplay {
            reason: "baseline_observation",
            next: "Counts apply only to the baseline. Remeasure the proposed path and any timing on the same workload. Check whether work moved to setup, rejection or deferred effects.",
        });
    }
    let Some(selected) = after
        .investigation
        .as_ref()
        .filter(|x| !x.evidence.is_empty())
    else {
        return Some(ExperimentReplay {
            reason: "experiment_absent",
            next: "The original experiment is no longer shown. Run its check on both versions and compare results, errors and effects.",
        });
    };
    // Compare the displayed question and the roles that support it. Line
    // movement or a different digest alone does not change the experiment.
    let same_sites = original
        .evidence
        .iter()
        .zip(&selected.evidence)
        .all(|(a, b)| a.role == b.role && a.path == b.path && a.symbol == b.symbol);
    if original.check == selected.check {
        if same_sites && original.evidence.len() == selected.evidence.len() {
            // A shared producer can lose a field while every call, read and
            // headline is unchanged. Ignore edits to unrelated declarations.
            if original.evidence.iter().any(|e| {
                matches!(
                    e.role.as_str(),
                    "other_read"
                        | "guard_write"
                        | "second_effect"
                        | "opposite_call"
                        | "peer_producer"
                        | "peer_input"
                        | "conversion"
                        | "shared_setup"
                        | "shared_result"
                        | "receiver_replace"
                        | "payload_append"
                        | "state_install"
                        | "shared_policy"
                        | "selector_call"
                        | "ordered_input"
                        | "composed_call"
                        | "input_call"
                        | "input_again"
                        | "first_gate"
                )
            }) && original
                .evidence
                .iter()
                .zip(&selected.evidence)
                .any(|(a, b)| {
                    a.digest != b.digest
                        && match (enclosing_body(base, a), enclosing_body(proposal, b)) {
                            (Some(x), Some(y)) => !same_body(x, y),
                            (None, None) => false,
                            _ => true,
                        }
                })
            {
                return Some(ExperimentReplay {
                    reason: "shared_path_changed",
                    next: "A compared path changed. Replay both callers alone and together. Compare results, remaining state, failures and total work, including repeated setup.",
                });
            }
            return None;
        }
        return Some(ExperimentReplay {
            reason: "experiment_support_changed",
            next: "The same question now rests on different evidence. Verify the proposed path and replay the original check on both versions.",
        });
    }
    Some(ExperimentReplay {
        reason: "different_experiment",
        next: "The proposal highlights a different experiment. Run the original check on both versions before following the new question.",
    })
}

/// Reuse observations for untouched inputs but recompute every derived join.
fn overlay<'a>(
    base: &'a Snapshot,
    scan: impl Into<Coverage>,
    path: &str,
    replacement: String,
) -> Result<Cow<'a, Snapshot>> {
    let index = base
        .files
        .binary_search_by_key(&path, |doc| doc.path.as_str())
        .ok()
        .context("replacement target is missing, excluded or outside the selected tree")?;
    let original = &base.files[index];
    ensure!(
        replacement.len() <= workspace::MAX_FILE_BYTES
            && base.coverage.bytes - original.text.len() + replacement.len()
                <= workspace::MAX_BYTES,
        "replacement exceeds analysis limits"
    );
    if replacement == original.text {
        return Ok(Cow::Borrowed(base));
    }
    text::classify(&replacement).map_err(anyhow::Error::msg)?;
    Ok(Cow::Owned(base.replacing(index, replacement, scan.into())))
}

fn delta(old: &Report, new: &Report) -> Vec<String> {
    old.findings
        .iter()
        .filter(|hit| !new.findings.iter().any(|f| f.id == hit.id))
        .map(|f| f.id.clone())
        .collect()
}

/// Compare the exact selected bodies. File digests alone would also
/// flag edits to unrelated siblings in the candidate module.
fn selected_hash(s: &Snapshot, e: &crate::model::Evidence) -> Option<blake3::Hash> {
    let i = s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
    let body = s.files[i].range(e.line, e.end_line.unwrap_or(e.line));
    Some(blake3::hash(body.as_bytes()))
}

fn obligation(
    c: &crate::model::Connection,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Obligation {
    let why = &c.foundations.reasoning;
    let mut changed = Vec::new();
    let linked = after
        .findings
        .iter()
        .flat_map(|h| &h.connections)
        .find(|n| n.record_id == c.record_id);
    if let Some(next) = linked {
        for (a, b) in why
            .alternative_evidence
            .iter()
            .zip(&next.foundations.reasoning.alternative_evidence)
        {
            if a.path != b.path
                || a.symbol != b.symbol
                || selected_hash(base, a) != selected_hash(proposal, b)
            {
                let mut site = b.clone();
                site.role = "proposed_alternative_change".into();
                changed.push(site);
            }
        }
    }
    Obligation {
        proposed_use: crate::query::reach::proposed_use(base, proposal, &c.foundations),
        record_id: c.record_id.clone(),
        must_hold: c.foundations.intent.must_hold.clone(),
        check: c.check.clone(),
        blocker: why.blocker.clone(),
        alternative: why.alternative.clone(),
        caveat: why.caveat.clone(),
        revisit: why.revisit.clone(),
        changed,
    }
}

// Keep the two original consumers in view if the same reuse question
// survived an edit inside the helper. These sites refer to the proposal.
fn shared_change(
    base: &Snapshot,
    proposal: &Snapshot,
    original: &crate::model::Finding,
    after: &Report,
) -> Option<Vec<crate::model::Evidence>> {
    let roles = [
        ("candidate_definition", "changed_helper"),
        ("call", "proposed_caller"),
        ("peer_call", "other_caller"),
    ];
    after
        .findings
        .iter()
        .filter(|f| f.kind == "reuse")
        .find_map(|f| {
            let mut sites = Vec::new();
            for (role, label) in roles {
                let old = original.evidence.iter().find(|e| e.role == role)?;
                let mut next = f
                    .evidence
                    .iter()
                    .find(|e| e.role == role && e.symbol == old.symbol && e.path == old.path)?
                    .clone();
                if role == "candidate_definition"
                    && (old.digest == next.digest
                        || same_body(enclosing_body(base, old)?, enclosing_body(proposal, &next)?))
                {
                    return None;
                }
                next.role = label.into();
                sites.push(next);
            }
            Some(sites)
        })
}

// Compare the actual producer and its readers, even when the same
// positions are still tested. An edit to a different declaration in the
// file changes every digest. Keep that separate from a changed decision.
// None leaves missing, redirected and ambiguous evidence to normal review.
fn result_changes(
    base: &Snapshot,
    proposal: &Snapshot,
    original: &crate::model::Finding,
    after: &Report,
) -> Option<Vec<crate::model::Evidence>> {
    let mut matches = after.findings.iter().filter(|f| {
        f.kind == original.kind
            && f.evidence.len() == original.evidence.len()
            && original
                .evidence
                .iter()
                .zip(&f.evidence)
                .all(|(a, b)| a.path == b.path && a.symbol == b.symbol && a.role == b.role)
    });
    let proposed = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut changed = Vec::new();
    for (old, new) in original.evidence.iter().zip(&proposed.evidence) {
        let role = match old.role.as_str() {
            "producer_origin" => "changed_producer",
            "unpack_test" => "changed_reader",
            _ => continue,
        };
        if old.digest != new.digest
            && !same_body(enclosing_body(base, old)?, enclosing_body(proposal, new)?)
        {
            let mut site = new.clone();
            site.role = role.into();
            changed.push(site);
        }
    }
    if changed.is_empty() {
        // Even identical findings can hide a change in the first operation
        // applied to a value. Bind the same use on each snapshot separately.
        let previous = crate::query::result_branches::recipients(base, original);
        let current = crate::query::result_branches::recipients(proposal, proposed);
        for (i, old) in previous {
            let Some((_, new)) = current.iter().find(|(j, _)| *j == i) else {
                let mut at = proposed.evidence.get(i)?.clone();
                at.role = "unresolved_consumer".into();
                return Some(vec![at]);
            };
            if (old.path != new.path
                || old.symbol != new.symbol
                || old.digest != new.digest
                    && !same_body(enclosing_body(base, &old)?, enclosing_body(proposal, new)?))
                && !changed.contains(new)
            {
                changed.push(new.clone());
            }
        }
    }
    Some(changed)
}

// A changed digest withdraws an evidence set even after a harmless edit.
// Keep the original separating test accessible when the ranking, binding
// or available syntax changes. Compare only the two supplied snapshots.
fn challenges(
    before: &Report,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Vec<Challenge> {
    if before.investigation.is_none() || before.snapshot == after.snapshot {
        return vec![];
    }
    let reduced = match (&before.coverage.scope, &after.coverage.scope) {
        (Some(a), Some(b)) => {
            b.entry != a.entry
                || b.incomplete > a.incomplete
                || b.skipped_functions > a.skipped_functions
                || b.unparsed > a.unparsed
                || b.stops.iter().any(|stop| {
                    !a.stops.iter().any(|old| {
                        old.at.path == stop.at.path
                            && old.at.symbol == stop.at.symbol
                            && old.reason == stop.reason
                    })
                })
        }
        _ => false,
    } || after
        .coverage
        .reasons
        .iter()
        .any(|r| !before.coverage.reasons.contains(r));
    let mut out = Vec::new();
    for f in &before.findings {
        let obligations: Vec<_> = f
            .connections
            .iter()
            .map(|c| obligation(c, after, base, proposal))
            .collect();
        let adopted = obligations.iter().any(|o| o.proposed_use.is_some());
        let reconsider = obligations.iter().any(|o| !o.changed.is_empty());
        let stages = match f.kind.as_str() {
            "result_branch" => match result_changes(base, proposal, f, after) {
                Some(changed) if changed.is_empty() && obligations.is_empty() && !reduced => {
                    continue;
                }
                changed => changed.unwrap_or_default(),
            },
            "reuse" => shared_change(base, proposal, f, after).unwrap_or_default(),
            "ranked_prefix" => crate::query::prefix::remaining(base, proposal, f),
            "parallel_result" => crate::query::paired::remaining(base, proposal, f),
            "typed_recipients" => crate::query::dispatch::changed(base, proposal, f),
            "repeated_order" => {
                crate::query::demand::changed(base, proposal, f).unwrap_or_default()
            }
            _ => crate::query::outputs::change(base, proposal, f),
        };
        if !adopted
            && stages.is_empty()
            && !reconsider
            && (after.findings.iter().any(|h| h.id == f.id)
                || obligations.is_empty()
                    && (f.check.is_empty()
                        || matches!(
                            f.kind.as_str(),
                            "lookup" | "file" | "record" | "reopen" | "shared"
                        )))
        {
            continue;
        }
        let Some(at) = f.evidence.first() else {
            continue;
        };
        let similar = after.findings.iter().any(|h| {
            h.kind == f.kind
                && h.evidence.first().is_some_and(|e| {
                    e.path == at.path && e.role == at.role && e.symbol == at.symbol
                })
        });
        let branch = crate::query::reach::branch_change(base, proposal, f);
        let first = stages.first().map(|e| e.role.as_str());
        let (reason, next) = match (f.kind.as_str(), first) {
            ("result_branch", Some("unresolved_consumer")) => (
                "result_consumer_unresolved",
                "The operation receiving this output no longer resolves. Check the coverage gap, binding and arguments before relying on the earlier result.",
            ),
            _ if reduced => (
                "coverage_changed",
                "The selected entry or its coverage changed. Resolve any new gap and trace the original path before judging the result.",
            ),
            ("result_branch", Some("changed_consumer")) => (
                "result_consumer_changed",
                "An operation receiving the unpacked values changed. Replay both outcomes and check what each reader gets, even if the calls and tests stayed the same.",
            ),
            ("result_branch", Some(_)) => (
                "result_path_changed",
                "A producer or reader changed. Replay both outcomes of the original test. Check each reader separately even if the final result still agrees.",
            ),
            ("reuse", Some(_)) => (
                "shared_path_changed",
                "The shared helper changed. Check both callers separately and together. Which effects or failures must still occur, and which caller now pays for the work?",
            ),
            ("ranked_prefix", Some(_)) => (
                "producer_remains",
                "The edited entry still calls an unchanged producer that appends items. Confirm which branch runs. Count items built per returned result and compare grouping before construction against limiting only the final ranking. Include unique inputs and tied scores.",
            ),
            ("parallel_result", Some(_)) => (
                "other_result",
                "Another file still has the original call. Compare the two results on the same boundary input and control. Verify receiver identity, errors and effect order before sharing a rule.",
            ),
            (_, Some("changed_recipient")) => (
                "other_recipient",
                "The proposal changes one receiver while the other implementation remains intact. Count work reaching both before and after the edit. Confirm both see the same item before moving the decision upstream.",
            ),
            (_, Some("proposed_first_call")) => (
                "order_routes",
                "The proposal retains both a direct call and a call inside the helper. A new argument or guard can make the second call a fallback. Count actual builds on a range action with and without a supplied order, and on a no-op. A cheaper algorithm alone can still run twice.",
            ),
            _ if crate::query::platform::changed(f, proposal) => (
                "declarations_changed",
                "The proposal adds type coverage while the API call is unchanged. Verify which compiler options actually apply. Run the same input with and without the method before relying on the oldest supported runtime.",
            ),
            (_, Some("original_first")) => (
                "effect_order_changed",
                "Two standalone calls trade places. Fail each call in turn and compare the visible prefix before retry. Check which state a concurrent reader or callback can observe between them.",
            ),
            (_, Some("removed_call")) => (
                "effect_removed",
                "A standalone call disappears while the rest of the operation stays in place. Verify who now owns its effects. Compare failures, cleanup, retries and observations by other readers.",
            ),
            (_, Some(_)) => (
                "consumption_changed",
                "The proposal removes a wrapper around the same producer expression. Test whether the original took a snapshot or forced work before returning. Inject a failure after one item, mutate the source between reads and check ordering, identity, repeated access and peak memory.",
            ),
            _ if branch.is_some() => (
                "branch_removed",
                "The proposal returns one earlier implementation without the original guard. Replay a case from each arm, especially the displaced one. Compare values, failures and ordered effects before removing the distinction.",
            ),
            _ if adopted => (
                "prior_option_selected",
                "The proposal returns a call to a previously reported option. Reproduce the original blocker first. Compare the proposed result with the original guarantee and test the retry condition separately.",
            ),
            _ if reconsider => (
                "alternative_changed",
                "The proposal changes a previously reported option or dependency. Replay the original failure against both implementations. Check each guarantee before redirecting callers.",
            ),
            _ if similar => (
                "same_question",
                "A similar question remains at this operation. Check what actually changed in the work or behavior.",
            ),
            _ => (
                "not_listed",
                "The earlier question is no longer listed. Check whether the path changed or fell outside the returned results. Replay the original case.",
            ),
        };
        out.push(Challenge {
            stages,
            branch,
            previous: f.id.clone(),
            at: at.clone(),
            reason,
            next,
            check: f.check.clone(),
            obligations,
        });
    }
    out
}

pub fn compare(root: &Path, request: Request) -> Result<Comparison> {
    ensure!(
        !request.selection.observe || (request.scan && request.with.is_some()),
        "use --scan and --with FILE for an observation"
    );
    let sample = request.selection.observation(request.from.as_deref())?;
    ensure!(
        request.from.as_deref() != Some(Path::new("-")) || request.with.is_some(),
        "supply --with FILE when the map is on stdin"
    );
    ensure!(
        request.scan || (request.selection.paths.is_empty() && request.selection.metric.is_none()),
        "use --scan for a structured comparison"
    );
    ensure!(
        (request.scan || !request.task.trim().is_empty() || request.anchor.is_some())
            && request.task.len() <= 16384,
        "provide a task of at most 16384 bytes or an explicit --anchor"
    );
    ensure!(
        request
            .anchor
            .as_ref()
            .is_none_or(|s| !s.trim().is_empty() && s.len() <= 512),
        "invalid anchor"
    );
    let path = request.replace.replace('\\', "/");
    ensure!(workspace::allowed_path(&path), "invalid replacement target");
    let project = if request.stateless {
        None
    } else {
        Project::open(root)?
    };
    let (cache, records, mode) = if let Some(p) = &project {
        (p.load()?, records::storage::read(p)?, "project")
    } else {
        (Cache::new(), Vec::new(), "stateless")
    };
    let bytes = if let Some(file) = request.with {
        let file = file.canonicalize()?;
        ensure!(
            !file.starts_with(root.join(".weave")),
            "project state is not a replacement source"
        );
        workspace::read_bounded(&file, workspace::MAX_FILE_BYTES)?
    } else {
        ensure!(
            !io::stdin().is_terminal(),
            "provide replacement content on stdin or with --with FILE"
        );
        let mut data = Vec::new();
        io::stdin()
            .take(workspace::MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut data)?;
        data
    };
    let replacement = String::from_utf8(bytes).context("replacement must be UTF-8")?;
    let task = if request.scan {
        Task::structured(
            request
                .anchor
                .as_deref()
                .or_else(|| sample.as_ref().map(crate::query::observed::Sample::entry)),
            request.selection.scope()?,
        )
    } else {
        Task::new(&request.task, request.anchor.as_deref())
    };
    let mut priority = crate::selected_paths(&task);
    if !priority.contains(&path) {
        priority.insert(0, path.clone())
    }
    let (base, scan) = workspace::focused(root, workspace::DEFAULT_FILES, cache, &priority);
    let proposed = overlay(&base, scan, &path, replacement)?;
    let timing = sample.as_ref().and_then(|v| v.timing(&task));
    let observed = sample.map(|v| v.join(&base, &task)).transpose()?;
    let bound = timing
        .map(|(target, t)| records::timed_source(&base, &target, t))
        .transpose()?;
    let supplied = if let Some(file) = request.from.as_deref() {
        let mut input = crate::initialization::catalog::supplied(file)?;
        input.transient = true;
        input.captured = crate::query::atlas::contracts::capture(&base, &input);
        Ok(Some(input))
    } else {
        project
            .as_ref()
            .map(crate::initialization::catalog::load)
            .transpose()
    };
    let ask = |s: &Snapshot, mode: &str| {
        let mut coverage = s.coverage.clone();
        let mut hits =
            crate::investigate_snapshot(s, &task, request.limit as usize, &records, &mut coverage);
        if s.id == base.id {
            if let Some(observation) = &bound {
                crate::lead_with_bound(&mut hits, observation.clone(), request.limit);
            }
        } else {
            // Even an unchanged function can run under different conditions
            // in a proposal. Preserve the record and its selective standing,
            // but display elapsed bounds only alongside the baseline.
            for h in &mut hits {
                h.time_bound = None;
                for link in &mut h.connections {
                    link.time_bound = None;
                }
            }
        }
        let unavailable = supplied.is_err();
        if unavailable {
            coverage.note("architecture map unavailable");
        }
        let fallback = crate::query::atlas::catalog::Catalog::default();
        let catalog = supplied
            .as_ref()
            .ok()
            .and_then(|v| v.as_ref())
            .unwrap_or(&fallback);
        let context = crate::query::atlas::context::project(
            s,
            &task,
            &hits,
            &records,
            catalog,
            &mut coverage,
        );
        let mut report =
            crate::query::trail::attach(Report::new(mode, &s.id, coverage, hits), s, &task);
        report.context = context;
        if s.id == base.id
            && let Some((counts, question)) = &observed
        {
            report.reported = Some(counts.clone());
            report.investigation = Some(question.clone());
        } else if let Some((counts, question)) = &observed
            && counts.calls > 0
            && let Some(probe) = crate::query::observed::proposal(&base, s, &task, question)
        {
            report.investigation = Some(probe);
        } else if let Some(q) = crate::query::remaining::timed(s, &task, &report) {
            report.investigation = Some(q);
        }
        crate::query::probe::missing(report, &task)
    };
    checked_comparison(root, path, &base, proposed, mode, ask)
}

fn checked_comparison(
    root: &Path,
    path: String,
    base: &Snapshot,
    proposed: Cow<'_, Snapshot>,
    mode: &str,
    mut ask: impl FnMut(&Snapshot, &str) -> Report,
) -> Result<Comparison> {
    let before = ask(base, mode);
    let after = match &proposed {
        Cow::Borrowed(_) => Report {
            mode: "hypothetical".into(),
            ..before.clone()
        },
        Cow::Owned(snapshot) => ask(snapshot, "hypothetical"),
    };
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, base),
        "sources changed during comparison"
    );
    Ok(Comparison {
        schema: SCHEMA,
        path,
        withdrawn: delta(&before, &after),
        added: delta(&after, &before),
        challenges: challenges(&before, &after, base, &proposed),
        replay_experiment: replay_experiment(&before, &after, base, &proposed),
        before,
        after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{self, Input, Inputs};
    #[test]
    fn overlays_change_only_the_requested_input() {
        let inputs = Inputs {
            files: vec![
                Input::new("entry.whim", "a".into()),
                Input::new("test.py", "def foo(): pass".into()),
            ],
            ..Default::default()
        };
        let live = snapshot::build(inputs.clone(), Cache::new());
        let changed = overlay(&live, inputs.clone(), "entry.whim", "b".into()).unwrap();
        assert_ne!(changed.id, live.id);
        assert_eq!(changed.reused, 1);
        assert_eq!(live.files[0].text, "a");
        assert_eq!(
            overlay(&live, inputs, "entry.whim", "a".into()).unwrap().id,
            live.id
        );
    }

    #[test]
    fn unchanged_proposal_borrows_the_baseline_and_changed_sources_still_pass_admission() {
        let live = snapshot::fixture(&[("entry.whim", "a"), ("test.py", "def foo(): pass")]);
        let changed = overlay(&live, Coverage::default(), "entry.whim", "b".into()).unwrap();
        assert_eq!(changed.files[0].text, "b");
        assert!(std::sync::Arc::ptr_eq(&live.files[1], &changed.files[1]));
        let same = overlay(&live, Coverage::default(), "entry.whim", "a".into()).unwrap();
        assert_eq!(same.id, live.id);
        assert!(matches!(same, Cow::Borrowed(_)));
        assert!(
            overlay(
                &live,
                Coverage::default(),
                "entry.whim",
                "token=private\n".into()
            )
            .is_err()
        );
    }

    #[test]
    fn comparison_rejects_an_unrelated_edit_and_never_publishes() {
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = "entry.py";
        let text = "def save(): return 0\n";
        fs::write(root.join(path), text).unwrap();
        let peer = root.join("other.py");
        fs::write(&peer, "def other(): return 1\n").unwrap();
        crate::prepare(root).unwrap();
        let project = crate::prepared(root).unwrap();
        let base = workspace::analyze(root, workspace::DEFAULT_FILES, project.load().unwrap());
        let note = records::capture(
            &base,
            "review save",
            "verify",
            "retry",
            &["entry.py:save".into()],
            &[],
        )
        .unwrap();
        records::storage::change(&project, Some(note), None).unwrap();
        let records = records::storage::read(&project).unwrap();
        let image =
            || ["graph.v1", "records.v1.json"].map(|p| fs::read(project.dir.join(p)).unwrap());
        let saved = image();
        let task = Task::new("review save", None);
        for (replacement, expected) in [(text.to_owned(), 1), (text.replace('0', "1"), 2)] {
            fs::write(&peer, "def other(): return 1\n").unwrap();
            let proposed = overlay(&base, Coverage::default(), path, replacement).unwrap();
            let mut calls = 0;
            let result = checked_comparison(
                root,
                path.into(),
                &base,
                proposed,
                "project",
                |snap, mode| {
                    let mut coverage = snap.coverage.clone();
                    let findings =
                        crate::investigate_snapshot(snap, &task, 2, &records, &mut coverage);
                    assert_eq!(
                        findings[0].kind,
                        if calls == 0 { "record" } else { "reopen" }
                    );
                    calls += 1;
                    if calls == 1 {
                        fs::write(&peer, "def other(): return 2\n").unwrap();
                    }
                    Report::new(mode, &snap.id, coverage, findings)
                },
            );
            assert_eq!(calls, expected);
            assert_eq!(
                result.err().unwrap().to_string(),
                "sources changed during comparison"
            );
            assert_eq!(image(), saved);
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
        }
    }

    #[test]
    fn retry_after_peer_edit_matches_a_clean_rebuild_and_keeps_check_history() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = "line.py";
        let text = "def amount(x): return x\n";
        let peer = root.join("policy.py");
        fs::write(root.join(path), text).unwrap();
        fs::write(&peer, "def minimum(): return 1\n").unwrap();
        fs::write(root.join("case.txt"), "one item\n").unwrap();
        crate::prepare(root).unwrap();
        let project = crate::prepared(root).unwrap();
        let initial = crate::current(root, &project).unwrap();
        let note = records::capture(
            &initial,
            "item count",
            "policy can vary",
            "check one item",
            &["line.py:amount".into()],
            &["case.txt:1".into()],
        )
        .unwrap();
        let id = note.id.clone();
        records::storage::change(&project, Some(note), None).unwrap();
        records::rechecks::record(
            &project,
            root,
            &initial,
            records::rechecks::Request {
                record_id: &id,
                expected: &initial.id,
                passed: true,
                observation: "one item passed",
                sources: &["policy.py:minimum".into()],
                tests: &[],
                replace_support: false,
            },
        )
        .unwrap();
        let image = || {
            ["graph.v1", "records.v1.json", "rechecks.v1.json"]
                .map(|p| fs::read(project.dir.join(p)).unwrap())
        };
        let saved = image();
        let task = Task::structured(
            None,
            crate::terms::Scope {
                paths: vec![],
                metric: None,
            },
        );
        let evaluate = |cache: Cache, interrupt: bool| {
            let inputs = workspace::read_tree(root, workspace::DEFAULT_FILES, Some(&cache));
            let scan = inputs.coverage.clone();
            let base = snapshot::build(inputs, cache);
            let notes = records::storage::read(&project).unwrap();
            let proposed =
                overlay(&base, scan, path, text.replace("return x", "return x + 1")).unwrap();
            checked_comparison(
                root,
                path.into(),
                &base,
                proposed,
                "project",
                |snap, mode| {
                    let mut coverage = snap.coverage.clone();
                    let hits = crate::investigate_snapshot(snap, &task, 2, &notes, &mut coverage);
                    if interrupt && mode == "project" {
                        assert!(hits.is_empty());
                        fs::write(&peer, "def minimum(): return 2\n").unwrap();
                    }
                    Report::new(mode, &snap.id, coverage, hits)
                },
            )
        };
        let drift = evaluate(project.load().unwrap(), true);
        assert_eq!(
            drift.err().unwrap().to_string(),
            "sources changed during comparison"
        );
        assert_eq!(image(), saved);
        let retry = evaluate(project.load().unwrap(), false).unwrap();
        assert_eq!(retry.before.findings[0].standing, "recheck");
        assert_eq!(retry.before.findings[0].record_id.as_ref(), Some(&id));
        let clean = evaluate(Cache::new(), false).unwrap();
        assert_eq!(
            serde_json::to_value(retry).unwrap(),
            serde_json::to_value(clean).unwrap()
        );
        assert_eq!(image(), saved);
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
        assert_eq!(
            fs::read_to_string(&peer).unwrap(),
            "def minimum(): return 2\n"
        );
    }
}
