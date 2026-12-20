//! One structural investigation for a whole checkout, selected areas or an
//! operation. Rank opportunities to avoid work, never estimated wall time.
use super::{Edge, Finding, Graph, Site, Task, avoid, boundary, growth, reach, routes, through};
use crate::{
    facts::{Action, Demand, Function, Stage, Work},
    model::{Coverage, Evidence, MAX_EVIDENCE, compact},
    snapshot::Document,
};
use std::collections::BTreeSet;

pub(super) fn question(
    kind: &str,
    summary: String,
    alternative: &str,
    objection: &str,
    check: &str,
    evidence: Vec<Evidence>,
) -> Finding {
    Finding {
        kind: kind.into(),
        standing: "question".into(),
        summary,
        alternative: alternative.into(),
        objection: objection.into(),
        check: check.into(),
        evidence,
        ..Default::default()
    }
    .finish()
}
pub(super) const ORDER_CAVEAT: &str = "Full order, ties, empty inputs, observable mutation and late errors can require the original work.";
pub(super) const OUTPUT_CHECK: &str = "Compare items processed with items used at N and 2N. Check output and errors on empty and tied inputs. Measure the whole operation and peak memory.";

fn output(
    stage: &Stage,
    need: Demand,
    who: &str,
    source: &str,
    evidence: Vec<Evidence>,
) -> Finding {
    let result = match need {
        Demand::First => "the first element",
        Demand::Last => "the last element",
        Demand::Prefix => "a prefix",
        Demand::Count => "a count",
        Demand::Exists => "an emptiness test",
    };
    let (work, alternative) = match (stage, need) {
        (Stage::Order, Demand::First | Demand::Last) => (
            "orders the full input",
            "Compare one-pass min/max selection with sorting. Preserve the comparator and which equal item wins.",
        ),
        (Stage::Order, Demand::Prefix) => (
            "orders the full input",
            "Select only the top K, then order the retained items. Compare a bounded heap with partitioning.",
        ),
        (Stage::Order, _) => (
            "orders the full input",
            "Test skipping the sort entirely. Verify whether comparison errors or a caller-visible mutation must still happen.",
        ),
        (_, Demand::Exists) => (
            "builds a complete collection",
            "Test a short-circuiting any/some check, preserving the original predicate and its polarity. Later evaluations may have required effects.",
        ),
        (_, Demand::Count) => (
            "builds a collection",
            "Test using an existing size, counting in one pass or checking for one item without retaining the collection.",
        ),
        (_, Demand::Last) => (
            "builds a collection",
            "Read the last element directly or retain one candidate while streaming.",
        ),
        _ => (
            "builds a collection",
            "Stream only the requested prefix and stop upstream production once it is available.",
        ),
    };
    let elsewhere = evidence.iter().any(|e| e.role == "other_consumer");
    let objection = if elsewhere {
        "Another caller may require the complete result. Specialize this path only. Check order, ties, late failures and effects."
    } else {
        ORDER_CAVEAT
    };
    question(
        "demand",
        format!("{source} {work}. {who} returns only {result}."),
        alternative,
        objection,
        OUTPUT_CHECK,
        evidence,
    )
}

