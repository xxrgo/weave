//! A scan can be continued from either side of a cited operation.
//! Each link carries both locations and a reusable exact selector.
use super::{Edge, Graph, Site, routes};
use crate::{
    facts::Function,
    model::{Follow, Report},
    snapshot::{Document, Snapshot},
    terms::Task,
};
const LIMIT: usize = 6;

pub(crate) fn anchor(doc: &Document, f: &Function) -> String {
    let name = if let Some(owner) = &f.owner {
        format!("{owner}::{}", f.name)
    } else {
        f.name.clone()
    };
    format!("{}#{name}", doc.path)
}

/// Distinct linked files help a first investigation find an entry. A
/// syntactic edge does not establish which entry actually runs.
pub(crate) fn linked_files(g: &Graph<'_>, site: Site) -> usize {
    use std::collections::BTreeSet;
    let doc = g.doc(site);
    let f = g.function(site);
    if f.calls.is_empty() || !routes::eligible(g, site) {
        return 0;
    }
    let mut files = BTreeSet::new();
    for (index, call) in f.calls.iter().enumerate().take(96) {
        if doc.pack != crate::facts::Pack::Lua
            && !call.qualified
            && (call.receiver.is_some()
                || !doc
                    .entry
                    .syntax
                    .imports
                    .iter()
                    .any(|i| i.local == call.name))
        {
            continue;
        }
        if let Ok((to, _)) = routes::trace(g, Edge { owner: site, index })
            && to.file != site.file
        {
            files.insert(to.file);
        }
    }
    files.len()
}

pub(super) fn link(
    doc: &Document,
    f: &Function,
    line: u32,
    peer_doc: &Document,
    peer: &Function,
    caller: bool,
) -> Follow {
    let (from, to, relation) = if caller {
        (
            peer_doc.cite(line, &peer.name, "caller"),
            doc.cite(f.start, &f.name, "definition"),
            "caller",
        )
    } else {
        (
            doc.cite(line, &f.name, "call"),
            peer_doc.cite(peer.start, &peer.name, "definition"),
            "callee",
        )
    };
    Follow {
        via: Vec::new(),
        also_from: None,
        anchor: anchor(peer_doc, peer),
        relation: relation.into(),
        from,
        to,
    }
}

pub(super) fn add(out: &mut Vec<Follow>, edge: Follow) {
    if out.len() < LIMIT
        && !out
            .iter()
            .any(|e| e.anchor == edge.anchor && e.relation == edge.relation)
    {
        out.push(edge)
    }
}

fn selected(task: &Task, line: u32) -> bool {
    task.location()
        .is_none_or(|(_, lo, hi)| (lo..=hi).contains(&line))
}

fn cpp(doc: &Document, index: usize, task: &Task, out: &mut Vec<Follow>) {
    let functions = doc.focused_functions();
    let f = &functions[index];
    let Some(flow) = &f.pipeline else { return };
    for &(line, i) in &flow.calls {
        if !selected(task, line) {
            continue;
        }
        if let Some(peer) = functions.get(i)
            && peer.pipeline.as_ref().is_some_and(|p| !p.ambiguous_anchor)
        {
            add(out, link(doc, f, line, doc, peer, false))
        }
        if out.len() >= 4 {
            break;
        }
    }
    if !selected(task, f.start) {
        return;
    }
    for caller in functions {
        let Some(calls) = caller.pipeline.as_ref() else {
            continue;
        };
        if let Some((line, _)) = calls.calls.iter().find(|(_, dest)| *dest == index) {
            if !calls.ambiguous_anchor {
                add(out, link(doc, f, *line, doc, caller, true));
            }
            if out.len() == LIMIT {
                break;
            }
        }
    }
}
fn general(g: &Graph<'_>, site: Site, task: &Task, out: &mut Vec<Follow>) {
    if !routes::eligible(g, site) {
        return;
    }
    let f = g.function(site);
    let range = task.location();
    for (index, c) in f
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| range.is_none_or(|(_, lo, hi)| (lo..=hi).contains(&c.line)))
        .take(96)
    {
        let edge = Edge { owner: site, index };
        if let Ok((dest, via)) = routes::trace(g, edge) {
            let mut next = link(g.doc(site), f, c.line, g.doc(dest), g.function(dest), false);
            next.via = via;
            add(out, next);
            if out.len() >= 4 {
                break;
            }
        }
    }
    if !selected(task, f.start) {
        return;
    }
    for edge in g.nearby_callers(site).take(64) {
        if routes::eligible(g, edge.owner)
            && let Ok((dest, via)) = routes::trace(g, edge)
            && dest == site
        {
            let mut next = link(
                g.doc(site),
                f,
                g.call(edge).line,
                g.doc(edge.owner),
                g.function(edge.owner),
                true,
            );
            next.via = via;
            add(out, next);
            if out.len() == LIMIT {
                break;
            }
        }
    }
    if let Some(test) = g.assertion(site) {
        add(
            out,
            Follow {
                via: Vec::new(),
                also_from: None,
                relation: "check".into(),
                anchor: format!("{}:{}", test.path, test.line),
                from: g.cite(site, f.start, "target"),
                to: test,
            },
        )
    }
}

