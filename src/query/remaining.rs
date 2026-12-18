//! A subtotal cannot identify another cost. A straight-line handoff can
//! identify a reader to test, and an earlier decision to vary. Re-resolve
//! every call for the current bytes, including on a return visit.
use super::{Edge, Graph, Site, Task, experiment, joint, observed, routes};
use crate::{
    facts::{HandoffPart, OutputUse},
    model::{Evidence, Observation, Report, SerialTiming},
    snapshot::Snapshot,
};
use HandoffPart::{Consumer, Producer, Upstream};

/// A single reminder for an explicitly watched caller need not suppress
/// the very comparison it asks the agent to repeat. Rebuild the comparison
/// on the live bytes. Never select among unrelated records or leave scope.
pub(super) fn revisit(snapshot: &Snapshot, task: &Task, report: &Report) -> Option<Observation> {
    let [hit] = report.findings.as_slice() else {
        return None;
    };
    let evidence = match (hit.kind.as_str(), hit.connections.as_slice()) {
        ("reopen", []) if hit.record_id.is_some() => &hit.evidence,
        ("route" | "lookup" | "file", [link]) if link.standing == "recheck" => &link.evidence,
        _ => return None,
    };
    let caller = evidence
        .iter()
        .find(|e| matches!(e.role.as_str(), "recorded_handoff" | "changed_handoff"))?;
    if !task.scope.as_ref()?.includes(&caller.path) {
        return None;
    }
    let selected = task.selected(&format!(
        "{}:{}-{}",
        caller.path, caller.line, caller.end_line?
    ));
    let g = Graph::new(snapshot);
    let site = observed::resolve(&g, &selected)?;
    let path = Path::at(&g, site)?;
    if path.flow == Flow::Separate {
        return None;
    }
    shared(&g, site, &selected).or_else(|| {
        path.question(
            &g,
            task.scope.as_ref()?.metric.unwrap_or("outcome"),
            None,
            None,
        )
    })
}

fn prefix(g: &Graph<'_>, site: Site, slot: usize) -> Option<u32> {
    let f = g.function(site);
    let name = f
        .signature
        .as_ref()
        .map(|s| &s.parameters)
        .or(f.lexical_params.as_ref())?
        .get(slot)?;
    let mut slices = g
        .doc(site)
        .entry
        .syntax
        .input_prefixes
        .get(&site.function)?
        .iter()
        .filter(|(s, _)| *s == slot);
    let &(_, line) = slices.next()?;
    (slices.next().is_none()
        && !f.writes.iter().any(|(n, s)| s == name && *n < line)
        && f.writes
            .iter()
            .filter(|(n, s)| s == name && *n == line)
            .count()
            <= 1)
        .then_some(line)
}

/// Require evidence that these exact calls share the argument. A measurement
/// can select the pair but never establishes either bound on its own.
fn limits(
    g: &Graph<'_>,
    [(first, producer), (next, reader)]: [(Edge, Site); 2],
) -> Option<[Evidence; 2]> {
    if next.owner != first.owner
        || first.index + 1 != next.index
        || !g.function(next.owner).shared_reads.contains(&next.index)
    {
        return None;
    }
    let input = g.call(first).args.first()?;
    let slot = g.call(next).args.iter().position(|arg| arg == input)?;
    Some([
        g.cite(producer, prefix(g, producer, 0)?, "first_prefix"),
        g.cite(reader, prefix(g, reader, slot)?, "second_prefix"),
    ])
}

const LIMIT_CHECK: &str = "Hold the first result fixed. Test both limits and the default. If truncation matters, compare an extra item with an explicit flag. Check every output and peak live copies.";

