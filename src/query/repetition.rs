//! A direct call and a second route can perform the same operation on the
//! same input. Follow one explicit positional forwarding boundary, never aliases.
use super::{Edge, Finding, Graph, Site, Task, compact};

fn identifier(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn simple(s: &str) -> bool {
    s.len() <= 64 && (s.split("::").all(identifier) || s.parse::<i64>().is_ok())
}

/// Accept only simple positional signatures. Destructuring, defaults, receivers,
/// nested types and ambiguous declarations make this route ineligible.
fn parameters<'a>(g: &Graph<'a>, site: Site) -> Option<Vec<&'a str>> {
    let f = g.function(site);
    let snippet = g.doc(site).range(f.start, f.end.min(f.start + 8));
    let (_, tail) = snippet.split_once(&f.name)?;
    let args = tail.trim_start().strip_prefix('(')?.split_once(')')?.0;
    let mut out = vec![];
    for arg in args.trim().trim_end_matches(',').split(',') {
        if arg.contains(['=', '(', '{', '[', '<', '*']) {
            return None;
        }
        let name = arg.trim().split(':').next()?.trim();
        if !identifier(name) || out.contains(&name) || name == "self" {
            return None;
        }
        out.push(name);
    }
    Some(out)
}

fn target(g: &Graph<'_>, e: Edge) -> Option<Site> {
    let c = g.call(e);
    if c.args.is_empty()
        || c.args.len() >= 8
        || c.name.len() < 3
        || !c.args.iter().all(|s| simple(s))
        || matches!(
            c.name.as_str(),
            "new"
                | "get"
                | "set"
                | "log"
                | "print"
                | "debug"
                | "trace"
                | "assert"
                | "error"
                | "warn"
                | "push"
                | "info"
        )
    {
        return None;
    }
    let site = g.single_target(e.owner, &c.name)?;
    (site != e.owner && g.plausible_call(e, site) && !g.doc(site).entry.syntax.incomplete)
        .then_some(site)
}

fn forwarded(g: &Graph<'_>, direct: Edge, via: Edge, nested: Edge, params: &[&str]) -> bool {
    let original = g.call(direct);
    let second = g.call(nested);
    let wrapper = g.call(via);
    if original.args.len() != second.args.len() || params.len() != wrapper.args.len() {
        return false;
    }
    if g.function(nested.owner)
        .writes
        .iter()
        .any(|(at, name)| *at <= second.line && second.args.contains(name))
    {
        return false;
    }
    original.args.iter().zip(&second.args).all(|(a, b)| {
        params
            .iter()
            .position(|p| p == b)
            .is_some_and(|i| &wrapper.args[i] == a)
    })
}

fn trace(g: &Graph<'_>, root: Site, required: Option<Site>) -> Option<Finding> {
    if g.test_only(root) || g.doc(root).entry.syntax.incomplete {
        return None;
    }
    let f = g.function(root);
    if f.calls.len() > 96 {
        return None;
    }
    for index in 0..f.calls.len() {
        let first = Edge { owner: root, index };
        let Some(work) = target(g, first) else {
            continue;
        };
        if required.is_some_and(|s| s != work) {
            continue;
        }
        let call = g.call(first);
        // Parallel alternatives can share text without both running. Declare
        // observed guards and never infer runtime frequency.
        for i in index + 1..f.calls.len() {
            let via = Edge {
                owner: root,
                index: i,
            };
            let second = g.call(via);
            if f.writes
                .iter()
                .any(|(at, name)| *at >= call.line && *at < second.line && call.args.contains(name))
            {
                continue;
            }
            if second.region != call.region {
                if call.choice.is_some()
                    && call.choice == second.choice
                    && call.name == second.name
                    && call.args == second.args
                    && target(g, via) == Some(work)
                {
                    return Some(contrast(g, first, via, work));
                }
                continue;
            }
            if second.line == call.line
                || second.guards != call.guards
                || call.loop_line != second.loop_line
            {
                continue;
            }
            if second.name == call.name && second.args == call.args && target(g, via) == Some(work)
            {
                if f.compared_calls.contains(&(index, i)) {
                    // Passing the first result through would turn an explicit
                    // comparison into a comparison of a value with itself.
                    continue;
                }
                return Some(lead(g, first, None, via, work));
            }
            let Some(wrapper) = g.single_target(root, &second.name) else {
                continue;
            };
            if wrapper == root
                || wrapper == work
                || !g.plausible_call(via, wrapper)
                || g.doc(wrapper).entry.syntax.incomplete
                || g.function(wrapper).calls.len() > 48
            {
                continue;
            }
            let Some(params) = parameters(g, wrapper) else {
                continue;
            };
            for j in 0..g.function(wrapper).calls.len() {
                let nested = Edge {
                    owner: wrapper,
                    index: j,
                };
                if g.call(nested).name == call.name
                    && target(g, nested) == Some(work)
                    && forwarded(g, first, via, nested, &params)
                {
                    return Some(lead(g, first, Some(via), nested, work));
                }
            }
        }
    }
    None
}

