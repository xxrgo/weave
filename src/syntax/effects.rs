//! Adjacent calls on different parts of one receiver. A later operation
//! also uses the result of a call on the second part. These are candidates
//! for a consistency check, not classifications of the called methods.
use super::Lang;
use crate::facts::{Call, Function, Relation};
use std::collections::BTreeMap;

fn direct(c: &Call) -> bool {
    !c.receiver_changed && !c.deferred && c.region == 0 && c.construction.is_none()
}

fn member<'a>(c: &'a Call, receiver: &str) -> Option<&'a str> {
    let (base, name) = c.receiver.as_deref()?.split_once('.')?;
    (base == receiver
        && !name.is_empty()
        && name.len() <= 72
        && name
            .chars()
            .all(|c| c == '_' || c == '$' || c.is_alphanumeric()))
    .then_some(name)
}

pub(super) fn collect(
    lang: Lang,
    methods: &[(usize, usize)],
    functions: &[Function],
    relations: &mut Vec<Relation>,
    changed: impl Fn(usize, usize, &str) -> bool,
) {
    let mut budget = 128;
    let receiver = if lang.is_js() { "this" } else { "self" };
    for group in methods.chunk_by(|a, b| a.0 == b.0) {
        if !(2..=256).contains(&group.len()) {
            continue;
        }
        let scope = group[0].0;
        let valid = |i: usize| {
            let f = &functions[i];
            f.signature.as_ref().is_some_and(|s| s.instance) && f.calls.len() <= 32 && !f.is_test
        };
        let mut lookups = BTreeMap::<&str, Vec<(usize, usize)>>::new();
        let mut helpers = BTreeMap::new();
        for &(_, i) in group {
            if !valid(i) {
                continue;
            }
            let f = &functions[i];
            if let [c] = f.calls.as_slice()
                && direct(c)
                && c.standalone
                && member(c, receiver).is_some()
            {
                helpers.insert(f.name.as_str(), i);
            }
            for (j, c) in f.calls.iter().enumerate() {
                if direct(c)
                    && (c.assigned || c.returned)
                    && let Some(field) = member(c, receiver)
                {
                    lookups.entry(field).or_default().push((i, j));
                }
            }
        }
        if lookups.is_empty() {
            continue;
        }
        for &(_, i) in group {
            if !valid(i) {
                continue;
            }
            let f = &functions[i];
            for (j, pair) in f.calls.windows(2).enumerate() {
                let (a, b) = (&pair[0], &pair[1]);
                if !a.standalone || !b.standalone || !direct(a) || !direct(b) {
                    continue;
                }
                let Some(from) = member(a, receiver) else {
                    continue;
                };
                let (k, n) = if b.receiver.as_deref() == Some(receiver) {
                    let Some(&k) = helpers.get(b.name.as_str()) else {
                        continue;
                    };
                    (k, 0)
                } else {
                    (i, j + 1)
                };
                let after = &functions[k].calls[n];
                let Some(to) = member(after, receiver) else {
                    continue;
                };
                if from == to || changed(scope, i, from) || changed(scope, k, to) {
                    continue;
                }
                let Some(peers) = lookups.get(to) else {
                    continue;
                };
                for &(reader, idx) in peers {
                    if budget == 0 {
                        return;
                    }
                    budget -= 1;
                    if reader == i
                        || reader == k
                        || changed(scope, reader, to)
                        || functions[reader].calls[idx].name == after.name
                    {
                        continue;
                    }
                    relations.push(Relation::Effects {
                        first: (i, j),
                        second: (k, n),
                        reader: (reader, idx),
                    });
                    break;
                }
            }
        }
    }
}