/// A second use can be visible before either destination can be resolved.
/// Keep this strictly local, including for long or keyword-only signatures.
/// The pair does not assert that the same object survived the first call.
pub(super) fn shared(g: &Graph<'_>, site: Site, task: &Task) -> Option<Observation> {
    let f = g.function(site);
    if f.shared_reads.is_empty() || !routes::declared(g, site) || !experiment::label(&f.name) {
        return None;
    }
    let (lo, hi) = experiment::selection(g, site, task);
    let read = f
        .shared_reads
        .iter()
        .filter_map(|&i| joint::calls(f, i))
        .find(|(a, b)| (lo..=hi).contains(&a.line) || (lo..=hi).contains(&b.line))?;
    let (first, second, input) = (&read.0.name, &read.1.name, read.0.args.first()?);
    if ![first, second, input].iter().all(|s| experiment::label(s)) {
        return None;
    }
    let mut evidence = vec![
        g.doc(site).cite(read.0.line, first, "first_use"),
        g.doc(site).cite(read.1.line, second, "input_again"),
    ];
    if let Some(pair @ [(_, producer), (_, reader)]) = joint::endpoints(g, site, read) {
        evidence.push(g.cite(producer, g.function(producer).start, "producer"));
        evidence.push(g.cite(reader, g.function(reader).start, "consumer"));
        if let Some(proof) = limits(g, pair) {
            let check = format!(
                "{} passes {input} to {first} and again to {second}. Each has a prefix operation. Can one sample satisfy both?",
                f.name
            );
            let follow_up = format!("Confirm both reads. {LIMIT_CHECK}");
            evidence.extend(proof);
            if experiment::fits(&check, &follow_up, &evidence, 64) {
                return Some(Observation {
                    check,
                    follow_up,
                    metric: task
                        .scope
                        .as_ref()
                        .and_then(|s| s.metric)
                        .unwrap_or("outcome")
                        .into(),
                    evidence,
                });
            }
            evidence.truncate(4);
        }
    }
    let check = format!(
        "{} passes {input} to {first}, then passes {input} and the first result to {second}. Can both use a smaller input?",
        f.name
    );
    let follow_up = format!(
        "Verify each binding and any mutation. Keep the first result fixed and vary the rest of {input}. Compare all outputs, errors and effects at {second}. Retest if either reader changes."
    );
    experiment::fits(&check, &follow_up, &evidence, 64).then(|| Observation {
        metric: task
            .scope
            .as_ref()
            .and_then(|s| s.metric)
            .unwrap_or("outcome")
            .into(),
        check,
        follow_up,
        evidence,
    })
}

#[derive(Clone, Copy)]
struct Step {
    part: HandoffPart,
    edge: Edge,
    site: Site,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    Return,
    SharedInput,
    Separate,
}

struct Path {
    flow: Flow,
    input: Option<Step>,
    producer: Step,
    reader: Step,
}

impl Path {
    fn at(g: &Graph<'_>, owner: Site) -> Option<Self> {
        let f = g.function(owner);
        if f.calls.len() > routes::BREADTH || f.shared_reads.len() > 1 {
            return None;
        }
        if let [index] = f.shared_reads.as_slice() {
            let read = joint::calls(f, *index)?;
            // The caller alone cannot select between two different pairs.
            if let Some(h) = &f.handoff {
                if h.producer.0 != read.0.name
                    || h.producer.1 != read.0.line
                    || h.line != read.1.line
                    || !matches!(&h.output, OutputUse::Argument(name) if *name == read.1.name)
                {
                    return None;
                }
            } else {
                return Some(Self::pair(
                    Flow::SharedInput,
                    joint::endpoints(g, owner, read)?,
                ));
            }
        }
        if f.handoff.is_none() {
            return Self::separate(g, owner);
        }
        let h = f.handoff.as_ref()?;
        let OutputUse::Argument(name) = &h.output else {
            return None;
        };
        if !routes::eligible(g, owner) {
            return None;
        }
        let bind = |part, name: &str, line| {
            let (edge, site) = experiment::bind_call(g, owner, name, line, None, false)?;
            Some(Step { part, edge, site })
        };
        let producer = bind(Producer, &h.producer.0, h.producer.1)?;
        let reader = bind(Consumer, name, h.line)?;
        let input = match &h.input {
            Some((name, line)) => Some(bind(Upstream, name, *line)?),
            None => None,
        };
        if producer.site == reader.site
            || input.is_some_and(|s| s.site == producer.site || s.site == reader.site)
        {
            return None;
        }
        Some(Self {
            flow: Flow::Return,
            input,
            producer,
            reader,
        })
    }

    fn pair(flow: Flow, [(first, producer), (second, reader)]: [(Edge, Site); 2]) -> Self {
        Self {
            flow,
            input: None,
            producer: Step {
                part: Producer,
                edge: first,
                site: producer,
            },
            reader: Step {
                part: Consumer,
                edge: second,
                site: reader,
            },
        }
    }

