//! Test the assumption behind a local rejection. Resolve every call in
//! one small part of the data flow. A use is not a runtime dependency.
use super::{Edge, Graph, Site, Task, experiment, joint, routes};
use crate::model::{Evidence, Observation};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
struct Step {
    edge: Edge,
    site: Site,
}

impl Step {
    fn bind(g: &Graph<'_>, owner: Site, index: usize) -> Option<Self> {
        let call = g.function(owner).calls.get(index)?;
        let (edge, site) = joint::bind(g, owner, &call.name, call.line)?;
        (edge.index == index).then_some(Self { edge, site })
    }

    fn cite(self, g: &Graph<'_>, evidence: &mut Vec<Evidence>, uses: &str, definition: &str) {
        let call = g.call(self.edge);
        evidence.push(g.doc(self.edge.owner).cite(call.line, &call.name, uses));
        evidence.push(g.cite(self.site, g.function(self.site).start, definition));
    }

    /// An actual iteration on the bound parameter makes a single-use
    /// alternative worth testing. Do not infer a second pass from two calls.
    fn iteration(self, g: &Graph<'_>, slot: usize) -> Option<Evidence> {
        let f = g.function(self.site);
        let param = f.signature.as_ref()?.parameters.get(slot)?;
        if f.writes.iter().any(|(_, name)| name == param) {
            return None;
        }
        let (_, line) = f.iterated.iter().find(|(name, _)| name == param)?;
        Some(g.cite(self.site, *line, "iteration"))
    }
}

struct Choice {
    steps: [Step; 3],
    through: Option<Step>,
    slots: [usize; 2],
    shared: bool,
}
impl Choice {
    fn question(&self, g: &Graph<'_>, task: &Task) -> Option<Observation> {
        let [a, b, c] = self.steps;
        let owner = a.edge.owner;
        let [source, first, last] = self.steps.map(|s| g.function(s.site).name.as_str());
        let name = &g.function(owner).name;
        let mut evidence = Vec::new();
        let (check, mut follow) = if let Some(via) = self.through {
            a.cite(g, &mut evidence, "result_call", "result_source");
            via.cite(g, &mut evidence, "via_reader", "reader_entry");
            b.cite(g, &mut evidence, "reader_call", "reader");
            c.cite(g, &mut evidence, "other_reader_call", "other_reader");
            let mid = &g.function(via.site).name;
            (
                format!(
                    "{name} passes {source}'s result to {mid}, which passes that input to {first} and {last}. Could changing those readers remove a step?"
                ),
                format!(
                    "Verify both uses. Keep {first}'s result fixed and vary what {last} needs. Test a different handoff, including late failure, effects and retry. Revisit the earlier objection with both readers changed."
                ),
            )
        } else if self.shared {
            a.cite(g, &mut evidence, "result_call", "result_source");
            b.cite(g, &mut evidence, "reader_call", "reader");
            c.cite(g, &mut evidence, "other_reader_call", "other_reader");
            let question = format!("{name} passes the result of {source} to {first} and {last}.");
            if let (Some(x), Some(y)) =
                (b.iteration(g, self.slots[0]), c.iteration(g, self.slots[1]))
            {
                evidence.extend([x, y]);
                (
                    format!(
                        "{question} Both iterate. Could the readers share one pass if their outputs were staged?"
                    ),
                    format!(
                        "Give {first} a one-use input. What remains for {last}? Fail on the last item. Can both prepare their results before either makes an effect visible? Compare retries, setup, peak memory and the original."
                    ),
                )
            } else {
                (
                    format!(
                        "{question} If one reader blocks a new representation, could that reader change too?"
                    ),
                    format!(
                        "Hold the answer at {first} fixed and vary what {last} sees. Reverse the test. Could {source} supply each result directly? Check both readers alone and together, including a late error and retry."
                    ),
                )
            }
        } else {
            a.cite(g, &mut evidence, "input_call", "upstream");
            b.cite(g, &mut evidence, "producer_call", "producer");
            c.cite(g, &mut evidence, "consumer_call", "consumer");
            (
                format!(
                    "{name} routes {source} → {first} → {last}. Could changing {source} and {last} together remove {first}?"
                ),
                format!(
                    "Try a direct result that passes the first check. At {last}, force an error or effect that {first} handled. Who could own that guarantee instead? Retest each step and the combination on the same input."
                ),
            )
        };
        let metric = task.scope.as_ref()?.metric.unwrap_or("outcome");
        let more = match metric {
            "elapsed_time" => " Time the whole operation.",
            "peak_bytes" if evidence.last().is_none_or(|e| e.role != "iteration") => {
                " Include peak live bytes."
            }
            "throughput" => " Count completions including setup.",
            _ => "",
        };
        follow.push_str(more);
        experiment::fits(&check, &follow, &evidence, 64).then(|| Observation {
            check,
            follow_up: follow,
            evidence,
            metric: metric.into(),
        })
    }
}

