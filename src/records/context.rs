//! Project a live path onto saved reports without changing their standing.
//! Durable data is still stored only by explicit notebook commands. No
//! second graph on disk can diverge from the current or proposed source.
use super::Record;
use crate::{
    model::{Connection, Coverage, Evidence, Finding, SourceLink},
    snapshot::Snapshot,
};
use std::collections::{BTreeMap, BTreeSet};

/// Preserve the newest account per explicitly bound alternative, within
/// the latest continuous series on the same primary inputs. A plain report
/// or a change of scope closes the series. Keep a still-failing peer
/// visible beside a newer account of the very same decision.
pub(super) fn active(records: &[Record]) -> impl Iterator<Item = &Record> {
    let mut heads = BTreeMap::new();
    let mut options = BTreeMap::new();
    records.iter().rev().filter(move |r| {
        let id = r.intent_id();
        let option = r
            .alternative_index()
            .map(|i| (&r.anchors[i].path, &r.anchors[i].selector));
        let inputs = r.declaration.as_ref().map(|d| {
            d.inputs
                .iter()
                .map(|&i| (&r.anchors[i].path, &r.anchors[i].selector))
                .collect::<Vec<_>>()
        });
        let mut primary = inputs.unwrap_or_default();
        primary.sort_unstable();
        let scope = option.map(|_| primary);
        let head = heads
            .entry(id.clone())
            .or_insert_with(|| Some(scope.clone()));
        if head.as_ref() != Some(&scope) {
            *head = None;
            return false;
        }
        let newest = *options.entry((id, option)).or_insert(*r);
        newest.id == r.id || super::rechecks::outstanding(r, newest)
    })
}

type Locations = BTreeSet<(String, u32, String)>;

/// The newest still-resolvable primary operations that are not already
/// visible in a live result. A check or a bare file is not an operation.
pub fn remaining(
    records: &[Record],
    snapshot: &Snapshot,
    live: &[Finding],
) -> (Locations, Locations) {
    let mut out = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for note in active(records) {
        if linked(live, &note.id) {
            continue;
        }
        let resolved = note.resolve(snapshot);
        let unresolved = resolved.standing() == "unresolved";
        if unresolved && note.alternative_index().is_none() {
            continue;
        }
        for (i, entry) in resolved.indexed().into_iter().enumerate() {
            if note.anchors[i].check
                || note.declaration.as_ref().is_some_and(|d| {
                    !d.inputs.contains(&i)
                        && note.alternative_index() != Some(i)
                        && note.anchors[i].follow.is_none()
                        && note.anchors[i].handoff.is_none()
                })
            {
                continue;
            }
            if let Some(e) = entry
                && e.basis == "syntax"
                && !e.symbol.is_empty()
                && e.end_line.is_some()
            {
                let key = (e.path.clone(), e.line, e.symbol.clone());
                if unresolved {
                    // Never let a broken candidate consume a live result slot.
                    if note
                        .declaration
                        .as_ref()
                        .is_some_and(|d| d.inputs.contains(&i))
                    {
                        missing.insert(key);
                    }
                } else {
                    out.insert(key);
                }
            }
        }
    }
    (out, missing)
}

pub fn linked(live: &[Finding], id: &str) -> bool {
    live.iter()
        .any(|h| h.connections.iter().any(|c| c.record_id == id))
}

fn intersects(live: &Evidence, recorded: &Evidence) -> bool {
    if live.path != recorded.path
        || live.digest != recorded.digest
        || live.revision.is_some()
        || matches!(
            live.role.as_str(),
            "assertion" | "test_call" | "file" | "span"
        )
    {
        return false;
    }
    // A whole file, an occurrence, or a shared test cannot establish which
    // operation was meant. A name must agree for a symbol-bound report.
    let Some(last) = recorded.end_line else {
        return false;
    };
    (recorded.line..=last).contains(&live.line)
        && (recorded.basis == "text" || recorded.symbol == live.symbol)
}

fn join(
    note: &Record,
    snapshot: &Snapshot,
    hit: &Finding,
    coverage: &mut Coverage,
) -> Option<Connection> {
    let resolution = note.resolve(snapshot);
    let state = resolution.standing();
    let indexed = resolution.indexed();
    let mut links = Vec::new();
    for (recorded, entry) in indexed.iter().enumerate() {
        let Some(entry) = entry else { continue };
        if note.anchors[recorded].check {
            continue;
        }
        for (live, e) in hit.evidence.iter().enumerate() {
            if intersects(e, entry) {
                links.push(SourceLink { live, recorded });
            }
        }
    }
    if links.is_empty() {
        return None;
    }
    if state == "unresolved" {
        coverage.note("linked record has an unresolved input");
        return None;
    }
    if resolution
        .recheck
        .as_ref()
        .is_some_and(|r| r.state == "unresolved")
    {
        coverage.note("recheck evidence unresolved");
    }
    let changed = state == "changed";
    let time_bound = note
        .declaration
        .as_ref()
        .and_then(|d| Some(d.serial?.bound(*d.inputs.first()?)))
        .filter(|_| {
            !note.history.unavailable && !changed && resolution.original_state() == "unchanged"
        });
    Some(Connection {
        record_id: note.id.clone(),
        standing: if changed { "recheck" } else { "reported" }.into(),
        links,
        foundations: resolution.foundations(note),
        recheck: resolution.recheck.clone(),
        evidence: resolution.visible(),
        check: note.check.clone(),
        time_bound,
    })
}

pub fn connect(
    hits: &mut [Finding],
    records: &[Record],
    snapshot: &Snapshot,
    coverage: &mut Coverage,
) {
    for hit in hits {
        let mut attached = Vec::new();
        for note in active(records) {
            if !note.anchors.iter().any(|a| {
                !a.check
                    && !a.selector.is_empty()
                    && (a.follow.is_some()
                        || a.handoff.is_some()
                        || hit.evidence.iter().any(|e| e.path == a.path))
            }) {
                continue;
            }
            if let Some(c) = join(note, snapshot, hit, coverage) {
                attached.push(c)
            }
        }
        if attached.is_empty() {
            continue;
        }
        // Prefer rechecks. Explicit ID retrieval keeps the entire history.
        attached.sort_by_key(|c| super::reminder_rank(&c.standing, c.recheck.as_ref()));
        if attached.len() > 3 {
            coverage.note("linked report limit");
            // Keep rechecks first, then prefer goals still absent from
            // the entire list, including the already selected rechecks.
            let mut visible = BTreeSet::new();
            let mut ranked = attached
                .into_iter()
                .map(|c| {
                    let repeated = !visible.insert(c.foundations.intent.id.clone());
                    (
                        (
                            super::reminder_rank(&c.standing, c.recheck.as_ref()),
                            repeated,
                        ),
                        c,
                    )
                })
                .collect::<Vec<_>>();
            ranked.sort_by_key(|(key, _)| *key);
            attached = ranked.into_iter().take(3).map(|(_, c)| c).collect();
        }
        hit.connections = attached;
        *hit = std::mem::take(hit).finish();
    }
}
