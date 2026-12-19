//! Link decisions to their actual primary inputs. Sharing a test, file
//! name, or secondary premise does not transfer a goal to a different site.
use super::Record;
use crate::{model::MappedGoal, snapshot::Snapshot};
use std::collections::{BTreeMap, BTreeSet};

/// Match the exact active selectors, including added support on the last
/// receipt. Never use a common file name or the words of a past result.
pub(crate) struct References(BTreeMap<(String, u32, Option<u32>, String), Vec<String>>);

impl References {
    fn key(e: &crate::model::Evidence) -> (String, u32, Option<u32>, String) {
        (e.path.clone(), e.line, e.end_line, e.symbol.clone())
    }
    pub(crate) fn collect(records: &[Record], s: &Snapshot) -> Self {
        let mut index = BTreeMap::<_, Vec<String>>::new();
        let mut ordered = records.iter().rev().collect::<Vec<_>>();
        ordered.sort_by_cached_key(|r| {
            !r.history.failed() || r.history.latest(s).is_none_or(|v| v.state != "current")
        });
        for r in ordered {
            for a in r.history.inputs().unwrap_or(&r.anchors) {
                if let Some((e, _)) = a.current(s) {
                    let ids = index.entry(Self::key(&e)).or_default();
                    if ids.last() != Some(&r.id) {
                        ids.push(r.id.clone());
                    }
                }
            }
        }
        Self(index)
    }
    pub(crate) fn at(&self, e: &crate::model::Evidence) -> &[String] {
        self.0.get(&Self::key(e)).map_or(&[], Vec::as_slice)
    }
}

pub(crate) fn fingerprint(s: &Snapshot, target: &str) -> Option<String> {
    let (path, selector) = target.split_once(['#', ':']).unwrap_or((target, ""));
    super::bind(s, path, selector).map(|(_, digest)| digest)
}

pub(crate) fn reference(s: &Snapshot, target: &str) -> Option<crate::model::Evidence> {
    let (path, selector) = target.split_once(['#', ':']).unwrap_or((target, ""));
    super::bind(s, path, selector).map(|(site, _)| site)
}

pub(crate) fn project(records: &[Record], s: &Snapshot) -> (Vec<MappedGoal>, usize) {
    let active_ids = super::context::active(records)
        .map(|r| &r.id)
        .collect::<BTreeSet<_>>();
    let mut goals = Vec::new();
    let mut unresolved = 0;
    for r in records.iter().rev() {
        let id = r.intent_id().0;
        let active = active_ids.contains(&r.id);
        let resolved = r.resolve(s);
        let state = resolved.standing();
        if state == "unresolved" {
            unresolved += 1;
            continue;
        }
        let data = resolved.foundations(r);
        let mut entries = Vec::new();
        let mut tests = Vec::new();
        for (i, (a, e)) in r.anchors.iter().zip(resolved.visible()).enumerate() {
            let location = if a.selector.is_empty() {
                a.path.clone()
            } else if e.basis == "syntax" && !e.symbol.is_empty() {
                format!("{}#{}", a.path, a.selector)
            } else {
                format!("{}:{}", a.path, e.line)
            };
            if a.check {
                tests.push(location);
            } else if r.declaration.as_ref().is_none_or(|d| d.inputs.contains(&i)) {
                entries.push(location);
            }
        }
        let latest_result = resolved.recheck.as_ref().map(|attempt| {
            tests = attempt
                .evidence
                .iter()
                .filter(|e| e.role.ends_with("_check"))
                .map(|e| format!("{}:{}", e.path, e.line))
                .collect();
            format!("{} ({})", attempt.result, attempt.state)
        });
        let why = data.reasoning;
        goals.push(MappedGoal {
            record_id: r.id.clone(),
            goal: r.goal.clone(),
            intent_id: id,
            active,
            attempts: r.history.count(),
            premise: why.premise.map(|p| p.id.0),
            state: state.into(),
            entries,
            tests,
            must_hold: data.intent.must_hold,
            decision: why.decision,
            reason: why.why.or(why.blocker),
            alternative: r.alternative.clone(),
            caveat: r.caveat.clone(),
            revisit: r.revisit.clone(),
            check: r.check.clone(),
            latest_result,
        });
    }
    (goals, unresolved)
}