fn stage_role(s: &Stage) -> &'static str {
    if matches!(s, Stage::Order) {
        "ordering"
    } else {
        "materialization"
    }
}
fn action(doc: &Document, f: &Function, work: &Work, weak: bool) -> Option<Finding> {
    let cite = |n, role| doc.cite(n, &f.name, role);
    let mut proof = vec![cite(f.start, "target")];
    let owner = compact(&f.name, 56);
    match work {
        Work::Output {
            stage,
            line,
            demand: Some((at, need)),
        } if !matches!(stage, Stage::Call(_)) => {
            proof.push(cite(*line, stage_role(stage)));
            proof.push(cite(*at, "demand"));
            Some(output(stage, *need, &owner, &owner, proof))
        }
        Work::Loop {
            outer,
            line,
            subject,
            action,
        } => {
            proof.push(cite(*outer, "outer_loop"));
            let name = compact(subject, 64);
            let (kind, role, summary, alt, objection, check) = match action {
                Action::CountMatches(_) => (
                    "scan",
                    "search",
                    format!(
                        "{owner} can count matches over {name} again while visiting that same input."
                    ),
                    "Look for counts or uniqueness already available where the collection is built. Otherwise compare one frequency table keyed by the complete comparison.",
                    "Only some items may need a count. Updates, aliasing, custom equality, short inputs or extra memory can defeat a separate table.",
                    "Check collisions on each part of the key and duplicate counts. Count predicate evaluations on sparse and dense requests, then measure the whole path.",
                ),
                Action::Search | Action::Predicate(_) | Action::Pairs(_) => (
                    "scan",
                    if matches!(action, Action::Pairs(_)) {
                        "inner_loop"
                    } else {
                        "search"
                    },
                    format!("Each iteration in {owner} can search {name} again."),
                    "Test an index built once per stable input, or group both inputs by key. Preserve first matches, duplicates and order.",
                    "An existing index, small inputs, early matches, mutation, equality rules or extra memory can defeat this.",
                    "Count comparisons on hits and misses at N and 2N per input. Compare end-to-end time, peak memory and exact ordered results.",
                ),
                Action::Rebuild => (
                    "rebuild",
                    "construction",
                    format!(
                        "{owner} can rebuild from {name} inside a loop without naming the item."
                    ),
                    "Compare building once on first use with rebuilding per item. If only membership matters, keep one index for the batch.",
                    "The input may change through an alias. Empty batches, fresh identity, mutation or error timing may matter.",
                    "Count builds and distinct input versions. Replay empty, repeated and changed inputs. Check effects and peak live bytes.",
                ),
                Action::Wait => (
                    "batch",
                    "wait",
                    format!("{owner} has a per-item wait on {name}."),
                    "Look for one bulk request or eliminate duplicate requests before testing bounded concurrency.",
                    "The requests may be ordered or dependent. Respect resource limits, cancellation and partial failures.",
                    "Measure round trips and time waiting per batch. Replay duplicate inputs, failures and cancellation. Verify order and whole-operation latency.",
                ),
                Action::Drain(order) => (
                    "drain",
                    "front_removal",
                    format!("{owner} repeatedly removes the first item of {name}."),
                    if order.is_some() {
                        "If the best item changes on insert, use a priority queue with a stable tie key. For fixed input, sort once and consume in order."
                    } else {
                        "Test a cursor or a deque instead of shifting the remaining items on every removal. Release consumed references promptly."
                    },
                    "Front removal may already be cheap. Preserve FIFO order or priority ties, visibility to aliases, memory reclamation and newly added items.",
                    "Count moved items and sorts at N and 2N. Compare the complete output sequence with duplicates, empty input and additions during the drain.",
                ),
                Action::Overlap => (
                    "overlap",
                    "overlap",
                    format!("{owner} sums growing prefixes of {name}."),
                    "Carry a running sum, or compute prefix sums once for repeated range queries.",
                    "Check numeric order, rounding, overflow, mutation and side effects when fewer reads occur.",
                    "Count values read at N and 2N. Verify every prefix, empty input and cancellation-prone numeric cases.",
                ),
                Action::Selected(_) => (
                    "selection",
                    "per_item",
                    format!("{owner} skips some items before calling {name}."),
                    "Compare visiting every item with maintaining the eligible subset when membership changes. Can the producer supply just that subset?",
                    "Frequent updates, visibility changes, ordering and invalidation can cost more than the scan. The skipped path may be cheap.",
                    "Measure visited versus retained counts and update frequency over a representative run. Replay entries, removals and reordering before comparing total time.",
                ),
                Action::PerItem if weak => (
                    "area",
                    "per_item",
                    format!("{owner} passes an item to {name} inside a loop."),
                    "Trace the consumer. Check whether it needs every item, only changes since the previous pass, or one batch.",
                    "This is a location to investigate. Neither the binding nor the frequency, cost or necessity is established.",
                    "Measure call count, distinct inputs and retained results on a representative operation. Trace a slow case and discard this lead if the work is negligible.",
                ),
                Action::Dispatch if weak => (
                    "area",
                    "per_item",
                    format!("{owner} forwards each item directly to {name}."),
                    "Check whether the consumer can accept the original collection in one call.",
                    "The binding, processing cost and ability to batch are unknown. Check order, partial failure and per-item effects.",
                    "Trace the consumer on empty and repeated inputs. Compare call count and actual work with the whole operation before changing the interface.",
                ),
                _ => return None,
            };
            if let Action::Drain(Some(at)) = action {
                proof.push(cite(*at, "repeated_order"))
            }
            if let Action::Selected(at) = action {
                proof.push(cite(*at, "skip"));
            }
            proof.push(cite(*line, role));
            if let Action::Predicate(at) | Action::Pairs(at) | Action::CountMatches(at) = action {
                proof.push(cite(*at, "key_match"))
            }
            Some(question(kind, summary, alt, objection, check, proof))
        }
        _ => None,
    }
}
fn touches(f: &Finding, scope: Option<(u32, u32)>) -> bool {
    scope.is_none_or(|(lo, hi)| f.evidence.iter().any(|e| (lo..=hi).contains(&e.line)))
}
pub(super) fn alternative(doc: &Document, f: &Function) -> Option<Finding> {
    use crate::facts::Contrast;
    let peer = f.alternative.as_ref()?;
    let (fact, option) = match peer.kind {
        Contrast::Storage => (
            "have identical body text and return type but different parameter declarations",
            "Check whether one parameter representation avoids copying or allocation at the call site. Compare lifetimes and ownership.",
        ),
        Contrast::Interface => (
            "have matching parameter and return declarations and share a member call inside their implementations",
            "Compare the two implementations before writing another path. Identify how their data structures and traversal differ.",
        ),
        Contrast::Batch => (
            "use the same receiver operation and another call name, once with a parameter and once with a loop item",
            "Check whether the existing batch path can replace repeated single-item calls. Verify receiver identity, ordering, errors and duplicate keys.",
        ),
        Contrast::KeyIndex => (
            "compare and index the same field of the same input parameter",
            "Compare a per-item search with the existing index. A search can return the first duplicate while a map keeps the last.",
        ),
        Contrast::Memo => (
            "are linked by a guarded fill and a read of the same store and key",
            "Compare the direct call with the existing wrapper. Verify cache lifetime, invalidation, identity and error handling.",
        ),
        Contrast::Positions => (
            "search a sequence and consult a position map built from that sequence",
            "Compare the existing position map with the direct search. A map can keep the last duplicate while the search returns the first.",
        ),
        Contrast::Prepared => (
            "use a matching consumer operation and input types. A separate setup applies the same constructor to the same input field",
            "Compare preparing once and using the existing reader with doing the transformation per request. Check lifetime and update policy.",
        ),
    };
    let challenge = match peer.kind {
        Contrast::KeyIndex | Contrast::Positions => {
            "Replay the same input with duplicate and missing keys. Compare which record wins, ordering, key equality and construction cost."
        }
        Contrast::Batch => {
            "Replay the same input with duplicates, misses and partial failures. Compare order, output cardinality, effects and call count."
        }
        Contrast::Memo => {
            "Replay the same input twice, then change its source without changing the key. Compare freshness, failures, effects and retained memory."
        }
        Contrast::Prepared => {
            "Replay the same input with and without setup, including empty inputs, changes and failed construction. Compare first-match order, results, setup cost, total work and retained memory."
        }
        _ => {
            "Replay the same input through both paths, including empty and failure cases. Compare exact output, effects, resource use and whole-operation cost."
        }
    };
    let mut evidence = vec![
        doc.cite(f.start, &f.name, "target"),
        doc.cite(peer.start, &peer.peer, "alternative_definition"),
    ];
    if let Some((name, line)) = &peer.preparation {
        evidence.push(doc.cite(*line, name, "preparation"));
    }
    if peer.kind != Contrast::Storage {
        evidence.push(doc.cite(peer.here, &f.name, "operation"));
        evidence.push(doc.cite(peer.there, &peer.peer, "peer_operation"));
    }
    Some(question(
        "alternative",
        format!("{} and {} {fact}.", f.name, peer.peer),
        option,
        "A similar implementation surface does not establish equivalent semantics. Check bindings, invariants and effects.",
        challenge,
        evidence,
    ))
}

