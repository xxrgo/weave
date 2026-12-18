//! Optional projection of caller-provided 'ael inspect --all --json' values.
//! No executable, daemon, repository probes, snippets or inference.
use crate::{
    model::{Contract, DeclaredLink},
    query::atlas::catalog::{Catalog, Component},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
pub(super) mod compact;
mod read;

#[derive(Deserialize)]
struct Export {
    query: String,
    matches: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    entity: Entity,
    #[serde(default)]
    outgoing: Vec<Relation>,
    #[serde(default)]
    impl_binding: Bindings,
}
#[derive(Deserialize)]
struct Entity {
    key: Key,
    statement: String,
    rationale: Option<String>,
    description: Option<String>,
    #[serde(default)]
    body: Value,
}
#[derive(Deserialize)]
struct Relation {
    rel: String,
    dst: Key,
}
#[derive(Deserialize)]
struct Key {
    kind: String,
    id: String,
}
impl Key {
    fn name(&self) -> String {
        format!("{}.{}", self.kind, self.id)
    }
}
#[derive(Default, Deserialize)]
struct Bindings {
    #[serde(default)]
    owns: Vec<String>,
    #[serde(default)]
    code: Vec<Reference>,
    #[serde(default)]
    verified_by: Vec<Reference>,
    #[serde(default)]
    unverified: Vec<Gap>,
}
#[derive(Deserialize)]
struct Gap {
    reason: String,
}
#[derive(Deserialize)]
struct Reference {
    kind: String,
    file: Option<String>,
    name: Option<String>,
    path: Option<String>,
    purpose: Option<String>,
}
impl Reference {
    fn selector(&self) -> Option<String> {
        match self.kind.as_str() {
            "file" => self.path.as_deref().map(|p| p.replace('\\', "/")),
            "symbol" => Some(format!(
                "{}#{}",
                self.file.as_deref()?.replace('\\', "/"),
                self.name.as_deref()?
            )),
            _ => None,
        }
    }
}

fn retain_selectors(owns: &mut Vec<String>, omitted: &mut usize) -> Result<()> {
    for path in &mut *owns {
        *path = path.replace('\\', "/");
        ensure!(
            !path.contains(':') && path.split('/').all(|s| !matches!(s, "" | "." | "..")),
            "invalid ownership path"
        );
    }
    let count = owns.len();
    owns.retain(|p| super::catalog::selector(p));
    *omitted += count - owns.len();
    Ok(())
}

fn add_bindings(data: &mut Catalog, contract: &mut Contract, binding: Bindings) {
    for (refs, targets, dropped) in [
        (binding.code, &mut contract.at, &mut contract.omitted_code),
        (
            binding.verified_by,
            &mut contract.tests,
            &mut contract.omitted_tests,
        ),
    ] {
        for r in refs {
            if let Some(key) = r.selector().filter(|v| super::catalog::reference(v)) {
                if let Some(note) = r.purpose {
                    contract.purposes.insert(key.clone(), note);
                }
                targets.push(key);
            } else {
                *dropped += 1;
                data.omitted_bindings += 1;
            }
        }
    }
    contract
        .gaps
        .extend(binding.unverified.into_iter().map(|g| g.reason));
    if contract.omitted_code + contract.omitted_tests > 0 {
        contract
            .gaps
            .push("Unsupported or excluded external binding".into());
    }
}

pub(super) fn declarations(value: Value) -> Result<Catalog> {
    let export: Export = serde_json::from_value(value)
        .map_err(|_| anyhow::anyhow!("expected a full entity export with source bindings"))?;
    ensure!(
        export.query.is_empty() && !export.matches.is_empty(),
        "supply the full entity export"
    );
    let mut data = Catalog::default();
    let mut units = BTreeMap::new();
    for item in &export.matches {
        if item.entity.key.kind == "measure"
            && let Some(unit) = item.entity.body["Measure"]["unit"].as_str()
        {
            units.insert(item.entity.key.name(), unit.to_owned());
        }
    }
    for item in export.matches {
        let e = item.entity;
        let mut binding = item.impl_binding;
        let body = match e.body.as_object() {
            Some(values) if values.len() == 1 => values.values().next().unwrap(),
            Some(values) if values.is_empty() => &Value::Null,
            None if e.body.is_null() => &Value::Null,
            _ => anyhow::bail!("ambiguous entity body"),
        };
        let id = e.key.name();
        let (when, bounds) = read::terms(body, &id, &units)?;
        let mut d = Contract {
            id,
            kind: e.key.kind.clone(),
            statement: e.statement,
            because: e.rationale,
            description: e.description,
            when,
            bounds,
            pre: read::clauses(body, "pre")?,
            post: read::clauses(body, "post")?,
            errors: read::clauses(body, "errors")?,
            ..Default::default()
        };
        if e.key.kind == "component" {
            let mut parent = read::parent(body.get("parent"))?;
            let mut reasons = BTreeMap::new();
            let mut uses = read::names(body, "uses")?;
            let mut forbids = read::names(body, "forbids")?;
            for ban in body["forbids"].as_array().into_iter().flatten() {
                if let Some(why) = ban["reason"].as_str() {
                    let id = ban["target"]["id"]
                        .as_str()
                        .context("invalid restriction target")?;
                    reasons.insert(id.to_owned(), why.to_owned());
                }
            }
            for edge in &item.outgoing {
                if edge.dst.kind != "component" {
                    continue;
                }
                match edge.rel.as_str() {
                    "forbids" => forbids.push(edge.dst.id.clone()),
                    "uses" => uses.push(edge.dst.id.clone()),
                    "parent" => {
                        ensure!(
                            parent.as_ref().is_none_or(|id| id == &edge.dst.id),
                            "conflicting component parents"
                        );
                        parent = Some(edge.dst.id.clone());
                    }
                    _ => {}
                }
            }
            let mut owns = std::mem::take(&mut binding.owns);
            retain_selectors(&mut owns, &mut data.omitted_bindings)?;
            d.scope.push(e.key.id.clone());
            data.components.push(Component {
                id: e.key.id,
                statement: d.statement.clone(),
                owns,
                parent,
                uses,
                forbids,
                reasons,
            });
            if binding.code.is_empty()
                && binding.verified_by.is_empty()
                && binding.unverified.is_empty()
                && d.when.is_empty()
            {
                continue;
            }
        }
        add_bindings(&mut data, &mut d, binding);
        for link in item.outgoing {
            if link.dst.kind == "component"
                && matches!(link.rel.as_str(), "component" | "governs" | "scope")
            {
                d.scope.push(link.dst.id.clone());
            }
            d.relations.push(DeclaredLink {
                kind: link.rel,
                to: link.dst.name(),
            });
        }
        if let Some(entries) = e.body["Decision"]["rejected_alternatives"].as_object() {
            for (label, reason) in entries {
                if let Some(reason) = reason.as_str() {
                    d.alternatives.push(format!("{label} — {reason}"));
                }
            }
        }
        for effect in e.body["Operation"]["effects"]["forbids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            d.relations.push(DeclaredLink {
                kind: "forbids_effect".into(),
                to: effect.into(),
            });
        }
        data.contracts.push(d);
    }
    // Preserve component-level rule lookup even when the richer input is supplied.
    // References to operations remain typed links, never wider folder constraints.
    for d in &data.contracts {
        if matches!(d.kind.as_str(), "constraint" | "invariant") && !d.scope.is_empty() {
            let rule = crate::query::atlas::catalog::Rule {
                entity: d.id.clone(),
                statement: d.statement.clone(),
                category: None,
                when: d.when.clone(),
                bounds: d.bounds.clone(),
                description: d.description.clone(),
                scope: d.scope.clone(),
            };
            if d.kind == "constraint" {
                data.constraints.push(rule);
            } else {
                data.invariants.push(rule);
            }
        }
    }
    Ok(data)
}