fn selected_entry(g: &Graph<'_>, site: Site, task: &Task, report: &mut Report) {
    general(g, site, task, &mut report.follow);
    super::continuation::append(g, site, task, report);
    if report
        .coverage
        .scope
        .as_ref()
        .and_then(|s| s.entry.as_deref())
        == Some("syntax")
    {
        super::experiment::attach(g.snapshot, task, Some(site), report);
        super::remaining::selected(g, site, task, report);
    }
}

// A source window may end in the next operation. Never promote one
// overlapping function to the selected entry or infer a call between them.
fn narrower(doc: &Document, task: &Task, report: &mut Report) {
    let Some((_, lo, hi)) = task.location() else {
        return;
    };
    let Some(scope) = report.coverage.scope.as_mut() else {
        return;
    };
    if doc.text_only || scope.entry.as_deref() != Some("unresolved") || lo == hi {
        return;
    }
    let syntax = &doc.entry.syntax;
    let before = report.follow.len();
    for f in syntax
        .functions
        .iter()
        .filter(|f| f.start <= hi && lo <= f.end)
        .take(LIMIT)
    {
        if !super::experiment::label(&f.name) {
            continue;
        }
        let target = anchor(doc, f);
        let Some((_, selector)) = target.rsplit_once('#') else {
            continue;
        };
        if syntax
            .functions
            .iter()
            .filter(|v| v.selected_by(selector))
            .take(2)
            .count()
            != 1
            || syntax.items.iter().any(|item| item.selected_by(selector))
        {
            continue;
        }
        add(
            &mut report.follow,
            Follow {
                relation: "narrow".into(),
                anchor: target,
                from: doc.cite(lo.max(f.start), &f.name, "overlap"),
                to: doc.cite(f.start, &f.name, "definition"),
                via: Vec::new(),
                also_from: None,
            },
        );
    }
    if report.follow.len() > before {
        scope.next =
            Some("The range extends beyond one operation. Choose a narrower anchor below.".into());
    }
}

fn live(mut report: Report, s: &Snapshot, task: &Task) -> Report {
    if task.scope.is_none() {
        return report;
    }
    if let Some((path, name)) = task.source() {
        let mut docs = s
            .files
            .iter()
            .enumerate()
            .filter(|(_, doc)| doc.path.to_lowercase() == path);
        let Some((file, doc)) = docs.next() else {
            return report;
        };
        if docs.next().is_some() || doc.entry.syntax.incomplete || name.starts_with('@') {
            return report;
        }
        if task
            .location()
            .is_some_and(|(_, lo, hi)| lo == 0 || hi < lo || hi as usize > doc.text.lines().count())
        {
            return report;
        }
        let fs = if doc.text_only {
            doc.focused_functions()
        } else {
            &doc.entry.syntax.functions
        };
        let mut matches = fs.iter().enumerate().filter(|(_, f)| {
            task.location().map_or_else(
                || f.selected_by(name),
                |(_, lo, hi)| lo >= f.start && hi <= f.end,
            )
        });
        let Some((function, _)) = matches.next() else {
            if task.location().is_some() && !doc.entry.syntax.callbacks.is_empty() {
                super::continuation::callbacks(&Graph::new(s), file, task, &mut report)
            }
            narrower(doc, task, &mut report);
            return report;
        };
        if matches.next().is_some() {
            return report;
        }
        if doc.text_only {
            cpp(doc, function, task, &mut report.follow);
            let index = super::cpp::Index::new(s);
            let site = Site { file, function };
            for step in index
                .edges(site)
                .into_iter()
                .filter(|link| link.declaration.is_some())
                .chain(index.incoming(site))
            {
                if !selected(
                    task,
                    if step.from == site {
                        step.line
                    } else {
                        fs[function].start
                    },
                ) {
                    continue;
                }
                let (other, f) = index.at(if step.from == site {
                    step.to
                } else {
                    step.from
                });
                let mut next = link(doc, &fs[function], step.line, other, f, step.to == site);
                next.also_from = step.declaration;
                add(&mut report.follow, next)
            }
        } else {
            let g = Graph::new(s);
            let site = Site { file, function };
            selected_entry(&g, site, task, &mut report);
        }
    } else if task.anchor.is_some() {
        let g = Graph::new(s);
        if let Ok(Some(file)) = g.declaration_file(&task.raw)
            && let Some(function) = s.files[file]
                .entry
                .syntax
                .functions
                .iter()
                .position(|f| f.selected_by(&task.raw))
        {
            let site = Site { file, function };
            selected_entry(&g, site, task, &mut report);
        }
    } else {
        for hit in &report.findings {
            let Some(e) = hit
                .evidence
                .iter()
                .find(|e| e.role == "via_call")
                .or_else(|| hit.evidence.first())
            else {
                continue;
            };
            if e.basis != "syntax" {
                continue;
            }
            let Ok(idx) = s.files.binary_search_by(|d| d.path.cmp(&e.path)) else {
                continue;
            };
            let doc = &s.files[idx];
            let fs = if doc.text_only {
                doc.focused_functions()
            } else {
                &doc.entry.syntax.functions
            };
            let mut matched = fs
                .iter()
                .filter(|f| f.name == e.symbol && f.start <= e.line && f.end >= e.line);
            let Some(f) = matched.next() else { continue };
            if matched.next().is_some() {
                continue;
            }
            let mut key = anchor(doc, f);
            if fs
                .iter()
                .filter(|other| {
                    other.name == f.name && (f.owner.is_none() || other.owner == f.owner)
                })
                .count()
                != 1
            {
                key = format!("{}:{}", doc.path, e.line)
            }
            add(
                &mut report.follow,
                Follow {
                    via: Vec::new(),
                    also_from: None,
                    relation: "focus".into(),
                    anchor: key,
                    from: e.clone(),
                    to: doc.cite(f.start, &f.name, "definition"),
                },
            );
        }
    }
    report
}

