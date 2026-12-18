//! A question is useful only if the answer could rule out a concrete change.
//! These rules identify source boundaries. They do not estimate runtime costs.
use super::{Edge, Finding, Graph, Site, Task, compact};
use crate::model::{Observation, Report};

fn materializes(g: &Graph<'_>, edge: Edge) -> bool {
    let c = g.call(edge);
    match g.family(edge.owner) {
        0 => matches!(
            c.name.as_str(),
            "collect" | "read_to_end" | "read_to_string" | "read_dir" | "to_vec"
        ),
        1 => matches!(
            c.name.as_str(),
            "list"
                | "sorted"
                | "tuple"
                | "read_text"
                | "read_bytes"
                | "listdir"
                | "readlines"
                | "fetchall"
        ),
        _ => {
            matches!(
                c.name.as_str(),
                "readFile" | "readFileSync" | "readdirSync" | "toArray"
            ) || (c.name == "from" && c.receiver.as_deref() == Some("Array"))
        }
    }
}

fn eligible(g: &Graph<'_>, site: Site, task: &Task) -> bool {
    let f = g.function(site);
    if task.lookup
        || task.metric().is_none()
        || g.test_only(site)
        || g.doc(site).entry.syntax.incomplete
        || g.single_target(site, &f.name) != Some(site)
    {
        return false;
    }
    let words = crate::terms::words(&f.name);
    task.exact(&f.name)
        || (!words.is_empty() && words.is_subset(&task.words))
        || super::path_matches(task, &g.doc(site).path)
}

pub(super) fn find(g: &Graph<'_>, site: Site, task: &Task) -> Option<Finding> {
    if !eligible(g, site, task) {
        return None;
    }
    let f = g.function(site);
    let owner = compact(&f.name, 48);
    let mut best = None;
    let mut consider = |score: usize,
                        summary: String,
                        alternative: String,
                        objection: &str,
                        check: String,
                        mut extra: Vec<crate::model::Evidence>| {
        if best.as_ref().is_some_and(|(s, _)| *s >= score) {
            return;
        }
        let mut evidence = vec![g.cite(site, f.start, "target")];
        evidence.append(&mut extra);
        if let Some(test) = g.assertion(site) {
            evidence.push(test)
        }
        let finding = Finding {
            kind: "probe".into(),
            standing: "question".into(),
            summary,
            alternative,
            objection: objection.into(),
            check,
            evidence,
            ..Finding::default()
        }
        .finish();
        best = Some((score, finding));
    };
    for (index, call) in f.calls.iter().take(96).enumerate() {
        if call.deferred {
            continue;
        }
        let edge = Edge { owner: site, index };
        let name = compact(&call.name, 48);
        // A unique project definition need not be in scope. In particular,
        // an unrelated module can define a name used as a built-in here.
        let target = if g.family(site) == 1 {
            super::experiment::bind_call(g, site, &call.name, call.line, None, true)
                .filter(|(bound, _)| *bound == edge)
                .map(|(_, target)| target)
        } else {
            g.single_target(site, &call.name).filter(|&s| {
                s != site && g.plausible_call(edge, s) && !g.doc(s).entry.syntax.incomplete
            })
        };
        let boundary = || g.doc(site).cite(call.line, &call.name, "boundary_call");
        let origin = || target.map(|s| g.cite(s, g.function(s).start, "candidate_definition"));
        let significant = target.is_some() || materializes(g, edge);
        if !significant {
            continue;
        }
        if let Some(line) = call.loop_line
            && !call.guards.iter().any(|&at| at >= line)
        {
            let mut ev = vec![boundary(), g.cite(site, line, "loop")];
            ev.extend(origin());
            consider(
                100,
                format!("Does {owner} need a separate {name} call for each item?"),
                format!(
                    "Compare calls with distinct inputs to {name}. Repeated inputs could permit sharing within this batch."
                ),
                "A loop does not establish call count, cost or purity. Errors and effect order may be observable.",
                format!(
                    "Run {owner} with empty, single and repeated inputs. Count {name} calls and distinct arguments. Reject batching if results or effect order differ."
                ),
                ev,
            );
        }
        if let Some(&line) = f.guards.iter().find(|&&at| {
            at > call.line
                && g.condition(site, at)
                && f.exits.iter().any(|&x| x >= at && x - at <= 4)
        }) {
            let mut ev = vec![boundary(), g.cite(site, line, "later_guard")];
            ev.extend(origin());
            consider(
                95,
                format!("Does {name} need to run before the later exit in {owner}?"),
                format!("Test whether the condition at line {line} can be decided before {name}."),
                "The condition may consume the result. Moving the call could change errors or required effects.",
                format!(
                    "Exercise both outcomes of line {line}. Trace {name} on the early exit and check whether the guard, returned value or effects depend on it."
                ),
                ev,
            );
        }
        let inner = target.and_then(|s| {
            g.function(s)
                .calls
                .iter()
                .enumerate()
                .take(64)
                .map(|(index, _)| Edge { owner: s, index })
                .find(|&e| materializes(g, e))
        });
        if let Some(m) = inner.or_else(|| materializes(g, edge).then_some(edge)) {
            let operation = compact(&g.call(m).name, 48);
            let mut ev = vec![];
            if m != edge {
                ev.push(boundary());
            }
            ev.push(
                g.doc(m.owner)
                    .cite(g.call(m).line, &operation, "materialization"),
            );
            ev.extend(origin());
            consider(
                90,
                format!(
                    "Does {owner} need all the data from {name} before its first useful result?"
                ),
                format!(
                    "Inspect the {operation} call. If the consumer needs only a prefix, try stopping the read at that boundary."
                ),
                "The operation matches by name. Complete ordering, later errors or a second consumer may require all inputs.",
                format!(
                    "Measure items read by {name} versus items consumed in {owner}. Compare first-result latency, late errors and output on a large input before narrowing the read."
                ),
                ev,
            );
        } else if let Some(target) = target {
            let dep = g.function(target);
            if let Some(&line) = dep.loops.first() {
                consider(
                    85,
                    format!("How much data does {name} traverse for one {owner} request?"),
                    format!(
                        "Check whether the caller could restrict the inputs to {name} before the loop."
                    ),
                    "A loop can stop early. Static structure does not establish volume, cost or the required ordering.",
                    format!(
                        "Count visited and retained items in {name} on a small and large request. Reject narrowing if discarded items affect output or errors."
                    ),
                    vec![boundary(), g.cite(target, line, "dependency_loop")],
                );
            } else if let Some(&line) = dep.guards.iter().find(|&&n| g.condition(target, n)) {
                consider(
                    75,
                    format!("Which path through {name} accounts for the cost in {owner}?"),
                    format!(
                        "Separate the two outcomes at line {line} in {name} before changing {owner}."
                    ),
                    "A named dependency is a candidate. The frequent path may be the cheap one.",
                    format!(
                        "Record counts and time in {name} for each guard outcome under the same {owner} workload. Drop this route if the costly outcome is rare and its total share is small."
                    ),
                    vec![boundary(), g.cite(target, line, "dependency_guard")],
                );
            } else if !dep.calls.is_empty() && !super::reuse::common_name(&call.name) {
                consider(
                    60,
                    format!("How much of {owner} would remain if {name} cost nothing?"),
                    format!(
                        "Use the time outside {name} as a measured limit on this optimization before changing its implementation."
                    ),
                    "A static call edge cannot establish dispatch, call frequency or time on the critical path.",
                    format!(
                        "Time one representative {owner} input and the non-overlapping time spent in {name}. If the remainder exceeds the target, investigate the caller or remove the operation."
                    ),
                    vec![
                        boundary(),
                        g.cite(target, dep.start, "candidate_definition"),
                    ],
                );
            }
        }
    }
    best.map(|(_, hit)| hit)
}

