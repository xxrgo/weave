//! Explicit, checkout-local check results. Never execute an observation.
//! Keep historical fingerprints separate from the current reminder state.
use super::{Anchor, Record, storage, valid};
use crate::{
    model::{Coverage, MAX_EVIDENCE, Recheck},
    snapshot::Snapshot,
    store::{Project, atomic},
    workspace,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    path::Path,
};

const NAME: &str = "rechecks.v1.json";
const MAX_BYTES: usize = 4 << 20;
const MAX_RESULTS: usize = 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    attempt: u32,
    record_id: String,
    recorded_snapshot: String,
    snapshot: String,
    passed: bool,
    observation: String,
    // The original selectors come first, in the record's stable order.
    // Only their input digests are allowed to differ.
    inputs: Vec<Anchor>,
    // A property of this pass. Never store a reference to a forgotten peer.
    // Absent in older logs and omitted from the observation's stable ID.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    historical: bool,
}

impl Receipt {
    fn belongs_to(&self, record: &Record) -> bool {
        self.record_id == record.id && self.recorded_snapshot == record.snapshot
    }

    fn covers(&self, record: &Record) -> bool {
        self.inputs.len() >= record.anchors.len()
            && self.inputs.iter().zip(&record.anchors).all(|(a, b)| {
                a.follow == b.follow
                    && a.handoff == b.handoff
                    && a.check == b.check
                    && a.path == b.path
                    && a.selector == b.selector
            })
            && self.inputs.iter().any(|a| a.check)
    }

