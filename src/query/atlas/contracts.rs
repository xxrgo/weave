//! Live anchors for a supplied map. A test mention says nothing about its outcome.
use super::catalog::{Catalog, Layout};
use crate::{
    model::{BoundContract, Contract},
    records::areas::fingerprint,
    snapshot::Snapshot,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn path(reference: &str) -> &str {
    reference.split(['#', ':']).next().unwrap_or_default()
}
pub(crate) fn capture(s: &Snapshot, data: &Catalog) -> BTreeMap<String, String> {
    let refs = data
        .contracts
        .iter()
        .flat_map(|d| d.at.iter().chain(&d.tests))
        .collect::<BTreeSet<_>>();
    refs.into_iter()
        .map(|key| (key.clone(), fingerprint(s, key).unwrap_or_default()))
        .collect()
}
pub(super) fn resolve(
    s: &Snapshot,
    data: &Catalog,
    d: &Contract,
    memo: &mut BTreeMap<String, String>,
) -> BoundContract {
    let mut view = BoundContract {
        declaration: d.clone(),
        missing: 0,
        changed: 0,
        changed_refs: vec![],
    };
    let mut visit = |key: &String| {
        let digest = memo
            .entry(key.clone())
            .or_insert_with(|| fingerprint(s, key).unwrap_or_default());
        if digest.is_empty() {
            view.missing += 1;
            return false;
        }
        if data.captured.get(key).is_some_and(|old| old != digest) {
            view.changed += 1;
            view.changed_refs.push(key.clone());
        }
        true
    };
    view.declaration.at.retain(&mut visit);
    view.declaration.tests.retain(visit);
    let d = &mut view.declaration;
    d.purposes
        .retain(|k, _| d.at.contains(k) || d.tests.contains(k));
    view
}
/// These are occurrence counts, so a test used by several entities
/// contributes one binding per entity. Distinct targets are counted apart.
#[derive(Clone, Copy, Default, serde::Serialize)]
pub(crate) struct BindingCounts {
    pub total: usize,
    pub resolved: usize,
    pub missing: usize,
    pub file_unavailable: usize,
    pub selector_unresolved: usize,
    pub omitted: usize,
    pub changed: usize,
}
impl BindingCounts {
    fn record(
        &mut self,
        s: &Snapshot,
        all: &[String],
        live: &[String],
        omitted: usize,
        changed: &[String],
    ) {
        self.total += all.len() + omitted;
        self.resolved += live.len();
        self.missing += all.len() - live.len();
        if all.len() != live.len() {
            for key in all.iter().filter(|k| live.binary_search(k).is_err()) {
                if s.files
                    .binary_search_by_key(&path(key), |d| d.path.as_str())
                    .is_ok()
                {
                    self.selector_unresolved += 1;
                } else {
                    self.file_unavailable += 1;
                }
            }
        }
        self.omitted += omitted;
        self.changed += live.iter().filter(|k| changed.contains(k)).count();
    }
}
pub(crate) struct Bindings {
    pub contracts: Vec<BoundContract>,
    pub areas: BTreeMap<String, Vec<usize>>,
    pub unresolved: usize,
    pub changed: usize,
    pub tests: usize,
    pub code_bindings: BindingCounts,
    pub test_bindings: BindingCounts,
}
impl Bindings {
    pub fn new(s: &Snapshot, layout: &Layout, data: &Catalog) -> Self {
        let mut areas: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut current = BTreeMap::new();
        let mut contracts = Vec::new();
        let mut unresolved = 0;
        let mut changed = 0;
        let mut tests = BTreeSet::new();
        let mut code_bindings = BindingCounts::default();
        let mut test_bindings = BindingCounts::default();
        for (index, d) in data.contracts.iter().enumerate() {
            let view = resolve(s, data, d, &mut current);
            code_bindings.record(
                s,
                &d.at,
                &view.declaration.at,
                d.omitted_code,
                &view.changed_refs,
            );
            test_bindings.record(
                s,
                &d.tests,
                &view.declaration.tests,
                d.omitted_tests,
                &view.changed_refs,
            );
            let mut owners = d.scope.iter().cloned().collect::<BTreeSet<_>>();
            for key in view.declaration.at.iter().chain(&view.declaration.tests) {
                let p = path(key);
                if let Ok(file) = s.files.binary_search_by_key(&p, |d| d.path.as_str()) {
                    owners.insert(layout.owners[file].clone());
                }
            }
            for owner in owners {
                areas.entry(owner).or_default().push(index);
            }
            tests.extend(view.declaration.tests.iter().cloned());
            unresolved += view.missing;
            changed += view.changed;
            contracts.push(view);
        }
        Self {
            contracts,
            areas,
            unresolved,
            changed,
            tests: tests.len(),
            code_bindings,
            test_bindings,
        }
    }
}

/// A resolved declaration can have a more specific display name than its
/// stored selector. Never attach a short name if two owners could match.
pub(super) fn same(s: &Snapshot, reference: &str, anchor: &str) -> bool {
    if reference == anchor {
        return true;
    }
    let Some((file, name)) = anchor.split_once('#') else {
        return false;
    };
    let Some((path, selector)) = reference.split_once(['#', ':']) else {
        return false;
    };
    if file != path {
        return false;
    }
    if name == selector {
        return true;
    }
    if !name.ends_with(selector.rsplit("::").next().unwrap_or(selector)) {
        return false;
    }
    let Ok(index) = s.files.binary_search_by_key(&file, |d| d.path.as_str()) else {
        return false;
    };
    let doc = &s.files[index];
    if doc.entry.syntax.incomplete || !matches!(doc.named_item(selector), Ok(None)) {
        return false;
    }
    let mut candidates = doc
        .entry
        .syntax
        .functions
        .iter()
        .filter(|f| f.selected_by(selector));
    candidates.next().is_some_and(|f| f.selected_by(name)) && candidates.next().is_none()
}
pub(crate) fn matches(s: &Snapshot, c: &Contract, anchor: &str) -> bool {
    c.at.iter()
        .chain(&c.tests)
        .any(|item| same(s, item, anchor))
}

/// A range can inherit a question about the unique enclosing operation.
/// Its own evidence, selected bytes and check receipts stay range-scoped.
pub(crate) fn enclosing(s: &Snapshot, key: &str) -> Option<String> {
    let t = crate::terms::Task::structured(
        Some(key),
        crate::terms::Scope {
            paths: vec![],
            metric: None,
        },
    );
    t.location()?;
    let focus = super::focus::resolve(&crate::graph::Graph::new(s), &t, &[])?;
    (focus.site.is_some() && focus.name != key).then_some(focus.name)
}