pub(super) fn local(
    doc: &Document,
    f: &Function,
    scope: Option<(u32, u32)>,
    weak: bool,
) -> Option<Finding> {
    if f.is_test || f.name.starts_with("test_") {
        return None;
    }
    f.work
        .iter()
        .filter_map(|w| action(doc, f, w, weak))
        .chain(super::pipeline::find(doc, f, scope))
        .chain(alternative(doc, f))
        .filter(|h| touches(h, scope))
        .max_by_key(|h| score(h, None))
}

fn bind(g: &Graph<'_>, owner: Site, name: &str, line: u32) -> Option<(Edge, Site, Vec<Evidence>)> {
    let mut calls = g
        .function(owner)
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.line == line && c.name == name);
    let (index, _) = calls.next()?;
    let edge = Edge { owner, index };
    let (target, via) = routes::trace(g, edge).ok()?;
    (calls.next().is_none()
        && target != owner
        && routes::eligible(g, owner)
        && !through::cyclic(g, target, &[edge]))
    .then_some((edge, target, via))
}
fn composed(g: &Graph<'_>, consumer: Site) -> Option<Finding> {
    let f = g.function(consumer);
    let (name, line, at, need) = f.work.iter().find_map(|w| match w {
        Work::Output {
            stage: Stage::Call(name),
            line,
            demand: Some((at, n)),
        } => Some((name, *line, *at, *n)),
        _ => None,
    })?;
    let (edge, source, via) = bind(g, consumer, name, line)?;
    let producer = g.function(source);
    let (stage, work_line) = producer.work.iter().find_map(|w| match w {
        Work::Output {
            stage,
            line,
            demand: None,
        } if !matches!(stage, Stage::Call(_)) => Some((stage, *line)),
        _ => None,
    })?;
    let mut proof = vec![
        g.cite(consumer, f.start, "target"),
        g.cite(consumer, line, "producer_call"),
        g.cite(source, producer.start, "producer"),
        g.cite(source, work_line, stage_role(stage)),
        g.cite(consumer, at, "demand"),
    ];
    proof.extend(via);
    if proof.len() > MAX_EVIDENCE {
        return None;
    }
    if proof.len() < MAX_EVIDENCE
        && let Some(other) = g.incoming(source).take(32).find(|&e| {
            e != edge
                && !g.test_only(e.owner)
                && routes::eligible(g, e.owner)
                && routes::resolve(g, e) == Ok(source)
        })
    {
        proof.push(g.cite(other.owner, g.call(other).line, "other_consumer"))
    }
    Some(output(stage, need, &f.name, &producer.name, proof))
}
fn shared_arg<'a>(
    f: &Function,
    helper: &Function,
    call: &'a crate::facts::Call,
    outer: u32,
    param: &str,
) -> Option<&'a str> {
    let entry = &f.signature.as_ref()?.parameters;
    let inputs = &helper.signature.as_ref()?.parameters;
    let item = f.visits.iter().find(|v| v.line == outer)?.item.as_deref()?;
    let slot = inputs.iter().position(|s| s == param)?;
    let argument = call.args.get(slot)?.trim_start_matches('&').trim();
    let owner = argument.split('.').next()?;
    if !argument
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        || !entry.iter().any(|s| s == owner)
        || owner == item
        || f.writes.iter().any(|(_, s)| s == owner)
        || helper.writes.iter().any(|(_, s)| s == param)
    {
        return None;
    }
    Some(argument)
}

fn shared_input<'a>(
    f: &Function,
    helper: &Function,
    call: &'a crate::facts::Call,
    outer: u32,
) -> Option<(u32, &'a str)> {
    helper.visits.iter().find_map(|v| {
        let param = v.input.split('.').next()?;
        Some((v.line, shared_arg(f, helper, call, outer, param)?))
    })
}

// An item operation can mix per-item values with a stable-looking
// parameter. Trace only the slots passed on to an assigned producer.
fn repeated_input(
    g: &Graph<'_>,
    edge: Edge,
    helper: Site,
    outer: u32,
    via: &[Evidence],
) -> Option<Finding> {
    let caller = g.function(edge.owner);
    let inner = g.function(helper);
    if inner.calls.len() > 16 || g.call(edge).guards.iter().any(|at| *at >= outer) {
        return None;
    }
    inner.calls.iter().enumerate().find_map(|(index, call)| {
        if !call.assigned || call.region != 0 || call.deferred || !call.guards.is_empty()
            || call.receiver.is_some() || call.loop_line.is_some() {
            return None;
        }
        let [arg] = call.args.as_slice() else { return None };
        let input = shared_arg(caller, inner, g.call(edge), outer, arg)?;
        let next = Edge { owner: helper, index };
        let (dest,second) = routes::trace(g, next).ok()?;
        if dest == edge.owner || through::cyclic(g, dest, &[edge, next]) {
            return None;
        }
        let mut evidence = vec![
            g.cite(edge.owner, caller.start, "target"),
            g.cite(edge.owner, outer, "outer_loop"),
            g.cite(edge.owner, g.call(edge).line, "per_item_call"),
            g.cite(helper, inner.start, "per_item_definition"),
            g.doc(helper).cite(call.line, &call.name, "batch_call"),
            g.cite(dest, g.function(dest).start, "candidate_definition"),
        ];
        if evidence.len()+via.len()+second.len()>MAX_EVIDENCE { return None }
        evidence.extend_from_slice(via);
        evidence.extend(second);
        let summary = format!(
            "{} passes {input} to {} per item. The inner call to {} takes only the corresponding parameter {arg}.",
            caller.name, inner.name, call.name
        );
        Some(question(
            "probe",
            summary,
            "Compare evaluating the inner call once on first use with the current path. Keep standalone calls and empty batches working.",
            "Aliases or external state can change the input. Repeating the call may be required for freshness, effects or error timing.",
            "Verify both calls. Count distinct input versions. Replay an empty batch, a change between items and a later failure. Compare output, identity and effects.",
            evidence,
        ))
    })
}