fn members(d: &Document) -> &[Function] {
    if d.text_only {
        d.focused_functions()
    } else {
        &d.entry.syntax.functions
    }
}

// Start from topology even without any recognized opportunity. Do not
// confuse a frequently referenced function with a runtime bottleneck.
fn shared(snapshot: &Snapshot, scope: &crate::terms::Scope, out: &mut Vec<Follow>) {
    use std::collections::BTreeMap;
    let g = Graph::new(snapshot);
    let mut incoming = BTreeMap::<Site, Vec<(Site, u32)>>::new();
    let mut example = None;
    let mut loop_call = None;
    let mut record = |source: Site, line: u32, target: Site| {
        let list = incoming.entry(target).or_default();
        if list.len() < 32 && list.last().is_none_or(|(last, _)| *last != source) {
            list.push((source, line))
        }
    };
    for (file, doc) in snapshot.files.iter().enumerate() {
        if !scope.includes(&doc.path) || doc.entry.syntax.incomplete {
            continue;
        }
        let examples = scope
            .paths
            .is_empty()
            .then(|| super::selection::exercises(&g, file));
        for (function, f) in members(doc).iter().enumerate() {
            let site = Site { file, function };
            if !doc.text_only && g.test_only(site) {
                continue;
            }
            if examples.as_ref().is_some_and(|set| set.contains(&function)) {
                if example.is_none() && (!f.growth.is_empty() || f.alternative.is_some()) {
                    example = Some(Follow {
                        anchor: anchor(doc, f),
                        relation: "check_example".into(),
                        from: doc.cite(f.start, &f.name, "target"),
                        to: doc.cite(f.start, &f.name, "definition"),
                        via: Vec::new(),
                        also_from: None,
                    });
                }
                continue;
            }
            if loop_call.is_none()
                && f.pipeline.as_ref().is_none_or(|p| !p.ambiguous_anchor)
                && let Some((outer, line)) = f.work.iter().find_map(|w| match w {
                    crate::facts::Work::Loop {
                        action: crate::facts::Action::PerItem,
                        outer,
                        line,
                        ..
                    } => Some((*outer, *line)),
                    _ => None,
                })
            {
                loop_call = Some(Follow {
                    anchor: format!("{}:{line}", doc.path),
                    relation: "loop_call".into(),
                    from: doc.cite(outer, &f.name, "outer_loop"),
                    to: doc.cite(line, &f.name, "per_item"),
                    via: Vec::new(),
                    also_from: None,
                });
            }
            if doc.text_only {
                if let Some(flow) = &f.pipeline {
                    for &(line, target) in &flow.calls {
                        record(
                            site,
                            line,
                            Site {
                                file,
                                function: target,
                            },
                        )
                    }
                }
            } else if !f.calls.is_empty() && f.calls.len() <= 48 && routes::eligible(&g, site) {
                for (index, call) in f.calls.iter().enumerate() {
                    if call.deferred || super::reuse::common_name(&call.name) {
                        continue;
                    }
                    let edge = Edge { owner: site, index };
                    if let Ok(dest) = routes::resolve(&g, edge) {
                        record(site, call.line, dest);
                    }
                }
            }
        }
    }
    let mut candidates: Vec<_> = incoming.into_iter().filter(|(_, v)| v.len() >= 2).collect();
    candidates.sort_by_key(|(s, v)| (std::cmp::Reverse(v.len()), *s));
    for (site, entries) in candidates {
        let dest = &snapshot.files[site.file];
        let Some(f) = members(dest).get(site.function) else {
            continue;
        };
        let cite = |(s, line): (Site, u32)| {
            let d = &snapshot.files[s.file];
            d.cite(line, &members(d)[s.function].name, "call")
        };
        add(
            out,
            Follow {
                relation: "shared_callee".into(),
                anchor: anchor(dest, f),
                from: cite(entries[0]),
                via: Vec::new(),
                also_from: Some(cite(entries[1])),
                to: dest.cite(f.start, &f.name, "definition"),
            },
        );
        if out.len() >= 3 {
            break;
        }
    }
    if out.is_empty()
        && let Some(link) = loop_call
    {
        add(out, link)
    }
    if let Some(link) = example {
        add(out, link)
    }
}

