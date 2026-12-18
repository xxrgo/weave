//! Link decisions to their actual primary inputs. Sharing a test, file
//! name, or secondary premise does not transfer a goal to a different site.
use super::Record;
use crate::{model::MappedGoal, snapshot::Snapshot};
use std::collections::BTreeSet;

pub(crate) fn fingerprint(s: &Snapshot, target: &str) -> Option<String> {
    let (path, selector) = target.split_once(['#', ':']).unwrap_or((target, ""));
    super::bind(s, path, selector).map(|(_, digest)| digest)
}

pub(crate) fn project(records: &[Record], s: &Snapshot) -> (Vec<MappedGoal>, usize) {
    let mut seen = BTreeSet::new();
    let mut goals = Vec::new();
    let mut unresolved = 0;
    for r in records.iter().rev() {
        let id = r.intent_id().0;
        let active = seen.insert(id.clone());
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
