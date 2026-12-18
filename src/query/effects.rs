//! One source-backed question about a later reader. A shared lexical
//! receiver is a reason to test a sequence, not proof of shared identity.
use super::{
    Edge, Graph, Site,
    experiment::{bind_call, label},
    routes,
};
use crate::model::Evidence;

pub(super) fn compare(
    g: &Graph<'_>,
    file: usize,
    positions: [(usize, usize); 3],
    selected: Option<Site>,
    proof: &mut Vec<Evidence>,
) -> Option<(u8, String, String)> {
    let edge = |(function, index): (usize, usize)| {
        let owner = Site { file, function };
        let f = g
            .snapshot
            .files
            .get(file)?
            .entry
            .syntax
            .functions
            .get(function)?;
        let call = f.calls.get(index)?;
        (routes::eligible(g, owner) && label(&f.name) && label(&call.name))
            .then_some(Edge { owner, index })
    };
    let [before, after, reader] = positions.map(edge);
    let (a, b, r) = (before?, after?, reader?);
    if selected.is_some_and(|s| ![a.owner, b.owner, r.owner].contains(&s)) {
        return None;
    }
    let (first, second, used) = (g.call(a), g.call(b), g.call(r));
    let member = |e| {
        let (_, field) = g.call(e).receiver.as_ref()?.split_once('.')?;
        label(field).then_some(field)
    };
    let (left, right) = (member(a)?, member(b)?);
    if member(r)? != right || left == right {
        return None;
    }
    let doc = g.doc(a.owner);
    proof.push(doc.cite(first.line, &first.name, "first_effect"));
    let via = if a.owner != b.owner {
        // The parser records a possible one-method relay. Rebind the call
        // with normal receiver, dispatch, argument and ambiguity checks.
        let relay = edge((a.owner.function, a.index + 1))?;
        let c = g.call(relay);
        if bind_call(g, a.owner, &c.name, c.line, None, false)? != (relay, b.owner) {
            return None;
        }
        proof.push(doc.cite(c.line, &c.name, "effect_call"));
        proof.push(g.cite(b.owner, g.function(b.owner).start, "effect_method"));
        format!(" via {}", c.name)
    } else {
        String::new()
    };
    proof.push(doc.cite(second.line, &second.name, "second_effect"));
    proof.push(doc.cite(used.line, &used.name, "effect_reader"));
    let (change, check) = (&g.function(a.owner).name, &g.function(r.owner).name);
    let usage = if used.returned { "returns" } else { "assigns" };
    Some((
        2,
        format!(
            "{change} calls {left}.{} before {right}.{}{via}. {check} {usage} the result of {right}.{}. Could one owner keep both paths consistent?",
            first.name, second.name, used.name
        ),
        format!(
            "Verify the receivers and call order. Run {check}, make the change, then repeat {check} from two views. Fail between the calls and retry. Compare deriving the result on read with updating it on change. Check stale values and retained state."
        ),
    ))
}
