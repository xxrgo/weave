//! Independent ways to expose a selection. Keep the evidence on both sides
//! and ask which responsibilities survive a proposed consolidation.
use super::{Finding, Graph, Site, Task, scan};
use crate::facts::YieldForm;

fn in_range(task: &Task, line: u32) -> bool {
    task.location()
        .is_none_or(|(_, lo, hi)| (lo..=hi).contains(&line))
}

fn selection(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    let f = g.function(s);
    let a = f.selection_form.as_ref()?;
    if !a.returns.iter().any(|&l| in_range(task, l)) {
        return None;
    }
    let mut peers = g
        .doc(s)
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let b = t.selection_form.as_ref()?;
            if a.digest != b.digest || a.calls == b.calls || f.name == t.name || t.is_test {
                return None;
            }
            let (call, lookup) = if a.calls { (f, t) } else { (t, f) };
            let args = lookup.lexical_params.as_ref()?;
            if args.is_empty() || !call.lexical_params.as_ref()?.starts_with(args) {
                return None;
            }
            Some((
                Site {
                    file: s.file,
                    function: i,
                },
                b,
                call,
                lookup,
            ))
        });
    let (peer, b, call, lookup) = peers.next()?;
    if peers.next().is_some() || g.test_only(peer) {
        return None;
    }
    let mut proof = vec![];
    for (site, form, role) in [(s, a, "target"), (peer, b, "alternative_definition")] {
        proof.push(g.cite(site, g.function(site).start, role));
        for &line in &form.returns {
            proof.push(g.cite(
                site,
                line,
                if form.calls {
                    "invoke_selected"
                } else {
                    "return_selected"
                },
            ))
        }
    }
    Some(scan::question(
        "selection_pair",
        format!(
            "{} invokes the selected values. {} returns them. Their guarded bodies match after separating the return calls.",
            call.name, lookup.name
        ),
        "Try sharing just the selection. A caller that needs the selected object may avoid constructing an instance.",
        "Matching control syntax cannot prove matching bindings. Argument evaluation, plugins, cache mutation and failure timing can differ.",
        "Compare each successful path and a miss, cold and warm. Check selected identity, forwarded options, ordered effects and exceptions.",
        proof,
    ))
}
fn representations(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    let root = g.function(s);
    let functions = &g.doc(s).entry.syntax.functions;
    let owner = root.owner.as_ref()?;
    let mut candidates = vec![];
    for (i, f) in functions.iter().enumerate() {
        if f.owner.as_ref() != Some(owner) || f.is_test || f.yielded.len() != 1 {
            continue;
        }
        let site = Site {
            file: s.file,
            function: i,
        };
        let form = &f.yielded[0];
        if form.whole && !super::outputs::container(g, site, "list") {
            continue;
        }
        if !super::routes::eligible(g, site) || f.signature.as_ref().is_none_or(|sig| !sig.instance)
        {
            continue;
        }
        candidates.push((site, form));
        if candidates.len() > 32 {
            return None;
        }
    }
    let mut choice = None;
    for &(a, x) in &candidates {
        for &(b, y) in &candidates {
            if x.whole == y.whole
                || x.source != y.source
                || g.function(a).name == g.function(b).name
            {
                continue;
            }
            let mut proof = vec![];
            if s != a {
                if s == b
                    || !x.whole
                    || !super::outputs::container(g, s, "dict")
                    || root
                        .lexical_params
                        .as_ref()
                        .and_then(|p| p.first())
                        .is_none_or(|v| v != "self")
                    || !root.yielded.is_empty()
                    || root.calls.len() > 32
                    || root.writes.iter().any(|(_, n)| n == "self")
                {
                    continue;
                }
                let via = |target| {
                    let mut calls = root.calls.iter().filter(|c| {
                        !c.deferred
                            && c.receiver.as_deref() == Some("self")
                            && c.name == g.function(target).name
                            && c.args.is_empty()
                            && c.consumption.as_ref().is_some_and(|v| {
                                v.returned
                                    && v.wrapper
                                        .as_ref()
                                        .is_some_and(|w| w.0 == "dict" && w.2 == 1)
                            })
                    });
                    let c = calls.next()?;
                    calls.next().is_none().then_some(c.line)
                };
                let (Some(first), Some(second)) = (via(a), via(b)) else {
                    continue;
                };
                if !in_range(task, first) && !in_range(task, second) {
                    continue;
                }
                proof.push(g.cite(s, first, "via_call"));
                proof.push(g.cite(s, second, "via_call"));
            } else if !in_range(task, x.at) && !in_range(task, x.input) {
                continue;
            }
            let mut add = |site, form: &YieldForm, role| {
                proof.push(g.cite(site, g.function(site).start, role));
                proof.push(g.cite(
                    site,
                    form.at,
                    if form.whole {
                        "all_values"
                    } else {
                        "first_value"
                    },
                ))
            };
            add(a, x, "target");
            add(b, y, "alternative_definition");
            if choice.is_some() {
                return None;
            }
            let (whole, first) = if x.whole { (a, b) } else { (b, a) };
            choice = Some(scan::question(
                "representation",
                format!(
                    "{} yields a list per key while {} indexes element zero. Both loops use the same source expression.",
                    g.function(whole).name,
                    g.function(first).name
                ),
                "Check whether the grouped producer already preserves the required multiplicity before reconstructing it downstream.",
                "Overrides or guards can select other behavior. Copies, empty groups, iteration order and element identity matter.",
                "Pass repeated keys, an empty group and mutable values. Compare output order and errors. Mutate the returned collection and check the original.",
                proof,
            ))
        }
    }
    choice
}
pub(super) fn find(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    if g.doc(s).entry.syntax.incomplete || !g.doc(s).path.ends_with(".py") || g.test_only(s) {
        return None;
    }
    selection(g, s, task)
        .or_else(|| mapping(g, s, task))
        .or_else(|| recovery(g, s, task))
        .or_else(|| representations(g, s, task))
}

