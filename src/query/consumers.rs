//! Look for a second demand on the same producer. One projected field is
//! evidence about one caller, never permission to weaken a shared service.
use super::{Edge, Graph, Site, conditions, experiment, routes};
use crate::{
    facts::OutputUse,
    model::{Evidence, Observation},
};

fn field<'a>(g: &Graph<'a>, e: Edge) -> Option<(&'a str, u32)> {
    let h = g.function(e.owner).handoff.as_ref()?;
    let c = g.call(e);
    let OutputUse::Member(name) = &h.output else {
        return None;
    };
    (h.producer.0 == c.name && h.producer.1 == c.line && experiment::label(name))
        .then_some((name, h.line))
}

/// Keep the observed replacement tied to the reader of this exact call.
/// A neighboring invocation, or another call on the same line, is not a
/// handoff. Re-resolve both ends, including aliases, on the current bytes.
pub(super) fn reader(
    g: &Graph<'_>,
    edge: Edge,
    producer: Site,
    alternative: Site,
) -> Option<(Site, [Evidence; 2])> {
    let owner = edge.owner;
    let h = g.function(owner).handoff.as_deref()?;
    let OutputUse::Argument(name) = &h.output else {
        return None;
    };
    if experiment::bind_call(g, owner, &h.producer.0, h.producer.1, None, true)
        != Some((edge, producer))
    {
        return None;
    }
    let (_, reader) = experiment::bind_call(g, owner, name, h.line, None, true)?;
    if [producer, alternative].contains(&reader) {
        return None;
    }
    Some((
        reader,
        [
            g.doc(owner).cite(h.line, name, "consumer_call"),
            g.cite(reader, g.function(reader).start, "consumer"),
        ],
    ))
}

/// Prefer an actual different requirement over an unrelated similarly named
/// producer. Only the selected site has any measurement attached to it.
pub(super) fn contrast(g: &Graph<'_>, edge: Edge, producer: Site, question: &mut Observation) {
    let mine = field(g, edge).map(|v| v.0);
    let gate = question.evidence.iter().find_map(|e| {
        (matches!(
            e.role.as_str(),
            "producer_condition" | "reported_condition" | "next_condition"
        ) && e.path == g.doc(producer).path
            && e.symbol == g.function(producer).name)
            .then(|| conditions::supplied(g, edge, producer, e.line).map(|value| (e.line, value)))?
    });
    if mine.is_none() && gate.is_none() {
        return;
    }
    for other in g.nearby_callers(producer).take(routes::BREADTH) {
        let caller = other.owner;
        let different = field(g, other).filter(|(theirs, _)| mine.is_some_and(|s| s != *theirs));
        let opposite = gate
            .is_some_and(|(line, v)| conditions::supplied(g, other, producer, line) == Some(!v));
        let name = &g.function(caller).name;
        if caller == edge.owner
            || (!opposite && different.is_none())
            || !experiment::label(name)
            || !routes::eligible(g, caller)
        {
            continue;
        }
        let c = g.call(other);
        // Require the same independently resolved declaration, including
        // import aliases. Do not attach controls through an unreported hop.
        if experiment::bind_call(g, caller, &c.name, c.line, None, false) != Some((other, producer))
        {
            continue;
        }
        let mut extra = Vec::new();
        let check = if opposite {
            extra.push(g.cite(caller, c.line, "opposite_call"));
            format!(
                "{name} passes the opposite flag. Test both paths. Would specializing this caller preserve the other caller's effects and errors?"
            )
        } else if let Some((theirs, read)) = different {
            if c.line != read {
                extra.push(g.cite(caller, c.line, "other_call"));
            }
            extra.push(g.doc(caller).cite(read, theirs, "other_read"));
            format!(
                "{name} reads .{theirs}. Test both callers separately and together. Can they share work without losing either result?"
            )
        } else {
            continue;
        };
        if extend(question, &check, &extra) {
            break;
        }
    }
}

pub(super) fn extend(question: &mut Observation, text: &str, more: &[Evidence]) -> bool {
    let count = question.evidence.len();
    let follow = format!("{} {text}", question.follow_up);
    question.evidence.extend_from_slice(more);
    if !experiment::fits(&question.check, &follow, &question.evidence, 64) {
        question.evidence.truncate(count);
        return false;
    }
    question.follow_up = follow;
    true
}
