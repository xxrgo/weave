//! One optional comparison. A targeted state check can accompany a finding
//! about calls. It is never a finding or a claim about execution.
use super::{Edge, Graph, Site, Task, routes, through};
use crate::facts::Pack;
use crate::{
    facts::{OutputUse, RELATION_BUDGET, Relation, Stage, ValueFlow, Work},
    model::{Evidence, MAX_EVIDENCE, Observation, Report},
};

pub(super) fn label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 72
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
}

// Bind the call captured by the expression, not another call on the same line.
fn bind(
    g: &Graph<'_>,
    owner: Site,
    name: &str,
    at: u32,
    proof: Option<&mut Vec<Evidence>>,
) -> Option<(Edge, Site)> {
    bind_call(g, owner, name, at, proof, false)
}

/// Positional arity is already checked by the normal resolver. Also make
/// sure a keyword hasn't occupied the wrong slot in a reported Python call.
pub(super) fn arguments_match(g: &Graph<'_>, edge: Edge, site: Site) -> bool {
    g.function(site)
        .signature
        .as_ref()
        .is_some_and(|sig| g.call(edge).omitted(sig) == Some(0))
}

// A reported path and its replay can be inside a branch or loop.
// Unprompted comparisons continue to require the unconditional shape.
pub(super) fn bind_call(
    g: &Graph<'_>,
    owner: Site,
    name: &str,
    at: u32,
    proof: Option<&mut Vec<Evidence>>,
    scoped: bool,
) -> Option<(Edge, Site)> {
    if !label(name) {
        return None;
    }
    let mut matches = g
        .function(owner)
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.name == name && c.line == at);
    let (index, c) = matches.next()?;
    let edge = Edge { owner, index };
    let syntax = &g.doc(owner).entry.syntax;
    if matches.next().is_some()
        || !scoped && c.region != 0
        || c.deferred
        || c.construction.is_some()
        || c.receiver.is_none() && (syntax.masked.contains("*") || syntax.masked.contains(name))
    {
        return None;
    }
    let dest = if let Some(binding) = &c.method_binding {
        // An inferred call needs room for its assignment. Do not turn a
        // local name into a new graph edge or an uncited second hop.
        let proof = proof?;
        let f = g.function(owner);
        if f.signature.as_ref()?.parameters.contains(&c.name)
            || f.writes.iter().filter(|(_, n)| *n == c.name).count() != 1
        {
            return None;
        }
        let method = crate::facts::Call {
            name: binding.method.clone(),
            receiver: Some(binding.receiver.clone()),
            args: c.args.clone(),
            named: c.named.clone(),
            ..Default::default()
        };
        let site = routes::target(g, owner.file, Some(owner), &method).ok()?;
        proof.push(
            g.doc(owner)
                .cite(binding.line, &binding.method, "method_binding"),
        );
        site
    } else if let Some(proof) = proof {
        let (target, via) = routes::trace(g, edge).ok()?;
        proof.extend(via);
        target
    } else {
        routes::resolve(g, edge).ok()?
    };
    if g.pack(owner) == Pack::Python && owner.file != dest.file {
        let origin = syntax
            .imports
            .iter()
            .find(|i| i.local == name)?
            .origin
            .as_deref()?;
        if routes::unique_module(g, g.doc(owner), origin).ok()?? != dest.file {
            return None;
        }
    }
    let sy = &g.doc(dest).entry.syntax;
    // A wildcard can mask an unqualified name. It does not by itself
    // bind a self attribute. Keep the ordinary owner and signature checks.
    let instance = scoped
        && g.pack(owner) == Pack::Python
        && owner.file == dest.file
        && c.receiver.as_deref() == Some("self")
        && g.function(dest).owner.is_some();
    if !label(&g.function(dest).name)
        || sy.masked.contains(&g.function(dest).name)
        || sy.masked.contains("*") && !instance
        || c.receiver_changed
        || !scoped && through::cyclic(g, dest, &[edge])
    {
        return None;
    }
    Some((edge, dest))
}

/// A caller that passes its sole input directly is a comparison case.
/// The two public inputs need not have the same type or guarantees.
fn direct(g: &Graph<'_>, target: Site, skip: [Site; 3]) -> Option<Edge> {
    g.nearby_callers(target).take(32).find(|&e| {
        let c = g.call(e);
        !skip.contains(&e.owner)
            && label(&g.function(e.owner).name)
            && matches!(g.function(e.owner).flow.as_deref(),
                Some(ValueFlow::Forward { target }) if *target == c.name)
            && routes::eligible(g, e.owner)
            && bind(g, e.owner, &c.name, c.line, None) == Some((e, target))
    })
}

