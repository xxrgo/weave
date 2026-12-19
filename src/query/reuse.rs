//! Compare two production routes through one primitive. Keep the exception beside the lead.
use super::{Edge, Finding, Graph, Site, Task, compact};
use crate::facts::Pack;

pub(super) fn common_name(s: &str) -> bool {
    s.len() < 3
        || matches!(
            s,
            "new"
                | "get"
                | "set"
                | "add"
                | "log"
                | "debug"
                | "info"
                | "warn"
                | "error"
                | "trace"
                | "print"
                | "println"
                | "push"
                | "map"
                | "filter"
                | "collect"
                | "unwrap"
                | "expect"
                | "clone"
                | "default"
                | "to_string"
                | "len"
                | "str"
                | "int"
                | "float"
                | "list"
                | "dict"
                | "min"
                | "max"
                | "range"
                | "sum"
                | "main"
                | "assert"
                | "from"
                | "into"
                | "ok"
                | "as_ref"
                | "iter"
                | "next"
                | "append"
                | "format"
                | "join"
                | "is_some"
                | "is_none"
        )
}

fn gate(g: &Graph<'_>, edge: Edge) -> Option<u32> {
    let c = g.call(edge);
    let f = g.function(edge.owner);
    c.guards.last().copied().or_else(|| {
        f.guards.iter().rev().copied().find(|&at| {
            at < c.line
                && g.condition(edge.owner, at)
                && f.exits.iter().any(|&x| x >= at && x < c.line)
        })
    })
}

fn label(text: &str) -> String {
    // The caller can open the source location. Do not copy literal contents or
    // trailing comments into terminal output, HTML, or downstream agent data.
    let text = text.split(['{', '#', '/']).next().unwrap_or_default();
    let text = text.split(['\'', '"', '\x60']).next().unwrap_or_default();
    let text = text
        .split_once(':')
        .filter(|(_, t)| !t.starts_with(':'))
        .map(|v| v.0)
        .unwrap_or(text);
    compact(&text.split_whitespace().collect::<Vec<_>>().join(" "), 60)
}

fn arg_label(text: &str) -> String {
    if text.len() > 32
        || text.is_empty()
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-= :&".contains(c))
    {
        return "expression".to_owned();
    }
    compact(text, 32)
}

fn contrast(g: &Graph<'_>, a: Edge, b: Edge) -> (u32, String) {
    let ca = g.call(a);
    let cb = g.call(b);
    let mut details = vec![];
    let mut score = 0;
    let guards = [a, b].map(|e| gate(g, e).map(|line| label(g.doc(e.owner).line(line))));
    if guards[0] != guards[1] {
        let a = guards[0].as_deref().unwrap_or("no matching local guard");
        let b = guards[1].as_deref().unwrap_or("no matching local guard");
        details.push(format!("The guards differ ({a} / {b})."));
        score += 8;
    }
    if ca.args.len() != cb.args.len() {
        details.push(format!(
            "Argument counts differ ({} / {}).",
            ca.args.len(),
            cb.args.len()
        ));
        score += 3;
    } else if let Some((i, (x, y))) = ca
        .args
        .iter()
        .zip(&cb.args)
        .enumerate()
        .find(|(_, (x, y))| x != y)
    {
        let (x, y) = (arg_label(x), arg_label(y));
        let examples = if x != y {
            format!(" ({x} / {y})")
        } else {
            String::new()
        };
        details.push(format!("Argument {} differs{examples}.", i + 1));
        score += 4;
    }
    if ca.loop_line.is_some() != cb.loop_line.is_some() {
        details.push("Only one call is nested in a loop.".into());
        score += 3;
    }
    if details.is_empty() {
        details.push(
            "Matching call syntax does not establish equal inputs, effects or error handling."
                .into(),
        );
    }
    (score, details.join(" "))
}

fn compatible(g: &Graph<'_>, a: Edge, b: Edge, target: Site) -> bool {
    let fa = g.function(a.owner);
    let fb = g.function(b.owner);
    if g.test_only(a.owner)
        || g.test_only(b.owner)
        || fa.name == fb.name
        || target == a.owner
        || target == b.owner
        || !g.plausible_call(a, target)
        || !g.plausible_call(b, target)
        || g.pack(a.owner) != g.pack(b.owner)
    {
        return false;
    }
    [a.owner, b.owner, target]
        .iter()
        .all(|&s| !g.doc(s).entry.syntax.incomplete)
}

