//! Choose a control case on the selected path. Lexical arm boundaries can
//! rule out a poor follow-up without proving dispatch or path feasibility.
use super::{Edge, Graph, Site};
use crate::facts::Decision;

fn decision<'a>(g: &Graph<'a>, site: Site, line: u32) -> Option<&'a Decision> {
    let mut found = g.function(site).decisions.iter().filter(|d| d.line == line);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Only match a literal in the corresponding positional slot. A reassignment,
/// computed flag, keyword or forwarded value needs its own evidence.
pub(super) fn supplied(g: &Graph<'_>, edge: Edge, site: Site, line: u32) -> Option<bool> {
    let f = g.function(site);
    let (slot, positive) = decision(g, site, line)?.flag?;
    let key = f.signature.as_ref()?.parameters.get(slot)?;
    let call = g.call(edge);
    if f.writes.iter().any(|(_, n)| n == key)
        || call
            .args
            .iter()
            .any(|v| v.contains('=') || v.starts_with('*') || v.starts_with("..."))
    {
        return None;
    }
    let value = match (g.family(site), call.args.get(slot)?.as_str()) {
        (1, "True") | (0 | 2, "true") => true,
        (1, "False") | (0 | 2, "false") => false,
        _ => return None,
    };
    Some(value == positive)
}

pub(super) fn next(g: &Graph<'_>, site: Site, line: u32, outcome: Option<bool>) -> Option<u32> {
    let fixed = outcome.zip(decision(g, site, line));
    // Python elif clauses are siblings within a single if node. A true
    // clause skips the remaining alternatives of its nearest enclosing if.
    let chain_end = if matches!(fixed, Some((true, _)))
        && g.family(site) == 1
        && g.doc(site).line(line).starts_with("elif")
    {
        g.function(site)
            .decisions
            .iter()
            .filter(|p| p.then_end < line && line <= p.end)
            .map(|p| p.end)
            .min()
    } else {
        None
    };
    g.function(site).guards.iter().copied().find(|&n| {
        if n <= line || !g.condition(site, n) {
            return false;
        }
        let Some((yes, d)) = fixed else { return true };
        if n > d.then_end && chain_end.is_some_and(|end| n <= end) {
            return false;
        }
        let continues = if yes { !d.then_exits } else { !d.else_exits };
        if n <= d.end {
            // A closing brace can share a line with an else-if, or
            // with a following statement. Compare the full AST spans.
            // If line coordinates cannot distinguish them, omit the lead.
            if g.family(site) != 1 && (n == d.then_end || n == d.end) {
                let Some(other) = decision(g, site, n) else {
                    return false;
                };
                if other.end > d.end {
                    return continues;
                }
                return other.end > d.then_end && !yes;
            }
            return (n <= d.then_end) == yes;
        }
        continues
    })
}