// A loop can be hidden behind an apparently cheap item operation.
// Require a corroborated local binding on this exact expression.
fn amplification(g: &Graph<'_>, owner: Site) -> Option<Finding> {
    let f = g.function(owner);
    f.work.iter().find_map(|work| {
        let Work::Loop {
            outer, line, subject,
            action: Action::PerItem | Action::Dispatch,
        } = work else {
            return None;
        };
        let (edge, dest, via) = bind(g, owner, subject, *line)?;
        if g.call(edge).loop_line != Some(*outer) {
            return None;
        }
        let inner = g.function(dest);
        let Some((visit, shared)) = shared_input(f, inner, g.call(edge), *outer) else {
            return repeated_input(g, edge, dest, *outer, &via);
        };
        let mut evidence = vec![
            g.cite(owner, f.start, "target"),
            g.cite(owner, *outer, "outer_loop"),
            g.doc(owner).cite(*line, subject, "per_item"),
            g.cite(dest, inner.start, "candidate_definition"),
            g.cite(dest, visit, "dependency_loop"),
        ];
        evidence.extend(via);
        if evidence.len()>MAX_EVIDENCE { return None }
        if evidence.len()<MAX_EVIDENCE && let Some(test) = g.assertion(owner) {
            evidence.push(test)
        }
        let summary = format!(
            "{} passes {shared} to {subject} inside a loop. The helper can visit that input again for each item.",
            f.name
        );
        Some(question(
            "amplification",
            summary,
            "Confirm the same input reaches each call. Compare one batch pass or a reusable index.",
            "Inputs may be disjoint or tiny. Check the binding, early exits, mutation, output order and extra memory.",
            "Count inner visits per outer item at N and 2N. Compare distinct inputs, retained results and time in the whole operation.",
            evidence,
        ))
    })
}

pub(super) fn strong(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let doc = g.doc(site);
    if doc.entry.syntax.incomplete || g.test_only(site) || doc.declarations_only {
        return None;
    }
    let f = g.function(site);
    super::keys::find(g, site)
        .or_else(|| local(doc, f, None, false))
        .or_else(|| composed(g, site))
        .or_else(|| amplification(g, site))
        .or_else(|| super::stages::find(g, site))
        .or_else(|| {
            if !f.calls.iter().any(|call| call.assigned) {
                return None;
            }
            g.nearby_callers(site).take(32).find_map(|edge| {
                if g.call(edge).loop_line.is_none()
                    || !routes::trace(g, edge).is_ok_and(|(s, _)| s == site)
                {
                    return None;
                }
                let hit = amplification(g, edge.owner)?;
                hit.evidence
                    .iter()
                    .any(|e| {
                        e.role == "per_item_definition"
                            && e.path == doc.path
                            && e.line == f.start
                            && e.symbol == f.name
                    })
                    .then_some(hit)
            })
        })
        .or_else(|| {
            if !f
                .work
                .iter()
                .any(|w| matches!(w, Work::Output { demand: None, .. }))
            {
                return None;
            }
            g.incoming(site).take(32).find_map(|e| {
                let hit = composed(g, e.owner)?;
                hit.evidence
                    .iter()
                    .any(|c| {
                        c.role == "producer"
                            && c.path == doc.path
                            && c.line == f.start
                            && c.symbol == f.name
                    })
                    .then_some(hit)
            })
        })
}

const ROUTE_CALLS: usize = 6;

/// Charge the survey's path budget only when some comparison can start.
/// Keep imported routes eligible even when a local spelling has no definition.
fn can_start(g: &Graph<'_>, site: Site, consider_flow: bool) -> bool {
    let f = g.function(site);
    consider_flow && f.flow.is_some()
        || f.calls.iter().any(|c| {
            f.calls.len() <= ROUTE_CALLS && through::can_delegate(c) && routes::possible(g, site, c)
                || avoid::can_examine(f, c) && g.definitions.contains_key(&c.name)
        })
}

