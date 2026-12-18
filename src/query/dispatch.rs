//! Trace two independent consumers back to a shared C++ member read.
//! Only intact methods, an unambiguous owner and concrete value arguments
//! qualify. The relation says nothing about frequency or runtime dispatch.
use super::{Finding, Site, scan};
use crate::{
    facts::{Dispatch, Function},
    model::{Evidence, MAX_EVIDENCE},
    snapshot::{Document, Snapshot},
};
use std::collections::BTreeMap;

fn at(s: &Snapshot, site: Site) -> (&Document, &Function) {
    let d = &s.files[site.file];
    (d, &d.focused_functions()[site.function])
}
fn cite(s: &Snapshot, site: Site, line: u32, role: &str) -> Evidence {
    let (d, f) = at(s, site);
    d.cite(line, &f.name, role)
}
fn owner(f: &Function) -> Option<String> {
    let flow = f.member_flow.as_ref()?;
    let name = f.owner.as_deref()?;
    Some(if flow.namespace.is_empty() {
        name.into()
    } else {
        format!("{}::{name}", flow.namespace)
    })
}
fn include(s: &Snapshot, doc: &Document, path: &str) -> Option<usize> {
    let mut parts = doc.path.split('/').collect::<Vec<_>>();
    parts.pop();
    for component in path.split('/') {
        match component {
            "" => return None,
            "." => (),
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let selected = parts.join("/");
    s.files.binary_search_by(|d| d.path.cmp(&selected)).ok()
}
#[derive(Clone, Copy)]
struct Sink<'a> {
    site: Site,
    read: &'a Dispatch,
    header: usize,
    class_line: u32,
    field_line: u32,
    ty: &'a str,
}
struct Index<'a> {
    methods: BTreeMap<(String, &'a str), Option<Site>>,
    headers: BTreeMap<(usize, String), Option<(usize, u32)>>,
    sinks: Vec<Sink<'a>>,
}
impl<'a> Index<'a> {
    fn new(s: &'a Snapshot) -> Self {
        let mut methods = BTreeMap::new();
        let mut headers = BTreeMap::new();
        let mut sinks = vec![];
        for (file, d) in s.files.iter().enumerate() {
            if d.focused_functions().is_empty() {
                continue;
            }
            if let Some(meta) = &d.entry.syntax.member_file {
                for path in &meta.includes {
                    let Some(h) = include(s, d, path) else {
                        continue;
                    };
                    let Some(surface) = &s.files[h].entry.syntax.member_file else {
                        continue;
                    };
                    for (name, line) in &surface.classes {
                        headers
                            .entry((file, name.clone()))
                            .and_modify(|prev| *prev = None)
                            .or_insert(Some((h, *line)));
                    }
                }
            }
            for (function, f) in d.focused_functions().iter().enumerate() {
                let site = Site { file, function };
                let Some(class) = owner(f) else { continue };
                methods
                    .entry((class.clone(), f.name.as_str()))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(site));
                let Some(&Some((header, class_line))) = headers.get(&(file, class.clone())) else {
                    continue;
                };
                let Some(meta) = &s.files[header].entry.syntax.member_file else {
                    continue;
                };
                for read in &f.member_flow.as_ref().unwrap().dispatches {
                    let mut fields = meta
                        .fields
                        .iter()
                        .filter(|v| v.class == class && v.field == read.receiver);
                    if let Some(field) = fields.next()
                        && fields.next().is_none()
                    {
                        sinks.push(Sink {
                            site,
                            read,
                            header,
                            class_line,
                            field_line: field.line,
                            ty: &field.ty,
                        })
                    }
                }
            }
        }
        Self {
            methods,
            headers,
            sinks,
        }
    }
    fn resolve(&self, s: &Snapshot, sink: Sink<'_>, name: &str) -> Option<Site> {
        let class = owner(at(s, sink.site).1)?;
        let site = (*self.methods.get(&(class.clone(), name))?)?;
        if self.headers.get(&(site.file, class))?.as_ref()?.0 != sink.header
            || at(s, site).1.member_flow.as_ref()?.arity != 0
        {
            return None;
        }
        Some(site)
    }
    fn paths(&self, s: &Snapshot, sink: Sink<'_>) -> Vec<(Site, Option<(Site, u32)>)> {
        let mut paths = vec![];
        if let Some(site) = self.resolve(s, sink, &sink.read.source) {
            paths.push((site, None));
            for (name, line) in &at(s, site).1.member_flow.as_ref().unwrap().returns {
                if let Some(dest) = self.resolve(s, sink, name)
                    && dest != site
                {
                    paths.push((dest, Some((site, *line))))
                }
            }
        }
        paths
    }
}
fn selected(range: Option<(u32, u32)>, line: u32) -> bool {
    range.is_none_or(|(a, b)| (a..=b).contains(&line))
}
fn start(
    idx: &Index<'_>,
    s: &Snapshot,
    root: Site,
    sink: Sink<'_>,
    range: Option<(u32, u32)>,
) -> Option<Vec<Evidence>> {
    let (_, f) = at(s, root);
    let r = sink.read;
    if sink.site == root {
        return (selected(range, r.read) || selected(range, r.send)).then(Vec::new);
    }
    let class = owner(f)?;
    if let Some((line, _)) = f.pipeline.as_ref()?.calls.iter().find(|(line, dest)| {
        root.file == sink.site.file && *dest == sink.site.function && selected(range, *line)
    }) {
        return Some(vec![cite(s, root, *line, "via_call")]);
    }
    if range.is_none()
        && sink.ty == class
        && r.method == f.name
        && f.member_flow.as_ref()?.arity == r.arity
        && idx.methods.get(&(class, &f.name)) == Some(&Some(root))
    {
        return Some(vec![
            cite(s, root, f.start, "target"),
            s.files[sink.header].cite(sink.field_line, &r.receiver, "receiver_field"),
        ]);
    }
    None
}
pub(super) fn find(s: &Snapshot, root: Site, range: Option<(u32, u32)>) -> Option<Finding> {
    let (_, f) = at(s, root);
    f.member_flow.as_ref()?;
    ranked(s, &Index::new(s), root, range)
}

