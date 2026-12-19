//! Questions about who supplies the input and who restores the result.
//! The two callers and their source evidence are independent of a prompt,
//! any recorded request, and whether another finding ranked highly.
use super::{
    Edge, Graph, Site, Task,
    experiment::{bind_call, fits, label, selection},
    outputs, routes, trail,
};
use crate::facts::Pack;
use crate::{
    facts::{RELATION_BUDGET, RangeInput, Relation},
    model::{Evidence, Observation},
    snapshot::Snapshot,
};

fn relevant(r: &Relation) -> bool {
    matches!(r, Relation::InputOrder { .. } | Relation::Composed { .. })
}

pub(super) fn present(s: &Snapshot, task: &Task, selected: Option<Site>) -> bool {
    if task.scope.is_none() {
        return false;
    }
    let local = |i: usize| {
        let doc = &s.files[i];
        !doc.entry.syntax.incomplete
            && doc
                .entry
                .syntax
                .relations
                .iter()
                .take(RELATION_BUDGET)
                .any(relevant)
    };
    if let Some(site) = selected {
        let sy = &s.files[site.file].entry.syntax;
        return local(site.file)
            || !sy.imports.is_empty()
                && sy.functions[site.function]
                    .calls
                    .iter()
                    .take(routes::BREADTH)
                    .any(|c| c.returned)
                && (0..s.files.len()).any(local);
    }
    (0..s.files.len()).any(local)
}

fn bind(g: &Graph<'_>, edge: Edge) -> Option<Site> {
    let c = g.call(edge);
    if c.method_binding.is_some()
        || c.qualified
        || c.deferred
        || c.construction.is_some()
        || c.receiver.is_some()
    {
        return None;
    }
    let (selected, site) = bind_call(g, edge.owner, &c.name, c.line, None, true)?;
    (edge == selected && routes::eligible(g, edge.owner) && edge.owner.file == site.file)
        .then_some(site)
}

// The call names are on one line, but the AST recorded the inner
// constructor as one argument of this exact call. Do not relax the rule
// for a second statement, an unrelated call, or an inferred receiver.
pub(super) fn range_edge(g: &Graph<'_>, owner: Site, at: Site, line: u32) -> Option<Edge> {
    if g.pack(owner) != Pack::Python {
        return None;
    }
    let f = g.function(owner);
    let mut calls = f.calls.iter().enumerate().filter(|(_, c)| c.line == line);
    let (index, outer) = calls.next()?;
    let expected: &[&str] = match outer.range_input? {
        RangeInput::Bound => &["range"],
        RangeInput::Length => &["range", "len"],
    };
    let sy = &g.doc(owner).entry.syntax;
    // Only the nested length form uses len. Check file-wide bindings in
    // one pass per collection and keep local checks tied to each call.
    let hides_builtin = |name: &str| expected.contains(&name);
    if sy.masked.contains("*")
        || sy.imports.iter().any(|i| hides_builtin(&i.local))
        || sy
            .functions
            .iter()
            .any(|x| x.owner.is_none() && hides_builtin(&x.name))
    {
        return None;
    }
    for &name in expected {
        let (_, inner) = calls.next()?;
        if inner.name != name
            || inner.receiver.is_some()
            || inner.deferred
            || outer.region != inner.region
            || sy.masked.contains(name)
            || f.shadows(inner)
            || f.signature.as_ref()?.parameters.contains(&inner.name)
        {
            return None;
        }
    }
    if calls.next().is_some() {
        return None;
    }
    let edge = Edge { owner, index };
    (bind(g, edge)? == at).then_some(edge)
}

fn cite(g: &Graph<'_>, e: Edge, role: &str) -> Evidence {
    let c = g.call(e);
    g.doc(e.owner).cite(c.line, &c.name, role)
}

