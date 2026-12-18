//! Two paths may perform a similar operation but owe different results.
//! Only cite local syntax. The receiver and runtime cases need verification.
use super::{Graph, Site, Task, experiment, routes};
use crate::{
    facts::{Call, Decision, Function},
    model::Observation,
};

fn gate<'a>(f: &'a Function, call: &Call) -> Option<&'a Decision> {
    let line = *call.guards.first()?;
    let mut choices = f.decisions.iter().filter(|d| d.line == line);
    let gate = choices.next()?;
    (choices.next().is_none() && line < call.line && call.line <= gate.then_end).then_some(gate)
}

fn comparable(a: &Call, b: &Call) -> bool {
    let [arg] = a.args.as_slice() else {
        return false;
    };
    a.name == b.name
        && a.receiver == b.receiver
        && a.args == b.args
        && a.region != b.region
        && experiment::label(&a.name)
        && [a, b]
            .iter()
            .all(|c| !c.deferred && c.loop_line.is_none() && c.named.is_none())
        && !matches!(
            arg.as_str(),
            "true" | "false" | "True" | "False" | "None" | "null" | "undefined"
        )
        && arg
            .split('.')
            .all(|part| experiment::label(part) && !part.starts_with(|c: char| c.is_numeric()))
}

/// Require an inner choice before the early path's next call, and a
/// separate condition after the other use. Do not infer a common contract
/// from two independent flags or the spelling of an operation alone.
pub(super) fn find(g: &Graph<'_>, site: Site, task: &Task) -> Option<Observation> {
    let f = g.function(site);
    if f.decisions.len() > routes::BREADTH
        || f.calls.len() > routes::BREADTH
        || !routes::declared(g, site)
        || !experiment::label(&f.name)
    {
        return None;
    }
    let (lo, hi) = experiment::selection(g, site, task);
    let cite = |c: &Call, role: &str| g.doc(site).cite(c.line, &c.name, role);
    for (i, a) in f.calls.iter().enumerate() {
        let Some(left) = gate(f, a) else { continue };
        if !f.exits.contains(&left.then_end) || left.then_end != left.end {
            continue;
        }
        let Some(inner) = f.decisions.iter().find(|d| {
            left.line < d.line
                && d.end < left.then_end
                && a.guards.contains(&d.line)
                && d.line < a.line
                && a.line <= d.then_end
        }) else {
            continue;
        };
        let Some(next) = f.calls.iter().find(|c| {
            c.guards == [left.line]
                && c.line > inner.end
                && c.line < left.then_end
                && !c.deferred
                && experiment::label(&c.name)
        }) else {
            continue;
        };
        for b in &f.calls[i + 1..] {
            if b.line <= left.end || !comparable(a, b) {
                continue;
            }
            let Some(right) = gate(f, b) else { continue };
            if right.line <= left.end {
                continue;
            }
            let Some(later) = f
                .decisions
                .iter()
                .find(|d| b.line < d.line && d.end <= right.then_end)
            else {
                continue;
            };
            let evidence = vec![
                g.cite(site, left.line, "first_gate"),
                g.cite(site, inner.line, "nested_gate"),
                cite(a, "first_use"),
                cite(next, "later_call"),
                g.cite(site, right.line, "other_gate"),
                cite(b, "other_use"),
                g.cite(site, later.line, "other_condition"),
            ];
            if !evidence.iter().any(|e| (lo..=hi).contains(&e.line)) {
                continue;
            }
            let check = format!(
                "{} has two paths using {}. Would applying the rule at line {} before {} change a working case?",
                f.name, a.name, later.line, next.name
            );
            let follow_up = format!(
                "Verify both calls. Keep a passing input from the path at line {}. Try both outcomes at line {} and compare exact values, types and effects at {}. Which behavior should stay different?",
                left.line, inner.line, next.name
            );
            if experiment::fits(&check, &follow_up, &evidence, 64) {
                return Some(Observation {
                    metric: task.scope.as_ref()?.metric.unwrap_or("outcome").into(),
                    check,
                    follow_up,
                    evidence,
                });
            }
        }
    }
    None
}
