//! A bounded output can be preceded by unbounded construction. Look for
//! local producers separately from the cost of ordering their output.
use super::{Finding, Graph, Site, scan};
use crate::facts::Pack;

pub(super) fn find(g: &Graph<'_>, s: Site) -> Option<Finding> {
    let f = g.function(s);
    if g.pack(s) != Pack::JavaScript
        || f.owner.is_none()
        || f.calls.len() > 128
        || g.doc(s).entry.syntax.incomplete
        || g.test_only(s)
    {
        return None;
    }
    let (end, cut) =
        f.calls.iter().enumerate().find(|(_, c)| {
            c.name == "slice" && c.args.len() == 2 && c.args[0] == "0" && !c.deferred
        })?;
    let rows = cut.receiver.as_deref()?;
    if rows.is_empty() || !rows.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let (start, order) = f.calls[..end]
        .iter()
        .enumerate()
        .rev()
        .find(|(_, c)| c.name == "sort" && c.receiver == cut.receiver && !c.deferred)?;
    if order.line >= cut.line
        || f.writes
            .iter()
            .any(|(line, name)| name == rows && order.line < *line && *line < cut.line)
    {
        return None;
    }
    let before = &f.calls[..start];
    let mut proof = vec![
        g.cite(s, f.start, "target"),
        g.cite(s, order.line, "ordering"),
        g.cite(s, cut.line, "selection"),
    ];
    // Restrict candidates to the same declaration and a visible assignment.
    // A conditional initializer can use several producers. Do not pick a branch.
    let line = f
        .writes
        .iter()
        .filter(|(l, n)| n == rows && *l < order.line)
        .map(|(l, _)| *l)
        .max()?;
    if let Some(stage) = before
        .iter()
        .rev()
        .find(|c| c.line >= line && !c.deferred && c.args.iter().any(|a| a == rows))
    {
        proof.push(g.cite(s, stage.line, "intermediate_call"));
    }
    for c in before
        .iter()
        .filter(|c| c.line >= line && !c.deferred && c.receiver.as_deref() == Some("this"))
    {
        // Exclude unrelated statements between construction and sorting.
        let doc = g.doc(s);
        if c.line - line > 24
            || (c.line > line && !doc.line(c.line).starts_with(['?', ':']))
            || doc
                .range(line, c.line)
                .split_once(';')
                .is_some_and(|(_, rest)| !rest.trim().is_empty())
        {
            continue;
        }
        let Some(sites) = g.definitions.get(&c.name) else {
            continue;
        };
        if sites.len() > 64 {
            continue;
        }
        let mut candidates = sites
            .iter()
            .copied()
            .filter(|t| t.file == s.file && g.function(*t).owner == f.owner);
        let Some(t) = candidates.next() else { continue };
        if candidates.next().is_some() || g.test_only(t) {
            continue;
        }
        let p = g.function(t);
        if p.end - p.start > 512 {
            continue;
        }
        let Some(name) = g
            .doc(t)
            .range(p.start, p.end)
            .lines()
            .rev()
            .map(str::trim)
            .find_map(|l| l.trim_end_matches(';').strip_prefix("return "))
        else {
            continue;
        };
        let Some(push) = p
            .calls
            .iter()
            .find(|a| a.name == "push" && a.receiver.as_deref() == Some(name))
        else {
            continue;
        };
        proof.push(g.cite(s, c.line, "producer_call"));
        proof.push(g.cite(t, push.line, "materialization"));
        if proof.len() >= 7 {
            break;
        }
    }
    if !proof.iter().any(|e| e.role == "producer_call") {
        return None;
    }
    Some(scan::question(
        "ranked_prefix",
        format!(
            "{} has a possible array producer before sort and slice(0, …) on the same named receiver.",
            f.name
        ),
        "Compare bounded selection with avoiding construction. Can the producer process distinct inputs once and expand only winning identities?",
        "Confirm which branch feeds this slice and whether both operations run. Equal values may have different weights, mutable results or effects.",
        "Count rows, distinct inputs and returned items. Compare full requests including index cost on duplicates and unique inputs. Check ties, identity, invalidation, errors, concurrent readers and peak memory.",
        proof,
    ))
}

/// Keep a concrete challenge only for an edited entry with the same
/// initial statements and a uniquely rebound, unchanged producer body.
pub(crate) fn remaining(
    base: &crate::snapshot::Snapshot,
    proposal: &crate::snapshot::Snapshot,
    hit: &Finding,
) -> Vec<crate::model::Evidence> {
    fn retained(
        base: &crate::snapshot::Snapshot,
        proposal: &crate::snapshot::Snapshot,
        hit: &Finding,
    ) -> Option<Vec<crate::model::Evidence>> {
        let at = hit.evidence.iter().find(|e| e.role == "target")?;
        let old = base.files.iter().find(|d| d.path == at.path)?;
        let new = proposal.files.iter().find(|d| d.path == at.path)?;
        if new.entry.syntax.incomplete || old.text == new.text {
            return None;
        }
        let locate = |e: &crate::model::Evidence| {
            let mut sources = old
                .entry
                .syntax
                .functions
                .iter()
                .filter(|f| f.name == e.symbol && f.start <= e.line && f.end >= e.line);
            let f = sources.next()?;
            let mut matches = new
                .entry
                .syntax
                .functions
                .iter()
                .filter(|n| n.owner == f.owner && n.name == f.name);
            let n = matches.next()?;
            if sources.next().is_some() || matches.next().is_some() || n.is_test {
                return None;
            }
            Some((f, n))
        };
        let (f, n) = locate(at)?;
        if old
            .range(f.start, f.end)
            .lines()
            .eq(new.range(n.start, n.end).lines())
        {
            return None;
        }
        let mut proof = vec![];
        for pair in hit.evidence.windows(2) {
            let (call, build) = (&pair[0], &pair[1]);
            if call.role != "producer_call" || build.role != "materialization" {
                continue;
            }
            let Some((before, after)) = locate(build) else {
                continue;
            };
            let line = n.start + call.line.checked_sub(f.start)?;
            if line > n.end
                || !old
                    .range(f.start, call.line)
                    .lines()
                    .eq(new.range(n.start, line).lines())
                || !old
                    .range(before.start, before.end)
                    .lines()
                    .eq(new.range(after.start, after.end).lines())
                || !n.calls.iter().any(|c| {
                    c.line == line
                        && c.name == after.name
                        && c.receiver.as_deref() == Some("this")
                        && !c.deferred
                })
            {
                continue;
            }
            proof.push(new.cite(line, &n.name, "producer_call"));
            proof.push(new.cite(
                after.start + (build.line - before.start),
                &after.name,
                "materialization",
            ));
        }
        Some(proof)
    }
    retained(base, proposal, hit).unwrap_or_default()
}