fn compare(
    g: &Graph<'_>,
    file: usize,
    r: &Relation,
    selected: Option<Site>,
    comparison: Option<(Site, Site)>,
) -> Option<(u8, Observation)> {
    let doc = g.snapshot.files.get(file)?;
    let sy = &doc.entry.syntax;
    let site = |function| Site { file, function };
    let edge = |(function, index): (usize, usize)| {
        sy.functions.get(function)?.calls.get(index)?;
        Some(Edge {
            owner: site(function),
            index,
        })
    };
    let mut evidence = Vec::new();
    let (rank, check, follow_up) = match *r {
        Relation::InputOrder {
            generated,
            ordered,
            sort,
            slot,
            producer,
            visit,
            keyed,
        } => {
            let (a, b) = (edge(generated)?, edge(ordered)?);
            let target = site(producer);
            let sites = [target, a.owner, b.owner];
            if selected.is_some_and(|s| !sites.contains(&s))
                || comparison.is_some_and(|(x, y)| !sites.contains(&x) || !sites.contains(&y))
                || bind(g, a)? != target
                || bind(g, b)? != target
                || !g.call(a).keywords()?.is_empty()
                || !g.call(b).keywords()?.is_empty()
            {
                return None;
            }
            let worker = g.function(target);
            let param = worker.signature.as_ref()?.parameters.get(slot)?;
            if !label(param)
                || !worker
                    .visits
                    .iter()
                    .any(|v| v.line == visit && v.input == *param)
                || ![a.owner, b.owner]
                    .iter()
                    .all(|&s| label(&g.function(s).name))
            {
                return None;
            }
            evidence.extend([
                cite(g, a, "range_input"),
                g.cite(target, worker.start, "worker"),
                g.cite(target, visit, "input_loop"),
                g.cite(b.owner, sort, "ordered_input"),
                cite(g, b, "ordered_call"),
            ]);
            let later = if let Some((start, end)) = keyed {
                let mut at = g.cite(b.owner, start, "keyed_write");
                at.end_line = Some(end);
                evidence.push(at);
                " and writes by key"
            } else {
                ""
            };
            (
                if keyed.is_some() { 6 } else { 5 },
                format!(
                    "{} supplies a range to {}. {} sorts the input for {param}{later}. Could you request only selected positions?",
                    g.function(a.owner).name,
                    worker.name,
                    g.function(b.owner).name
                ),
                "Try a later key, an earlier one and a duplicate. Does processing order matter? Try sorting a copy and restoring request order. Check for skipped errors and effects. Compare full demand, setup and memory.",
            )
        }
        Relation::Composed {
            first,
            second,
            link,
            width,
            passed,
        } => {
            let (a, b, call) = (edge(first)?, edge(second)?, edge((first.0, link))?);
            let (outer, inner) = (a.owner, b.owner);
            if comparison
                .is_some_and(|(x, y)| ![outer, inner].contains(&x) || ![outer, inner].contains(&y))
                || bind(g, call)? != inner
                || outer == inner
                || !routes::eligible(g, inner)
                || !label(&g.function(outer).name)
                || !label(&g.function(inner).name)
                || !label(&g.call(a).name)
            {
                return None;
            }
            let origin = if g.pack(outer) == Pack::Python {
                outputs::unpack_origin(g, a, b)?
            } else {
                let supplier = bind(g, a)?;
                if bind(g, b)? != supplier || [outer, inner].contains(&supplier) {
                    return None;
                }
                g.cite(supplier, g.function(supplier).start, "producer_origin")
            };
            if let Some(s) = selected
                && ![outer, inner].contains(&s)
            {
                let f = g.function(s);
                if s.file != file
                    || f.owner.is_some()
                    || f.name != origin.symbol
                    || f.start != origin.line
                    || !routes::declared(g, s)
                {
                    return None;
                }
            }
            let x = &g.function(outer).name;
            let y = &g.function(inner).name;
            let name = &g.call(a).name;
            evidence.extend([
                origin,
                cite(g, a, "first_unpack"),
                cite(g, call, "composed_call"),
                g.cite(inner, g.function(inner).start, "second_consumer"),
                cite(g, b, "second_unpack"),
            ]);
            let separate = g.nearby_callers(inner).take(routes::BREADTH).find(|&e| {
                e.owner.file == file
                    && ![outer, inner].contains(&e.owner)
                    && bind(g, e) == Some(inner)
            });
            if let Some(c) = separate {
                evidence.push(cite(g, c, "separate_call"));
            }
            // Prefer a visible handoff, then an independent entry and
            // matching named slots over the number of arguments alone.
            let (rank, question) = if let Some(slot) = passed {
                (
                    4,
                    format!(
                        "{x} passes result {} of {name} to {y}. Both unpack {width} results from {name}. Could {y} use the prepared input here?",
                        slot + 1
                    ),
                )
            } else {
                let rank =
                    2 * u8::from(separate.is_some()) + u8::from(!g.call(a).keywords()?.is_empty());
                (
                    rank,
                    format!(
                        "{x} calls {y}. Both unpack {width} results from {name}. Could they prepare the same input twice?"
                    ),
                )
            };
            (
                rank,
                question,
                "Trace inputs, options and effects. If compatible, try a shared operation on prepared data. Keep the combined result fixed. Run the inner operation alone with reordered, repeated inputs. Compare both outputs, errors and peak memory.",
            )
        }
        _ => return None,
    };
    Some((
        rank,
        Observation {
            check,
            follow_up: follow_up.into(),
            metric: String::new(),
            evidence,
        },
    ))
}

fn usable(q: &mut Observation, task: &Task) -> bool {
    let metric = task
        .scope
        .as_ref()
        .and_then(|s| s.metric)
        .unwrap_or("outcome");
    q.metric = metric.into();
    q.follow_up.push_str(match metric {
        "elapsed_time" => " Time the whole path.",
        "peak_bytes" => " Measure peak live storage.",
        "throughput" => " Count completed requests per second.",
        _ => "",
    });
    if !fits(&q.check, &q.follow_up, &q.evidence, 64) {
        q.evidence.retain(|e| e.role != "separate_call");
    }
    fits(&q.check, &q.follow_up, &q.evidence, 64)
}