    /// Two unguarded calls on the same parameter can have independent
    /// obligations. Never count this as a data handoff or a reusable value.
    fn separate(g: &Graph<'_>, owner: Site) -> Option<Self> {
        let f = g.function(owner);
        let [a, b] = f.calls.as_slice() else {
            return None;
        };
        let [arg] = a.args.as_slice() else {
            return None;
        };
        if !a.standalone
            || !(b.returned || b.standalone)
            || a.line >= b.line
            || a.args != b.args
            || a.named.is_some()
            || b.named.is_some()
            || !f.guards.is_empty()
            || !f.loops.is_empty()
            || !f.writes.is_empty()
            || !f.signature.as_ref()?.parameters.contains(arg)
            || !routes::eligible(g, owner)
        {
            return None;
        }
        let first = experiment::bind_call(g, owner, &a.name, a.line, None, false)?;
        let second = experiment::bind_call(g, owner, &b.name, b.line, None, false)?;
        (first.1 != second.1).then(|| Self::pair(Flow::Separate, [first, second]))
    }

    fn steps(&self) -> impl Iterator<Item = Step> {
        self.input.into_iter().chain([self.producer, self.reader])
    }

    /// No caller was reported. Only offer a comparison if the structural
    /// path is unique within a complete, bounded set of candidate calls.
    fn incoming(g: &Graph<'_>, site: Site) -> Option<Self> {
        let mut found = None;
        for (i, e) in g.nearby_callers(site).take(routes::BREADTH + 1).enumerate() {
            if i == routes::BREADTH {
                return None;
            }
            if let Some(path) = Self::at(g, e.owner)
                && path.steps().any(|s| s.edge == e && s.site == site)
            {
                if found.is_some() {
                    return None;
                }
                found = Some(path);
            }
        }
        found
    }

    fn limits(&self, g: &Graph<'_>) -> Option<[Evidence; 2]> {
        limits(
            g,
            [
                (self.producer.edge, self.producer.site),
                (self.reader.edge, self.reader.site),
            ],
        )
    }

    fn for_stage(g: &Graph<'_>, site: Site, via: Option<Edge>) -> Option<Self> {
        let Some(edge) = via else {
            return Self::incoming(g, site);
        };
        let path = Self::at(g, edge.owner)?;
        let matches = path.steps().any(|s| s.edge == edge && s.site == site);
        matches.then_some(path)
    }

    fn stage_limit(&self, g: &Graph<'_>, site: Site, task: &Task) -> Option<u32> {
        let [first, second] = self.limits(g)?;
        let limit = if self.producer.site == site {
            first.line
        } else if self.reader.site == site {
            second.line
        } else {
            return None;
        };
        let (lo, hi) = experiment::selection(g, site, task);
        ((lo..=hi).contains(&limit) || (lo..=hi).contains(&g.function(site).start)).then_some(limit)
    }

    fn for_input(&self, g: &Graph<'_>, site: Site, task: &Task) -> Option<Observation> {
        self.stage_limit(g, site, task)?;
        let owner = self.producer.edge.owner;
        let caller = task.selected(&super::trail::anchor(g.doc(owner), g.function(owner)));
        shared(g, owner, &caller)
    }