// Follow a single result into another operation where two distinct
// recipients use the bound parameter. Rebinding or branching in the
// intermediate reader is a reason to ask for better evidence.
fn delegated(g: &Graph<'_>, owner: Site, pair: (usize, usize, usize)) -> Option<Choice> {
    let (source, reader, index) = pair;
    let a = Step::bind(g, owner, source)?;
    let mid = Step::bind(g, owner, reader)?;
    if a.site == mid.site {
        return None;
    }
    let f = g.function(mid.site);
    let arg = f.signature.as_ref()?.parameters.get(index)?;
    if f.calls.len() > routes::BREADTH || f.writes.iter().any(|(_, name)| name == arg) {
        return None;
    }
    let mut uses = f.calls.iter().enumerate().filter_map(|(i, c)| {
        if !c.standalone && !c.assigned && !c.returned || c.named.is_some() {
            return None;
        }
        let slot = c.args.iter().position(|input| input == arg)?;
        Some((i, slot))
    });
    let (i, x) = uses.next()?;
    let (j, y) = uses.next()?;
    let b = Step::bind(g, mid.site, i)?;
    let c = Step::bind(g, mid.site, j)?;
    if b.site == c.site
        || [b.site, c.site]
            .iter()
            .any(|s| [owner, a.site, mid.site].contains(s))
    {
        return None;
    }
    Some(Choice {
        steps: [a, b, c],
        slots: [x, y],
        shared: true,
        through: Some(mid),
    })
}

fn local(
    g: &Graph<'_>,
    owner: Site,
    selected: Option<Site>,
    via: Option<Edge>,
    task: &Task,
    budget: &mut usize,
) -> Option<Choice> {
    let pairs = g.doc(owner).entry.syntax.result_uses.get(&owner.function)?;
    let f = g.function(owner);
    if !routes::eligible(g, owner) || !experiment::label(&f.name) {
        return None;
    }
    // A fork is more informative than the chain through just one reader.
    for shared in [true, false] {
        for &(a, b, slot) in pairs {
            for &(other, c, next) in pairs {
                *budget = budget.checked_sub(1)?;
                if b >= c || other != if shared { a } else { b } {
                    continue;
                }
                let (Some(start), Some(first), Some(last)) = (
                    Step::bind(g, owner, a),
                    Step::bind(g, owner, b),
                    Step::bind(g, owner, c),
                ) else {
                    continue;
                };
                let steps = [start, first, last];
                if start.site == first.site
                    || start.site == last.site
                    || first.site == last.site
                    || via.is_some_and(|edge| !steps.iter().any(|s| s.edge == edge))
                {
                    continue;
                }
                if let Some(site) = selected {
                    let (lo, hi) = experiment::selection(g, site, task);
                    let inside = |line| (lo..=hi).contains(&line);
                    if site == owner {
                        if !steps.iter().any(|s| inside(g.call(s.edge).line)) {
                            continue;
                        }
                    } else if !steps.iter().any(|s| s.site == site)
                        || !inside(g.function(site).start)
                    {
                        continue;
                    }
                }
                return Some(Choice {
                    steps,
                    through: None,
                    slots: [slot, next],
                    shared,
                });
            }
        }
    }
    for &pair in pairs {
        *budget = budget.checked_sub(1)?;
        let Some(choice) = delegated(g, owner, pair) else {
            continue;
        };
        let input = choice.steps[0];
        let bridge = choice.through?;
        if via.is_some_and(|e| e != input.edge && e != bridge.edge) {
            continue;
        }
        if let Some(site) = selected {
            let (lo, hi) = experiment::selection(g, site, task);
            if site == owner {
                if ![input, bridge]
                    .iter()
                    .any(|s| (lo..=hi).contains(&g.call(s.edge).line))
                {
                    continue;
                }
            } else if ![input.site, bridge.site].contains(&site)
                || !(lo..=hi).contains(&g.function(site).start)
            {
                continue;
            }
        }
        return Some(choice);
    }
    None
}