// An immutable borrow at the call site is common when one Rust caller
// owns its input and the other already has a reference. Without an
// independent contrast, this difference offers no reason to change policy.
fn borrow_only(g: &Graph<'_>, a: Edge, b: Edge) -> bool {
    fn value(s: &str) -> &str {
        s.strip_prefix('&')
            .map(str::trim_start)
            .filter(|name| {
                !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
            .unwrap_or(s)
    }
    let left = g.call(a);
    let right = g.call(b);
    g.pack(a.owner) == Pack::Rust
        && left.args != right.args
        && left.args.len() == right.args.len()
        && left
            .args
            .iter()
            .zip(&right.args)
            .all(|(x, y)| value(x) == value(y))
        && left.loop_line.is_some() == right.loop_line.is_some()
        && gate(g, a).is_none()
        && gate(g, b).is_none()
}

fn flag(value: &str) -> Option<bool> {
    match value {
        "True" | "true" => Some(true),
        "False" | "false" => Some(false),
        _ => None,
    }
}

pub(super) fn policy_candidate(f: &crate::facts::Function) -> bool {
    f.calls
        .iter()
        .any(|c| c.returned && !c.deferred && c.args.iter().any(|v| flag(v).is_some()))
}

// A shared helper alone is useful navigation. A broad comparison needs
// a specific observable difference to investigate at the two callers.
fn policy(g: &Graph<'_>, a: Edge, b: Edge, target: Site) -> Option<usize> {
    let left = g.call(a);
    let right = g.call(b);
    if !left.returned
        || !right.returned
        || left.args.len() != right.args.len()
        || ![a, b].iter().all(|e| {
            super::routes::eligible(g, e.owner) && super::routes::resolve(g, *e) == Ok(target)
        })
    {
        return None;
    }
    let mut pos = None;
    for (i, (x, y)) in left.args.iter().zip(&right.args).enumerate() {
        if x != y {
            if flag(x)? == flag(y)? || pos.is_some() {
                return None;
            }
            pos = Some(i + 1);
        }
    }
    pos
}

fn specific_contrast(g: &Graph<'_>, a: Edge, b: Edge, target: Site) -> bool {
    if ![a, b]
        .into_iter()
        .all(|e| super::routes::eligible(g, e.owner) && super::routes::resolve(g, e) == Ok(target))
    {
        return false;
    }
    let (left, right) = (g.call(a), g.call(b));
    let constant = |v: &str| {
        flag(v).is_some()
            || v.parse::<i64>().is_ok()
            || matches!(v, "None" | "null" | "undefined")
            || v.len() >= 2
                && v.starts_with(['\'', '"'])
                && v.as_bytes().last() == v.as_bytes().first()
    };
    let mut changed = left.args.iter().zip(&right.args).filter(|(x, y)| x != y);
    // A literal beside several unrelated changing payloads does not
    // establish a policy difference. Keep a controlled contrast or
    // distinct constants at a common position.
    let policy = if let Some((x, y)) = changed.next() {
        let comparable = |(x, y): (&String, &String)| constant(x) && constant(y);
        comparable((x, y))
            || match changed.next() {
                None => constant(x) || constant(y),
                Some(other) => comparable(other) || changed.any(comparable),
            }
    } else {
        false
    };
    policy
        || (left.returned
            && right.returned
            && left.args == right.args
            && (gate(g, a).is_some() != gate(g, b).is_some()))
}

pub(super) fn find(g: &Graph<'_>, site: Site, task: &Task) -> Option<Finding> {
    let f = g.function(site);
    if g.test_only(site) || task.lookup {
        return None;
    }
    let mut best = None;
    let broad = task.scope.is_some() && task.anchor.is_none();
    let mut consider = |a: Edge, b: Edge, target: Site| {
        if !compatible(g, a, b, target)
            || borrow_only(g, a, b)
            || (broad && policy(g, a, b, target).is_none())
            || (task.scope.is_some() && !broad && !specific_contrast(g, a, b, target))
        {
            return;
        }
        let (mut score, why) = contrast(g, a, b);
        score += (task.overlap(&g.function(b.owner).name).min(4) as u32) * 2;
        if g.assertion(b.owner).is_some() {
            score += 2
        }
        if g.assertion(target).is_some() {
            score += 1
        }
        if best.as_ref().is_none_or(|(s, _, _, _, _)| score > *s) {
            best = Some((score, a, b, target, why));
        }
    };
    // A named route points outward to a shared callee.
    for (index, c) in f.calls.iter().take(128).enumerate() {
        if common_name(&c.name) || g.callers.get(c.name.as_str()).is_none_or(|v| v.len() > 32) {
            continue;
        }
        let Some(target) = g.single_target(site, &c.name) else {
            continue;
        };
        let a = Edge { owner: site, index };
        for b in g.incoming(target) {
            consider(a, b, target);
        }
    }
    // A named primitive points inward to callers with different policies.
    if !common_name(&f.name) && g.single_target(site, &f.name) == Some(site) {
        let callers: Vec<_> = g
            .incoming(site)
            .filter(|e| !g.test_only(e.owner))
            .take(17)
            .collect();
        if callers.len() <= 16 {
            for (i, &a) in callers.iter().enumerate() {
                for &b in &callers[i + 1..] {
                    consider(a, b, site)
                }
            }
        }
    }
    let (_, a, b, target, why) = best?;
    let [left, right, callee] =
        [a.owner, b.owner, target].map(|s| compact(&g.function(s).name, 54));
    let mut evidence = vec![
        g.cite(a.owner, g.call(a).line, "call"),
        g.cite(b.owner, g.call(b).line, "peer_call"),
        g.cite(target, g.function(target).start, "candidate_definition"),
    ];
    for edge in [a, b] {
        if let Some(line) = gate(g, edge) {
            evidence.push(g.cite(edge.owner, line, "guard"));
        }
    }
    let mut check = if gate(g, a).is_some() || gate(g, b).is_some() {
        format!(
            "Vary the guard input across {left} and {right}. Reject sharing if it changes when {callee} runs, what it returns or which effects occur."
        )
    } else if g.call(a).loop_line.is_some() != g.call(b).loop_line.is_some() {
        format!(
            "Count {callee} calls for zero, one and many inputs. Compare results, errors and effect order before sharing."
        )
    } else {
        format!(
            "Trace both bindings to {callee}. Run {left} and {right} with equivalent inputs, then compare outputs, errors and effects on a boundary case."
        )
    };
    for s in [a.owner, b.owner, target] {
        if let Some(test) = g.assertion(s)
            && !evidence.iter().any(|e| e == &test)
        {
            if !evidence.iter().any(|e| e.role == "assertion") {
                check = format!("Start with {}. {check}", test.symbol);
            }
            evidence.push(test);
        }
    }
    if broad {
        let slot = policy(g, a, b, target)?;
        return Some(super::scan::question(
            "reuse",
            format!(
                "{left} and {right} return {callee} with opposite boolean values for argument {slot}."
            ),
            "Keep each caller's policy explicit until you verify the flag's effect.",
            &why,
            "Trace the flag inside the helper. Exercise each caller with matching input and compare output, errors and effects.",
            evidence,
        ));
    }
    Some(Finding {
        kind:"reuse".into(),standing:"hypothesis".into(),
        summary:format!("{left} and {right} both call {callee} by name."),
        alternative:format!("Check whether {callee} already does the shared work. Keep the policy at each caller."),
        objection:why, check,evidence,..Finding::default()
    }.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::fixture;
    #[test]
    fn independent_guard_and_argument_are_kept_with_the_claim() {
        let s = fixture(&[(
            "jobs.py",
            "def write_blob(text, force):\n    return text\ndef publish(text, owner):\n    if owner:\n        return write_blob(text, True)\ndef preview(text):\n    return write_blob(text, False)\n",
        )]);
        let g = Graph::new(&s);
        let f = find(
            &g,
            g.definitions["publish"][0],
            &Task::new("improve publish", None),
        )
        .unwrap();
        assert!(
            f.objection.contains("owner")
                && f.objection.contains("True")
                && f.objection.contains("False"),
            "{f:?}"
        );
        assert!(f.evidence.iter().any(|e| e.line == 4 && e.role == "guard"));
        assert!(
            f.evidence
                .iter()
                .any(|e| e.line == 7 && e.role == "peer_call")
        );
    }
}