    fn question(
        &self,
        g: &Graph<'_>,
        metric: &str,
        timed: Option<Site>,
        reported: Option<(Option<Edge>, u64)>,
    ) -> Option<Observation> {
        let owner = self.producer.edge.owner;
        let caller = &g.function(owner).name;
        let producer = &g.function(self.producer.site).name;
        let reader = &g.function(self.reader.site).name;
        let earlier = self.input.map(|i| &g.function(i.site).name);
        let mut evidence = Vec::new();
        for s in self.steps() {
            let (at, def) = match s.part {
                Producer if self.flow == Flow::Separate => ("first_call", "first_stage"),
                Consumer if self.flow == Flow::Separate => ("second_call", "second_stage"),
                Upstream => ("input_call", "upstream"),
                Producer => ("producer_call", "producer"),
                Consumer => ("consumer_call", "consumer"),
            };
            let at = if reported.is_some_and(|(edge, _)| Some(s.edge) == edge) {
                "reported_call"
            } else {
                at
            };
            let def = if reported.is_some() && timed == Some(s.site) {
                "reported_target"
            } else {
                def
            };
            let c = g.call(s.edge);
            evidence.push(g.doc(owner).cite(c.line, &c.name, at));
            evidence.push(g.cite(s.site, g.function(s.site).start, def));
        }
        let path =
            earlier.map_or_else(|| producer.clone(), |first| format!("{first} → {producer}"));
        let prefix = reported.map_or(String::new(), |(_, n)| {
            format!("Reported {n} call{}. ", if n == 1 { "" } else { "s" })
        });
        let need = if timed == Some(self.reader.site) {
            format!("Could {producer} supply the final form directly?")
        } else {
            format!("Does {reader} need the full result of {producer}?")
        };
        let check = match self.flow {
            Flow::Separate => format!(
                "{prefix}{caller} passes the same parameter to {producer} and {reader}. Does the outcome need both steps?"
            ),
            Flow::SharedInput => format!(
                "{prefix}{caller} passes an input and the result of {producer} to {reader}. Can both use a smaller input?"
            ),
            Flow::Return => format!("{prefix}{caller} routes {path} → {reader}. {need}"),
        };
        let mut follow_up = if let Some(selected) = timed {
            let other = if self.reader.site == selected {
                producer
            } else {
                reader
            };
            format!("Time {other} separately. The split cannot attribute the remainder. ")
        } else {
            "Confirm this route runs. ".into()
        };
        if let Some(proof) = self.limits(g) {
            let count = evidence.len();
            evidence.extend(proof);
            let compare = format!("{follow_up}{LIMIT_CHECK}");
            if experiment::fits(&check, &compare, &evidence, 64) {
                return Some(Observation {
                    metric: metric.into(),
                    check,
                    follow_up: compare,
                    evidence,
                });
            }
            evidence.truncate(count);
        }
        if self.flow == Flow::Separate {
            follow_up.push_str("Check mutation and order. In isolation, skip one call at a time. Compare errors, effects and the next read or retry, even if the first result matches.");
        } else {
            let decision = earlier.unwrap_or(producer);
            follow_up.push_str(&format!(
                "Hold the input fixed. Try a smaller result and a wrong one that passes the first check. Compare the next output, errors and effects at {reader}. Change only {decision} and retest."
            ));
        }
        if !experiment::fits(&check, &follow_up, &evidence, 64) {
            return None;
        }
        Some(Observation {
            metric: metric.into(),
            check,
            follow_up,
            evidence,
        })
    }
}

/// On a source-only request spend the existing experiment slot on the
/// third stage only for a specific selection, never a project-wide sweep.
pub(super) fn selected(g: &Graph<'_>, site: Site, task: &Task, report: &mut Report) {
    // A local finding can depend on the metric and still leave the
    // experiment slot open. Preserve this bounded comparison from either
    // reader without displacing an existing question or a measured split.
    if report.investigation.is_none()
        && report
            .findings
            .iter()
            .all(|h| h.time_bound.is_none() && h.standing != "recheck" && h.connections.is_empty())
        && let Some(q) = counted(g, site, None, task)
        && q.evidence.iter().any(|e| e.role == "first_prefix")
    {
        report.investigation = Some(q);
        return;
    }
    if report
        .findings
        .iter()
        .any(|h| !matches!(h.kind.as_str(), "lookup" | "file" | "probe"))
        || report.investigation.as_ref().is_some_and(|q| {
            q.evidence.iter().any(|e| {
                !matches!(
                    e.role.as_str(),
                    "producer"
                        | "producer_call"
                        | "consumer"
                        | "consumer_call"
                        | "producer_condition"
                        | "producer_loop"
                        | "next_condition"
                )
            })
        })
    {
        return;
    }
    if report.investigation.is_none()
        && let Some(q) = joint::downstream(g, site, task)
    {
        report.investigation = Some(q);
        return;
    }
    let Some(path) = Path::at(g, site).or_else(|| Path::incoming(g, site)) else {
        return;
    };
    let (lo, hi) = experiment::selection(g, site, task);
    if path.input.is_none() && path.flow != Flow::Separate {
        return;
    }
    if path.producer.edge.owner == site
        && !path
            .steps()
            .any(|s| (lo..=hi).contains(&g.call(s.edge).line))
        || path.producer.edge.owner != site && !(lo..=hi).contains(&g.function(site).start)
    {
        return;
    }
    let metric = task
        .scope
        .as_ref()
        .and_then(|s| s.metric)
        .unwrap_or("outcome");
    if let Some(q) = path.question(g, metric, None, None) {
        report.investigation = Some(q);
    }
}