pub(crate) fn attach(report: Report, snapshot: &Snapshot, task: &Task) -> Report {
    let Some(scope) = task.scope.as_ref() else {
        return report;
    };
    let mut r = report;
    r.coverage.scope = Some(super::coverage::inspect(snapshot, task, scope));
    r = live(r, snapshot, task);
    let file = task.anchor.is_some() && snapshot.files.iter().any(|d| d.path == task.raw);
    if !scope.paths.is_empty() || file {
        super::continuation::selected_paths(&Graph::new(snapshot), task, &mut r);
    }
    if task.anchor.is_none() && r.follow.len() < 3 {
        shared(snapshot, scope, &mut r.follow);
    }
    if task.anchor.is_none() || file {
        super::experiment::attach(snapshot, task, None, &mut r);
    }
    if let Some((path, lo, hi)) = task.location() {
        r.follow.retain(|e| {
            [&e.from, &e.to]
                .iter()
                .any(|refe| refe.path.to_lowercase() == path && (lo..=hi).contains(&refe.line))
        });
    }
    for hit in &r.findings {
        if let Some(peer) = hit
            .evidence
            .iter()
            .find(|e| e.role == "alternative_definition")
            && let Ok(i) = snapshot.files.binary_search_by(|d| d.path.cmp(&peer.path))
            && let Some(f) = members(&snapshot.files[i])
                .iter()
                .find(|f| f.name == peer.symbol && f.start == peer.line)
            && let Some(from) = ["operation", "candidate_definition", "call", "target"]
                .iter()
                .find_map(|role| hit.evidence.iter().find(|e| e.role == *role))
        {
            let link = Follow {
                relation: "alternative".into(),
                anchor: anchor(&snapshot.files[i], f),
                from: from.clone(),
                via: Vec::new(),
                also_from: None,
                to: peer.clone(),
            };
            if !r
                .follow
                .iter()
                .any(|e| e.anchor == link.anchor && e.relation == link.relation)
            {
                r.follow.insert(0, link);
                r.follow.truncate(LIMIT);
            }
        }
        for note in &hit.connections {
            let Some(from) = note
                .links
                .first()
                .and_then(|link| hit.evidence.get(link.live))
            else {
                continue;
            };
            for (kind, to) in note
                .foundations
                .reasoning
                .alternative_evidence
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    (
                        if i == 0 {
                            "reported_alternative"
                        } else {
                            "reported_dependency"
                        },
                        e,
                    )
                })
                .chain(
                    note.foundations
                        .intent
                        .evidence
                        .iter()
                        .map(|e| ("guarantee", e)),
                )
                .chain(
                    note.foundations
                        .behavior
                        .checks
                        .iter()
                        .map(|e| ("check", e)),
                )
                .chain(
                    note.foundations
                        .reasoning
                        .premise
                        .iter()
                        .filter_map(|p| p.evidence.as_ref())
                        .map(|e| ("premise", e)),
                )
            {
                let Some(end) = to.end_line else { continue };
                let target = if end == to.line {
                    format!("{}:{}", to.path, to.line)
                } else {
                    format!("{}:{}-{end}", to.path, to.line)
                };
                add(
                    &mut r.follow,
                    Follow {
                        relation: kind.into(),
                        anchor: target,
                        from: from.clone(),
                        via: Vec::new(),
                        also_from: None,
                        to: to.clone(),
                    },
                );
            }
        }
    }
    super::cpp_index::attach(snapshot, task, &mut r);
    r
}
