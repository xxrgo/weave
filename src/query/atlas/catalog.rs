//! Pure projection of supplied ownership selectors onto admitted files only.
//! All inputs are data. A declared boundary never supplies a call edge.
use crate::{
    model::{AreaLabel, AreaRule},
    snapshot::Snapshot,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Component {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default)]
    pub owns: Vec<String>,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbids: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasons: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub entity: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<crate::model::Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<crate::model::RuleBound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Catalog {
    pub components: Vec<Component>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overview_only: bool,
    #[serde(skip)]
    pub transient: bool,
    /// Count discarded external selectors without retaining their names.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_bindings: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<crate::model::Contract>,
    #[serde(skip)]
    pub captured: BTreeMap<String, String>,
    #[serde(skip)]
    pub patterns: Option<super::ownership::Patterns>,
    #[serde(skip)]
    pub legacy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Rule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariants: Vec<Rule>,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
impl Catalog {
    pub fn rules(&self) -> impl Iterator<Item = &Rule> {
        self.constraints.iter().chain(&self.invariants)
    }
    pub fn revision(&self) -> Option<String> {
        if let Some(old) = &self.legacy_revision {
            return Some(old.clone());
        }
        (!self.components.is_empty() || !self.contracts.is_empty()).then(|| {
            blake3::hash(
                &serde_json::to_vec(&(self, &self.captured)).expect("declarations are values"),
            )
            .to_hex()[..20]
                .into()
        })
    }
    pub fn note_limits(&self, coverage: &mut crate::model::Coverage) {
        if self.overview_only {
            coverage.note("architecture overview only, supply the full export to check bindings");
        }
        if self.legacy_revision.is_some() {
            coverage
                .note("earlier architecture format, review a fresh export before relying on rules");
        }
    }
}

/// Exact paths refine recursive folders. A child folder refines its parent.
/// Identical selectors for two components are rejected at the input boundary.
pub(crate) struct Layout {
    pub labels: BTreeMap<String, AreaLabel>,
    pub owners: Vec<String>,
    pub unmatched: usize,
    pub unbound_scopes: usize,
    pub ambiguous: usize,
}

fn inferred(path: &str) -> String {
    // Use the containing directory as a navigation group. Flat source
    // roots still need an independent entry for each file.
    match path.rsplit_once('/') {
        Some((folder, _)) if !matches!(folder, "src" | "lib" | "app") => format!("{folder}/"),
        _ => format!("./{path}"),
    }
}

impl Layout {
    pub fn new(snapshot: &Snapshot, catalog: &Catalog) -> Self {
        let mut labels = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut trees = BTreeMap::new();
        for part in &catalog.components {
            labels.insert(
                part.id.clone(),
                AreaLabel {
                    id: part.id.clone(),
                    basis: "reported".into(),
                    purpose: Some(part.statement.clone()),
                    forbids: part.forbids.clone(),
                    reasons: part.reasons.clone(),
                    parent: part.parent.clone(),
                    inherited: BTreeMap::new(),
                    rules: vec![],
                },
            );
            for path in &part.owns {
                if path
                    .strip_suffix("/**")
                    .unwrap_or(path)
                    .contains(['*', '?'])
                {
                    continue;
                }
                if let Some(dir) = path.strip_suffix("/**") {
                    trees.insert(dir, (&part.id, path));
                } else {
                    paths.insert(path.as_str(), (&part.id, path));
                }
            }
        }
        super::ownership::inherit(&mut labels);
        let mut unbound_scopes = 0;
        for rule in catalog.rules() {
            for scope in &rule.scope {
                if let Some(label) = labels.get_mut(scope) {
                    label.rules.push(AreaRule {
                        entity: rule.entity.clone(),
                        statement: rule.statement.clone(),
                        when: rule.when.clone(),
                        bounds: rule.bounds.clone(),
                        description: rule.description.clone(),
                    });
                } else {
                    unbound_scopes += 1;
                }
            }
        }
        let mut matched = BTreeSet::new();
        let mut ambiguous = 0;
        let mut owners = Vec::with_capacity(snapshot.files.len());
        for doc in &snapshot.files {
            let mut found = paths.get(doc.path.as_str());
            if let Some((_, path)) = found {
                matched.insert(path.as_str());
            }
            let mut current = doc.path.as_str();
            while let Some((parent, _)) = current.rsplit_once('/') {
                if let Some(pair) = trees.get(parent) {
                    matched.insert(pair.1.as_str());
                    found.get_or_insert(pair);
                }
                current = parent;
            }
            let priority = found.map_or((0, 0), |(_, selector)| {
                selector
                    .strip_suffix("/**")
                    .map_or((usize::MAX, 3), |s| (s.split('/').count(), 0))
            });
            let id = found.map(|(id, _)| id.as_str());
            let (winner, conflict) = catalog.patterns.as_ref().map_or((id, false), |p| {
                p.best(&doc.path, id, priority, &mut matched)
            });
            ambiguous += usize::from(conflict);
            if let Some(id) = winner {
                owners.push(id.into());
            } else {
                let id = inferred(&doc.path);
                labels.entry(id.clone()).or_insert_with(|| AreaLabel {
                    id: id.clone(),
                    basis: "path".into(),
                    purpose: None,
                    forbids: vec![],
                    reasons: BTreeMap::new(),
                    parent: None,
                    inherited: BTreeMap::new(),
                    rules: vec![],
                });
                owners.push(id);
            }
        }
        let unmatched =
            paths.len() + trees.len() + catalog.patterns.as_ref().map_or(0, |p| p.len())
                - matched.len();
        Self {
            ambiguous,
            labels,
            owners,
            unmatched,
            unbound_scopes,
        }
    }
    pub fn at(&self, index: usize) -> &AreaLabel {
        &self.labels[&self.owners[index]]
    }
    pub fn restricts(&self, source: &AreaLabel, dest: &AreaLabel) -> bool {
        let mut node = Some(dest);
        while let Some(label) = node {
            if source.forbids.contains(&label.id) {
                return true;
            }
            node = label.parent.as_ref().and_then(|id| self.labels.get(id));
        }
        false
    }
}
