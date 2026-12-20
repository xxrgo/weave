//! Link an existing ordering question to a later read of its input.
//! Preserve every hop and binding or keep the original, weaker question.
use super::{Edge, Finding, Graph, Site, routes};
use crate::{
    facts::{AfterCall, Demand, Pack, Stage, Work},
    model::{Evidence, MAX_EVIDENCE},
};

fn producer(g: &Graph<'_>, hit: &Finding) -> Option<(Site, usize)> {
    let order = hit.evidence.iter().find(|e| e.role == "ordering")?;
    let sites = g.definitions.get(&order.symbol)?;
    let file = g.snapshot.files.iter().position(|d| d.path == order.path)?;
    let mut matches = routes::local_sites(sites, file)
        .iter()
        .copied()
        .filter(|s| {
            let f = g.function(*s);
            f.start <= order.line && order.line <= f.end && f.ordered_input.is_some()
        });
    let s = matches.next()?;
    if matches.next().is_some() || !routes::eligible(g, s) {
        return None;
    }
    Some((s, g.function(s).ordered_input?))
}

fn cited(g: &Graph<'_>, edge: Edge, proof: &[Evidence]) -> bool {
    proof.iter().any(|e| {
        matches!(
            e.role.as_str(),
            "via_call" | "producer_call" | "argument_call"
        ) && e.path == g.doc(edge.owner).path
            && e.symbol == g.function(edge.owner).name
            && e.line == g.call(edge).line
    })
}

struct Witness {
    evidence: Vec<Evidence>,
    caller: String,
    read: String,
    index: Option<u32>,
}

fn witness(g: &Graph<'_>, hit: &Finding, source: Site, slot: usize) -> Option<Witness> {
    // A selected caller may occur beyond the reverse lookup budget. Recheck
    // the exact edges cited in the finding before sampling nearby callers.
    let mut active = Vec::new();
    for e in hit
        .evidence
        .iter()
        .filter(|e| matches!(e.role.as_str(), "via_call" | "producer_call"))
    {
        if let Some(file) = g.snapshot.files.iter().position(|d| d.path == e.path)
            && let Some(owner) = g.containing(file, e.line)
            && g.function(owner).name == e.symbol
        {
            for (index, c) in g.function(owner).calls.iter().enumerate() {
                if c.line == e.line && c.after_call.is_some() {
                    active.push(Edge { owner, index })
                }
            }
        }
    }
    let mut queue = std::collections::VecDeque::from([(source, slot, hit.evidence.clone())]);
    let mut budget = 64;
    // Prefer the active call path, then a different consumer of the same operation.
    let mut candidate = None;
    let mut best = 0;
    while let Some((target, slot, proof)) = queue.pop_front() {
        let nearby = g
            .nearby_callers(target)
            .take(32)
            .filter(|e| !active.contains(e));
        for edge in active.iter().copied().chain(nearby) {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let call = g.call(edge);
            let Some(use_site) = call.after_call.as_deref() else {
                continue;
            };
            let Some(arg) = call.args.get(slot) else {
                continue;
            };
            if edge.owner == source
                || call.named.is_some()
                || call.deferred
                || call.implicit_self
                || !routes::eligible(g, edge.owner)
            {
                continue;
            }
            let Ok((resolved, via)) = routes::trace(g, edge) else {
                continue;
            };
            if resolved != target {
                continue;
            }
            let mut evidence = proof.clone();
            if g.pack(edge.owner) == Pack::Python
                && edge.owner.file != target.file
                && let Some(binding) = g
                    .doc(edge.owner)
                    .entry
                    .syntax
                    .imports
                    .iter()
                    .find(|i| i.local == call.name)
            {
                let import = g.cite(edge.owner, binding.line, "argument_import");
                if !evidence.iter().any(|e| {
                    e.path == import.path && e.line == import.line && e.role.contains("import")
                }) {
                    evidence.push(import)
                }
            }
            for e in via {
                if !evidence.contains(&e) {
                    evidence.push(e)
                }
            }
            if !cited(g, edge, &proof) {
                evidence.push(g.cite(edge.owner, call.line, "argument_call"));
            }
            if evidence.len() >= MAX_EVIDENCE {
                continue;
            }
            match use_site {
                AfterCall::Forward if target == source && queue.len() < 8 => {
                    if let Some(sig) = &g.function(edge.owner).signature
                        && !sig.instance
                        && let Some(pos) = sig.parameters.iter().position(|p| p == arg)
                    {
                        queue.push_back((edge.owner, pos, evidence));
                    }
                }
                AfterCall::Reads(reads) => {
                    let Some(read) = reads.iter().find(|r| r.slot == slot) else {
                        continue;
                    };
                    let base = u32::from(g.pack(edge.owner) == Pack::Lua);
                    let score = if cited(g, edge, &hit.evidence) {
                        3
                    } else if read.index.is_none() {
                        2
                    } else {
                        1
                    };
                    if score <= best {
                        continue;
                    }
                    evidence.push(g.cite(edge.owner, read.line, "argument_read"));
                    candidate = Some(Witness {
                        evidence,
                        caller: g.function(edge.owner).name.clone(),
                        read: read
                            .index
                            .map_or_else(|| arg.clone(), |index| format!("{arg}[{index}]")),
                        index: read.index.map(|index| index - base),
                    });
                    best = score;
                    if best == 3 {
                        return candidate;
                    }
                }
                _ => {}
            }
        }
    }
    candidate
}

