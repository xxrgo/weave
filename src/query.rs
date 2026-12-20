//! Select likely entry points first. Then join to exceptions and separating checks.
mod after_call;
pub(crate) mod atlas;
mod avoid;
mod boundary;
#[cfg(test)]
mod cases;
mod choices;
mod conditions;
mod consumers;
mod continuation;
mod coverage;
mod cpp;
pub(crate) mod cpp_data;
pub(crate) mod cpp_index;
pub(crate) mod demand;
pub(crate) mod design;
pub(crate) mod dispatch;
mod effects;
mod entry;
mod experiment;
mod forms;
mod growth;
mod inputs;
mod interaction;
mod joint;
mod keys;
mod modes;
pub(crate) mod observed;
pub(crate) mod outputs;
mod overrides;
pub(crate) mod packs;
pub(crate) mod paired;
mod peers;
mod pipeline;
pub(crate) mod platform;
pub(crate) mod prefix;
pub(crate) mod probe;
pub(crate) mod reach;
mod receivers;
pub(crate) mod remaining;
mod repetition;
mod representations;
pub(crate) mod result_branches;
mod reuse;
mod routes;
mod scan;
mod selection;
mod stages;
pub(crate) mod text;
mod through;
pub(crate) mod trail;
mod views;

use crate::{
    graph::{Edge, Graph, Site},
    model::{Coverage, Finding, compact},
    snapshot::Snapshot,
    terms::{Task, identifier_present, words},
};
use std::collections::BTreeSet;

pub(crate) fn path_matches(task: &Task, path: &str) -> bool {
    let p = path.to_lowercase();
    if let Some((selected, _)) = task.source() {
        return p == selected;
    }
    let base = p.rsplit('/').next().unwrap_or_default();
    let q = task.search();
    [p.as_str(), base].iter().any(|key| {
        q.match_indices(key).any(|(i, _)| {
            let before = &q[..i];
            let after = &q[i + key.len()..];
            !before.ends_with(|ch: char| ch.is_alphanumeric() || "._-/".contains(ch))
                && !after.starts_with(|ch: char| ch.is_alphanumeric() || "_-/".contains(ch))
                && (!after.starts_with('.') || after.len() == 1 || after.starts_with(". "))
        })
    })
}

fn score(task: &Task, g: &Graph<'_>, s: Site, in_path: bool) -> usize {
    let f = g.function(s);
    let name = f.name.as_str();
    let explicit = task.exact(name);
    let test_only = g.test_only(s);
    if !task.identifiers.is_empty() && !explicit && !in_path {
        return 0;
    }
    if test_only
        && !in_path
        && task.anchor.is_none()
        && !task.asks_tests()
        && !(explicit && (task.search() == name.to_lowercase() || name.starts_with("test_")))
    {
        return 0;
    }
    if explicit {
        let head = g.doc(s).line(f.start);
        let public = head.starts_with("pub ") || head.starts_with("export ");
        let path = &g.doc(s).path;
        let entry = matches!(
            path.rsplit('/').next(),
            Some("lib.rs" | "mod.rs" | "__init__.py" | "index.js" | "index.ts")
        );
        return 130
            + usize::from(in_path) * 20
            + task.overlap(path).min(2) * 3
            + usize::from(entry) * 2
            + usize::from(public) * 4
            + usize::from(!test_only) * 2;
    }
    let terms = words(name);
    let overlap = terms.intersection(&task.words).count();
    if in_path {
        return 55 + overlap.min(5) * 4;
    }
    if task.anchor.is_some() {
        return 0;
    }
    let path_overlap = task.overlap(&g.doc(s).path);
    if overlap == 1
        && terms
            .intersection(&task.words)
            .any(|t| task.needs_subject(t))
        && !entry::contextual(task, name, &g.doc(s).path)
    {
        return 0;
    }
    if overlap == 0 {
        if path_overlap > 0 && !test_only {
            let head = g.doc(s).line(f.start);
            if head.starts_with("pub ") || head.starts_with("export ") {
                return 9 + path_overlap.min(3);
            }
        }
        return 0;
    }
    let n = terms.len();
    if overlap == 1 && n > 1 && task.words.len() > 3 && path_overlap == 0 {
        return 0;
    }
    14 * overlap.min(6)
        + usize::from(n == overlap) * 8
        + path_overlap.min(2) * 3
        + usize::from(!test_only) * 6
}