fn forwarded(g: &Graph<'_>, source: Site, entry: Edge) -> Option<(Edge, Site)> {
    let f = g.function(source);
    let ValueFlow::Forward { target } = f.flow.as_deref()? else {
        return None;
    };
    let [call] = f.calls.as_slice() else {
        return None;
    };
    let (edge, upstream) = bind(g, source, target, call.line, None)?;
    (upstream != entry.owner && !through::cyclic(g, upstream, &[entry, edge]))
        .then_some((edge, upstream))
}

// A real control site, independent of the spelling of the stage. An exit or
// assertion recorded on its own does not give us two arms to exercise.
fn stimulus(
    g: &Graph<'_>,
    source: Site,
    edge: Option<Edge>,
    evidence: &mut Vec<Evidence>,
) -> Option<String> {
    let p = g.function(source);
    if let Some(n) = p.guards.iter().copied().find(|&n| g.condition(source, n)) {
        evidence.push(g.cite(source, n, "producer_condition"));
        let fixed = edge.and_then(|e| super::conditions::supplied(g, e, source, n));
        let mut probe = if let Some(result) = fixed {
            format!(
                "The caller passes a constant. Verify {}:{n} stays {result} on this path.",
                p.name
            )
        } else {
            format!(
                "Trace which arms of {}:{n} are reachable from this caller.",
                p.name
            )
        };
        if let Some(next) = super::conditions::next(g, source, n, fixed) {
            evidence.push(g.cite(source, next, "next_condition"));
            probe.push_str(&format!(" Check reachability at line {next}."));
        }
        Some(probe)
    } else {
        let n = *p.loops.first()?;
        evidence.push(g.cite(source, n, "producer_loop"));
        Some(format!(
            "If reachable from this caller, try zero iterations and a late failure in {} at line {n}.",
            p.name
        ))
    }
}

fn collects(g: &Graph<'_>, site: Site, name: &str, line: u32) -> bool {
    let f = g.function(site);
    f.work
        .iter()
        .any(|w| matches!(w, Work::Output { stage: Stage::Materialize, line: at, demand: None } if *at == line))
        && f.calls.iter().any(|c| {
            c.name == name
                && c.line == line
                && c.args.len() == 1
                && match g.pack(site) {
                    Pack::Python => c.receiver.is_none() && super::outputs::container(g, site, name),
                    Pack::JavaScript => {
                        c.receiver.as_deref() == Some("Array")
                            && name == "from"
                            && !g.doc(site).entry.syntax.masked.contains("Array")
                    }
                    _ => false,
                }
        })
}

// Rank by what can be compared. The order says nothing about runtime cost.
#[derive(PartialOrd, Ord, PartialEq, Eq)]
enum Comparison {
    Replay,
    Effect,
    Conditions,
    Transform,
    Narrow,
    Direct,
}
type Priority = (Comparison, bool, bool, bool, bool, bool);

/// Tool selections often point at the definition line alone. The caller
/// has already established a unique enclosing function. Treat just that
/// line like its qualified name, keeping interior ranges exact.
pub(super) fn selection(g: &Graph<'_>, site: Site, task: &Task) -> (u32, u32) {
    let f = g.function(site);
    match task.location() {
        Some((_, lo, hi)) if lo != f.start || lo != hi => (lo, hi),
        _ => (f.start, f.end),
    }
}