pub(super) fn enrich(g: &Graph<'_>, hit: &mut Finding) {
    if hit.kind != "demand"
        || hit.evidence.len() >= MAX_EVIDENCE
        || hit.evidence.iter().any(|e| e.role == "argument_read")
    {
        return;
    }
    let Some((site, slot)) = producer(g, hit) else {
        return;
    };
    let Some(w) = witness(g, hit, site, slot) else {
        return;
    };
    hit.evidence = w.evidence;
    let peer = hit
        .evidence
        .iter()
        .any(|e| e.role == "alternative_definition");
    if !peer
        && w.index == Some(1)
        && g.function(site).work.iter().any(|work| {
            matches!(
                work,
                Work::Output {
                    stage: Stage::Order,
                    demand: Some((_, Demand::First)),
                    ..
                }
            )
        })
    {
        hit.alternative = "If only two ranks matter, try selecting both in one pass. Preserve comparator and tie order.".into();
    } else if !peer && w.index.is_none() {
        hit.alternative = "Keep sorting where callers expose the order. Compare selection on paths that discard it.".into();
    } else if !peer && w.index.is_some_and(|i| i > 1) {
        hit.alternative = "Compare partial ordering through the last required position with a full sort. Preserve comparator and tie order.".into();
    }
    let action = if w.index.is_some() {
        "reads"
    } else {
        "returns"
    };
    let caveat = format!(
        "{} {action} {} after the call. Removing the sort could change that result.",
        w.caller, w.read
    );
    if hit.objection == super::scan::ORDER_CAVEAT {
        hit.objection = caveat;
    } else {
        hit.objection.insert_str(0, &format!("{caveat} "));
    }
    let question = match w.index {
        None => "Must the collection stay sorted?",
        Some(1) => "Is the second item enough or does full order matter?",
        _ => "Which positions must stay ordered?",
    };
    let check = format!(
        "{question} Compare {} on unsorted, short and tied inputs, including errors.",
        w.caller
    );
    if let Some(prefix) = hit.check.strip_suffix(super::scan::OUTPUT_CHECK) {
        hit.check = format!("{prefix}{check} Measure end-to-end time and peak memory at N and 2N.");
    } else {
        hit.check.insert_str(0, &format!("{check} "));
    }
    *hit = std::mem::take(hit).finish();
}