fn diagnostic(g: &Graph<'_>, task: &Task) -> Option<Finding> {
    let search = task.search();
    let mut candidates = Vec::new();
    let mut named_operation = None;
    for (file, d) in g.snapshot.files.iter().enumerate() {
        for literal in &d.entry.syntax.literals {
            let text = literal
                .text
                .trim()
                .trim_matches(['\'', '"', '\x60'])
                .to_lowercase();
            if text.len() < 4
                || (!text.contains([' ', '_', '-', ':', '!', '.'])
                    && !text.chars().any(|c| c.is_numeric())
                    && !search.contains('"')
                    && !search.contains('\x60')
                    && search != text)
            {
                continue;
            }
            if !identifier_present(search, &text) {
                continue;
            }
            let Some(s) = g.containing(file, literal.line) else {
                continue;
            };
            let f = g.function(s);
            if g.test_only(s) {
                continue;
            }
            let line = d.line(literal.line);
            let likely = f.exits.contains(&literal.line)
                || ["throw", "raise", "error", "Error", "Err(", "panic!", "fail"]
                    .iter()
                    .any(|s| line.contains(s));
            if !likely
                && task.anchor.is_none()
                && !search.contains(['"', '`'])
                && *named_operation
                    .get_or_insert_with(|| g.definitions.keys().any(|name| task.exact(name)))
            {
                // An example prompt or fixture label can reproduce the
                // request verbatim. A named operation is a stronger entry.
                continue;
            }
            if !likely
                && !search.contains('"')
                && !search.contains('\x60')
                && task.anchor.is_none()
                && search != text
            {
                continue;
            }
            candidates.push((text.len() + usize::from(likely) * 32, s, literal.line, text));
        }
    }
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    let (_, s, line, matched) = candidates.first()?;
    let f = g.function(*s);
    let name = compact(&f.name, 64);
    let mut evidence = vec![g.cite(*s, *line, "literal")];
    let mut objection =
        "A matching string alone does not establish which condition produced the observed failure."
            .to_owned();
    if let Some((_, other, at, _)) = candidates
        .iter()
        .skip(1)
        .find(|(_, other, _, t)| t == matched && other != s)
    {
        evidence.push(g.cite(*other, *at, "other_literal"));
        objection = format!(
            "{} contains the same literal. Disambiguate the emitting path before changing either site.",
            compact(&g.function(*other).name, 54)
        );
    }
    if let Some(&guard) = f
        .guards
        .iter()
        .rev()
        .find(|&&l| l <= *line && g.condition(*s, l))
    {
        evidence.push(g.cite(*s, guard, "nearby_condition"));
    }
    let caller = g
        .incoming(*s)
        .find(|e| !g.test_only(e.owner) && g.plausible_call(*e, *s));
    let alternative = if let Some(e) = caller {
        evidence.push(g.cite(e.owner, g.call(e).line, "possible_caller"));
        format!(
            "Trace the value through {} before changing the diagnostic in {name}.",
            compact(&g.function(e.owner).name, 54)
        )
    } else {
        format!(
            "Reproduce the failure at {name} before changing the text or suppressing the error."
        )
    };
    let mut check="Vary the input across the nearby success and failure cases. Verify the emitted value and the caller's response.".to_owned();
    if let Some(e) = g.assertion(*s) {
        check = format!("Start with {}. {check}", e.symbol);
        evidence.push(e);
    }
    Some(
        Finding {
            kind: "diagnostic".into(),
            standing: "observed".into(),
            summary: format!("{name} contains the matching literal."),
            alternative,
            objection,
            check,
            evidence,
            ..Finding::default()
        }
        .finish(),
    )
}