fn compare(
    g: &Graph<'_>,
    edge: Edge,
    source: Site,
    origin: Site,
    control: Option<&str>,
    evidence: &mut Vec<Evidence>,
) -> Option<(Comparison, String, String, Option<Site>)> {
    let owner = edge.owner;
    let f = g.function(owner);
    let caller = &f.name;
    let producer = &g.function(source).name;
    let Some(h) = f.handoff.as_deref() else {
        let probe = control?;
        return Some(if g.call(edge).standalone {
            (
                Comparison::Effect,
                format!(
                    "{caller} calls {producer} without using its result. What must the call still do?"
                ),
                format!(
                    "{probe} In isolation, omit just that call. Compare errors and visible state before and after a retry. Keep any required effect."
                ),
                None,
            )
        } else {
            (
                Comparison::Replay,
                format!("Is the return value all {caller} needs from {producer}?"),
                format!(
                    "{probe} In isolation, replay the result without running {producer}. Check for changes in object identity, visible state and the next call."
                ),
                None,
            )
        });
    };
    match &h.output {
        OutputUse::Member(_) | OutputUse::Index => {
            let demand = if let OutputUse::Member(field) = &h.output {
                evidence.push(g.doc(owner).cite(h.line, field, "member_read"));
                format!(".{field}")
            } else {
                evidence.push(g.cite(owner, h.line, "index_read"));
                "the indexed value".into()
            };
            let probe =
                control.unwrap_or("Hold that value fixed and vary another part of the input.");
            Some((
                Comparison::Narrow,
                format!("Could {caller} request just {demand} from {producer}?"),
                format!(
                    "{probe} Compare a direct read with the original. Would it skip required validation or effects?"
                ),
                None,
            ))
        }
        OutputUse::Argument(name) if collects(g, owner, name, h.line) => {
            evidence.push(g.doc(owner).cite(h.line, name, "materialization"));
            Some((
                Comparison::Narrow,
                format!("Does {caller} need the whole collection before the first item from {producer} is useful?"),
                "Compare taking one item directly with consuming the full result. Force a late failure. Check when it surfaces, cleanup and whether callers need a second pass.".into(),
                None,
            ))
        }
        OutputUse::Argument(name) => {
            let (_, dest) = bind(g, owner, name, h.line, None)?;
            if dest == source || dest == origin {
                return None;
            }
            let sink = &g.function(dest).name;
            evidence.push(g.doc(owner).cite(h.line, name, "consumer_call"));
            evidence.push(g.cite(dest, g.function(dest).start, "consumer"));
            let input = format!("{caller} passes the result of {producer} to {sink}.");
            if let Some(peer) = direct(g, dest, [owner, source, origin]) {
                evidence.push(g.cite(peer.owner, g.call(peer).line, "direct_call"));
                let other = &g.function(peer.owner).name;
                let probe =
                    control.unwrap_or("Try an input the first stage might reject or change.");
                Some((
                    Comparison::Direct,
                    format!("{input} {other} passes its input directly. What does {producer} add?"),
                    format!(
                        "{probe} Check input compatibility and compare both paths in isolation. If {sink} needs the conversion, could it change too? Preserve output, errors and effects, including work moved to {other}."
                    ),
                    Some(dest),
                ))
            } else if let Some(probe) = control {
                Some((
                    Comparison::Transform,
                    format!("{input} Could {sink} take a narrower input?"),
                    format!(
                        "{probe} Trace what {sink} reads. Compare supplying only that data, including whether {sink} should run at all."
                    ),
                    Some(dest),
                ))
            } else {
                Some((
                    Comparison::Transform,
                    format!("{input} Which inputs could become indistinguishable?"),
                    format!(
                        "Vary one detail that matters. Compare values before {producer} and at {sink}. If the distinction is lost, test branching earlier and preserve required effects."
                    ),
                    Some(dest),
                ))
            }
        }
    }
}

pub(super) fn fits(check: &str, follow: &str, evidence: &[Evidence], reserve: usize) -> bool {
    let bytes: usize = evidence
        .iter()
        .map(|e| e.path.len() + e.symbol.len() + 24)
        .sum();
    evidence.len() <= MAX_EVIDENCE
        && check.len() <= 512
        && follow.len() <= 512
        && check.len() + follow.len() + bytes + reserve <= 1024
}

