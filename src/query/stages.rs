//! Compare two components of one operation without inferring the cost or
//! type of a dynamically dispatched method from its spelling.
use super::{Edge, Finding, Graph, Site, routes, scan};
use crate::{
    facts::Call,
    model::{MAX_EVIDENCE, compact},
};

fn operation(call: &Call) -> (Option<&str>, &str) {
    match &call.method_binding {
        Some(b) => (Some(&b.receiver), &b.method),
        None => (call.receiver.as_deref(), &call.name),
    }
}

pub(super) fn find(g: &Graph<'_>, root: Site) -> Option<Finding> {
    let entry = g.function(root);
    if !(2..=64).contains(&entry.calls.len())
        || !g.doc(root).path.ends_with(".py")
        || !routes::eligible(g, root)
    {
        return None;
    }
    let mut stages = Vec::new();
    for (index, call) in entry.calls.iter().enumerate() {
        if !call.standalone || call.loop_line.is_some() || !call.guards.is_empty() {
            continue;
        }
        let Ok(owner) = routes::resolve(g, Edge { owner: root, index }) else {
            continue;
        };
        let calls = &g.function(owner).calls;
        if calls.len() > 64 {
            continue;
        }
        // Two calls on one receiver with a resolved local helper
        // between their start positions. Do not assume value flow.
        for (i, open) in calls.iter().enumerate() {
            if open.deferred || open.receiver.is_none() || open.args.is_empty() {
                continue;
            }
            let Some((offset, end)) = calls[i + 1..]
                .iter()
                .take(8)
                .enumerate()
                .find(|(_, c)| operation(c).0 == open.receiver.as_deref())
            else {
                continue;
            };
            if end.deferred
                || end.region != open.region
                || operation(end).1 == open.name
                || end.line <= open.line
                || end.loop_line != open.loop_line
                || open.guards != end.guards
            {
                continue;
            }
            for (j, inner) in calls.iter().enumerate().skip(i + 1).take(offset) {
                if inner.loop_line != open.loop_line
                    || inner.line >= end.line
                    || inner.guards != open.guards
                {
                    continue;
                }
                let Ok(helper) = routes::resolve(g, Edge { owner, index: j }) else {
                    continue;
                };
                if helper == root {
                    continue;
                }
                stages.push((owner, call.line, open, inner, end, helper));
                break;
            }
        }
    }
    for &(hot, via, a, b, c, helper) in &stages {
        let Some(line) = a.loop_line else { continue };
        let Some(&(peer, other, x, y, z, _)) = stages.iter().find(|(s, _, x, _, z, h)| {
            *s != hot
                && *h == helper
                && x.loop_line.is_none()
                && x.name == a.name
                && operation(z).1 == operation(c).1
                && x.args.len() == a.args.len()
                && z.args.len() == c.args.len()
        }) else {
            continue;
        };
        let mut evidence = vec![
            g.cite(root, via, "via_call"),
            g.cite(root, other, "competing_call"),
            g.cite(hot, b.line, "shared_call"),
            g.cite(hot, c.line, "stage_end"),
            g.cite(peer, y.line, "shared_call"),
            g.cite(peer, z.line, "stage_end"),
            g.cite(helper, g.function(helper).start, "candidate_definition"),
        ];
        for (site, end) in [(hot, c), (peer, z)] {
            if let Some(binding) = &end.method_binding {
                evidence.push(
                    g.doc(site)
                        .cite(binding.line, &binding.method, "method_binding"),
                );
            }
        }
        if evidence.len() > MAX_EVIDENCE {
            continue;
        }
        let name = |s| compact(&g.function(s).name, 44);
        return Some(scan::question(
            "stage_pair",
            format!(
                "{} calls {} and {}. Both show {} then {} with a call to {} between them in source. Only the first sequence is inside a loop (line {line}).",
                name(root),
                name(hot),
                name(peer),
                compact(&x.name, 36),
                compact(operation(z).1, 36),
                name(helper)
            ),
            &format!(
                "Measure {} separately. Could a narrow producer deliver its part directly while retaining {} and the surrounding operation?",
                name(hot),
                name(peer)
            ),
            "Matching method names do not prove shared bindings or cost. Check registration, ordering, cleanup and failures before bypassing any step.",
            "Trace one item through both stages. Compare local tuning with replacing only the repeated stage. Check complete output, unsupported inputs on the original path, tiny cases, total time and peak memory.",
            evidence,
        ));
    }
    None
}