fn lookup(g: &Graph<'_>, s: Site, task: &Task) -> Finding {
    let f = g.function(s);
    let name = compact(&f.name, 64);
    let scoped = (task.scope.is_some() || task.source().is_some() && f.owner.is_some())
        && routes::eligible(g, s);
    let ambiguous = !scoped && g.single_target(s, &f.name).is_none() && !g.test_only(s);
    let mut evidence = vec![g.cite(s, f.start, if f.is_test { "test" } else { "definition" })];
    let mut alternative = String::new();
    let mut objection = String::new();
    let mut check = String::new();
    if ambiguous {
        if let Some(&other) = g.definitions[f.name.as_str()].iter().find(|&&candidate| {
            candidate != s && g.pack(candidate) == g.pack(s) && !g.test_only(candidate)
        }) {
            evidence.push(g.cite(other, g.function(other).start, "ambiguous_definition"));
        }
        objection="Multiple definitions share this name. Confirm the import or receiver before tracing calls.".into();
    } else if !task.lookup {
        if let Some(e) = g.nearby_callers(s).take(512).find(|e| {
            if scoped {
                routes::eligible(g, e.owner) && routes::resolve(g, *e) == Ok(s)
            } else {
                !g.test_only(e.owner) && g.plausible_call(*e, s)
            }
        }) {
            evidence.push(g.cite(e.owner, g.call(e).line, "possible_caller"));
            alternative = format!(
                "Inspect how {} uses the result before changing {name}.",
                compact(&g.function(e.owner).name, 54)
            );
            objection =
                "The call matches by name. Its binding and runtime path are unverified.".into();
        }
        if let Some(&line) = f.guards.iter().find(|&&line| g.condition(s, line)) {
            evidence.push(g.cite(s, line, "condition"));
            check =
                format!("Compare reachable outcomes of the condition at line {line} in {name}.");
        }
        if let Some(e) = g.assertion(s) {
            check = format!("Exercise the assertion in {}. {check}", e.symbol)
                .trim()
                .to_owned();
            evidence.push(e);
        }
    }
    Finding {
        kind: "lookup".into(),
        standing: "observed".into(),
        summary: format!(
            "{} {name} in {}.",
            if f.is_test { "Test" } else { "Definition" },
            g.doc(s).path
        ),
        alternative,
        objection,
        check,
        evidence,
        ..Finding::default()
    }
    .finish()
}

/// Prefer a concrete contrast over a generic timing question. Only walk
/// beyond a selected operation when its binding is sufficiently specific.
fn opportunity(g: &Graph<'_>, site: Site, task: &Task, follow: bool) -> Option<Finding> {
    let f = g.function(site);
    if task.lookup || g.test_only(site) || g.single_target(site, &f.name) != Some(site) {
        return None;
    }
    // Compare work that can grow with two dimensions before settling on
    // a constant number of matching calls at the entry point.
    if follow && let Some(hit) = reach::local(g, site) {
        return Some(hit);
    }
    let local = follow.then(|| growth::find(g, site)).flatten();
    let strong = follow.then(|| scan::strong(g, site)).flatten();
    let downstream = follow.then(|| scan::downstream(g, site, task)).flatten();
    let nested = (follow && local.is_none() && strong.is_none() && downstream.is_none())
        .then(|| through::find(g, site, task))
        .flatten();
    if task.scope.is_some()
        && follow
        && let Some(hit) = prefix::find(g, site)
    {
        return Some(hit);
    }
    let repeated = repetition::find(g, site, task);
    if let Some(hit) = scan::prefer(
        local.or(strong).or_else(|| peers::selected(g, site, task)),
        downstream
            .as_ref()
            .filter(|h| {
                h.work_experiment()
                    || matches!(
                        h.kind.as_str(),
                        "alternative"
                            | "boundary"
                            | "bypass"
                            | "interaction"
                            | "recovery"
                            | "mapping"
                            | "representation"
                            | "selection_pair"
                    )
                    || h.evidence
                        .iter()
                        .any(|e| matches!(e.role.as_str(), "batch_call" | "avoidable_call"))
            })
            .cloned(),
        task,
    )
    .or_else(|| nested.as_ref().filter(|h| h.work_experiment()).cloned())
    {
        return Some(growth::compare(g, site, hit, repeated));
    }
    if repeated.is_some() {
        return repeated;
    }
    if follow && let Some(hit) = avoid::find(g, site) {
        return Some(hit);
    }
    if follow && let Some(hit) = interaction::find(g, site) {
        return Some(hit);
    }
    if follow && let Some(hit) = boundary::find(g, site) {
        return Some(hit);
    }
    let direct = reuse::find(g, site, task);
    if !follow {
        return direct.or_else(|| probe::find(g, site, task));
    }
    if task.scope.is_some()
        && let Some(hit) = paired::find(g, site)
    {
        return Some(hit);
    }
    let question = probe::find(g, site, task);
    let boundary = question.as_ref().is_some_and(|q| {
        q.evidence
            .iter()
            .any(|e| matches!(e.role.as_str(), "loop" | "later_guard" | "materialization"))
    });
    if boundary {
        return question;
    }

    if nested.as_ref().is_some_and(|h| {
        matches!(h.kind.as_str(), "repeat" | "contrast" | "interaction")
            || h.evidence
                .iter()
                .any(|e| matches!(e.role.as_str(), "batch_call" | "avoidable_call"))
    }) {
        return nested;
    }
    if task.scope.is_some()
        && let Some(route) = scan::route(g, site)
        && direct.is_none()
        && nested.is_none()
    {
        return Some(route);
    }
    direct.or(downstream).or(nested).or(question).or_else(|| {
        (task.scope.is_some() || task.metric().is_some())
            .then(|| scan::local(g.doc(site), f, None, true))
            .flatten()
    })
}

