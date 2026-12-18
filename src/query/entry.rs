//! Resolve weak task language against local, inspectable evidence. A test
//! can identify a candidate operation. It cannot prove coverage or behavior.
use super::{Coverage, Edge, Finding, Graph, Site, Task, compact, words};
use crate::model::{Evidence, MAX_EVIDENCE};

/// A term in a path can support a verb in a function name. Seeing the very
/// same term twice is not independent corroboration.
pub(super) fn contextual(task: &Task, name: &str, path: &str) -> bool {
    if task.anchor.is_some() || task.words.len() < 2 {
        return false;
    }
    let terms = words(name);
    terms.intersection(&task.words).next().is_some()
        && words(path)
            .intersection(&task.words)
            .any(|t| !terms.contains(t))
}

fn matches_test(task: &Task, name: &str, path: &str) -> bool {
    let terms = words(name);
    let mut shared = terms.intersection(&task.words);
    let Some(one) = shared.next() else {
        return false;
    };
    let specific = |term: &str| {
        !task.needs_subject(term)
            && !matches!(
                term,
                "too" | "long" | "take" | "time" | "latency" | "error" | "fail" | "work"
            )
    };
    if let Some(two) = shared.next() {
        return specific(one) || specific(two) || shared.any(|t| specific(t));
    }
    words(path)
        .intersection(&task.words)
        .any(|t| t != one && (specific(t) || specific(one)))
}

pub(super) fn plausible(g: &Graph<'_>, edge: Edge, target: Site) -> bool {
    let from = g.doc(edge.owner);
    let to = g.doc(target);
    let call = g.call(edge);
    if !g.plausible_call(edge, target)
        || to.entry.syntax.incomplete
        || g.function(edge.owner)
            .signature
            .as_ref()
            .is_some_and(|sig| sig.parameters.contains(&call.name))
        || g.function(edge.owner)
            .writes
            .iter()
            .any(|(line, n)| *line <= call.line && n == &call.name)
    {
        return false;
    }
    // A same-named helper in the test module may be a mock.
    if g.definitions.get(call.name.as_str()).is_some_and(|sites| {
        sites
            .iter()
            .any(|s| s.file == edge.owner.file && *s != target)
    }) {
        return false;
    }
    edge.owner.file == target.file
        || from
            .entry
            .syntax
            .imports
            .iter()
            .any(|i| i.local == call.name)
}

/// Look only at parsed tests and calls inside an assertion. A competing
/// candidate cancels this route, even if it occurs later in file order.
pub(super) fn test_call(
    g: &Graph<'_>,
    task: &Task,
    selected: Option<Site>,
    coverage: &mut Coverage,
) -> Option<(Site, Evidence)> {
    if task.lookup
        || selected.is_none()
            && (task.asks_tests()
                || task.anchor.is_some()
                || !task.identifiers.is_empty()
                || task.words.len() < 2
                || task.words.len() > 48)
    {
        return None;
    }
    let mut choice: Option<(Site, Evidence)> = None;
    let mut matched = 0;
    for (file, doc) in g.snapshot.files.iter().enumerate() {
        if selected.is_some_and(|s| s.file != file)
            || doc.entry.syntax.incomplete
            || doc
                .path
                .split('/')
                .any(|s| matches!(s, "examples" | "benches" | "benchmarks" | "fixtures"))
        {
            continue;
        }
        let mut last = None;
        let mut relevant = false;
        for &(function, index) in &doc.entry.syntax.test_inputs {
            let owner = Site { file, function };
            let f = doc.entry.syntax.functions.get(function)?;
            if last != Some(function) {
                relevant = f.is_test
                    && selected
                        .map_or_else(|| matches_test(task, &f.name, &doc.path), |s| s == owner);
                last = Some(function);
            }
            if !relevant {
                continue;
            }
            matched += 1;
            if matched > 32 || f.calls.len() > 64 {
                coverage.note("test entry candidate limit");
                return None;
            }
            let c = f.calls.get(index)?;
            if task
                .location()
                .is_some_and(|(_, lo, hi)| !(lo..=hi).contains(&c.line))
            {
                continue;
            }
            if super::reuse::common_name(&c.name) || !g.definitions.contains_key(c.name.as_str()) {
                continue;
            }
            let edge = Edge { owner, index };
            let Some(target) = g.single_target(owner, &c.name) else {
                // A local mock or two declarations make the call uncertain.
                return None;
            };
            if !plausible(g, edge, target) {
                return None;
            }
            if let Some((existing, _)) = &choice {
                if *existing != target {
                    return None;
                }
            } else {
                // The callee name is safe to cite without copying a test
                // title, expectation, literal argument or source line.
                choice = Some((target, doc.cite(c.line, &c.name, "test_call")));
            }
        }
    }
    choice
}

/// Preserve the evidence that led from the request to the operation. The
/// caller must not silently lose that link to the presentation bound.
pub(super) fn attach(mut finding: Finding, cause: Evidence) -> Option<Finding> {
    if cause.role == "test_call" {
        finding
            .evidence
            .retain(|e| !(e.role == "assertion" && e.path == cause.path && e.line == cause.line));
        finding.summary = format!(
            "A matching test calls {} by name. {}",
            compact(&cause.symbol, 60),
            finding.summary
        );
        if finding.objection.is_empty() {
            finding.objection =
                "The expectation, setup or production path may explain the result.".into();
        }
        if !finding.check.is_empty() {
            finding.check.push(' ');
        }
        finding
            .check
            .push_str("Confirm the test exercises the requested path.");
    }
    if finding.evidence.len() >= MAX_EVIDENCE {
        let optional = finding
            .evidence
            .iter()
            .rposition(|e| e.role == "assertion" && !finding.check.contains(&e.symbol))?;
        finding.evidence.remove(optional);
    }
    finding.evidence.push(cause);
    Some(finding.finish())
}
