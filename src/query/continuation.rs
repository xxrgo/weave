//! A missing edge is a request for evidence at the last admitted site.
//! A further entry is navigation only. Never claim a longer route.
use super::{
    Graph, Site, Task,
    routes::{self, Stop},
    trail,
};
use crate::model::{Follow, Report, RouteStop};

fn reason(stop: Stop) -> (&'static str, &'static str) {
    match stop {
        Stop::Missing => (
            "unavailable_import",
            "Check the import in this caller. Use a runtime trace or an admitted source range to identify the active implementation.",
        ),
        Stop::Origin => (
            "origin",
            "Confirm the module and export at this call. Supply the resolved definition from source navigation.",
        ),
        Stop::Receiver => (
            "receiver",
            "Inspect the receiver type or trace this call. Continue at the resolved method and owner.",
        ),
        Stop::Shadow => (
            "shadow",
            "Check the local binding at this call and select the actual implementation.",
        ),
        Stop::Multiple => (
            "ambiguous",
            "Confirm the active definition or recursive path and select its exact range.",
        ),
        Stop::Signature => (
            "signature",
            "Compare the argument list with the declaration. Follow the resolved overload or adapter.",
        ),
        Stop::Deferred => (
            "deferred",
            "Identify when the callback runs. Follow its body using a trace from that invocation.",
        ),
        Stop::Incomplete => (
            "incomplete",
            "Inspect the call in source and continue at an intact definition.",
        ),
        Stop::Limit => (
            "limit",
            "Select a narrower call range from the active path or a trace to continue within the search budget.",
        ),
    }
}

pub(super) fn callbacks(g: &Graph<'_>, file: usize, task: &Task, r: &mut Report) {
    let doc = &g.snapshot.files[file];
    let syntax = &doc.entry.syntax;
    if syntax.incomplete || syntax.callbacks.is_empty() {
        return;
    }
    let range = task.location();
    for c in syntax.callbacks.iter().take(32).flat_map(|cb| &cb.calls) {
        if range.is_some_and(|(_, lo, hi)| !(lo..=hi).contains(&c.line)) {
            continue;
        }
        let from = doc.cite(c.line, &c.name, "callback_call");
        let mut via = Vec::new();
        match routes::target_with(g, file, None, c, Some(&mut via)) {
            Ok(dest) => trail::add(
                &mut r.follow,
                Follow {
                    relation: "callback_call".into(),
                    anchor: trail::anchor(g.doc(dest), g.function(dest)),
                    from,
                    via,
                    also_from: None,
                    to: g.cite(dest, g.function(dest).start, "definition"),
                },
            ),
            Err(stop) if syntax.imports.iter().any(|b| b.local == c.name) => {
                let Some(detail) = &mut r.coverage.scope else {
                    return;
                };
                let (why, next) = reason(stop);
                if detail.stops.len() < 6 {
                    detail.stops.push(RouteStop {
                        at: from,
                        via: None,
                        reason: why.into(),
                        next: next.into(),
                    });
                } else {
                    detail.omitted += 1
                }
            }
            _ => {}
        }
    }
}

pub(super) fn append(g: &Graph<'_>, root: Site, task: &Task, r: &mut Report) {
    let walk = routes::walk(g, root, task);
    let Some(detail) = &mut r.coverage.scope else {
        return;
    };
    let cite = |edge: super::Edge| g.cite(edge.owner, g.call(edge).line, "via_call");
    for (via, edge, stop) in walk.stopped {
        let (code, next) = reason(stop);
        let line = if stop == Stop::Limit {
            g.function(edge.owner).start
        } else {
            g.call(edge).line
        };
        let step = RouteStop {
            at: g.cite(edge.owner, line, "stopped_at"),
            via: via.map(cite),
            reason: code.into(),
            next: next.into(),
        };
        if detail
            .stops
            .iter()
            .any(|e| e.at == step.at && e.reason == code)
        {
            continue;
        }
        if detail.stops.len() < 6 {
            detail.stops.push(step)
        } else {
            detail.omitted += 1
        }
        if stop == Stop::Limit {
            r.status = "partial".into();
            r.coverage.note("call-path budget reached");
            break;
        }
    }
    if r.findings.iter().any(|h| {
        !matches!(
            h.kind.as_str(),
            "lookup" | "file" | "area" | "probe" | "route"
        )
    }) {
        return;
    }
    let mut remaining = 32;
    for (dest, path) in walk.reached {
        let via = path
            .iter()
            .flat_map(|e| routes::support(g, *e))
            .collect::<Vec<_>>();
        if via.len() > crate::model::MAX_EVIDENCE
            || via.iter().any(|p| {
                !matches!(
                    p.role.as_str(),
                    "construction" | "import" | "reexport" | "export"
                )
            })
        {
            continue;
        }
        let next = g.function(dest);
        let doc = g.doc(dest);
        let first = path[0];
        let link = if let [_, second] = path.as_slice() {
            if next.calls.is_empty() || next.calls.len() > routes::BREADTH {
                continue;
            }
            let link = Follow {
                anchor: trail::anchor(doc, next),
                relation: "continue".into(),
                from: cite(first),
                via,
                also_from: Some(cite(*second)),
                to: g.cite(dest, next.start, "definition"),
            };
            // Keep the two-hop finding boundary. Offer a separate, reusable
            // selector for the next supported local question.
            for index in 0..next.calls.len() {
                if remaining == 0 {
                    break;
                }
                remaining -= 1;
                let edge = super::Edge { owner: dest, index };
                if let Ok((target, support)) = routes::trace(g, edge)
                    && !path.iter().any(|e| e.owner == target)
                    && let Some(hit) =
                        super::scan::local(g.doc(target), g.function(target), None, false)
                {
                    trail::add(&mut r.follow, link.clone());
                    let mut step = trail::link(
                        doc,
                        next,
                        g.call(edge).line,
                        g.doc(target),
                        g.function(target),
                        false,
                    );
                    step.via = support;
                    step.relation = format!("inspect_{}", hit.kind);
                    trail::add(&mut r.follow, step);
                    break;
                }
            }
            link
        } else if task.anchor.is_none() {
            let mut step = trail::link(
                g.doc(root),
                g.function(root),
                g.call(first).line,
                doc,
                next,
                false,
            );
            step.via = via;
            step
        } else {
            continue;
        };
        trail::add(&mut r.follow, link)
    }
}

pub(super) fn selected_paths(g: &Graph<'_>, task: &Task, r: &mut Report) {
    let Some(scope) = &task.scope else { return };
    let literal = task.anchor.is_some();
    if !literal && scope.paths.is_empty() {
        return;
    }
    let mut scanned = 0;
    for (file, doc) in g.snapshot.files.iter().enumerate() {
        if (literal && doc.path != task.raw) || !scope.includes(&doc.path) {
            continue;
        }
        callbacks(g, file, task, r);
        for (function, f) in doc.entry.syntax.functions.iter().enumerate() {
            if f.calls.is_empty() {
                continue;
            }
            if scanned >= 96 {
                return;
            }
            append(g, Site { file, function }, task, r);
            scanned += 1;
        }
    }
}