fn scoped(
    snapshot: &Snapshot,
    task: &Task,
    scope: (&str, u32, u32),
    coverage: &mut Coverage,
) -> Option<Finding> {
    let location = text::span(snapshot, scope, coverage)?;
    if !task.lookup
        && task.scope.is_some()
        && let Some(doc) = snapshot
            .files
            .iter()
            .find(|d| d.path == location.evidence[0].path)
        && let Some(hit) = platform::find(snapshot, doc, Some((scope.1, scope.2)))
    {
        return entry::attach(hit, location.evidence[0].clone());
    }
    if !task.lookup
        && task.scope.is_some()
        && let Some(doc) = snapshot
            .files
            .iter()
            .find(|d| d.path == location.evidence[0].path)
        && let Some(hit) = cpp::rollback(doc, Some((scope.1, scope.2)))
    {
        return growth::with_span(hit, &location.evidence[0]);
    }
    if task.scope.is_some()
        && location.evidence.len() == 1
        && let Some(file) = snapshot.files.iter().position(|d| {
            d.path == location.evidence[0].path && !d.entry.syntax.callbacks.is_empty()
        })
    {
        let g = Graph::new(snapshot);
        if let Some(hit) = scan::callbacks(&g, file, task) {
            return growth::with_span(hit, &location.evidence[0]).map(|h| peers::enrich(&g, h));
        }
    }
    if !task.lookup
        && location.evidence.len() == 1
        && let Some(doc) = snapshot
            .files
            .iter()
            .find(|d| d.text_only && d.path == location.evidence[0].path)
        && let Some(hit) = cpp::focused(snapshot, doc, None, Some((scope.1, scope.2)), task)
    {
        return growth::with_span(hit, &location.evidence[0]);
    }
    if task.lookup || location.evidence.len() != 2 {
        return Some(location);
    }
    let root = &location.evidence[1];
    let source = &location.evidence[0];
    let g = Graph::new(snapshot);
    let mapped = g.definitions.get(root.symbol.as_str()).and_then(|sites| {
        let mut matches = sites
            .iter()
            .copied()
            .filter(|&s| g.doc(s).path == root.path && g.function(s).start == root.line);
        let site = matches.next()?;
        if matches.next().is_some() || g.doc(site).entry.syntax.incomplete {
            return None;
        }
        if g.function(site).is_test {
            return from_test(&g, task, Some(site), coverage);
        }
        let selected = task.selected(&root.symbol);
        if task.scope.is_some()
            && let Some(hit) = result_branches::find(&g, site, task, true)
        {
            return entry::attach(hit, source.clone());
        }
        if task.scope.is_some()
            && let Some(hit) = prefix::find(&g, site)
                .or_else(|| paired::find(&g, site))
                .or_else(|| stages::find(&g, site))
            && hit
                .evidence
                .iter()
                .any(|e| e.path == source.path && (scope.1..=scope.2).contains(&e.line))
        {
            return entry::attach(hit, source.clone());
        }
        if let Some(hit) = keys::find(&g, site)
            && hit
                .evidence
                .iter()
                .any(|e| e.path == source.path && (scope.1..=scope.2).contains(&e.line))
        {
            return growth::with_span(hit, source);
        }
        if task.scope.is_some()
            && let Some(hit) = demand::find(&g, site, task)
        {
            return growth::with_span(hit, source);
        }
        let downstream = scan::downstream(&g, site, task);
        if task.scope.is_some()
            && downstream.is_none()
            && let Some(hit) = outputs::find(&g, site, task, coverage)
        {
            return entry::attach(hit, source.clone());
        }
        if !g.test_only(site)
            && !g.doc(site).declarations_only
            && let Some(hit) =
                growth::local(g.doc(site), g.function(site), Some((scope.1, scope.2))).or_else(
                    || {
                        scan::local(
                            g.doc(site),
                            g.function(site),
                            Some((scope.1, scope.2)),
                            false,
                        )
                    },
                )
        {
            return growth::with_span(scan::prefer(Some(hit), downstream, task)?, source);
        }
        if let Some(hit) = downstream {
            return growth::with_span(hit, source);
        }
        let mut hit = opportunity(&g, site, &selected, true)?;
        if task.scope.is_some() {
            after_call::enrich(&g, &mut hit);
        }
        // The range must contain an actual site in the explanation. Merely
        // sharing a function or file with the selected lines is insufficient.
        hit.evidence
            .iter()
            .any(|e| e.path == source.path && (scope.1..=scope.2).contains(&e.line))
            .then_some(())?;
        if hit.work_experiment() || hit.kind == "area" {
            growth::with_span(hit, source)
        } else {
            entry::attach(hit, source.clone())
        }
    });
    let hit = mapped.unwrap_or(location);
    Some(if task.scope.is_some() {
        peers::enrich(&g, hit)
    } else {
        hit
    })
}

