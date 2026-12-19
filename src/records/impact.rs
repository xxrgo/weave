//! An explicit dependency joins by typed identity, path, selector and original
//! input fingerprint. Unlinked exact reports are candidates, never a causal edge.
use super::{Record, bind};
use crate::{
    foundations::{PremiseId, State},
    model::{Coverage, Finding, SharedGoal, SharedPremise, compact},
    snapshot::Snapshot,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
    Explicit(&'a PremiseId),
    MatchingReport(&'a str),
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key<'a> {
    path: &'a str,
    selector: &'a str,
    digest: &'a str,
    baseline: &'a str,
    identity: Identity<'a>,
}

pub(super) struct Group {
    ids: BTreeSet<String>,
    shared: SharedPremise,
    blocker: String,
}

/// No current evidence is needed to rule out a singleton. Keep the
/// original indices so later resolution still checks every premise edge.
fn candidates(records: &[Record]) -> BTreeMap<Key<'_>, Vec<(usize, usize)>> {
    let mut by_key = BTreeMap::<Key<'_>, Vec<(usize, usize)>>::new();
    for (ordinal, note) in records.iter().enumerate() {
        let explicit = note.premise();
        for (index, a) in note.anchors.iter().enumerate().filter(|(_, a)| !a.check) {
            let identity = if let Some((id, at)) = explicit {
                if index != at {
                    continue;
                }
                Identity::Explicit(id)
            } else {
                if note.blocker.is_empty()
                    || note
                        .declaration
                        .as_ref()
                        .is_some_and(|d| !d.inputs.contains(&index))
                {
                    continue;
                }
                Identity::MatchingReport(&note.blocker)
            };
            let key = Key {
                path: &a.path,
                selector: &a.selector,
                digest: &a.digest,
                baseline: note.history.digest(index).unwrap_or(&a.digest),
                identity,
            };
            by_key.entry(key).or_default().push((ordinal, index));
        }
    }
    by_key.retain(|_, inputs| inputs.len() >= 2);
    by_key
}

pub(super) fn groups(records: &[Record], snapshot: &Snapshot) -> Vec<Group> {
    let mut out = Vec::new();
    let mut resolved_notes = BTreeMap::new();
    for (key, inputs) in candidates(records) {
        let Some((mut source, digest)) = bind(snapshot, key.path, key.selector) else {
            continue;
        };
        let changed = digest != key.baseline;
        let mut reports = Vec::new();
        for (ordinal, index) in inputs {
            let note = &records[ordinal];
            let Some((resolved, graph)) = resolved_notes
                .entry(ordinal)
                .or_insert_with(|| {
                    let resolved = note.resolve(snapshot);
                    if matches!(resolved.standing(), "unresolved" | "rechecked") {
                        return None;
                    }
                    let graph = resolved.foundations(note);
                    Some((resolved, graph))
                })
                .as_ref()
            else {
                continue;
            };
            if let Identity::Explicit(id) = key.identity
                && graph.dependency().is_none_or(|p| p.id != *id)
            {
                continue;
            }
            // An unchanged common source cannot answer independent
            // questions about a changed option. Leave those as separate checks.
            if !changed && note.alternative_index().is_some() && resolved.standing() == "changed" {
                continue;
            }
            // A new failure or a changed test can affect one goal despite
            // the common input being unchanged. Surface it independently.
            if resolved
                .recheck
                .as_ref()
                .is_some_and(|r| !changed || r.result == "failed" || r.state == "unresolved")
            {
                continue;
            }
            let mut goal = SharedGoal {
                intent_id: graph.intent.id.clone(),
                goal: graph.intent.outcome.clone(),
                record_id: note.id.clone(),
                reason: graph
                    .reasoning
                    .why
                    .clone()
                    .unwrap_or_else(|| note.blocker.clone()),
                decision_ref: graph.reasoning.decision_ref.clone(),
                recorded_snapshot: graph.recorded_snapshot.clone(),
                must_hold: graph.intent.must_hold.clone(),
                operation: graph.behavior.operation.clone(),
                behavior_state: graph.behavior.state,
                checks: graph.behavior.checks.clone(),
                check_changed: graph.behavior.check_state == State::Changed,
                check: note.check.clone(),
                other_inputs: note
                    .anchors
                    .iter()
                    .filter(|a| !a.check)
                    .count()
                    .saturating_sub(1),
                other_input_changed: note
                    .anchors
                    .iter()
                    .enumerate()
                    .any(|(i, b)| !b.check && i != index && resolved.changed_at(i)),
            };
            if let Some(attempt) = &resolved.recheck {
                goal.checks = attempt
                    .evidence
                    .iter()
                    .filter(|e| e.role.ends_with("_check"))
                    .cloned()
                    .collect();
                goal.check_changed = goal.checks.iter().any(|e| e.role == "changed_check");
                goal.other_inputs = attempt.evidence.len().saturating_sub(goal.checks.len() + 1);
                goal.other_input_changed = attempt
                    .evidence
                    .iter()
                    .enumerate()
                    .any(|(i, e)| i != index && e.role == "changed_input");
            }
            reports.push(goal);
        }
        if reports.len() < 2 {
            continue;
        }
        let mut ids = BTreeSet::new();
        let mut intents = BTreeSet::new();
        // Prefer the latest supplied interpretation of a repeated intent.
        reports.reverse();
        reports.retain(|r| {
            ids.insert(r.record_id.clone());
            intents.insert(r.intent_id.clone())
        });
        if reports.len() < 2 {
            continue;
        }
        reports.sort_by_key(|r| r.goal.to_lowercase());
        source.role = if changed {
            "changed_premise"
        } else {
            "shared_premise"
        }
        .into();
        let (premise_id, link, blocker) = match key.identity {
            Identity::Explicit(id) => (
                Some(id.clone()),
                "explicit",
                format!(
                    "Shared premise “{}” is reported. Each goal has its own reason and constraints.",
                    id.0
                ),
            ),
            Identity::MatchingReport(text) => (
                None,
                "matching_report",
                format!(
                    "Identical reported blocker — {text}. A causal relationship remains unconfirmed."
                ),
            ),
        };
        out.push(Group {
            ids,
            blocker,
            shared: SharedPremise {
                premise_id,
                link: link.into(),
                recorded_digest: key.digest.into(),
                checked_digest: (key.baseline != key.digest).then(|| key.baseline.into()),
                source,
                changed,
                goal_count: reports.len(),
                goals: reports.into_iter().take(5).collect(),
            },
        });
    }
    out.sort_by_key(|g| {
        (
            !g.shared.changed,
            g.shared.premise_id.is_none(),
            std::cmp::Reverse(g.shared.goal_count),
        )
    });
    out
}

pub(super) fn related(groups: &[Group], note: &Record) -> Option<SharedPremise> {
    groups
        .iter()
        .find(|g| g.ids.contains(&note.id))
        .map(|g| g.shared.clone())
}

pub(super) fn summary(shared: &SharedPremise) -> String {
    let count = shared.goal_count;
    let names = shared
        .goals
        .iter()
        .take(3)
        .map(|g| format!("“{}”", compact(&g.goal, 48)))
        .collect::<Vec<_>>()
        .join(", ");
    let extra = if count > 3 {
        format!(" and {} more", count - 3)
    } else {
        String::new()
    };
    let action = if shared.changed {
        "changed for"
    } else {
        "links"
    };
    let subject = shared
        .premise_id
        .as_ref()
        .map(|p| format!("Reported premise “{}”", p.0))
        .unwrap_or_else(|| "An exact report match".into());
    format!("{subject} {action} {count} goals including {names}{extra}.")
}

fn describe(shared: SharedPremise, blocker: String) -> Finding {
    Finding {
        kind: "shared".into(),
        standing: if shared.changed {
            "recheck"
        } else {
            "reported"
        }
        .into(),
        summary: summary(&shared),
        alternative: "Test the common dependency once, then check each affected goal separately."
            .into(),
        objection: blocker,
        check: shared.goals[0].check.clone(),
        evidence: vec![shared.source.clone()],
        shared: Some(shared),
        ..Finding::default()
    }
    .finish()
}

/// Only an explicit, changed source shared by the same recorded
/// generation can stand in for multiple project-wide reminders.
pub(super) fn rechecks(groups: &[Group]) -> impl Iterator<Item = Finding> + '_ {
    groups
        .iter()
        .filter(|g| {
            g.shared.changed
                && g.shared.premise_id.is_some()
                && g.shared.goals.len() == g.shared.goal_count
        })
        .map(|group| describe(group.shared.clone(), group.blocker.clone()))
}