/// A route is a place to measure even when there is no established
/// transformation. Require both local edges and a concrete point of contrast.
pub(super) fn route(g: &Graph<'_>, entry: Site) -> Option<Finding> {
    let outer = g.function(entry);
    if outer.calls.is_empty() || outer.calls.len() > ROUTE_CALLS || !through::eligible(g, entry) {
        return None;
    }
    let mut best = None;
    let mut best_score = 0;
    for (idx, call) in outer.calls.iter().enumerate() {
        let Some((first, via, first_proof)) = bind(g, entry, &call.name, call.line) else {
            continue;
        };
        if first.index != idx || !through::delegates(g, first) {
            continue;
        }
        let mid = g.function(via);
        if mid.calls.len() > 8 {
            continue;
        }
        for inner in &mid.calls {
            let Some((second, leaf, second_proof)) = bind(g, via, &inner.name, inner.line) else {
                continue;
            };
            if leaf == entry
                || through::cyclic(g, leaf, &[first, second])
                || inner.loop_line.is_some()
                || !through::delegates(g, second)
            {
                continue;
            }
            let test = g.assertion(entry);
            let guard = inner.guards.iter().copied().find(|l| g.condition(via, *l));
            let across = entry.file != via.file || via.file != leaf.file;
            let relevance = usize::from(test.is_some()) * 4
                + usize::from(guard.is_some()) * 2
                + usize::from(across);
            if relevance <= best_score {
                continue;
            }
            let mut proof = vec![
                g.cite(entry, outer.start, "target"),
                g.cite(entry, call.line, "entry_call"),
                g.cite(via, inner.line, "intermediate_call"),
                g.cite(leaf, g.function(leaf).start, "candidate_definition"),
            ];
            proof.extend_from_slice(&first_proof);
            proof.extend(second_proof);
            if let Some(line) = guard {
                proof.push(g.cite(via, line, "guard"))
            }
            if proof.len() > MAX_EVIDENCE {
                continue;
            }
            best_score = relevance;
            if proof.len() < MAX_EVIDENCE
                && let Some(t) = test
            {
                proof.push(t)
            }
            best = Some(question(
                "route",
                format!(
                    "{} may reach {} through {}.",
                    outer.name, inner.name, mid.name
                ),
                "Trace what the caller actually uses. Compare keeping the result with skipping the dependency or requesting less at its source.",
                "A name match does not establish execution, cost or coverage. The dependency may enforce validation, ordering or required effects.",
                "Verify both bindings. Contrast a case that reaches the dependency with one that does not. Measure the whole operation and check the returned value, failures and effects.",
                proof,
            ));
        }
    }
    best
}

pub(super) fn prefer(
    first: Option<Finding>,
    other: Option<Finding>,
    task: &Task,
) -> Option<Finding> {
    [first, other].into_iter().flatten().reduce(|a, b| {
        if score(&b, task.metric()) > score(&a, task.metric()) {
            b
        } else {
            a
        }
    })
}

fn at_destination(g: &Graph<'_>, dest: Site, remaining: usize, task: &Task) -> Option<Finding> {
    let doc = g.doc(dest);
    let f = g.function(dest);
    let mut best = prefer(growth::local(doc, f, None), local(doc, f, None, true), task);
    let mut consider = |hit: Option<Finding>| {
        if let Some(hit) = hit {
            let extra = hit
                .evidence
                .iter()
                .filter(|e| {
                    matches!(
                        e.role.as_str(),
                        "producer_call"
                            | "candidate_definition"
                            | "per_item_definition"
                            | "consumer_call"
                            | "peer_call"
                            | "entry_call"
                            | "via_call"
                    )
                })
                .count();
            if extra <= remaining {
                best = prefer(best.take(), Some(hit), task)
            }
        }
    };
    if remaining > 0 {
        consider(super::keys::outgoing(g, dest));
        if !f.passes.is_empty() {
            consider(growth::find(g, dest))
        }
        if !f.work.is_empty() {
            consider(composed(g, dest));
            consider(amplification(g, dest));
        }
        if !f.calls.is_empty() {
            consider(avoid::local(g, dest))
        }
    }
    if task.metric().is_none() {
        consider(super::interaction::find(g, dest));
        if remaining > 0 {
            consider(super::peers::choice(g, dest));
        }
        consider(boundary::find(g, dest));
        if f.recovery.is_some()
            || !f.expanded.is_empty()
            || f.selection_form.is_some()
            || !f.yielded.is_empty()
        {
            consider(super::forms::find(g, dest, &task.selected(&f.name)))
        }
    }
    best
}

/// A scoped operation can be an orchestrator. A validated call is
/// evidence of a possible route even when its return value is discarded.
/// Never cross an unresolved receiver or silently drop an intervening hop.
pub(super) fn downstream(g: &Graph<'_>, root: Site, task: &Task) -> Option<Finding> {
    task.scope.as_ref()?;
    let mut best = None;
    for (dest, path) in routes::walk(g, root, task).reached {
        let Some(mut hit) = at_destination(g, dest, 2 - path.len(), task) else {
            continue;
        };
        if path.len()
            + path
                .iter()
                .map(|e| routes::support(g, *e).len())
                .sum::<usize>()
            + hit.evidence.len()
            + usize::from(task.location().is_some())
            > crate::model::MAX_EVIDENCE
            || hit.evidence.iter().any(|e| {
                path.iter().any(|hop| {
                    e.path == g.doc(hop.owner).path && e.symbol == g.function(hop.owner).name
                })
            })
        {
            continue;
        }
        let mut chain = Vec::new();
        for hop in path {
            chain.push(g.function(hop.owner).name.as_str());
            append_hop(g, hop, &mut hit.evidence);
        }
        chain.push(&g.function(dest).name);
        hit.summary = format!("Possible path {}. {}", chain.join(" -> "), hit.summary);
        hit.check
            .insert_str(0, "Confirm the calls on the actual path. ");
        best = prefer(best, Some(hit.finish()), task);
    }
    best
}

fn append_hop(g: &Graph<'_>, edge: Edge, evidence: &mut Vec<Evidence>) {
    let call = g.call(edge);
    evidence.extend(routes::support(g, edge));
    let role = if g
        .function(edge.owner)
        .signature
        .as_ref()
        .is_some_and(|s| s.invoked.is_some())
    {
        "callback_invocation"
    } else {
        "via_call"
    };
    evidence.push(g.cite(edge.owner, call.line, role));
}