    fn evaluate(&self, snapshot: &Snapshot) -> Recheck {
        let mut state = if self.historical {
            "historical"
        } else {
            "current"
        };
        let mut evidence = Vec::new();
        let mut missing = Vec::new();
        for input in &self.inputs {
            let Some((mut site, digest)) = input.current(snapshot) else {
                state = "unresolved";
                // Omit raw literal text from unavailable sources.
                missing.push(
                    if input.selector.is_empty() || input.selector.starts_with('@') {
                        input.path.clone()
                    } else {
                        format!("{}:{}", input.path, input.selector)
                    },
                );
                continue;
            };
            let changed = digest != input.digest;
            if changed && state != "unresolved" {
                state = "changed";
            }
            site.role = if let Some(part) = input.handoff_role() {
                format!("{}_{part}", if changed { "changed" } else { "rechecked" })
            } else {
                match (changed, input.check) {
                    (true, true) => "changed_check",
                    (true, false) => "changed_input",
                    (false, true) => "rechecked_check",
                    (false, false) => "rechecked_input",
                }
                .into()
            };
            evidence.push(site);
        }
        // This ID identifies the observation, not the current state.
        let observation;
        let original = if self.historical {
            observation = Self {
                historical: false,
                ..self.clone()
            };
            &observation
        } else {
            self
        };
        let bytes = serde_json::to_vec(original).expect("serializable receipt");
        Recheck {
            id: blake3::hash(&bytes).to_hex()[..16].to_owned(),
            record_id: self.record_id.clone(),
            snapshot: self.snapshot.clone(),
            standing: "reported".into(),
            result: if self.passed { "passed" } else { "failed" }.into(),
            observation: self.observation.clone(),
            state: state.into(),
            evidence,
            missing,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    entries: Vec<Receipt>,
    pub unavailable: bool,
}

impl History {
    pub(super) fn failed(&self) -> bool {
        self.entries.last().is_some_and(|entry| !entry.passed)
    }

    pub(super) fn inputs(&self) -> Option<&[Anchor]> {
        self.entries.last().map(|r| r.inputs.as_slice())
    }

    pub(super) fn count(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn latest(&self, snapshot: &Snapshot) -> Option<Recheck> {
        self.entries.last().map(|r| r.evaluate(snapshot))
    }

    pub(crate) fn reports(&self, snapshot: &Snapshot) -> Vec<Recheck> {
        self.entries.iter().map(|r| r.evaluate(snapshot)).collect()
    }

    pub(super) fn digest(&self, slot: usize) -> Option<&str> {
        self.entries
            .last()?
            .inputs
            .get(slot)
            .map(|a| a.digest.as_str())
    }

    pub(super) fn recorded(&self) -> bool {
        !self.entries.is_empty()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Log {
    version: u8,
    entries: Vec<Receipt>,
    checksum: String,
}

fn checksum(entries: &[Receipt]) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(entries)?)
        .to_hex()
        .to_string())
}

fn decision<'a>(r: &'a Record, checked: &'a [Anchor]) -> impl Ord + 'a {
    let option = r.alternative_index().map(|i| {
        let a = &r.anchors[i];
        (&a.path, &a.selector)
    });
    // With no binding, require an exact alternative label. Do not grade a
    // check, outcome or observation by reading its prose.
    let label = r.alternative.as_deref().filter(|_| option.is_none());
    let inputs = checked
        .iter()
        .take(r.anchors.len())
        .enumerate()
        .filter(|(i, a)| !a.check && r.declaration.as_ref().is_none_or(|d| d.inputs.contains(i)))
        .map(|(_, a)| (&a.path, &a.selector, &a.digest))
        .collect::<Vec<_>>();
    let watch = r.declaration.as_ref().and_then(|d| d.handoff_at.as_ref());
    (r.intent_id(), option, label, watch, inputs)
}

/// Additional non-test evidence may extend a check. If both accounts
/// name the same source at different revisions they are not peers.
fn compatible(a: &[Anchor], b: &[Anchor]) -> bool {
    !a.iter().filter(|x| !x.check).any(|x| {
        b.iter().any(|y| {
            !y.check
                && x.path == y.path
                && x.selector == y.selector
                && x.follow == y.follow
                && x.handoff == y.handoff
                && x.digest != y.digest
        })
    })
}

/// A new sibling may pass its own test without answering an earlier
/// failure. Only a repeat on that failing record can close its reminder.
pub(super) fn outstanding(older: &Record, new: &Record) -> bool {
    older.history.entries.last().is_some_and(|receipt| {
        let current = new.history.inputs().unwrap_or(&new.anchors);
        !receipt.passed
            && compatible(&receipt.inputs, current)
            && decision(older, &receipt.inputs) == decision(new, current)
    })
}

/// A failed check of the same design limits earlier passes, even when
/// the checks cite different tests. Compare the inputs as actually
/// checked. A shared word, source name or test alone cannot join reports.
/// Walk newest first so a real subsequent recheck gets its own standing.
fn scope_passes(entries: &mut [Receipt], records: &[Record]) {
    let mut failures = BTreeMap::<_, Vec<(&str, &[Anchor])>>::new();
    let mut latest = BTreeSet::new();
    for entry in entries.iter_mut().rev() {
        let Some(r) = records.iter().find(|r| entry.belongs_to(r)) else {
            continue;
        };
        if !entry.covers(r) {
            continue;
        }
        let newest = latest.insert(&r.id);
        let key = decision(r, &entry.inputs);
        if entry.passed {
            if newest {
                entry.historical |= failures.get(&key).is_some_and(|later| {
                    later
                        .iter()
                        .any(|(id, inputs)| *id != r.id && compatible(inputs, &entry.inputs))
                });
            }
        } else {
            // A later success on a different revision cannot erase a
            // failure when reconstructing an older log after rollback.
            failures
                .entry(key)
                .or_default()
                .push((&r.id, &entry.inputs));
        }
    }
}

fn load(project: &Project, records: &[Record]) -> Result<Vec<Receipt>> {
    let path = project.dir.join(NAME);
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
        Ok(m) => ensure!(
            m.is_file() && !workspace::link(&m),
            "unsafe recheck history"
        ),
    }
    let bytes = workspace::read_bounded(&path, MAX_BYTES)?;
    let mut log: Log =
        serde_json::from_slice(&bytes).context("invalid recheck history, original preserved")?;
    ensure!(
        log.version == 1
            && log.entries.len() <= MAX_RESULTS
            && log.checksum == checksum(&log.entries)?
            && log.entries.iter().all(|r| (!r.historical || r.passed)
                && valid(&r.observation, 320)
                && r.inputs.len() <= 2 * MAX_EVIDENCE
                && r.inputs
                    .iter()
                    .all(|a| valid(&a.path, 420)
                        && (a.selector.is_empty() || valid(&a.selector, 160)))),
        "invalid or newer recheck history, original preserved"
    );
    scope_passes(&mut log.entries, records);
    Ok(log.entries)
}

fn save(project: &Project, entries: Vec<Receipt>) -> Result<()> {
    let checksum = checksum(&entries)?;
    let bytes = serde_json::to_vec(&Log {
        version: 1,
        entries,
        checksum,
    })?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "recheck history would exceed limit"
    );
    atomic(&project.dir, NAME, &bytes)
}