/// A request for missing evidence remains separate from the list of findings.
pub fn missing(mut report: Report, task: &Task) -> Report {
    if report.investigation.is_some() {
        return report;
    }
    if let Some(scope) = &task.scope {
        let metric = scope.metric.unwrap_or("outcome");
        let check = match metric {
            "peak_bytes" => {
                "Measure peak live bytes across the whole operation. Attribute allocations that overlap at the peak."
            }
            "throughput" => {
                "Measure completed units across the whole operation. Separate useful work, waiting and backpressure."
            }
            "elapsed_time" => {
                "Measure the whole user operation. Trace the slow case and estimate what remains if each candidate costs nothing."
            }
            _ if report
                .findings
                .first()
                .is_some_and(|h| h.output_use.is_some()) =>
            {
                "Does one reader need the same form on both paths? Try a producer option or an earlier result that supplies it directly."
            }
            _ => {
                "Trace the whole operation on one representative case. Test whether a stage could disappear while preserving its guarantees."
            }
        };
        report.investigation = Some(Observation {
            evidence: vec![],
            metric: metric.into(),
            check: check.into(),
            follow_up: "Confirm the runtime path. Reject low-impact changes and compare against the original outcome.".into(),
        });
        return report;
    }
    if !report.findings.is_empty() || task.lookup {
        return report;
    }
    let Some(metric) = task.metric() else {
        return report;
    };
    let named = task.anchor.is_some()
        || task.raw.contains(['_', '/', '\\', '\x60'])
        || task
            .raw
            .split_whitespace()
            .any(|s| s.chars().skip(1).any(|c| c.is_uppercase() || c == ':'));
    if !named && !task.words.is_empty() {
        return report;
    }
    let measure = match metric {
        "peak_bytes" => {
            "Run one representative in-scope case and locate the allocation responsible for peak live bytes."
        }
        "throughput" => {
            "Count completed units and waiting time over one fixed workload. Identify the stage limiting throughput."
        }
        _ => {
            "Time one representative in-scope case. Locate the largest contributor to elapsed time on its critical path."
        }
    };
    report.next_observation = Some(Observation {
        evidence: vec![],
        metric: metric.into(),
        check: measure.into(),
        follow_up: "Use the observed file or symbol with weave ask --anchor on the original task. If measurement is unavailable, state that uncertainty and continue.".into(),
    });
    report
}