pub(super) fn callbacks(g: &Graph<'_>, file: usize, task: &Task) -> Option<Finding> {
    task.scope.as_ref()?;
    let doc = &g.snapshot.files[file];
    let mut best = None;
    let mut remaining = 96;
    for callback in doc.entry.syntax.callbacks.iter().take(32) {
        for call in &callback.calls {
            if task
                .location()
                .is_some_and(|(_, lo, hi)| !(lo..=hi).contains(&call.line))
            {
                continue;
            }
            let mut via = Vec::new();
            let Ok(dest) = routes::target_with(g, file, None, call, Some(&mut via)) else {
                continue;
            };
            let mut candidate = at_destination(g, dest, 1, task);
            let f = g.function(dest);
            if f.calls.len() <= routes::BREADTH {
                for index in 0..f.calls.len() {
                    if remaining == 0 {
                        break;
                    }
                    remaining -= 1;
                    let hop = Edge { owner: dest, index };
                    if let Ok((site, _)) = routes::trace(g, hop)
                        && !through::cyclic(g, site, &[hop])
                        && let Some(mut deeper) = at_destination(g, site, 0, task)
                    {
                        append_hop(g, hop, &mut deeper.evidence);
                        if deeper.evidence.len()
                            + via.len()
                            + 1
                            + usize::from(task.location().is_some())
                            <= crate::model::MAX_EVIDENCE
                        {
                            deeper.summary = format!(
                                "Inspect {} -> {}. {}",
                                f.name,
                                g.function(site).name,
                                deeper.summary
                            );
                            candidate = prefer(candidate, Some(deeper), task);
                        }
                    }
                }
            }
            let Some(mut hit) = candidate else {
                continue;
            };
            if hit.evidence.len() + via.len() + 1 + usize::from(task.location().is_some())
                > crate::model::MAX_EVIDENCE
            {
                continue;
            }
            hit.evidence.extend(via);
            hit.evidence
                .push(doc.cite(call.line, &call.name, "callback_call"));
            hit.summary = format!(
                "The callback contains a call to {}. {}",
                call.name, hit.summary
            );
            hit.objection
                .insert_str(0, "Confirm when this callback runs and what invokes it. ");
            best = prefer(best, Some(hit.finish()), task);
        }
    }
    best
}

// Scores order checks, not expected savings. Prefer a test that can remove
// multiplying work, then a whole stage, then a measurement boundary.
fn score(hit: &Finding, metric: Option<&str>) -> u16 {
    let has = |s| hit.evidence.iter().any(|e| e.role == s);
    let base = match hit.kind.as_str() {
        "opportunity" if has("outer_loop") => 114,
        "dispatch_pair" | "typed_recipients" => 97,
        "repeated_order" | "partitions" => 105,
        "ordered_projection" => 82,
        "rollback" | "ordering_policy" | "serial_callback" => 95,
        "runtime_surface" | "stage_pair" => 96,
        "result_branch" if hit.output_use.as_ref().is_some_and(|v| v.different_uses()) => 98,
        // Repeating one use adds less than a concrete difference between callers.
        "result_branch" => 72,
        "ranked_prefix" => 116,
        "ordering" => 120,
        "growth" => 110,
        "drain" if has("repeated_order") => 112,
        "selection_pair" | "representation" | "consumers" | "mapping" | "recovery"
        | "receiver_use" => 84,
        "drain" | "overlap" => 107,
        "scan" => 106,
        "alternative" => 90,
        "amplification" => 101,
        "demand" => 100,
        "rebuild" => 96,
        "selection" => 92,
        "batch" => 94,
        "probe" if has("batch_call") || has("avoidable_call") => 93,
        "opportunity" => 88,
        "bypass" | "boundary" | "interaction" => 80,
        "repeat" | "reuse" => 75,
        "probe" => 65,
        "route" => 48,
        "area" => 40,
        _ => 0,
    };
    let relevance = match metric {
        Some("peak_bytes") if has("materialization") || has("construction") => 30,
        Some("throughput") if has("wait") || has("batch_call") => 24,
        _ => 0,
    };
    base + relevance
}

/// Work backwards only from an existing question. Prefer a parsed
/// assertion to an untested caller. Never splice independent branches.
fn witnesses(g: &Graph<'_>, site: Site, hit: &mut Finding, budget: &mut usize) -> u16 {
    use std::collections::VecDeque;
    let room = crate::model::MAX_EVIDENCE.saturating_sub(hit.evidence.len());
    if room == 0
        || !routes::eligible(g, site)
        || hit.evidence.iter().any(|e| {
            matches!(
                e.role.as_str(),
                "assertion" | "via_call" | "entry_call" | "peer_call"
            )
        })
    {
        return 0;
    }
    let mut queue = VecDeque::from([(site, Vec::new())]);
    let mut seen = BTreeSet::from([site]);
    let mut best = Vec::new();
    let mut rank = 0;
    let mut left = 48;
    'search: while let Some((dest, path)) = queue.pop_front() {
        for edge in g.nearby_callers(dest).take(24) {
            if left == 0 || *budget == 0 {
                break 'search;
            }
            left -= 1;
            *budget -= 1;
            let f = g.function(edge.owner);
            if seen.contains(&edge.owner) {
                continue;
            }
            let Ok((target, via)) = routes::trace(g, edge) else {
                continue;
            };
            if target != dest {
                continue;
            }
            let mut evidence = Vec::new();
            let test = f.is_test
                && g.doc(edge.owner)
                    .entry
                    .syntax
                    .test_inputs
                    .contains(&(edge.owner.function, edge.index));
            if test {
                evidence.extend(via);
                evidence.push(g.cite(edge.owner, g.call(edge).line, "assertion"));
            } else if path.len() < 3 && routes::eligible(g, edge.owner) {
                append_hop(g, edge, &mut evidence);
            } else {
                continue;
            }
            evidence.extend_from_slice(&path);
            if evidence.len() > room {
                continue;
            }
            seen.insert(edge.owner);
            if test {
                best = evidence;
                rank = 2;
                break 'search;
            }
            if rank == 0 {
                best = evidence.clone();
                rank = 1;
            }
            queue.push_back((edge.owner, evidence));
        }
    }
    if rank > 0 {
        hit.evidence.extend(best);
        hit.check.insert_str(
            0,
            if rank == 2 {
                "Run the cited assertion and confirm it reaches this operation. "
            } else {
                "Trace the cited caller before changing this operation. "
            },
        );
    }
    rank
}