/// A count on either reader should retain the same two limits. Use the
/// reported edge when supplied, never a different invocation in its caller.
pub(super) fn counted(
    g: &Graph<'_>,
    site: Site,
    via: Option<Edge>,
    task: &Task,
) -> Option<Observation> {
    if g.function(site).shared_reads.len() == 1
        && let Some(q) = shared(g, site, task)
    {
        return Some(q);
    }
    g.doc(site)
        .entry
        .syntax
        .input_prefixes
        .get(&site.function)?;
    Path::for_stage(g, site, via)?.for_input(g, site, task)
}

pub(super) fn measured(
    g: &Graph<'_>,
    site: Site,
    reported: Option<(Option<Edge>, u64)>,
    timing: SerialTiming,
) -> Option<Observation> {
    if timing.part_us == timing.total_us
        || timing.target_us.is_some_and(|goal| timing.total_us <= goal)
    {
        return None;
    }
    let path = Path::for_stage(g, site, reported.and_then(|(edge, _)| edge))?;
    path.question(g, "elapsed_time", Some(site), reported)
}

pub(crate) fn timed(snapshot: &Snapshot, task: &Task, report: &Report) -> Option<Observation> {
    let hit = report.findings.first()?;
    let bound = hit.time_bound?;
    let timing = bound.timing;
    if timing.part_us == timing.total_us
        || timing.target_us.is_some_and(|goal| timing.total_us <= goal)
    {
        return None;
    }
    let timed = if hit.record_id.is_some() {
        let e = hit.evidence.get(bound.evidence_index)?;
        // Read the original timed location, never a workload or the anchor
        // that happened to retrieve this record. Files alone are too broad.
        task.selected(&format!("{}:{}-{}", e.path, e.line, e.end_line?))
    } else {
        task.clone()
    };
    let g = Graph::new(snapshot);
    let site = observed::resolve(&g, &timed)?;
    if let Some((_, lo, hi)) = timed.location()
        && lo == hi
        && lo != g.function(site).start
    {
        // A timed caller line is not a timing of its enclosing function.
        let Some(path) = Path::at(&g, site) else {
            let outer = Path::incoming(&g, site)?;
            outer.stage_limit(&g, site, &timed)?;
            return outer.question(&g, "elapsed_time", Some(site), None);
        };
        let mut steps = path.steps().filter(|s| g.call(s.edge).line == lo);
        let selected = steps.next()?;
        if steps.next().is_some()
            || g.function(site)
                .calls
                .iter()
                .filter(|c| c.line == lo)
                .count()
                != 1
        {
            return None;
        }
        return path.question(&g, "elapsed_time", Some(selected.site), None);
    }
    measured(&g, site, None, timing)
}

/// Return only exact, independently resolvable selectors for an explicitly
/// requested watch. Never freeze a textual call name as a binding.
pub(crate) fn bindings(
    snapshot: &Snapshot,
    path: &str,
    selector: &str,
) -> Option<Vec<(HandoffPart, String, String)>> {
    let g = Graph::new(snapshot);
    let task = Task::new("", Some(&format!("{path}#{selector}")));
    if task.location().is_some() {
        return None;
    }
    let owner = observed::resolve(&g, &task)?;
    let active = Path::at(&g, owner)?;
    if active.flow == Flow::Separate {
        return None;
    }
    Some(
        active
            .steps()
            .map(|s| {
                let f = g.function(s.site);
                let selector = f
                    .owner
                    .as_ref()
                    .map_or_else(|| f.name.clone(), |o| format!("{o}::{}", f.name));
                (s.part, g.doc(s.site).path.clone(), selector)
            })
            .collect(),
    )
}
