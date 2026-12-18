//! A system map is intentionally smaller than a full export. It carries
//! ownership, rules and effect restrictions without verifier bindings.
use super::read;
use crate::{
    model::{Contract, DeclaredLink},
    query::atlas::catalog::{Catalog, Component, Rule},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Summary {
    components: Vec<Component>,
    #[serde(default)]
    constraints: Vec<Value>,
    #[serde(default)]
    invariants: Vec<Value>,
    #[serde(default)]
    forbidden_effects: Vec<Effects>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Effects {
    entity: String,
    effects: Vec<String>,
}
pub(in crate::initialization) fn load(value: Value) -> Result<Catalog> {
    let summary: Summary =
        serde_json::from_value(value).map_err(|_| anyhow::anyhow!("invalid system map"))?;
    let mut map = Catalog {
        components: summary.components,
        overview_only: true,
        ..Catalog::default()
    };
    for part in &mut map.components {
        super::retain_selectors(&mut part.owns, &mut map.omitted_bindings)?;
    }
    for (input, list) in [
        (summary.constraints, &mut map.constraints),
        (summary.invariants, &mut map.invariants),
    ] {
        for mut entry in input {
            let id = entry
                .get("entity")
                .and_then(Value::as_str)
                .context("missing rule ID")?;
            let (when, bounds) = read::terms(&entry, id, &Default::default())?;
            let fields = entry
                .as_object_mut()
                .context("expected an architecture rule")?;
            fields.remove("when");
            fields.remove("bounds");
            let mut rule: Rule = serde_json::from_value(entry)
                .map_err(|_| anyhow::anyhow!("invalid scoped rule"))?;
            rule.when = when;
            rule.bounds = bounds;
            list.push(rule);
        }
    }
    for row in summary.forbidden_effects {
        ensure!(!row.effects.is_empty(), "missing restricted effects");
        let scope = row
            .entity
            .split_once('.')
            .and_then(|(_, rest)| rest.split_once("::"))
            .map(|(owner, _)| owner.to_owned())
            .filter(|id| map.components.iter().any(|c| c.id == *id));
        map.contracts.push(Contract {
            id: row.entity,
            kind: "effects".into(),
            scope: scope.into_iter().collect(),
            statement: "Reported effect restrictions".into(),
            relations: row
                .effects
                .into_iter()
                .map(|to| DeclaredLink {
                    kind: "forbids_effect".into(),
                    to,
                })
                .collect(),
            ..Default::default()
        });
    }
    Ok(map)
}