fn ranked(s: &Snapshot, idx: &Index<'_>, root: Site, range: Option<(u32, u32)>) -> Option<Finding> {
    let mut left = 1024usize;
    let mut best = None;
    for &a in &idx.sinks {
        let Some(prefix) = start(idx, s, root, a, range) else {
            continue;
        };
        let Some(class) = owner(at(s, a.site).1) else {
            continue;
        };
        let first = idx.paths(s, a);
        for &b in &idx.sinks {
            if left == 0 {
                break;
            }
            if a.header != b.header
                || a.site == b.site
                || a.read.receiver == b.read.receiver
                || owner(at(s, b.site).1).as_ref() != Some(&class)
            {
                continue;
            }
            left -= 1;
            if let Some(hit) = typed(s, idx, root, range, a, b, &prefix)
                && best.as_ref().is_none_or(|(rank, _)| *rank < 3)
            {
                best = Some((3, hit))
            }
            for (sink, hop) in idx.paths(s, b) {
                let Some((_, via)) = first.iter().find(|(dest, _)| *dest == sink) else {
                    continue;
                };
                if sink == a.site || sink == b.site {
                    continue;
                }
                let mut proof = prefix.clone();
                let producer = at(s, sink).1;
                proof.push(cite(s, sink, producer.start, "producer"));
                for (x, through, role) in [(a, *via, "consumer_call"), (b, hop, "peer_call")] {
                    if let Some((site, line)) = through {
                        proof.push(cite(s, site, line, "forwarded_value"))
                    }
                    proof.push(cite(s, x.site, x.read.read, "producer_call"));
                    proof.push(cite(s, x.site, x.read.send, role));
                }
                let room = MAX_EVIDENCE - usize::from(range.is_some());
                if proof.len() > room {
                    continue;
                }
                if proof.len() < room && prefix.len() < 2 {
                    proof.push(s.files[a.header].cite(a.class_line, &class, "shared_owner"))
                }
                let rank = 1
                    + 3 * usize::from(a.read.method == b.read.method)
                    + usize::from(!a.read.conditional && !b.read.conditional);
                if best.as_ref().is_some_and(|(prior, _)| *prior >= rank) {
                    continue;
                }
                let hit = scan::question(
                    "dispatch_pair",
                    format!(
                        "{} can supply {}.{} and {}.{} through separate reads in {}.",
                        producer.name,
                        a.read.receiver,
                        a.read.method,
                        b.read.receiver,
                        b.read.method,
                        class
                    ),
                    "Trace both recipients before changing one. Can the selection stay immediate while one shared decision delays or combines downstream requests?",
                    "Separate reads can observe different values. Branches, receiver lifetime and independent callers may require different timing.",
                    "Count work at each recipient on a single change, a burst, reversal and a held input. Verify final identity, release latency, cancellation, explicit actions and late completions.",
                    proof,
                );
                best = Some((rank, hit));
            }
        }
    }
    best.map(|(_, h)| h)
}