// Only spend forwarding work on an explicit entry or a named file. An
// open survey already considers the matched consumers in their own file.
fn entries(g: &Graph<'_>, task: &Task, selected: Option<Site>) -> Vec<Site> {
    if let Some(s) = selected {
        return vec![s];
    }
    let mut out = Vec::new();
    let Some(scope) = &task.scope else { return out };
    if task.anchor.is_none() && scope.paths.is_empty() {
        return out;
    }
    for (file, doc) in g.snapshot.files.iter().enumerate() {
        let sy = &doc.entry.syntax;
        let named = if task.anchor.is_some() {
            task.raw == doc.path && scope.includes(&doc.path)
        } else {
            scope.paths.contains(&doc.path)
        };
        if !named || doc.text_only || sy.incomplete || sy.imports.is_empty() {
            continue;
        }
        for (function, f) in sy.functions.iter().enumerate() {
            if f.calls.len() <= routes::BREADTH
                && f.calls.iter().any(|c| {
                    c.returned
                        && c.receiver.is_none()
                        && sy.imports.iter().any(|b| b.local == c.name)
                })
            {
                out.push(Site { file, function });
                if out.len() == routes::BREADTH {
                    return out;
                }
            }
        }
    }
    out
}

pub(super) fn find(
    g: &Graph<'_>,
    task: &Task,
    selected: Option<Site>,
    comparison: Option<(Site, Site)>,
) -> Option<Observation> {
    let scope = task.scope.as_ref()?;
    let files = selected.map_or(0..g.snapshot.files.len(), |s| s.file..s.file + 1);
    let mut budget = RELATION_BUDGET;
    let mut best = None;
    for file in files {
        let d = &g.snapshot.files[file];
        if d.entry.syntax.incomplete
            || !scope.includes(&d.path)
            || selected.is_none() && task.anchor.is_some() && task.raw != d.path
        {
            continue;
        }
        for r in d.entry.syntax.relations.iter().filter(|r| relevant(r)) {
            if budget == 0 {
                return best.map(|(_, q)| q);
            }
            budget -= 1;
            let Some((rank, mut q)) = compare(g, file, r, selected, comparison) else {
                continue;
            };
            if let Some(s) = selected {
                let (lo, hi) = selection(g, s, task);
                if !q
                    .evidence
                    .iter()
                    .any(|e| e.line <= hi && e.end_line.unwrap_or(e.line) >= lo)
                {
                    continue;
                }
            }
            if best.as_ref().is_none_or(|(score, _)| rank > *score) && usable(&mut q, task) {
                if rank == 6 {
                    return Some(q);
                }
                best = Some((rank, q));
            }
        }
    }
    if let Some((_, q)) = best {
        return Some(q);
    }
    // An exact forwarding entry can also reach a compared intake. Reuse
    // the normal walk so aliases and uncertain imports get the same veto.
    for s in entries(g, task, selected) {
        let f = g.function(s);
        if f.calls.len() > routes::BREADTH
            || !f.calls.iter().any(|c| c.returned)
            || !routes::declared(g, s)
        {
            continue;
        }
        let (lo, hi) = selection(g, s, task);
        let named = selected
            .is_none()
            .then(|| task.selected(&trail::anchor(g.doc(s), f)));
        for (target, via) in routes::walk(g, s, named.as_ref().unwrap_or(task)).reached {
            let [edge] = via.as_slice() else { continue };
            let c = g.call(*edge);
            if !c.returned || !(lo..=hi).contains(&c.line) || c.receiver.is_some() || c.deferred {
                continue;
            }
            let from = g.doc(s);
            for rel in g
                .doc(target)
                .entry
                .syntax
                .relations
                .iter()
                .filter(|r| relevant(r))
            {
                if budget == 0 {
                    return best.map(|(_, q)| q);
                }
                budget -= 1;
                let Some((rank, mut q)) = compare(g, target.file, rel, Some(target), comparison)
                else {
                    continue;
                };
                let mut proof = routes::support(g, *edge);
                if s.file != target.file && !proof.iter().any(|e| e.role == "import") {
                    let imp = from
                        .entry
                        .syntax
                        .imports
                        .iter()
                        .find(|i| i.local == c.name)?;
                    proof.push(from.cite(imp.line, &c.name, "import"));
                }
                proof.push(cite(g, *edge, "entry_call"));
                q.evidence.retain(|e| {
                    e.role != "separate_call" || e.path != from.path || e.line != c.line
                });
                q.evidence.splice(..0, proof);
                if best.as_ref().is_none_or(|(score, _)| rank > *score) && usable(&mut q, task) {
                    best = Some((rank, q));
                }
            }
        }
    }
    best.map(|(_, q)| q)
}
