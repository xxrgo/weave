//! A later ordering can combine runs that were already ordered or checked.
//! Establish a route and a data projection. Never assume key compatibility.
use super::Finding;
use crate::{
    facts::{Function, Order, Projection},
    snapshot::Document,
};
use std::collections::VecDeque;

type Origin<'a> = (&'a Function, &'a Order, Vec<(&'a Function, u32)>);

fn earlier<'a>(
    doc: &'a Document,
    root: &'a Function,
    projection: &Projection,
) -> Option<Origin<'a>> {
    let expected = root
        .pipeline
        .as_ref()?
        .orders
        .iter()
        .find(|e| e.line == projection.order && e.sequence == projection.output)?
        .key
        .as_ref()?;
    let mut queue = VecDeque::from([(root, Vec::new())]);
    let functions = doc.focused_functions();
    let mut budget = 48;
    while let Some((f, via)) = queue.pop_front() {
        let Some(plan) = f.pipeline.as_ref() else {
            continue;
        };
        for event in &plan.orders {
            let local = via.is_empty();
            if !(local && event.check_only)
                && event.key.as_ref() == Some(expected)
                && event.sequence == projection.input
                && (if local {
                    event.line < projection.read
                } else {
                    projection.shared && event.shared
                })
            {
                return Some((f, event, via));
            }
        }
        if via.len() == 2 || !projection.shared {
            continue;
        }
        for &(line, idx) in &plan.calls {
            let target = functions.get(idx)?;
            if (via.is_empty() && line >= projection.read)
                || std::ptr::eq(target, root)
                || via.iter().any(|(s, _)| std::ptr::eq(*s, target))
            {
                continue;
            }
            if budget == 0 {
                break;
            }
            budget -= 1;
            let mut next = via.clone();
            next.push((f, line));
            queue.push_back((target, next));
        }
    }
    None
}

pub(super) fn find(doc: &Document, f: &Function, scope: Option<(u32, u32)>) -> Option<Finding> {
    let plan = f.pipeline.as_ref()?;
    for p in &plan.projections {
        let Some((source, event, path)) = earlier(doc, f, p) else {
            continue;
        };
        let mut evidence = vec![doc.cite(f.start, &f.name, "target")];
        for (caller, line) in path {
            evidence.push(doc.cite(line, &caller.name, "via_call"));
        }
        let (role, action) = if event.check_only {
            ("order_check", "checks the order of")
        } else {
            ("producer_order", "sorts")
        };
        evidence.push(doc.cite(event.line, &source.name, role));
        // Reserve one reference for an explicit span even at two hops.
        let project = if scope.is_some_and(|(lo, hi)| (lo..=hi).contains(&p.append)) {
            p.append
        } else {
            p.read
        };
        evidence.push(doc.cite(project, &f.name, "projection"));
        if scope.is_none() && p.read != p.append {
            evidence.push(doc.cite(p.append, &f.name, "projected_output"));
        }
        let other = plan.projections.iter().find(|other| {
            other.order == p.order && other.output == p.output && other.input != p.input
        });
        if let Some(extra) = other {
            evidence.push(doc.cite(extra.append, &f.name, "second_input"))
        }
        evidence.push(doc.cite(p.order, &f.name, "ordering"));
        if scope.is_some_and(|(lo, hi)| !evidence.iter().any(|e| (lo..=hi).contains(&e.line))) {
            continue;
        }
        let extra = other
            .map(|v| format!(" and {}", v.input))
            .unwrap_or_default();
        let alternative = if other.is_some() {
            "If the projection preserves order, keep that run intact. Sort only the remaining input if necessary and merge the runs directly into the consumer."
        } else {
            "Check whether the projection preserves the required order. If it does, stream the ordered run directly or merge existing batches without sorting again."
        };
        let summary = format!(
            "{} {action} {}. {} builds {} from {}{extra} and sorts the result.",
            source.name, p.input, f.name, p.output, p.input
        );
        return Some(Finding {
            kind: "ordering".into(),
            standing: "question".into(),
            summary,
            alternative:alternative.into(),
            objection:"Confirm the calls and actual order. Different keys, intervening writes, conditional paths and the order of ties can require a fresh sort.".into(),
            check:"Compare key order and exact output on empty, tied, reversed and interleaved inputs. Count copies and allocations. Measure the stage and the whole operation separately.".into(),
            evidence,
            ..Default::default()
        }.finish());
    }
    None
}