/// Two independent flows into the same nominal input type. No producer
/// definition, identity, invocation frequency or equivalence is assumed.
fn typed(
    s: &Snapshot,
    idx: &Index<'_>,
    root: Site,
    range: Option<(u32, u32)>,
    a: Sink<'_>,
    b: Sink<'_>,
    prefix: &[Evidence],
) -> Option<Finding> {
    let ty = a.read.input.as_ref()?;
    if a.ty == b.ty || b.read.input.as_ref() != Some(ty) || a.read.method != b.read.method {
        return None;
    }
    let mut proof = prefix
        .iter()
        .filter(|e| e.role == "via_call")
        .cloned()
        .collect::<Vec<_>>();
    let room = MAX_EVIDENCE - usize::from(range.is_some());
    for (item, role) in [(a, "consumer_call"), (b, "peer_call")] {
        let to = (*idx.methods.get(&(item.ty.to_owned(), &item.read.method))?)?;
        let (_, method) = at(s, to);
        let sig = method.member_flow.as_ref()?;
        if sig.arity != item.read.arity
            || sig.first_input.as_ref() != Some(ty)
            || to == a.site
            || to == b.site
        {
            return None;
        }
        proof.push(s.files[item.header].cite(
            item.field_line,
            &item.read.receiver,
            "receiver_field",
        ));
        proof.push(cite(s, item.site, item.read.send, role));
        proof.push(cite(
            s,
            to,
            method.start,
            if to == root { "target" } else { "recipient" },
        ));
    }
    for item in [a, b] {
        if proof.len() < room {
            proof.push(cite(s, item.site, item.read.read, "producer_call"))
        }
    }
    if proof.len() > room {
        return None;
    }
    Some(scan::question(
        "typed_recipients",
        format!(
            "{} and {} pass {ty} to separate {} methods on {} and {}.",
            at(s, a.site).1.name,
            at(s, b.site).1.name,
            a.read.method,
            a.ty,
            b.ty
        ),
        "Can the UI or caller react immediately while a shared decision suppresses redundant work at both receivers?",
        "The type matches, but identity and execution are unresolved. The reads can select different items. A non-interactive caller might need immediate work.",
        "Trace the actual arguments. Count both receivers on one change, a burst, a held control and release. Verify final identity, explicit overrides, cancellation and late results.",
        proof,
    ))
}

/// Check bodies independently. A file-level digest change on a sibling
/// does not demonstrate that a particular recipient was edited.
pub(crate) fn changed(old: &Snapshot, new: &Snapshot, hit: &Finding) -> Vec<Evidence> {
    fn resolve(s: &Snapshot, path: &str, name: &str, class: &str) -> Option<Site> {
        let file = s
            .files
            .binary_search_by(|d| d.path.as_str().cmp(path))
            .ok()?;
        let mut defs = s.files[file]
            .focused_functions()
            .iter()
            .enumerate()
            .filter(|(_, f)| f.name == name && owner(f).as_deref() == Some(class));
        let function = defs.next()?.0;
        defs.next().is_none().then_some(Site { file, function })
    }
    if hit.kind != "typed_recipients" {
        return vec![];
    }
    let mut changed = None;
    let mut same = None;
    for e in hit
        .evidence
        .iter()
        .filter(|e| matches!(e.role.as_str(), "target" | "recipient"))
    {
        let Ok(file) = old.files.binary_search_by(|d| d.path.cmp(&e.path)) else {
            return vec![];
        };
        let Some(f) = old.files[file]
            .focused_functions()
            .iter()
            .find(|f| f.start == e.line && f.name == e.symbol)
        else {
            return vec![];
        };
        let Some(class) = owner(f) else { return vec![] };
        let Some(site) = resolve(new, &e.path, &e.symbol, &class) else {
            return vec![];
        };
        let (doc, next) = at(new, site);
        if old.files[file].range(f.start, f.end) == doc.range(next.start, next.end) {
            same = Some(cite(new, site, next.start, "other_recipient"))
        } else {
            changed = Some(cite(new, site, next.start, "changed_recipient"))
        }
    }
    if let (Some(a), Some(b)) = (changed, same) {
        vec![a, b]
    } else {
        vec![]
    }
}

/// A selected directory can contain the recipient rather than the
/// dispatcher. Reuse the same in-memory index for the whole area.
pub(super) fn survey(
    s: &Snapshot,
    paths: &[String],
    coverage: &mut crate::model::Coverage,
) -> Vec<(Site, usize, Finding)> {
    use std::collections::BTreeSet;
    if !s.files.iter().any(|d| {
        d.focused_functions().iter().any(|f| {
            f.member_flow
                .as_ref()
                .is_some_and(|v| !v.dispatches.is_empty())
        })
    }) {
        return vec![];
    }
    let idx = Index::new(s);
    let mut visited = BTreeSet::new();
    let mut pairs = BTreeSet::new();
    let mut results = vec![];
    let mut budget = 128;
    for sink in &idx.sinks {
        let receiver = idx
            .methods
            .get(&(sink.ty.to_owned(), sink.read.method.as_str()))
            .copied()
            .flatten();
        for root in [Some(sink.site), receiver].into_iter().flatten() {
            let Some(area) = paths
                .iter()
                .position(|p| crate::terms::Scope::contains(p, &s.files[root.file].path))
            else {
                continue;
            };
            if !visited.insert(root) {
                continue;
            }
            if budget == 0 {
                coverage.note("receiver comparison limit");
                return results;
            }
            budget -= 1;
            if let Some(hit) = ranked(s, &idx, root, None) {
                let mut calls: Vec<_> = hit
                    .evidence
                    .iter()
                    .filter(|e| matches!(e.role.as_str(), "consumer_call" | "peer_call"))
                    .map(|e| (e.path.clone(), e.line))
                    .collect();
                calls.sort();
                if pairs.insert(calls) {
                    results.push((root, area, hit))
                }
            }
        }
    }
    results
}