fn from_test(
    g: &Graph<'_>,
    task: &Task,
    selected: Option<Site>,
    coverage: &mut Coverage,
) -> Option<Finding> {
    let (site, witness) = entry::test_call(g, task, selected, coverage)?;
    let scoped = task.selected(&g.function(site).name);
    let hit = opportunity(g, site, &scoped, true)
        .filter(|hit| {
            // A test of the inner helper does not exercise arbitrary callers of
            // that helper. Require evidence flowing outward from the tested site.
            let source = hit
                .evidence
                .iter()
                .find(|e| e.role == "via_call")
                .or(hit.evidence.first());
            source.is_some_and(|e| e.path == g.doc(site).path && e.symbol == g.function(site).name)
        })
        .unwrap_or_else(|| lookup(g, site, &scoped));
    entry::attach(hit, witness)
}

/// Accept a location from the agent's existing investigation. A named
/// source is a scope boundary, including when the name has disappeared.
fn qualified(
    snapshot: &Snapshot,
    task: &Task,
    path: &str,
    selector: &str,
    coverage: &mut Coverage,
) -> Option<Finding> {
    let mut docs = snapshot
        .files
        .iter()
        .enumerate()
        .filter(|(_, d)| d.path.to_lowercase() == path);
    let (file, doc) = docs.next()?;
    if docs.next().is_some() {
        coverage.note("ambiguous source path");
        return None;
    }
    if selector.is_empty() {
        return None;
    }
    if doc.text_only
        && !task.lookup
        && !selector.starts_with('@')
        && let Some(hit) = cpp::focused(snapshot, doc, Some(selector), None, task)
    {
        return Some(hit);
    }
    if doc.text_only && task.scope.is_some() && !selector.starts_with('@') {
        let mut items = doc
            .entry
            .syntax
            .cpp_items
            .iter()
            .filter(|i| i.selected_by(selector));
        if let Some(item) = items.next() {
            if items.next().is_some() {
                coverage.note("ambiguous source symbol");
                return None;
            }
            let mut loc = doc.cite(item.start, &item.name, &item.kind);
            loc.end_line = Some(item.end);
            return Some(
                Finding {
                    kind: "lookup".into(),
                    standing: "observed".into(),
                    summary: format!(
                        "C++ {} {} in {}.",
                        if item.kind == "test_definition" {
                            "definition in test source".into()
                        } else {
                            item.kind.replace('_', " ")
                        },
                        item.name,
                        doc.path
                    ),
                    check: "Check build selection, definitions and test execution independently."
                        .into(),
                    evidence: vec![loc],
                    ..Default::default()
                }
                .finish(),
            );
        }
        let mut matches = doc
            .focused_functions()
            .iter()
            .filter(|f| f.selected_by(selector));
        if let Some(f) = matches.next() {
            if matches.next().is_some() {
                coverage.note("ambiguous source symbol");
                return None;
            }
            if f.pipeline.is_some() {
                return Some(
                    Finding {
                        kind: "lookup".into(),
                        standing: "observed".into(),
                        summary: format!("Definition {} in {}.", compact(selector, 100), doc.path),
                        evidence: vec![doc.cite(f.start, &f.name, "definition")],
                        ..Default::default()
                    }
                    .finish(),
                );
            }
        }
    }
    if doc.text_only || selector.starts_with('@') {
        return text::in_file(
            doc,
            selector.strip_prefix('@').unwrap_or(selector),
            coverage,
        );
    }
    match doc.named_item(selector) {
        Ok(Some(item)) if !doc.entry.syntax.incomplete => {
            let mut site = doc.cite(item.start, &item.name, "declaration");
            site.end_line = Some(item.end);
            return Some(
                Finding {
                    kind: "lookup".into(),
                    standing: "observed".into(),
                    summary: format!(
                        "{} {} {} in {}.",
                        doc.language_name(),
                        item.kind,
                        item.name,
                        doc.path
                    ),
                    evidence: vec![site],
                    ..Default::default()
                }
                .finish(),
            );
        }
        Err(()) => {
            coverage.note("ambiguous source symbol");
            return None;
        }
        _ => {}
    }
    let mut options = doc
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| f.selected_by(selector));
    let (function, f) = options.next()?;
    if options.next().is_some() {
        coverage.note("ambiguous source symbol");
        return None;
    }
    let site = Site { file, function };
    let location = || {
        Finding {
            kind: "lookup".into(),
            standing: "observed".into(),
            summary: format!(
                "{} {} in {}.",
                if f.is_test { "Test" } else { "Definition" },
                compact(selector, 100),
                doc.path
            ),
            evidence: vec![doc.cite(
                f.start,
                &f.name,
                if f.is_test { "test" } else { "definition" },
            )],
            ..Finding::default()
        }
        .finish()
    };
    if task.lookup || doc.entry.syntax.incomplete {
        return Some(location());
    }
    if task.scope.is_some()
        && let Some(hit) = platform::find(snapshot, doc, Some((f.start, f.end)))
    {
        return Some(hit);
    }
    let graph = Graph::new(snapshot);
    let hit = if f.is_test {
        from_test(&graph, task, Some(site), coverage)
    } else {
        let local = task.selected(&f.name);
        if graph.single_target(site, &f.name) == Some(site) {
            opportunity(&graph, site, &local, true)
        } else {
            scan::prefer(
                growth::find(&graph, site).or_else(|| scan::strong(&graph, site)),
                scan::downstream(&graph, site, task),
                task,
            )
            .or_else(|| {
                // The selector has a unique local owner. Restrict this
                // fallback to questions whose edges resolve independently.
                task.scope.as_ref()?;
                prefix::find(&graph, site)
                    .or_else(|| paired::find(&graph, site))
                    .or_else(|| interaction::find(&graph, site))
                    .or_else(|| peers::selected(&graph, site, task))
                    .or_else(|| reach::local(&graph, site))
            })
        }
    };
    let hit = if task.scope.is_some() {
        let prior = scan::prefer(hit, demand::find(&graph, site, task), task);
        scan::prefer(prior, result_branches::find(&graph, site, task, true), task)
    } else {
        hit
    };
    let hit = if task.scope.is_some()
        && hit
            .as_ref()
            .is_none_or(|h| matches!(h.kind.as_str(), "area" | "probe" | "route"))
    {
        outputs::find(&graph, site, task, coverage).or(hit)
    } else {
        hit
    };
    let result = hit.unwrap_or_else(|| {
        if !f.is_test
            && (graph.single_target(site, &f.name) == Some(site)
                || (task.scope.is_some() || f.owner.is_some()) && routes::eligible(&graph, site))
        {
            lookup(&graph, site, task)
        } else {
            location()
        }
    });
    Some(if task.scope.is_some() {
        peers::enrich(&graph, result)
    } else {
        result
    })
}