pub(super) fn survey(
    g: &Graph<'_>,
    paths: &[String],
    task: &Task,
    limit: usize,
    coverage: &mut Coverage,
) -> Vec<Finding> {
    let metric = task.metric();
    let mut results = Vec::new();
    let mut found = vec![false; paths.len()];
    let mut budget = 256usize;
    let mut expansions = 96usize;
    let mut witness_budget = 2048;
    let mut pair_budget = 64;
    let mut branch_budget = crate::facts::RELATION_BUDGET;
    let mut cpp = None;
    let mut missing = false;
    if task.scope.is_some() && !paths.is_empty() {
        for (site, area, hit) in super::dispatch::survey(g.snapshot, paths, coverage) {
            results.push((score(&hit, metric), area, site.file, hit))
        }
        for (site, area, hit) in super::result_branches::external(g, paths, coverage) {
            results.push((score(&hit, metric), area, site.file, hit))
        }
    }
    for (file, d) in g.snapshot.files.iter().enumerate() {
        let area = paths
            .iter()
            .enumerate()
            .filter_map(|(i, path)| {
                if crate::terms::Scope::contains(path, &d.path) {
                    found[i] = true;
                    Some(i)
                } else {
                    None
                }
            })
            .min();
        if !paths.is_empty() && area.is_none() {
            continue;
        }
        let syntax = &d.entry.syntax;
        if syntax.incomplete || d.declarations_only {
            continue;
        }
        if !paths.is_empty()
            && task.scope.is_some()
            && (!syntax.array_uses.is_empty() || !syntax.serial_steps.is_empty())
            && let Some(hit) = super::platform::find(g.snapshot, d, None)
        {
            results.push((score(&hit, metric), area.unwrap_or(0), file, hit))
        }
        if !paths.is_empty()
            && !syntax.callbacks.is_empty()
            && let Some(hit) = callbacks(g, file, task)
        {
            results.push((score(&hit, metric), area.unwrap_or(0), file, hit));
        }
        if task.scope.is_some()
            && !paths.is_empty()
            && let Some(hit) = super::cpp::rollback(d, None)
        {
            results.push((score(&hit, metric), area.unwrap_or(0), file, hit))
        }
        let fs = if d.text_only {
            &syntax.cpp_work
        } else {
            &syntax.functions
        };
        let exercises = (paths.is_empty() && task.scope.is_some())
            .then(|| super::selection::exercises(g, file));
        for (function, f) in fs.iter().enumerate() {
            let s = Site { file, function };
            if f.is_test
                || (!d.text_only && g.test_only(s))
                || exercises
                    .as_ref()
                    .is_some_and(|set| set.contains(&function))
            {
                continue;
            }
            let mut best = growth::local(d, f, None);
            let mut consider = |hit: Option<Finding>| {
                if let Some(h) = hit
                    && best
                        .as_ref()
                        .is_none_or(|b| score(&h, metric) > score(b, metric))
                {
                    best = Some(h)
                }
            };
            consider(local(d, f, None, true));
            if task.scope.is_some() && !d.text_only {
                consider(super::stages::find(g, s));
                if !syntax.result_branches.is_empty()
                    && syntax
                        .result_branches
                        .binary_search_by_key(&function, |b| b.site.0)
                        .is_ok()
                {
                    if branch_budget > 0 {
                        branch_budget -= 1;
                        consider(super::result_branches::find(g, s, task, false));
                    } else {
                        coverage.note("result branch comparison limit");
                    }
                }
            }
            if task.scope.is_some() && !d.text_only && f.calls.iter().any(|c| c.name == "slice") {
                consider(super::prefix::find(g, s));
            }
            if task.scope.is_some()
                && (f.ordering.is_some() || f.partition.is_some() || f.key_order.is_some())
            {
                consider(super::demand::find(g, s, task))
            }
            if d.text_only
                && !paths.is_empty()
                && task.scope.is_some()
                && f.pipeline
                    .as_ref()
                    .is_some_and(|p| !p.calls.is_empty() || !p.external.is_empty())
            {
                if expansions > 0 {
                    expansions -= 1;
                    let index = cpp.get_or_insert_with(|| super::cpp::Index::new(g.snapshot));
                    consider(index.downstream(s, task));
                } else {
                    missing = true
                }
            }
            if !d.text_only {
                if task.scope.is_some() && f.calls.iter().any(|c| c.choice.is_some()) {
                    consider(super::peers::choice(g, s));
                }
                if !paths.is_empty()
                    && task.scope.is_some()
                    && (expansions > 0 || !missing)
                    && (f.calls.len() > routes::BREADTH
                        || f.calls.iter().any(|c| routes::possible(g, s, c)))
                {
                    if expansions > 0 {
                        expansions -= 1;
                        consider(downstream(g, s, task));
                    } else {
                        missing = true
                    }
                }
                if !f.passes.is_empty() {
                    consider(growth::find(g, s))
                }
                if !f.work.is_empty() {
                    consider(super::keys::find(g, s));
                    consider(composed(g, s));
                    consider(amplification(g, s))
                }
                if !f.calls.is_empty()
                    && f.calls.len() <= 16
                    && (!f.loops.is_empty() || !f.exits.is_empty() || f.flow.is_some())
                    && (budget > 0 || !missing)
                    && can_start(g, s, metric.is_none())
                {
                    if budget > 0 {
                        budget -= 1;
                        consider(avoid::local(g, s));
                        consider(route(g, s));
                        if f.flow.is_some() && metric.is_none() {
                            consider(reach::local(g, s));
                            consider(boundary::find(g, s))
                        }
                    } else {
                        missing = true
                    }
                }
            }
            if (!paths.is_empty() || f.selection_form.is_some() || !f.yielded.is_empty())
                && task.scope.is_some()
                && d.path.ends_with(".py")
                && best
                    .as_ref()
                    .is_none_or(|h| matches!(h.kind.as_str(), "area" | "route" | "probe"))
                && (f.recovery.is_some()
                    || !f.expanded.is_empty()
                    || f.selection_form.is_some()
                    || !f.yielded.is_empty()
                    || f.calls.iter().any(|c| {
                        c.consumption.as_ref().is_some_and(|v| {
                            v.wrapper.is_some()
                                || v.unpack > 1
                                || v.binding.is_some()
                                    && c.keywords().is_some_and(|keys| !keys.is_empty())
                        })
                    }))
            {
                if pair_budget > 0 {
                    pair_budget -= 1;
                    best = super::outputs::find(g, s, task, coverage).or(best)
                } else {
                    coverage.note("consumer comparison limit")
                }
            }
            if let Some(hit) = best {
                // An arbitrary operation taking an item is navigation.
                // Keep an explicit dispatch boundary as a measurement
                // question when the entire loop simply passes items on.
                if hit.kind == "area"
                    && task.scope.is_some()
                    && !f.work.iter().any(|w| {
                        matches!(
                            w,
                            Work::Loop {
                                action: Action::Dispatch,
                                ..
                            }
                        )
                    })
                {
                    continue;
                }
                if hit.kind == "alternative"
                    && f.alternative.as_ref().is_some_and(|a| {
                        a.start < f.start
                            && matches!(
                                a.kind,
                                crate::facts::Contrast::Storage
                                    | crate::facts::Contrast::Interface
                                    | crate::facts::Contrast::Batch
                            )
                    })
                {
                    continue;
                }
                // A second, independently visible call boundary is a better
                // place to start than a single call with no known consumer.
                let context = if hit.kind == "area" {
                    f.loops.len().min(3)
                        + usize::from(
                            !d.text_only
                                && g.incoming(s)
                                    .take(12)
                                    .any(|e| !g.test_only(e.owner) && g.plausible_call(e, s)),
                        ) * 2
                } else {
                    0
                };
                let mut hit = hit;
                let mut bonus = 0;
                if paths.is_empty()
                    && !d.text_only
                    && task.scope.is_some()
                    && score(&hit, metric) >= 80
                    && witness_budget > 0
                    && hit.evidence.iter().any(|e| {
                        e.role == "target"
                            && e.path == d.path
                            && e.symbol == f.name
                            && e.line == f.start
                    })
                {
                    witness_budget -= 1;
                    hit = super::peers::enrich(g, hit);
                    bonus = witnesses(g, s, &mut hit, &mut witness_budget);
                    if bonus > 0 {
                        hit = hit.finish();
                    }
                }
                results.push((
                    score(&hit, metric) + context as u16 + bonus,
                    area.unwrap_or(0),
                    file,
                    hit,
                ));
            }
        }
    }
    // Review evidence is independent of a performance question elsewhere.
    // A shared helper needs a concrete contrast even on an otherwise quiet scan.
    if metric.is_none() && task.scope.is_some() {
        let mut left = 128usize;
        'files: for (file, doc) in g.snapshot.files.iter().enumerate() {
            if doc.entry.syntax.incomplete
                || !paths.is_empty()
                    && !paths
                        .iter()
                        .any(|path| crate::terms::Scope::contains(path, &doc.path))
            {
                continue;
            }
            let exercises = paths
                .is_empty()
                .then(|| super::selection::exercises(g, file));
            for (function, f) in doc.entry.syntax.functions.iter().enumerate() {
                let s = Site { file, function };
                if f.calls.len() > 16
                    || !(super::reuse::policy_candidate(f)
                        || f.guards.len() >= 2
                            && g.nearby_callers(s)
                                .take(64)
                                .any(|e| g.function(e.owner).is_test))
                    || !routes::eligible(g, s)
                {
                    continue;
                }
                if left == 0 {
                    missing = true;
                    break 'files;
                }
                left -= 1;
                if let Some(hit) = super::interaction::find(g, s).or_else(|| {
                    through::eligible(g, s)
                        .then(|| super::reuse::find(g, s, task))
                        .flatten()
                }) {
                    if exercises
                        .as_ref()
                        .is_some_and(|set| set.contains(&function))
                    {
                        continue;
                    }
                    let area = paths
                        .iter()
                        .position(|p| crate::terms::Scope::contains(p, &doc.path))
                        .unwrap_or(0);
                    results.push((score(&hit, metric), area, file, hit))
                }
            }
        }
    }
    if missing {
        coverage.note("call-path budget reached")
    }
    if found.contains(&false) {
        coverage.note("selected area absent or excluded")
    }
    results.sort_by_key(|(n, _, _, _)| std::cmp::Reverse(*n));
    // Cover requested areas before spending extra slots on the same path.
    // A weak lead must never displace a more grounded structural alternative.
    let mut out = Vec::new();
    let mut seen_files = BTreeSet::new();
    let mut seen_areas = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for weak in [false, true] {
        for pass in 0..3 {
            for (_, area, file, hit) in &results {
                if out.len() == limit {
                    return out;
                }
                if matches!(hit.kind.as_str(), "area" | "route") != weak
                    || (pass == 0 && seen_areas.contains(area))
                    || (pass < 2 && seen_files.contains(file))
                    || super::selection::represented(hit, &out, seen_areas.contains(area))
                {
                    continue;
                }
                let mut key = hit
                    .evidence
                    .iter()
                    .filter(|e| {
                        !matches!(e.role.as_str(), "via_call" | "assertion" | "competing_call")
                    })
                    .map(|e| (&e.path, e.line, &e.symbol))
                    .collect::<Vec<_>>();
                key.sort_unstable();
                if !seen.insert((&hit.kind, key)) {
                    continue;
                }
                seen_areas.insert(area);
                seen_files.insert(file);
                out.push(if task.scope.is_some() {
                    super::peers::enrich(g, hit.clone())
                } else {
                    hit.clone()
                });
            }
        }
    }
    out
}
