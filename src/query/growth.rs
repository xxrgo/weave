//! Rank a scaling experiment, never a predicted saving.
use super::{Finding, Graph, Site};
use crate::{
    facts::{Function, Growth, LoopWork},
    snapshot::Document,
};

pub(super) fn find(g: &Graph<'_>, site: Site) -> Option<Finding> {
    if g.test_only(site)
        || g.doc(site).entry.syntax.incomplete
        || g.doc(site).path.ends_with(".pyi")
    {
        return None;
    }
    local(g.doc(site), g.function(site), None).or_else(|| split(g, site))
}

pub(super) fn local(doc: &Document, f: &Function, scope: Option<(u32, u32)>) -> Option<Finding> {
    if f.is_test || f.name.starts_with("test_") {
        return None;
    }
    let fact = f.growth.iter().find(|fact| {
        scope.is_none_or(|(lo, hi)| {
            let lines = match fact.work {
                LoopWork::Membership { test, append } => [test, append],
                LoopWork::Join {
                    inner, comparison, ..
                } => [inner, comparison],
            };
            [f.start, fact.outer, lines[0], lines[1]]
                .iter()
                .any(|line| (lo..=hi).contains(line))
        })
    })?;
    Some(describe(
        doc,
        f,
        fact,
        vec![
            doc.cite(f.start, &f.name, "target"),
            doc.cite(fact.outer, &f.name, "outer_loop"),
        ],
    ))
}

fn describe(
    doc: &Document,
    f: &Function,
    fact: &Growth,
    mut evidence: Vec<crate::model::Evidence>,
) -> Finding {
    let Growth {
        input,
        collection,
        outer: _,
        work,
    } = fact;
    let cite = |line, role| doc.cite(line, &f.name, role);

    let (summary, alternative, objection, check) = match work {
        LoopWork::Membership { test, append } => {
            evidence.extend([cite(*test, "membership"), cite(*append, "append")]);
            (
                format!(
                    "The loop over {input} tests membership in {collection} and appends on misses."
                ),
                format!(
                    "Try a temporary index seeded from {collection}. Keep appends in first-seen order."
                ),
                "Membership may already be cheap or the collection small. Check equality, effects and extra memory before indexing.",
                "Time this path against the whole operation. At N and 2N count comparisons for all-new and duplicate inputs. Compare ordered results and peak memory.",
            )
        }
        LoopWork::Join {
            inner,
            comparison,
            left,
            right,
        } => {
            evidence.extend([cite(*inner, "inner_loop"), cite(*comparison, "key_match")]);
            (
                format!(
                    "The loop over {input} can revisit {collection} to compare {left} with {right}."
                ),
                format!("Try grouping {collection} by {right} once. Replay every match in order."),
                "A small or changing input, early exits, equality rules or extra memory can defeat grouping.",
                "Time this path against the whole operation. Count comparisons at N and 2N per input, then double both. Check duplicate keys, missing matches and effect order.",
            )
        }
    };
    Finding {
        kind: "growth".into(),
        standing: "question".into(),
        summary,
        alternative,
        objection: objection.into(),
        check: check.into(),
        evidence,
        ..Default::default()
    }
    .finish()
}

pub(super) fn focused(
    doc: &Document,
    selector: Option<&str>,
    scope: Option<(u32, u32)>,
) -> Option<Finding> {
    let functions = doc.focused_functions();
    let mut matches = functions.iter().filter(|f| {
        selector.is_some_and(|s| f.selected_by(s))
            || scope.is_some_and(|(lo, hi)| f.start <= lo && hi <= f.end)
    });
    let f = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    local(doc, f, scope).or_else(|| super::scan::local(doc, f, scope, true))
}

pub(super) fn with_span(hit: Finding, source: &crate::model::Evidence) -> Option<Finding> {
    let mut span = source.clone();
    span.basis = "syntax".into();
    span.symbol = hit
        .evidence
        .iter()
        .find(|e| {
            e.path == source.path
                && e.line >= source.line
                && e.line <= source.end_line.unwrap_or(source.line)
        })?
        .symbol
        .clone();
    super::entry::attach(hit, span)
}

// Only compare a pair at the entry itself. An inbound name match could
// belong to a completely different workload. Reserve one slot for a test
// or selected span even when there are two intervening return edges.
pub(super) fn compare(
    g: &Graph<'_>,
    site: Site,
    mut hit: Finding,
    repeated: Option<Finding>,
) -> Finding {
    if hit.evidence.len() + 3 > crate::model::MAX_EVIDENCE {
        return hit;
    }
    let Some(pair) = repeated.filter(|f| f.kind == "repeat") else {
        return hit;
    };
    let [a, b, definition, ..] = pair.evidence.as_slice() else {
        return hit;
    };
    if b.role != "second_call"
        || definition.role != "candidate_definition"
        || [a, b]
            .iter()
            .any(|e| e.symbol != g.function(site).name || e.path != g.doc(site).path)
    {
        return hit;
    }
    for e in [a, b] {
        let mut alt = e.clone();
        alt.role = "competing_call".into();
        hit.evidence.push(alt)
    }
    hit.check = format!(
        "Compare the two possible {} calls with the proposed change before sharing their result. {}",
        definition.symbol, hit.check
    );
    hit.finish()
}

// The outer iteration may pass its item into a helper that has no visible
// repeat of its own. Require both positional slots and an independent input.
fn split(g: &Graph<'_>, site: Site) -> Option<Finding> {
    use super::{Edge, through};
    let owner = g.function(site);
    if owner.passes.is_empty()
        || owner.calls.len() > 16
        || !through::eligible(g, site)
        || through::cyclic(g, site, &[])
    {
        return None;
    }
    owner.passes.iter().find_map(|pass| {
        let mut calls = owner.calls.iter().enumerate().filter(|(_, c)| {
            c.name == pass.callee && c.line == pass.line && c.loop_line == Some(pass.outer)
        });
        let (index, c) = calls.next()?;
        if calls.next().is_some() || c.receiver.is_some() {
            return None;
        }
        let edge = Edge { owner: site, index };
        let dest = g.single_target(site, &c.name)?;
        let f = g.function(dest);
        let step = f.step.as_ref()?;
        if step.item_slot != pass.item_slot
            || dest == site
            || !through::eligible(g, dest)
            || !through::bound(g, edge, dest)
            || through::cyclic(g, dest, &[edge])
        {
            return None;
        }
        let fact = Growth {
            outer: pass.outer,
            input: pass.input.clone(),
            collection: pass.collection.clone(),
            work: step.work.clone(),
        };
        let evidence = vec![
            g.cite(site, owner.start, "target"),
            g.cite(site, pass.outer, "outer_loop"),
            g.cite(site, pass.line, "per_item_call"),
            g.cite(dest, f.start, "per_item_definition"),
        ];
        let mut hit = describe(g.doc(dest), f, &fact, evidence);
        hit.summary = format!("Possible per-item call to {}. {}", f.name, hit.summary);
        hit.check = format!("Verify the binding and argument mapping. {}", hit.check);
        Some(hit)
    })
}