// The other caller projects the same member, without requiring a call
// between the producers. Keep this a bounded comparison within one scope.
pub(super) fn parallel(
    g: &Graph<'_>,
    edge: Edge,
    source: Site,
) -> Option<(String, Site, [Evidence; 3])> {
    let owner = edge.owner;
    let f = g.function(owner);
    let h = f.handoff.as_ref()?;
    let OutputUse::Member(field) = &h.output else {
        return None;
    };
    let c = g.call(edge);
    let functions = &g.doc(owner).entry.syntax.functions;
    if h.producer.0 != c.name || h.producer.1 != c.line || functions.len() > 256 || !label(field) {
        return None;
    }
    let mut found = None;
    for (function, other) in functions.iter().enumerate() {
        let site = Site {
            file: owner.file,
            function,
        };
        let Some(read) = other.handoff.as_ref() else {
            continue;
        };
        if site == owner
            || site == source
            || other.owner != f.owner
            || read.output != h.output
            || !label(&other.name)
            || !routes::eligible(g, site)
        {
            continue;
        }
        let Some((call, peer)) = bind(g, site, &read.producer.0, read.producer.1, None) else {
            continue;
        };
        if peer == source || peer == owner || g.call(call).args.len() != c.args.len() {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some((
            field.clone(),
            peer,
            [
                g.doc(site)
                    .cite(read.producer.1, &read.producer.0, "peer_call"),
                g.cite(peer, g.function(peer).start, "peer_producer"),
                g.doc(site).cite(read.line, field, "peer_read"),
            ],
        ));
    }
    found
}

fn candidate(
    g: &Graph<'_>,
    edge: Edge,
    selected: Option<Site>,
    task: &Task,
) -> Option<(Priority, Observation)> {
    let owner = edge.owner;
    let call = g.call(edge);
    let role = if g.function(owner).handoff.is_some() {
        "producer_call"
    } else if call.standalone {
        "discarded_call"
    } else {
        "returned_call"
    };
    let mut evidence = vec![g.doc(owner).cite(call.line, &call.name, role)];
    let (_, source) = bind(g, owner, &call.name, call.line, Some(&mut evidence))?;
    evidence.push(g.cite(source, g.function(source).start, "producer"));
    let origin = if let Some((via, dest)) = forwarded(g, source, edge) {
        let forward = g.call(via);
        evidence.push(
            g.doc(source)
                .cite(forward.line, &forward.name, "forward_call"),
        );
        evidence.push(g.cite(dest, g.function(dest).start, "upstream"));
        dest
    } else {
        source
    };
    let control = stimulus(g, origin, (origin == source).then_some(edge), &mut evidence);
    let (kind, mut check, mut follow_up, consumer) =
        compare(g, edge, source, origin, control.as_deref(), &mut evidence)?;
    let metric = task.scope.as_ref()?.metric.unwrap_or("outcome");
    let peer = (kind == Comparison::Narrow)
        .then(|| super::views::peer(g, edge, source))
        .flatten();
    if peer.is_some() && control.is_none() {
        follow_up="Hold the visible value fixed and alter discarded data. Would skipping work change validation, effects or the next use?".into();
    }
    if peer.is_none()
        && kind == Comparison::Narrow
        && evidence.len() + 3 <= MAX_EVIDENCE
        && let Some((field, peer, cites)) = parallel(g, edge, source)
    {
        let question = format!(
            "Another caller reads .{field} from {}. Could it replace {} for {}? Verify the field means the same thing.",
            g.function(peer).name,
            g.function(source).name,
            g.function(owner).name
        );
        let mut all = evidence.clone();
        all.extend(cites);
        if fits(&question, &follow_up, &all, 160) {
            evidence = all;
            check = question;
            let next = " Compare remaining state, order and the next operation.";
            if fits(&check, &format!("{follow_up}{next}"), &evidence, 160) {
                follow_up.push_str(next);
            }
        }
    }
    if let Some(binding) = &call.method_binding {
        follow_up.insert_str(
            0,
            &format!(
                "Confirm {} still invokes {}.{}. ",
                call.name, binding.receiver, binding.method
            ),
        );
    }
    follow_up.push_str(match metric {
        "elapsed_time" => " Time the whole operation.",
        "peak_bytes" => " Compare peak live bytes end to end.",
        "throughput" => " Compare completed units per second including setup.",
        _ => "",
    });
    // Keep the whole path or withhold this optional experiment. Reserve room
    // for the plain-text labels, separators and line numbers.
    if !fits(&check, &follow_up, &evidence, 64) {
        return None;
    }
    let mut question = Observation {
        metric: metric.into(),
        check,
        follow_up,
        evidence,
    };
    super::consumers::contrast(g, edge, source, &mut question);
    let linked = peer.is_some_and(|other| other.add(&mut question, ""));
    if let Some(site) = selected {
        let inside = |e: &Evidence| {
            e.path == g.doc(site).path
                && (g.function(site).start..=g.function(site).end).contains(&e.line)
        };
        if site != owner
            && site != source
            && site != origin
            && Some(site) != consumer
            && !(linked && question.evidence.iter().any(inside))
        {
            return None;
        }
        let (lo, hi) = selection(g, site, task);
        if !question.evidence.iter().any(|e| {
            inside(e)
                && ((lo..=hi).contains(&e.line)
                    || matches!(e.role.as_str(), "field_input" | "peer_input")
                        && e.end_line.is_some_and(|n| (lo..=hi).contains(&n)))
        }) {
            return None;
        }
    }
    // A second grounded use gives a test of the cost elsewhere. Respect
    // the selected caller before using this to break a tie.
    let priority = (
        kind,
        selected == Some(owner),
        linked,
        question.evidence.iter().any(|e| {
            matches!(
                e.role.as_str(),
                "other_read" | "peer_read" | "opposite_call"
            )
        }),
        control.is_some(),
        owner.file != source.file,
    );
    Some((priority, question))
}

/// Look for an existing control even if a finding has already identified
/// a local improvement. Keep exact bindings, range and evidence budgets.
pub(super) fn shortcut(
    g: &Graph<'_>,
    site: Site,
    via: Option<Edge>,
    task: &Task,
) -> Option<Observation> {
    let mut best = None;
    let owner = via.map_or(site, |e| e.owner);
    let owners = std::iter::once(owner).chain(
        g.nearby_callers(site)
            .take(if via.is_some() { 0 } else { routes::BREADTH })
            .map(|e| e.owner),
    );
    let mut seen = std::collections::BTreeSet::new();
    for owner in owners {
        if !seen.insert(owner) || !routes::eligible(g, owner) {
            continue;
        }
        let f = g.function(owner);
        let Some(h) = &f.handoff else { continue };
        if !matches!(h.output, OutputUse::Argument(_)) || f.calls.len() > routes::BREADTH {
            continue;
        }
        let Some(index) = f
            .calls
            .iter()
            .position(|c| c.name == h.producer.0 && c.line == h.producer.1)
        else {
            continue;
        };
        let edge = Edge { owner, index };
        if via.is_some_and(|e| e != edge) {
            continue;
        }
        if let Some(((Comparison::Direct, ..), q)) = candidate(g, edge, Some(site), task) {
            if best.is_some() {
                return None;
            }
            best = Some(q);
        }
    }
    best
}

pub(super) fn attach(
    snapshot: &crate::snapshot::Snapshot,
    task: &Task,
    selected: Option<Site>,
    report: &mut Report,
) {
    let Some(scope) = &task.scope else { return };
    if selected.is_none()
        && task.anchor.is_none()
        && let Some(q) = super::remaining::revisit(snapshot, task, report)
    {
        report.investigation = Some(q);
        return;
    }
    if super::inputs::present(snapshot, task, selected)
        && let Some(question) = super::inputs::find(&Graph::new(snapshot), task, selected, None)
    {
        report.investigation = Some(question);
        return;
    }
    // A connection explains prior work. On an exact selection it does
    // not replace the live comparison that could challenge that history.
    let strong = report.findings.iter().any(|h| {
        !matches!(h.kind.as_str(), "lookup" | "file" | "probe" | "area")
            || selected.is_none() && !h.connections.is_empty()
    });
    // Preserve broad finding priority and the lazy call index. A targeted
    // call comparison can still miss effects or a second use of the result.
    if strong
        && selected.is_none_or(|s| {
            !snapshot.files[s.file]
                .entry
                .syntax
                .relations
                .iter()
                .take(RELATION_BUDGET)
                .any(|r| match r {
                    Relation::Effects {
                        first,
                        second,
                        reader,
                    } => [first.0, second.0, reader.0].contains(&s.function),
                    Relation::ResultParts(path) => path.involves(s.function),
                    _ => false,
                })
        })
    {
        if let Some(site) = selected {
            let g = Graph::new(snapshot);
            report.investigation = super::choices::find(&g, Some(site), None, task)
                .or_else(|| shortcut(&g, site, None, task));
        }
        return;
    }
    let g = &Graph::new(snapshot);
    if let Some(question) = super::representations::observation(g, task, selected, None) {
        let cites = |role| question.evidence.iter().any(|e| e.role == role);
        let effects = cites("second_effect");
        // Two calls side by side are already visible on one read. Keep
        // this as a fallback in an open survey. A resolved helper hides
        // the second effect, so retain that comparison up front.
        let fallback = selected.is_none() && effects && !cites("effect_call");
        if !strong || effects || cites("shared_result") {
            report.investigation = Some(question);
        }
        if !fallback {
            return;
        }
    }
    if report.investigation.is_none()
        && let Some(q) = super::choices::find(g, selected, None, task)
    {
        report.investigation = Some(q);
        return;
    }
    if strong || report.findings.iter().any(|f| f.kind == "area") {
        return;
    }
    let mut best = None;
    let mut handoffs = 96;
    let mut contrasts = 64;
    let mut controls = 256;
    let mut consider = |site| {
        let f = g.function(site);
        if selected.is_none_or(|s| s == site)
            && f.decisions.len() >= 4
            && !f.exits.is_empty()
            && contrasts > 0
        {
            let rank = (
                Comparison::Conditions,
                selected.is_some(),
                false,
                false,
                false,
                false,
            );
            if best.as_ref().is_none_or(|r| &rank > r) {
                contrasts -= 1;
                if let Some(q) = super::modes::find(g, site, task) {
                    best = Some(rank);
                    report.investigation = Some(q);
                }
            }
        }
        if selected.is_none_or(|s| s == site) && !f.shared_reads.is_empty() {
            let rank = (
                Comparison::Transform,
                selected.is_some(),
                true,
                false,
                false,
                false,
            );
            if best.as_ref().is_none_or(|r| &rank > r)
                && let Some(question) = super::remaining::shared(g, site, task)
            {
                best = Some(rank);
                report.investigation = Some(question);
            }
        }
        if f.calls.is_empty()
            || f.calls.len() > routes::BREADTH
            || !label(&f.name)
            || !routes::eligible(g, site)
        {
            return;
        }
        for (index, c) in f.calls.iter().enumerate() {
            if f.handoff
                .as_deref()
                .is_some_and(|h| h.producer.0 == c.name && h.producer.1 == c.line)
            {
                if handoffs == 0 || !routes::possible(g, site, c) {
                    continue;
                }
                handoffs -= 1;
            } else if (c.standalone || c.returned)
                && f.handoff.is_none()
                && controls > 0
                && routes::possible(g, site, c)
            {
                controls -= 1;
            } else {
                continue;
            }
            if let Some((rank, question)) =
                candidate(g, Edge { owner: site, index }, selected, task)
                && best.as_ref().is_none_or(|r| &rank > r)
            {
                best = Some(rank);
                report.investigation = Some(question);
            }
        }
    };
    if let Some(site) = selected {
        consider(site);
        let mut seen = std::collections::BTreeSet::from([site]);
        let callers = || g.nearby_callers(site).take(routes::BREADTH);
        for edge in callers() {
            if seen.insert(edge.owner) {
                consider(edge.owner);
            }
        }
        // A location in the underlying producer can reach the same returned
        // projection through a simple forwarding layer. Rebind both calls.
        for edge in callers()
            .filter(|e| {
                matches!(
                    g.function(e.owner).flow.as_deref(),
                    Some(ValueFlow::Forward { .. })
                ) || g
                    .doc(e.owner)
                    .entry
                    .syntax
                    .field_sources
                    .iter()
                    .any(|v| v.function == e.owner.function && v.line == g.call(*e).line)
            })
            .flat_map(|e| g.nearby_callers(e.owner))
            .take(routes::BREADTH)
        {
            if g.function(edge.owner).handoff.is_some() && seen.insert(edge.owner) {
                consider(edge.owner);
            }
        }
        return;
    }
    for (file, doc) in g.snapshot.files.iter().enumerate() {
        if doc.entry.syntax.incomplete
            || !scope.includes(&doc.path)
            || task.anchor.is_some() && doc.path != task.raw
        {
            continue;
        }
        let mut examples = None;
        for (function, f) in doc.entry.syntax.functions.iter().enumerate() {
            if (f.decisions.len() < 4 || f.exits.is_empty())
                && f.shared_reads.is_empty()
                && f.handoff.is_none()
                && !f.calls.iter().any(|c| c.returned || c.standalone)
                || task.anchor.is_none()
                    && scope.paths.is_empty()
                    && examples
                        .get_or_insert_with(|| super::selection::exercises(g, file))
                        .contains(&function)
            {
                continue;
            }
            consider(Site { file, function });
        }
    }
}

#[test]
fn a_strong_finding_skips_even_the_lazy_call_index() {
    use crate::{model::Finding, snapshot, terms::Scope};
    let snapshot = snapshot::build(Default::default(), Default::default());
    let mut report = Report::new(
        "stateless",
        &snapshot.id,
        Default::default(),
        vec![Finding {
            kind: "demand".into(),
            ..Default::default()
        }],
    );
    let task = Task::structured(
        None,
        Scope {
            paths: vec![],
            metric: None,
        },
    );
    attach(&snapshot, &task, None, &mut report);
    assert!(snapshot.names.get().is_none() && report.investigation.is_none());
}