/// A damaged log cannot retire a reminder or destroy the original reports.
pub(super) fn attach(project: &Project, records: &mut [Record]) {
    if records.is_empty() {
        return;
    }
    let Ok(entries) = load(project, records) else {
        for record in records {
            record.history.unavailable = true;
        }
        return;
    };
    for entry in entries {
        if let Some(r) = records.iter_mut().find(|r| entry.belongs_to(r)) {
            if entry.covers(r) && !r.history.unavailable {
                r.history.entries.push(entry)
            } else {
                r.history = History {
                    unavailable: true,
                    ..Default::default()
                };
            }
        }
    }
}

pub(crate) fn note_limits(records: &[Record], coverage: &mut Coverage) {
    if records.iter().any(|r| r.history.unavailable) {
        coverage.note("recheck history unavailable");
    }
}

/// Called under the notebook's writer lock. Remove results first, so a
/// failed second write can at worst restore a reminder, never hide one.
pub(super) fn forget(project: &Project, id: &str, records: &[Record]) -> Result<()> {
    let mut entries = load(project, records)?;
    let before = entries.len();
    entries.retain(|r| r.record_id != id);
    if entries.len() != before {
        save(project, entries)?;
    }
    Ok(())
}

pub(crate) struct Request<'a> {
    pub record_id: &'a str,
    pub expected: &'a str,
    pub passed: bool,
    pub observation: &'a str,
    pub sources: &'a [String],
    pub tests: &'a [String],
    pub replace_support: bool,
}

