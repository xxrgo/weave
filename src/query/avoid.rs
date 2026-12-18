//! Try removing the work at a caller before optimizing the selected helper.
//! These are bounded lexical counterfactuals. Effects, values and cost are unknown.
use super::{Edge, Finding, Graph, Site, compact, identifier_present, reuse, text, through};

const MAX_CALLERS: usize = 32;
const MAX_LOCAL_CALLS: usize = 64;
const MAX_BODY: usize = 16 << 10;

fn identifier(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_alphabetic())
        && s.chars().all(|c| c == '_' || c.is_alphanumeric())
}

fn parameter(params: &str, arg: &str) -> bool {
    identifier(arg)
        && params.split(',').any(|p| {
            let name = p.split(':').next().unwrap_or("").trim();
            name.strip_prefix("mut ").unwrap_or(name) == arg
        })
}

/// Require a simple parameter, no visible rebinding and no other mention
/// from the loop header onward. An aliased object can still change.
fn batch(g: &Graph<'_>, edge: Edge) -> Option<u32> {
    let call = g.call(edge);
    let line = call.loop_line?;
    // A first-use guard may already limit this call to one evaluation.
    if call.guards.iter().any(|&at| at >= line) || call.args.is_empty() || call.args.len() > 4 {
        return None;
    }
    let f = g.function(edge.owner);
    let params = through::parameters(g, edge.owner)?;
    let body = g.doc(edge.owner).range(line, f.end);
    if body.len() > MAX_BODY {
        return None;
    }
    for arg in &call.args {
        if !parameter(params, arg)
            || f.writes.iter().any(|(_, n)| n == arg)
            || text::occurrences(body, arg).take(2).count() != 1
        {
            return None;
        }
    }
    Some(line)
}

/// The next decision must be a simple flag on a different parameter. Do
/// not treat a check of the returned value as a way of avoiding that call.
fn independent_exit(g: &Graph<'_>, edge: Edge) -> Option<u32> {
    let call = g.call(edge);
    if call.region != 0 || call.loop_line.is_some() || !call.guards.is_empty() {
        return None;
    }
    let owner = g.function(edge.owner);
    let doc = g.doc(edge.owner);
    let at = call.line;
    let line = at + 1;
    if !owner.guards.contains(&line)
        || !g.condition(edge.owner, line)
        || owner.calls.iter().filter(|c| c.line == at).count() != 1
    {
        return None;
    }
    let mut writes = owner.writes.iter().filter(|(n, _)| *n == at);
    let result = &writes.next()?.1;
    if writes.next().is_some() {
        return None;
    }
    let guard = doc.line(line).strip_prefix("if")?;
    if !guard.starts_with([' ', '(']) {
        return None;
    }
    let flag = guard
        .trim()
        .trim_end_matches([':', '{'])
        .trim()
        .trim_matches(['(', ')'])
        .trim();
    let flag = flag
        .strip_prefix("not ")
        .or_else(|| flag.strip_prefix('!'))
        .unwrap_or(flag)
        .trim();
    if !parameter(through::parameters(g, edge.owner)?, flag)
        || result == flag
        || call.args.iter().any(|a| identifier_present(a, flag))
        || owner.writes.iter().any(|(n, k)| *n <= line && k == flag)
    {
        return None;
    }
    let exit = line + 1;
    if !owner.exits.contains(&exit)
        || identifier_present(doc.line(exit), result)
        || owner.calls.iter().any(|c| c.line >= line && c.line <= exit)
        || !["return", "raise", "throw"]
            .iter()
            .any(|s| doc.line(exit).starts_with(s))
    {
        return None;
    }
    Some(line)
}

fn examine(g: &Graph<'_>, edge: Edge, helper: Site) -> Option<Finding> {
    let owner = edge.owner;
    let call = g.call(edge);
    if owner == helper
        || call.deferred
        || reuse::common_name(&call.name)
        || [owner, helper]
            .into_iter()
            .any(|s| g.test_only(s) || g.doc(s).entry.syntax.incomplete)
        || g.function(owner).calls.len() > MAX_LOCAL_CALLS
        || g.single_target(owner, &call.name) != Some(helper)
        || !through::bound(g, edge, helper)
    {
        return None;
    }
    let caller = compact(&g.function(owner).name, 54);
    let callee = compact(&call.name, 54);
    let (role, control, at, summary, alternative, objection, check) = if let Some(line) =
        batch(g, edge)
    {
        (
            "batch_call",
            "loop",
            line,
            format!(
                "Could {caller} evaluate {callee} once per batch? Its loop passes only caller parameters with no other visible use in the loop."
            ),
            format!(
                "Compare lazy first-use evaluation with calling {callee} per item. Keep the empty path free of new work."
            ),
            "Stable argument spelling cannot rule out mutations, hidden state, fresh objects or observable effects.",
            format!(
                "Count {callee} calls and distinct inputs in {caller} for empty, single and many items. Compare results, identity, error timing and effects. Reject sharing if any differ."
            ),
        )
    } else {
        let line = independent_exit(g, edge)?;
        (
            "avoidable_call",
            "later_guard",
            line,
            format!(
                "{caller} calls {callee} immediately before an early exit controlled by a separate input."
            ),
            format!(
                "Test whether {caller} can decide the exit first and skip {callee} on that path."
            ),
            "The call may intentionally raise errors or produce required effects even when its result is unused.",
            format!(
                "Exercise both outcomes at line {line}, including a failing {callee}. Reject reordering if the returned value, errors or effect order change."
            ),
        )
    };
    let mut evidence = vec![
        g.cite(owner, g.function(owner).start, "target"),
        g.doc(owner).cite(call.line, &call.name, role),
        g.cite(owner, at, control),
        g.cite(helper, g.function(helper).start, "candidate_definition"),
    ];
    if let Some(check) = g.assertion(owner) {
        evidence.push(check);
    }
    Some(
        Finding {
            kind: "probe".into(),
            standing: "question".into(),
            summary,
            alternative,
            objection: objection.into(),
            check,
            evidence,
            ..Finding::default()
        }
        .finish(),
    )
}

pub(super) fn can_examine(f: &crate::facts::Function, c: &crate::facts::Call) -> bool {
    !c.deferred
        && !reuse::common_name(&c.name)
        && (c.loop_line.is_some() || f.guards.contains(&(c.line + 1)))
}

/// When following a delegation, stay inside the operation actually reached.
pub(super) fn local(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let f = g.function(site);
    if f.calls.len() <= MAX_LOCAL_CALLS {
        for (index, c) in f.calls.iter().enumerate() {
            if !can_examine(f, c) {
                continue;
            }
            if let Some(helper) = g.single_target(site, &c.name)
                && let Some(hit) = examine(g, Edge { owner: site, index }, helper)
            {
                return Some(hit);
            }
        }
    }
    None
}

/// An agent can have either end of a call already open. Ignore an unbounded
/// fan-in rather than guessing which invocation matters from traversal order.
pub(super) fn find(g: &Graph<'_>, site: Site) -> Option<Finding> {
    if let Some(hit) = local(g, site) {
        return Some(hit);
    }
    if g.callers.get(g.function(site).name.as_str())?.len() > MAX_CALLERS {
        return None;
    }
    let mut candidates = g.incoming(site).filter_map(|edge| examine(g, edge, site));
    let hit = candidates.next()?;
    candidates.next().is_none().then_some(hit)
}
