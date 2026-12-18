//! A local emptiness check may have a more consequential caller.
//! Trace the repeated collection and the item-derived slot separately.
use super::{Finding, Graph, Site, routes};
use crate::facts::{Collection, Demand, Work};

pub(super) fn outgoing(g: &Graph<'_>, owner: Site) -> Option<Finding> {
    let caller = g.function(owner);
    let Collection::Apply {
        line,
        item,
        source,
        operation,
    } = caller.collection.as_deref()?
    else {
        return None;
    };
    if !routes::eligible(g, owner) {
        return None;
    }
    let inputs = &caller.signature.as_ref()?.parameters;
    if !inputs.contains(source) || inputs.contains(item) || inputs.contains(&operation.name) {
        return None;
    }
    let site = routes::target(g, owner.file, Some(owner), operation).ok()?;
    let helper = g.function(site);
    let Collection::Test {
        line: check,
        key,
        source: inner,
        field,
    } = helper.collection.as_deref()?
    else {
        return None;
    };
    let params = &helper.signature.as_ref()?.parameters;
    if inner == key || !params.contains(key) || !params.contains(inner) {
        return None;
    }
    let mut shared = None;
    let mut selected = None;
    for (slot, arg) in params.iter().zip(&operation.args) {
        if slot == key {
            if arg.split('.').next()? != item {
                return None;
            }
            selected = Some(arg)
        } else {
            if !inputs.contains(arg) || arg == source {
                return None;
            }
            if slot == inner {
                shared = Some(arg)
            }
        }
    }
    let input = shared?;
    let projected = selected?;
    let demand = helper.work.iter().find_map(|w| match w {
        Work::Output {
            demand: Some((line, Demand::Exists)),
            ..
        } => Some(*line),
        _ => None,
    })?;
    let evidence = vec![
        g.cite(owner, caller.start, "target"),
        g.cite(owner, *line, "outer_loop"),
        g.cite(owner, operation.line, "per_item_call"),
        g.cite(site, helper.start, "per_item_definition"),
        g.cite(site, *check, "key_match"),
        g.cite(site, demand, "demand"),
    ];
    Some(super::scan::question(
        "growth",
        format!(
            "{} passes {input} and {projected} to {} in a callback over {source}. The helper filters on {field} before testing for matches.",
            caller.name, helper.name
        ),
        &format!(
            "Compare a short-circuiting test per call with grouping {input} once by {field}. Preserve the other conditions and the direction of the test."
        ),
        "Confirm the bindings and effects. A Set matches NaN to itself while strict equality rejects that match.",
        "Compare results for duplicates, absent keys, NaN and failed predicates. Count comparisons and measure the whole path including setup and memory.",
        evidence,
    ))
}
pub(super) fn find(g: &Graph<'_>, s: Site) -> Option<Finding> {
    match g.function(s).collection.as_deref()? {
        Collection::Apply { .. } => outgoing(g, s),
        Collection::Test { .. } => g.nearby_callers(s).take(32).find_map(|e| {
            let h = outgoing(g, e.owner)?;
            h.evidence
                .iter()
                .any(|v| {
                    v.role == "per_item_definition"
                        && v.path == g.doc(s).path
                        && v.line == g.function(s).start
                        && v.symbol == g.function(s).name
                })
                .then_some(h)
        }),
    }
}