pub(crate) fn record(
    project: &Project,
    root: &Path,
    snapshot: &Snapshot,
    request: Request<'_>,
) -> Result<Recheck> {
    ensure!(
        snapshot.id == request.expected,
        "snapshot changed. Rerun the check on the current inputs"
    );
    ensure!(
        valid(request.observation, 320),
        "provide a short single-line observation"
    );
    crate::text::classify(request.observation).map_err(anyhow::Error::msg)?;
    ensure!(
        request.sources.len() + request.tests.len() <= MAX_EVIDENCE,
        "provide up to eight additional references"
    );
    let _guard = project.writer()?;
    super::permission::require(project)?;
    let records = storage::originals(project)?;
    let note = records
        .iter()
        .find(|r| r.id == request.record_id)
        .context("provide one exact record ID from weave memories, not a finding or group ID")?;
    super::permission::retain(project, note)?;
    let mut entries = load(project, &records)?;
    let previous = entries.iter().rev().find(|r| r.belongs_to(note));
    ensure!(
        previous.is_none_or(|r| r.covers(note)),
        "invalid recheck binding, original preserved"
    );
    let mut inputs = note.anchors.clone();
    let base = inputs.len();
    if let Some(prior) = previous.filter(|_| !request.replace_support) {
        inputs.extend_from_slice(&prior.inputs[base..]);
    }
    for (check, items) in [(false, request.sources), (true, request.tests)] {
        for location in items {
            let (file, selector) = location.split_once([':', '#']).unwrap_or((location, ""));
            let path = file.replace('\\', "/");
            ensure!(
                valid(&path, 420) && (selector.is_empty() || valid(selector, 160)),
                "invalid recheck reference"
            );
            if !inputs
                .iter()
                .any(|a| a.check == check && a.path == path && a.selector == selector)
            {
                inputs.push(Anchor {
                    follow: None,
                    handoff: None,
                    path,
                    selector: selector.into(),
                    check,
                    digest: String::new(),
                });
            }
        }
    }
    inputs[base..]
        .sort_by(|a, b| (a.check, &a.path, &a.selector).cmp(&(b.check, &b.path, &b.selector)));
    ensure!(
        inputs.len() - base <= MAX_EVIDENCE,
        "up to eight extra references including previous ones. Review them before using --replace-support"
    );
    ensure!(
        inputs.iter().any(|a| a.check),
        "cite a test or workload with --test path:symbol"
    );
    for (index, a) in inputs.iter_mut().enumerate() {
        let (_, digest) = a.current(snapshot).context(if index < base {
            "original input missing, excluded or ambiguous. Resolve the original references first"
        } else {
            "additional input missing, excluded or ambiguous. Review weave memories before using --replace-support"
        })?;
        a.digest = digest;
    }
    super::permission::screen(&serde_json::to_value(&inputs)?)?;
    let mut entry = Receipt {
        attempt: previous.map_or(0, |r| r.attempt),
        record_id: note.id.clone(),
        recorded_snapshot: note.snapshot.clone(),
        snapshot: snapshot.id.clone(),
        passed: request.passed,
        observation: request.observation.into(),
        inputs,
        historical: false,
    };
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, snapshot),
        "sources changed during recheck. Rerun the check on the current inputs"
    );
    // Consecutive retries are idempotent. Repeating a failure after a
    // peer passed has a new consequence even with identical wording.
    if previous == Some(&entry)
        && (entry.passed
            || !entries
                .iter()
                .rev()
                .take_while(|prior| !prior.belongs_to(note))
                .any(|prior| {
                    prior.passed
                        && records
                            .iter()
                            .find(|r| prior.belongs_to(r))
                            .is_some_and(|r| {
                                prior.covers(r)
                                    && decision(r, &prior.inputs) == decision(note, &entry.inputs)
                                    && compatible(&prior.inputs, &entry.inputs)
                            })
                }))
    {
        return Ok(entry.evaluate(snapshot));
    }
    ensure!(
        entries.len() < MAX_RESULTS,
        "recheck history limit reached, original preserved"
    );
    entry.attempt = entry
        .attempt
        .checked_add(1)
        .context("invalid recheck attempt")?;
    let result = entry.evaluate(snapshot);
    entries.push(entry);
    scope_passes(&mut entries, &records);
    save(project, entries)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_new_input_after_snapshot_validation_prevents_a_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("work.txt"), "item\n").unwrap();
        fs::write(root.join("proof.txt"), "empty case\n").unwrap();
        let project = Project::setup(root).unwrap();
        let snapshot = workspace::analyze(root, workspace::DEFAULT_FILES, project.load().unwrap());
        let note = crate::records::capture(
            &snapshot,
            "work",
            "scope",
            "an empty item",
            &["work.txt:1".into()],
            &["proof.txt:1".into()],
        )
        .unwrap();
        let id = note.id.clone();
        storage::change(&project, Some(note), None).unwrap();
        let old = fs::read(project.dir.join("records.v1.json")).unwrap();
        fs::write(root.join("late.txt"), "another input\n").unwrap();
        let request = Request {
            record_id: &id,
            expected: &snapshot.id,
            passed: true,
            observation: "empty item matched",
            sources: &[],
            tests: &[],
            replace_support: false,
        };
        let err = record(&project, root, &snapshot, request).unwrap_err();
        assert!(
            err.to_string().contains("sources changed during recheck"),
            "{err}"
        );
        assert!(!project.dir.join(NAME).exists());
        assert_eq!(old, fs::read(project.dir.join("records.v1.json")).unwrap());
    }
}