fn contrast(g: &Graph<'_>, first: Edge, other: Edge, target: Site) -> Finding {
    let owner = first.owner;
    let call = g.call(first);
    let name = compact(&call.name, 52);
    let caller = compact(&g.function(owner).name, 52);
    let line = call.guards.last().copied().unwrap_or(call.line);
    let mut evidence = vec![
        g.cite(owner, line, "condition"),
        g.cite(owner, call.line, "alternative_call"),
        g.cite(owner, g.call(other).line, "alternative_call"),
        g.cite(target, g.function(target).start, "candidate_definition"),
    ];
    if let Some(e) = g.assertion(owner) {
        evidence.push(e)
    }
    Finding{
        kind:"contrast".into(),standing:"observed".into(),
        summary:format!("{caller} calls {name} with matching arguments in opposite arms of one condition."),
        alternative:format!("Before caching {name}, check what the condition at line {line} changes."),
        objection:"Each evaluation selects only one arm. Counting the two sites would overstate the runtime work.".into(),
        check:format!("Take each arm once and count {name} calls per {caller} invocation. Compare results, exceptions and guard effects before simplifying."),
        evidence,..Finding::default()
    }.finish()
}

fn lead(g: &Graph<'_>, a: Edge, via: Option<Edge>, b: Edge, target: Site) -> Finding {
    let [entry, name] = [a.owner, target].map(|s| compact(&g.function(s).name, 48));
    let mut evidence = vec![g.cite(a.owner, g.call(a).line, "first_call")];
    let route = if let Some(e) = via {
        evidence.push(g.cite(e.owner, g.call(e).line, "forwarding_call"));
        format!("directly and via {}", compact(&g.call(e).name, 48))
    } else {
        "at two sites".to_owned()
    };
    evidence.push(g.cite(b.owner, g.call(b).line, "second_call"));
    evidence.push(g.cite(target, g.function(target).start, "candidate_definition"));
    if let Some(test) = via
        .and_then(|_| g.assertion(b.owner))
        .or_else(|| g.assertion(a.owner))
        .or_else(|| g.assertion(target))
    {
        evidence.push(test)
    }
    let inputs = g
        .call(a)
        .args
        .iter()
        .map(|s| compact(s, 24))
        .collect::<Vec<_>>()
        .join(", ");
    Finding {
        kind:"repeat".into(),standing:"hypothesis".into(),
        summary:format!("{entry} can reach {name}({inputs}) {route} by name."),
        alternative:format!("If both run on unchanged state, pass the first result through instead of repeating {name}."),
        objection:"The second call may need fresh state or repeat an effect. Matching argument names cannot prove equivalent values, bindings or executions.".into(),
        check:format!("Count calls in one {entry} run. Change an input between calls and compare results, errors and effects. Reject reuse on any difference."),
        evidence,..Finding::default()
    }.finish()
}

pub(super) fn find(g: &Graph<'_>, site: Site, task: &Task) -> Option<Finding> {
    if task.lookup || g.test_only(site) {
        return None;
    }
    if let Some(hit) = trace(g, site, None) {
        return Some(hit);
    }
    let count = g.callers.get(g.function(site).name.as_str())?.len();
    if count > 32 {
        return None;
    }
    g.incoming(site)
        .filter(|&e| g.plausible_call(e, site))
        .take(12)
        .find_map(|e| trace(g, e.owner, Some(site)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{query::discover, snapshot::fixture};

    fn repeat(files: &[(&str, &str)], task: &str) -> Option<Finding> {
        let s = fixture(files);
        discover(&s, &Task::new(task, None), 2, &mut s.coverage.clone())
            .into_iter()
            .find(|f| f.kind == "repeat")
    }

    #[test]
    fn follows_renamed_positional_inputs_and_keeps_the_freshness_objection() {
        let p = "def compile_map(zone): return zone\ndef verify(checksum, area):\n    return compile_map(area)\ndef preview(scope):\n    items = compile_map(scope)\n    return verify(items, scope)\n";
        let hit = repeat(&[("routing.py", p)], "improve preview").unwrap();
        assert!(hit.summary.contains("compile_map(scope)") && hit.summary.contains("verify"));
        assert_eq!(
            hit.evidence.iter().map(|e| e.line).collect::<Vec<_>>(),
            [5, 6, 3, 1]
        );
        assert!(hit.objection.contains("fresh") && hit.check.contains("Change an input"));
        assert!(repeat(&[("routing.py", p)], "Speed up compile_map").is_some());
        assert!(repeat(&[("routing.py", p)], "Where is compile_map?").is_none());
    }

    #[test]
    fn rejects_wrong_slot_expression_decoys_and_separate_conditional_routes() {
        for statement in [
            "verify(scope, items)",
            "verify(items, other)",
            "verify(items, next())",
        ] {
            let js = format!(
                "function compress(x) {{return x}}\nfunction verify(original, key) {{ return compress(key); }}\nfunction publish(scope) {{\n const items = compress(scope);\n return {statement};\n}}"
            );
            assert!(
                repeat(&[("work.js", &js)], "improve publish").is_none(),
                "{statement}"
            );
        }
        let p = "def convert(x): return x\ndef render(x, flag):\n    if flag:\n        return convert(x)\n    return convert(x)\n";
        assert!(repeat(&[("a.py", p)], "improve render").is_none());
    }

    #[test]
    fn direct_duplicate_calls_generalize_across_syntax() {
        for (path, text) in [
            (
                "file.ts",
                "function unpack(x:string){return x}\nfunction preview(x:string){\n const a=unpack(x);\n return unpack(x);\n}",
            ),
            (
                "file.rs",
                "fn unpack(x:u8)->u8{x}\nfn preview(x:u8)->u8{\n let _=unpack(x);\n unpack(x)\n}",
            ),
        ] {
            assert!(repeat(&[(path, text)], "optimize preview").is_some());
        }
    }
}