pub fn discover(
    snapshot: &Snapshot,
    task: &Task,
    limit: usize,
    coverage: &mut Coverage,
) -> Vec<Finding> {
    let mut findings = select(snapshot, task, limit, coverage);
    if findings.iter().any(|hit| hit.kind == "demand") {
        let graph = Graph::new(snapshot);
        for hit in &mut findings {
            after_call::enrich(&graph, hit);
        }
    }
    findings
}

fn select(snapshot: &Snapshot, task: &Task, limit: usize, coverage: &mut Coverage) -> Vec<Finding> {
    if task.quiet() || limit == 0 {
        return Vec::new();
    }
    if let Some(scope) = task.location() {
        return scoped(snapshot, task, scope, coverage)
            .into_iter()
            .collect();
    }
    if let Some((path, selector)) = task.source() {
        return qualified(snapshot, task, path, selector, coverage)
            .into_iter()
            .collect();
    }
    let g = Graph::new(snapshot);
    if let Some(scope) = &task.scope {
        // A scan never falls through to diagnostic or task vocabulary
        // matching. Resolve exactly the entry supplied by the agent.
        if task.anchor.is_none() {
            return scan::survey(&g, &scope.paths, task, limit, coverage);
        }
        if let Some(doc) = snapshot.files.iter().find(|d| d.path == task.raw) {
            if let Some(hit) = platform::find(snapshot, doc, None) {
                return vec![hit];
            }
            return scan::survey(&g, std::slice::from_ref(&doc.path), task, limit, coverage);
        }
        let file = match g.declaration_file(&task.raw) {
            Ok(Some(file)) => file,
            Ok(None) => return vec![],
            Err(()) => {
                coverage.note("ambiguous symbol");
                return vec![];
            }
        };
        return qualified(
            snapshot,
            task,
            &snapshot.files[file].path.to_lowercase(),
            &task.raw,
            coverage,
        )
        .into_iter()
        .collect();
    }
    if !task.lookup && (task.anchor.is_some() || task.metric().is_some()) {
        let mut files = snapshot
            .files
            .iter()
            .filter(|d| path_matches(task, &d.path));
        if let Some(file) = files.next()
            && files.next().is_none()
        {
            let hits = scan::survey(&g, std::slice::from_ref(&file.path), task, limit, coverage);
            if !hits.is_empty() {
                return hits;
            }
        }
    }
    let mut findings = vec![];
    let definition = text::needle(task).is_some_and(|name| {
        g.definitions
            .get(name)
            .is_some_and(|sites| sites.iter().any(|s| !g.test_only(*s)))
    });
    if !definition && let Some(hit) = text::find(snapshot, task, coverage, false) {
        findings.push(hit);
        if findings.len() >= limit {
            return findings;
        }
    }
    if findings.is_empty()
        && !task.lookup
        && let Some(d) = diagnostic(&g, task)
    {
        findings.push(d);
    }
    if findings.len() >= limit {
        return findings;
    }
    let mut ranked = vec![];
    let mut path_match = None;
    for (file, d) in snapshot.files.iter().enumerate() {
        let in_path = path_matches(task, &d.path);
        if in_path && path_match.is_none() {
            path_match = Some(d);
        }
        for function in 0..d.entry.syntax.functions.len() {
            let s = Site { file, function };
            let rank = score(task, &g, s, in_path);
            if rank > 0 {
                ranked.push((rank, s));
            }
        }
    }
    ranked.sort_by_key(|&(rank, s)| (std::cmp::Reverse(rank), s));
    let strongest = ranked.first().map(|(rank, _)| *rank).unwrap_or(0);
    if ranked.len() > 128 {
        coverage.note("candidate limit");
    }
    let mut seen = BTreeSet::new();
    let mut lookups = Vec::new();
    let mut question = None;
    let best = ranked
        .first()
        .filter(|(rank, _)| ranked.get(1).is_none_or(|(next, _)| rank > next))
        .map(|(_, s)| *s);
    // 30 exceeds a lone overlapping word without an explicit identifier.
    // Test language must never displace a confidently named source or path.
    let selected_test = best.filter(|&s| g.function(s).is_test && task.exact(&g.function(s).name));
    if findings.is_empty()
        && path_match.is_none()
        && (strongest < 30 || selected_test.is_some())
        && let Some(hit) = from_test(&g, task, selected_test, coverage)
    {
        return vec![hit];
    }
    for (rank, s) in ranked.into_iter().take(128) {
        if rank * 2 < strongest || (strongest >= 130 && rank < 130) {
            break;
        }
        let f = g.function(s);
        if findings.iter().any(|lead| {
            lead.evidence
                .iter()
                .any(|e| e.symbol == f.name && e.path == g.doc(s).path)
        }) {
            continue;
        }
        if !seen.insert((&f.name, g.pack(s))) {
            continue;
        }
        let follow = best == Some(s)
            && (task.exact(&f.name)
                || task.overlap(&f.name) >= 2
                || entry::contextual(task, &f.name, &g.doc(s).path));
        let scoped = (follow && !task.exact(&f.name)).then(|| task.selected(&f.name));
        if let Some(hit) = opportunity(&g, s, scoped.as_ref().unwrap_or(task), follow) {
            if hit.kind == "probe" {
                question.get_or_insert(hit);
            } else {
                findings.push(hit);
            }
        } else {
            lookups.push(lookup(&g, s, task));
        }
        if findings.len() >= limit {
            break;
        }
    }
    if findings.is_empty()
        && let Some(hit) = question
    {
        findings.push(hit);
    }
    if findings.is_empty() {
        findings.extend(lookups.into_iter().take(limit));
        if findings.is_empty()
            && let Some(hit) = text::find(snapshot, task, coverage, true)
        {
            findings.push(hit);
        }
        if findings.is_empty()
            && let Some(doc) = path_match
            && !doc.text.is_empty()
        {
            findings.push(
                Finding {
                    kind: "lookup".into(),
                    standing: "observed".into(),
                    summary: format!("Found {}.", doc.path),
                    evidence: vec![doc.cite(1, "", "file")],
                    ..Finding::default()
                }
                .finish(),
            )
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::fixture;

    #[test]
    fn direct_navigation_and_unrelated_tasks_remain_quiet() {
        let s = fixture(&[(
            "core.py",
            "def build_map(): pass\ndef slow_way(): build_map()\ndef quick_way(): build_map()",
        )]);
        let find = |q| discover(&s, &Task::new(q, None), 2, &mut s.coverage.clone());
        let out = find("where is build_map?");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "lookup");
        assert_eq!(out[0].evidence.len(), 1);
        assert!(find("rewrite calendar sorting").is_empty());
    }

    #[test]
    fn no_cross_language_join_or_test_only_route() {
        let s = fixture(&[
            (
                "jobs.py",
                "def transform(): pass\ndef upload(): transform()",
            ),
            ("tests/jobs.py", "def test_upload(): transform()"),
            ("api.js", "function serve(){ transform() }"),
        ]);
        let out = discover(
            &s,
            &Task::new("improve upload", None),
            2,
            &mut s.coverage.clone(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "lookup");
    }
}