/// A stored constructor argument is expanded into a new mapping and
/// supplied as a value. The keys and the consumer's policy are unknown.
fn mapping(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    let f = g.function(s);
    if f.expanded.is_empty() || f.name == "__init__" {
        return None;
    }
    let mut constructors = g
        .doc(s)
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter(|(_, t)| t.owner == f.owner && t.name == "__init__");
    let (function, ctor) = constructors.next()?;
    if constructors.next().is_some() {
        return None;
    }
    for (attr, name, line) in &f.expanded {
        let mut stores = ctor.stored.iter().filter(|(n, _, _)| n == attr);
        let Some((_, _, at)) = stores.next() else {
            continue;
        };
        if stores.next().is_some() || f.writes.iter().filter(|(_, n)| n == name).count() != 1 {
            continue;
        }
        if let Some(call) = f.calls.iter().find(|c| {
            c.line > *line
                && !c.deferred
                && c.args.iter().any(|n| n == name)
                && (in_range(task, *line) || in_range(task, c.line))
        }) {
            return Some(scan::question(
                "mapping",
                format!(
                    "{} expands self.{attr} into a mapping passed to {}. Its constructor has a store from an input.",
                    f.name, call.name
                ),
                "Check whether the consumer accepts every stored key. Consider projecting only the supported fields at this boundary while keeping the original for other readers.",
                "The stored mapping may have changed. Filtering in place can corrupt shared state or discard information needed to replay earlier inputs.",
                "Replay a historical input with an extra key and one with a conflicting key. Verify precedence, errors, the original mapping and a second reconstruction.",
                vec![
                    g.cite(s, f.start, "target"),
                    g.cite(
                        Site {
                            file: s.file,
                            function,
                        },
                        *at,
                        "stored_input",
                    ),
                    g.cite(s, *line, "mapping_expansion"),
                    g.cite(s, call.line, "consumer_call"),
                ],
            ));
        }
    }
    None
}
fn recovery(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    let f = g.function(s);
    let lines = f.recovery?;
    if !lines.iter().any(|l| in_range(task, *l)) {
        return None;
    }
    let mut proof = vec![g.cite(s, f.start, "target")];
    for (line, role) in lines
        .into_iter()
        .zip(["acquire", "iteration", "handler", "reraise"])
    {
        proof.push(g.cite(s, line, role))
    }
    Some(scan::question(
        "recovery",
        format!(
            "{} acquires a context before iteration. A handler inside the loop has a conditional and a bare raise.",
            f.name
        ),
        "Decide separately which acquisition failures mean no result and which item failures must propagate.",
        "Moving a catch around the whole operation can conceal partial work, permission errors or failures during cleanup.",
        "Fail acquisition, the second item and release independently. Compare exception types, partial results, order and cleanup counts.",
        proof,
    ))
}