/// A caller computes a choice but the receiving parameter is spelt only
/// in its declaration. This is a lexical contrast, not dead-code proof.
/// Even a comment or a string can veto the question. Suppress common
/// reflective reads and require another visible input at the receiver.
fn unused(
    g: &Graph<'_>,
    source: Step,
    reader: Step,
    slot: usize,
    task: &Task,
) -> Option<Observation> {
    let producer = g.function(source.site);
    let f = g.function(reader.site);
    let sig = f.signature.as_ref()?;
    let args = &g.call(reader.edge).args;
    let arg = args.get(slot)?;
    let param = sig.parameters.get(slot)?;
    if source.site == reader.site
        || sig.instance
        || sig.parameters.len() < 2
        || args.len() != sig.parameters.len()
        || !experiment::label(param)
        || args.iter().filter(|v| *v == arg).count() != 1
        || args
            .iter()
            .any(|a| a.starts_with('*') || a.starts_with("..."))
    {
        return None;
    }
    let text = g.doc(reader.site).range(f.start, f.end);
    if text.len() > 16384 || text.contains("\\u") {
        return None;
    }
    let mut seen = 0;
    let mut others = 0u32;
    let mut referenced = false;
    for token in text
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
        .filter(|v| !v.is_empty())
    {
        if matches!(
            token,
            "arguments" | "eval" | "exec" | "locals" | "vars" | "currentframe" | "f_locals"
        ) {
            return None;
        }
        if token == param {
            seen += 1;
            if seen > 1 {
                return None;
            }
        } else if !referenced && let Some(n) = sig.parameters.iter().position(|s| s == token) {
            let mask = 1u32.checked_shl(n as u32)?;
            referenced = others & mask != 0;
            others |= mask;
        }
    }
    if seen != 1 || !referenced {
        return None;
    }
    let mut evidence = vec![];
    source.cite(g, &mut evidence, "choice_call", "choice_source");
    reader.cite(g, &mut evidence, "choice_receiver", "unread_parameter");
    let check = format!(
        "{} passes the result of {} to {}. The parameter {} appears only in the declaration. Could it select a different result?",
        g.function(source.edge.owner).name,
        producer.name,
        f.name,
        param
    );
    let follow_up="Vary just that input. Check whether it matters at the next read. If a reader blocks the change, could both change while keeping older callers working? Preserve errors and effects even if the value is ignored.".to_owned();
    experiment::fits(&check, &follow_up, &evidence, 64).then(|| Observation {
        check,
        follow_up,
        evidence,
        metric: task
            .scope
            .as_ref()
            .and_then(|s| s.metric)
            .unwrap_or("outcome")
            .into(),
    })
}