pub fn inspect(
    records: &[Record],
    snapshot: &Snapshot,
    limit: usize,
    coverage: &mut Coverage,
) -> Vec<Finding> {
    super::rechecks::note_limits(records, coverage);
    let groups = groups(records, snapshot);
    let mut results = Vec::new();
    let has_history = records.iter().any(|r| r.history.recorded());
    if has_history || records.iter().any(|r| r.alternative_index().is_some()) {
        let task = crate::terms::Task::structured(
            None,
            crate::terms::Scope {
                paths: vec![],
                metric: None,
            },
        );
        let pending = super::recall_grouped(
            records
                .iter()
                .filter(|r| has_history || r.alternative_index().is_some())
                .collect(),
            &groups,
            snapshot,
            &task,
            coverage,
            usize::MAX,
        );
        for hit in pending {
            if hit.kind == "reopen"
                && hit
                    .record_id
                    .as_ref()
                    .is_some_and(|id| !groups.iter().any(|g| g.ids.contains(id)))
            {
                results.push(hit)
            }
        }
    } else if records.iter().any(|n| n.state(snapshot).0 == "unresolved") {
        coverage.note("recorded anchor unresolved");
    }
    results.extend(groups.into_iter().map(|g| describe(g.shared, g.blocker)));
    results.sort_by_key(|h| super::reminder_rank(&h.standing, h.recheck.as_ref()));
    results.truncate(limit);
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::capture, snapshot::fixture};
    #[test]
    fn singleton_inputs_do_not_require_a_foundation_graph_to_find_peers() {
        let s = fixture(&[("one.txt", "first\nsecond\n")]);
        let mut records = Vec::new();
        for n in 0..126 {
            records.push(
                capture(
                    &s,
                    &format!("goal {n}"),
                    &format!("constraint {n}"),
                    "verify",
                    &["one.txt:1".into()],
                    &[],
                )
                .unwrap(),
            );
        }
        assert!(candidates(&records).is_empty());
        for name in ["left", "right"] {
            records.push(
                capture(
                    &s,
                    name,
                    "one blocker",
                    "check",
                    &["one.txt:1".into(), "one.txt:2".into()],
                    &[],
                )
                .unwrap(),
            );
        }
        let needed: BTreeSet<_> = candidates(&records)
            .into_values()
            .flatten()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(needed, BTreeSet::from([126, 127]));
        let shared = groups(&records, &s);
        assert_eq!(shared.len(), 2);
        assert!(shared.iter().all(|g| g.shared.goal_count == 2));
    }
    #[test]
    fn equal_words_different_scopes_and_shared_tests_do_not_join() {
        let s = fixture(&[("x.abc", "line one\nline two\n"), ("probe.abc", "one test")]);
        let mk = |goal: &str, at: &str, check: &str| {
            capture(
                &s,
                goal,
                "same report",
                check,
                &[at.into()],
                &["probe.abc".into()],
            )
            .unwrap()
        };
        let mut records = vec![
            mk("first", "x.abc:1", "check a"),
            mk("second", "x.abc:2", "check b"),
            mk("first", "x.abc:1", "check c"),
        ];
        assert!(groups(&records, &s).is_empty());
        records.push(mk("third", "x.abc:1", "check d"));
        assert_eq!(groups(&records, &s)[0].shared.goal_count, 2);
        assert!(groups(&records, &fixture(&[("x.abc", "line one\nline two")])).is_empty());
    }
}
