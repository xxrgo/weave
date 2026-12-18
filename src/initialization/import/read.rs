//! Adapt typed configuration gates and numeric limits. An unknown
//! condition cannot be silently interpreted as an unconditional rule.
use super::Key;
use crate::model::{Condition, RuleBound};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Gate {
    config: Key,
    any_of: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bound {
    owner: Option<Key>,
    measure: Key,
    unit: Option<String>,
    op: String,
    limit: serde_json::Number,
}

pub(super) fn terms(
    body: &Value,
    id: &str,
    units: &std::collections::BTreeMap<String, String>,
) -> Result<(Vec<Condition>, Vec<RuleBound>)> {
    let mut when = vec![];
    if let Some(raw) = body.get("when") {
        let gates: Vec<Gate> =
            serde_json::from_value(raw.clone()).context("unsupported configuration gate")?;
        for gate in gates {
            ensure!(
                gate.config.kind == "config" && !gate.any_of.is_empty(),
                "missing configuration or allowed values"
            );
            when.push(Condition {
                config: gate.config.name(),
                any_of: gate.any_of,
            });
        }
    }
    let mut bounds = vec![];
    if let Some(raw) = body.get("bounds") {
        let values: Vec<Bound> =
            serde_json::from_value(raw.clone()).context("unsupported resource bound")?;
        for v in values {
            ensure!(
                v.measure.kind == "measure" && v.owner.is_none_or(|k| k.name() == id),
                "resource bound owner or measure mismatch"
            );
            let measure = v.measure.name();
            let declared = units.get(&measure);
            ensure!(
                v.unit.as_ref().zip(declared).is_none_or(|(a, b)| a == b),
                "conflicting measure units"
            );
            let unit = v
                .unit
                .or_else(|| declared.cloned())
                .context("missing measure unit")?;
            bounds.push(RuleBound {
                measure,
                op: v.op,
                limit: v.limit,
                unit,
            });
        }
    }
    Ok((when, bounds))
}
pub(super) fn parent(raw: Option<&Value>) -> Result<Option<String>> {
    let Some(raw) = raw else { return Ok(None) };
    let p: Key = serde_json::from_value(raw.clone()).context("invalid component parent")?;
    ensure!(p.kind == "component", "parent must be a component");
    Ok(Some(p.id))
}
pub(super) fn clauses<T: serde::de::DeserializeOwned + Default>(
    body: &Value,
    field: &str,
) -> Result<T> {
    match body.get(field) {
        None => Ok(T::default()),
        Some(raw) => serde_json::from_value(raw.clone()).context("unsupported contract clause"),
    }
}
pub(super) fn names(values: &Value, field: &str) -> Result<Vec<String>> {
    let mut names = Vec::new();
    if let Some(items) = values.get(field) {
        for v in items.as_array().context("expected component edges")? {
            let target: Key = serde_json::from_value(v.get("target").unwrap_or(v).clone())
                .context("missing component dependency")?;
            ensure!(target.kind == "component", "invalid component dependency");
            names.push(target.id);
        }
    }
    Ok(names)
}