fn at_owner(
    g: &Graph<'_>,
    owner: Site,
    selected: Option<Site>,
    via: Option<Edge>,
    task: &Task,
    budget: &mut usize,
) -> Option<Observation> {
    if let Some(q) = local(g, owner, selected, via, task, budget).and_then(|c| c.question(g, task))
    {
        return Some(q);
    }
    choice_input(g, owner, selected, via, task, budget)
}

fn choice_input(
    g: &Graph<'_>,
    owner: Site,
    selected: Option<Site>,
    via: Option<Edge>,
    task: &Task,
    budget: &mut usize,
) -> Option<Observation> {
    if !routes::eligible(g, owner) || !experiment::label(&g.function(owner).name) {
        return None;
    }
    for &(a, b, slot) in g.doc(owner).entry.syntax.result_uses.get(&owner.function)? {
        *budget = budget.checked_sub(1)?;
        let Some(reader) = Step::bind(g, owner, b) else {
            continue;
        };
        let Some(source) = Step::bind(g, owner, a) else {
            continue;
        };
        let parts = [source, reader];
        if via.is_some_and(|e| !parts.iter().any(|s| s.edge == e)) {
            continue;
        }
        if let Some(site) = selected {
            let (lo, hi) = experiment::selection(g, site, task);
            if !parts.iter().any(|s| {
                site == owner && (lo..=hi).contains(&g.call(s.edge).line)
                    || site == s.site && (lo..=hi).contains(&g.function(site).start)
            }) {
                continue;
            }
        }
        if let Some(q) = unused(g, source, reader, slot, task) {
            return Some(q);
        }
    }
    None
}

pub(super) fn find(
    g: &Graph<'_>,
    selected: Option<Site>,
    via: Option<Edge>,
    task: &Task,
) -> Option<Observation> {
    let mut budget = 512;
    if let Some(edge) = via {
        return at_owner(g, edge.owner, selected, via, task, &mut budget);
    }
    if let Some(site) = selected {
        if let Some(direct) = at_owner(g, site, selected, None, task, &mut budget) {
            return Some(direct);
        }
        let mut seen = BTreeSet::new();
        let mut result = None;
        for (i, edge) in g.nearby_callers(site).take(routes::BREADTH + 1).enumerate() {
            if i == routes::BREADTH || budget == 0 {
                return None;
            }
            if !seen.insert(edge.owner) {
                continue;
            }
            if let Some(candidate) = at_owner(g, edge.owner, selected, None, task, &mut budget) {
                if result.is_some() {
                    return None;
                }
                result = Some(candidate);
            }
        }
        return result;
    }
    let scope = task.scope.as_ref()?;
    let mut best = None;
    let mut fallback = None;
    let mut inputs = 64;
    let survey = task.anchor.is_none() && scope.paths.is_empty();
    for (file, d) in g.snapshot.files.iter().enumerate() {
        if !scope.includes(&d.path)
            || task.anchor.is_some() && d.path != task.raw
            || d.entry.syntax.incomplete
        {
            continue;
        }
        let mut examples = None;
        for (&function, pairs) in &d.entry.syntax.result_uses {
            if budget == 0 {
                return best.or(fallback);
            }
            let check_input = best.is_none() && fallback.is_none() && inputs > 0;
            if pairs.is_empty()
                || survey && pairs.len() == 1 && !check_input
                || survey
                    && examples
                        .get_or_insert_with(|| super::selection::exercises(g, file))
                        .contains(&function)
            {
                continue;
            }
            if check_input {
                fallback = choice_input(g, Site { file, function }, None, None, task, &mut inputs);
            }
            if pairs.len() == 1 && survey {
                continue;
            }
            if let Some(c) = local(g, Site { file, function }, None, None, task, &mut budget)
                && let Some(q) = c.question(g, task)
            {
                if c.shared {
                    return Some(q);
                }
                best.get_or_insert(q);
            }
        }
    }
    best.or(fallback)
}
