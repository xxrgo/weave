//! Compare independent consumers. A common import establishes a shared
//! spelling at a module boundary, never dispatch, purity or equivalence.
use super::{Edge, Finding, Graph, Site, Task, scan};
use crate::facts::Pack;
use crate::{
    facts::{Call, Consumption},
    model::{Coverage, Evidence},
    snapshot::Snapshot,
};

#[derive(PartialEq, Eq)]
struct Origin {
    module: String,
    name: String,
    line: u32,
}
impl Origin {
    fn matches(&self, b: &Self) -> bool {
        self.name == b.name && self.module == b.module
    }
}

/// Use the same visibility and module checks for an unpacking inside
/// another consumer. An import is evidence of spelling, not dispatch.
pub(super) fn unpack_origin(g: &Graph<'_>, a: Edge, b: Edge) -> Option<Evidence> {
    let definition = |e: Edge| {
        let c = g.call(e);
        let sy = &g.doc(e.owner).entry.syntax;
        let origin = origin(g, e.owner, &c.name, c.receiver.as_deref())?;
        if c.args.iter().any(|v| v.starts_with('*')) {
            return None;
        }
        if origin.module == g.doc(e.owner).path {
            let f = sy
                .functions
                .iter()
                .find(|f| f.owner.is_none() && f.name == c.name && f.start == origin.line)?;
            if let Some(sig) = &f.signature {
                c.omitted(sig)?;
            } else {
                // Keyword-only Python declarations can lack a positional
                // signature. Require all lexical parameters to be supplied.
                let parameters = f.lexical_params.as_ref()?;
                let keys = c.keywords()?;
                let n = c.args.len().checked_sub(keys.len())?;
                if parameters.len() != c.args.len()
                    || keys.is_empty()
                    || !parameters[n..]
                        .iter()
                        .all(|p| keys.iter().filter(|k| *k == p).count() == 1)
                {
                    return None;
                }
            }
        }
        (!sy.type_imports
            .iter()
            .any(|(i, _)| sy.imports.get(*i).is_some_and(|v| v.line == origin.line)))
        .then_some(origin)
    };
    let first = definition(a)?;
    let other = definition(b)?;
    (first.matches(&other) && first.line == other.line).then(|| {
        g.doc(a.owner)
            .cite(first.line, &g.call(a).name, "producer_origin")
    })
}

fn module_key(g: &Graph<'_>, s: Site, module: &str) -> Option<String> {
    let doc = g.doc(s);
    match super::routes::unique_module(g, doc, module).ok()? {
        Some(i) if !g.snapshot.files[i].entry.syntax.incomplete => {
            Some(g.snapshot.files[i].path.clone())
        }
        Some(_) => None,
        None if module.starts_with('.') => Some(format!(
            "relative:{}:{module}",
            doc.path.rsplit_once('/').map_or("", |p| p.0)
        )),
        None => Some(format!("external:{module}")),
    }
}

fn visible(g: &Graph<'_>, s: Site, name: &str) -> bool {
    let f = g.function(s);
    !g.doc(s).entry.syntax.masked.contains("*")
        && !g.doc(s).entry.syntax.masked.contains(name)
        && f.lexical_params
            .as_ref()
            .is_some_and(|args| !args.iter().any(|x| x == name))
        && !f.writes.iter().any(|(_, x)| x == name)
}
fn origin(g: &Graph<'_>, s: Site, name: &str, receiver: Option<&str>) -> Option<Origin> {
    let d = g.doc(s);
    let sy = &d.entry.syntax;
    let local = receiver.unwrap_or(name);
    if !visible(g, s, local) || local.contains('.') || name.len() > 72 {
        return None;
    }
    let mut imports = sy.imports.iter().filter(|i| i.local == local);
    let imp = imports.next();
    let mut defs = sy
        .functions
        .iter()
        .filter(|f| f.owner.is_none() && f.name == local);
    let def = defs.next();
    if imports.next().is_some() || defs.next().is_some() || imp.is_some() && def.is_some() {
        return None;
    }
    if let Some(i) = imp {
        let (module, remote) = if receiver.is_some() {
            (i.namespace.as_deref()?, name)
        } else {
            (i.origin.as_deref()?, i.remote.as_deref().unwrap_or(name))
        };
        let module = module_key(g, s, module)?;
        return Some(Origin {
            module,
            name: remote.into(),
            line: i.line,
        });
    }
    if receiver.is_some() {
        return None;
    }
    let def = def?;
    if def.start == g.function(s).start {
        return None;
    }
    Some(Origin {
        module: d.path.clone(),
        name: name.into(),
        line: def.start,
    })
}
pub(super) fn container(g: &Graph<'_>, s: Site, name: &str) -> bool {
    matches!(
        name,
        "list" | "dict" | "set" | "tuple" | "frozenset" | "sorted"
    ) && visible(g, s, name)
        && !g
            .doc(s)
            .entry
            .syntax
            .imports
            .iter()
            .any(|i| i.local == name)
        && !g
            .doc(s)
            .entry
            .syntax
            .functions
            .iter()
            .any(|f| f.name == name && f.owner.is_none())
}

struct Use<'a> {
    edge: Edge,
    call: &'a Call,
    value: &'a Consumption,
    source: Origin,
    wrapper: Option<Origin>,
    keyed: Option<(Site, u32)>,
    input: Option<usize>,
    later: Option<(&'static str, u32)>,
}
/// A nested reference is lexical evidence, not proof of invocation. Stop
/// at a second nested scope, a shadow or an ambiguous assignment.
fn read(g: &Graph<'_>, s: Site, name: &str, after: u32) -> Option<(Site, u32)> {
    let root = g.function(s);
    if root.writes.iter().filter(|(_, n)| n == name).count() != 1 {
        return None;
    }
    let fs = &g.doc(s).entry.syntax.functions;
    let mut end = 0;
    for (i, f) in fs.iter().enumerate().skip(s.function).take(32) {
        if f.start > root.end {
            break;
        }
        if i != s.function {
            if f.start <= end {
                continue;
            }
            end = f.end;
            if f.start <= after
                || f.lexical_params
                    .as_ref()
                    .is_none_or(|p| p.iter().any(|n| n == name))
                || f.writes.iter().any(|(_, n)| n == name)
            {
                continue;
            }
        }
        if let Some((_, line)) = f
            .indexed
            .iter()
            .find(|(n, line)| n == name && *line > after)
        {
            return Some((
                Site {
                    file: s.file,
                    function: i,
                },
                *line,
            ));
        }
    }
    None
}
fn observe<'a>(g: &'a Graph<'_>, edge: Edge) -> Option<Use<'a>> {
    let s = edge.owner;
    let f = g.function(s);
    let c = g.call(edge);
    let v = c.consumption.as_deref()?;
    if c.deferred
        || g.pack(s) != Pack::Python
        || !g.doc(s).path.ends_with(".py")
        || g.doc(s).entry.syntax.incomplete
        || g.test_only(s)
        || f.name.starts_with("test_")
    {
        return None;
    }
    let source = if let Some((module, line)) = &v.local_import {
        if !visible(g, s, &c.name)
            || module.starts_with('.')
            || g.doc(s)
                .entry
                .syntax
                .imports
                .iter()
                .filter(|i| i.local == c.name && (f.start..=f.end).contains(&i.line))
                .count()
                != 1
        {
            return None;
        }
        Origin {
            module: module_key(g, s, module)?,
            name: c.name.clone(),
            line: *line,
        }
    } else {
        origin(g, s, &c.name, c.receiver.as_deref())?
    };
    if let Some(name) = &v.fallback
        && (v.binding.as_ref() != Some(name) || !f.lexical_params.as_ref()?.contains(name))
    {
        return None;
    }
    let wrapper = match &v.wrapper {
        Some((name, _, _, _, _)) if container(g, s, name) => Some(Origin {
            module: String::new(),
            name: name.clone(),
            line: 0,
        }),
        Some((name, _, _, _, _)) => Some(origin(g, s, name, None)?),
        None => None,
    };
    let later = v.binding.as_ref().and_then(|n| {
        if f.writes.iter().filter(|(_, x)| x == n).count() != 1 {
            return None;
        }
        f.iterated
            .iter()
            .find(|(x, l)| x == n && *l > c.line)
            .map(|(_, l)| ("iteration", *l))
            .or_else(|| {
                f.calls
                    .iter()
                    .filter(|a| a.line > c.line && !a.deferred)
                    .find_map(|a| {
                        if a.receiver.is_none() && a.name == *n {
                            Some(("invocation", a.line))
                        } else if a.args.iter().any(|x| {
                            x == n
                                || x.split_once('=').is_some_and(|(k, v)| {
                                    k.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
                                        && v.trim() == n
                                })
                        }) {
                            Some(("argument", a.line))
                        } else {
                            None
                        }
                    })
            })
    });
    let keyed = if wrapper.as_ref().is_some_and(|w| w.module.is_empty()) {
        v.binding.as_deref().and_then(|n| read(g, s, n, c.line))
    } else {
        None
    };
    let input = c
        .args
        .first()
        .and_then(|arg| f.lexical_params.as_ref()?.iter().position(|n| n == arg));
    Some(Use {
        keyed,
        input,
        edge,
        call: c,
        value: v,
        source,
        wrapper,
        later,
    })
}
#[derive(Clone, Copy)]
enum Contrast {
    Pipeline(u32, u32),
    Fallback,
    Projection,
    Extract,
    Consumption,
    Unpack,
    Factory,
}
fn extracted(g: &Graph<'_>, u: &Use<'_>) -> bool {
    let f = g.function(u.edge.owner);
    u.value.returned
        && f.calls.len() == 2
        && !u.call.args.is_empty()
        && f.lexical_params
            .as_ref()
            .is_some_and(|params| u.call.args.iter().all(|a| params.contains(a)))
}

fn compare(g: &Graph<'_>, a: &Use<'_>, b: &Use<'_>) -> Option<(u8, Contrast)> {
    if !a.source.matches(&b.source) || a.edge.owner == b.edge.owner {
        return None;
    }
    let x = a.value;
    let y = b.value;
    let (left, right) = (a.call.keywords()?, b.call.keywords()?);
    let same = a.call.args.len() == b.call.args.len() && left == right;
    let pa = a.call.args.len().checked_sub(left.len())?;
    let pb = b.call.args.len().checked_sub(right.len())?;
    if x.fallback.is_some() || y.fallback.is_some() {
        return (same
            && x.fallback.is_some()
            && y.fallback.is_some()
            && a.wrapper.as_ref()?.matches(b.wrapper.as_ref()?)
            && a.wrapper.as_ref()?.module.is_empty()
            && a.later?.0 == "iteration"
            && b.later?.0 == "iteration")
            .then_some((9, Contrast::Fallback));
    }
    if let (Some(l), Some(r)) = (&a.wrapper, &b.wrapper)
        && same
        && l.matches(r)
        && x.wrapper.as_ref()?.2 == 1
        && y.wrapper.as_ref()?.2 == 1
        && let Some((p, q)) = shared_next(g, a, b)
    {
        return Some((11, Contrast::Pipeline(p, q)));
    }
    match (&a.wrapper, &b.wrapper) {
        (Some(l), None)
            if a.keyed.is_some()
                && l.module.is_empty()
                && x.wrapper.as_ref()?.2 == 1
                && a.input.is_some()
                && a.input == b.input
                && left == right
                && pa == 1
                && pb == 2
                && b.later.is_some()
                && b.call.args[1]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
                && b.call.args[1]
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || ch == '_') =>
        {
            Some((12, Contrast::Projection))
        }
        (Some(l), Some(r))
            if same
                && l.matches(r)
                && x.wrapper.as_ref()?.2 == y.wrapper.as_ref()?.2
                && (!l.module.is_empty() && a.later.is_some() && b.later.is_some()
                    || extracted(g, a)
                    || extracted(g, b)) =>
        {
            Some((
                if y.returned && !x.returned {
                    10
                } else if !l.module.is_empty() {
                    if a.later.is_some()
                        && b.later.is_some()
                        && a.later.map(|x| x.0) == b.later.map(|x| x.0)
                    {
                        10
                    } else {
                        7
                    }
                } else {
                    6
                },
                Contrast::Extract,
            ))
        }
        (Some(l), None)
            if l.module.is_empty()
                && x.wrapper.as_ref()?.2 == 1
                && pa == pb
                && (y.returned
                    || b.later.is_some_and(|(role, _)| {
                        role == "iteration" || same && role == "argument"
                    })) =>
        {
            Some((
                if same && y.returned {
                    10
                } else if b.later.is_some_and(|(r, _)| r == "iteration") {
                    8
                } else if same {
                    7
                } else {
                    5
                },
                Contrast::Consumption,
            ))
        }
        (None, Some(_)) => compare(g, b, a).filter(|(_, k)| matches!(k, Contrast::Consumption)),
        (None, None) if same && x.unpack >= 2 && x.unpack == y.unpack && !left.is_empty() => {
            Some((8, Contrast::Unpack))
        }
        (None, None)
            if pa >= 1
                && pa == pb
                && left.iter().any(|k| right.contains(k))
                && a.later.is_some()
                && b.later.is_some()
                && x.binding.is_some()
                && y.binding.is_some() =>
        {
            Some((if same { 8 } else { 7 }, Contrast::Factory))
        }
        _ => None,
    }
}
fn describe(g: &Graph<'_>, a: Use<'_>, b: Use<'_>, kind: Contrast) -> Finding {
    let mut evidence = vec![];
    let mut cite = |u: &Use<'_>, first: bool| {
        let s = u.edge.owner;
        evidence.push(g.cite(
            s,
            g.function(s).start,
            if first {
                "target"
            } else {
                "alternative_definition"
            },
        ));
        evidence.push(g.cite(
            s,
            u.call.line,
            if first { "producer_call" } else { "peer_call" },
        ));
        if let Contrast::Pipeline(p, q) = kind {
            evidence.push(g.cite(s, if first { p } else { q }, "next_stage"))
        } else if matches!(kind, Contrast::Extract | Contrast::Fallback)
            && let Some((role, line)) = u.later
            && u.value.wrapper.as_ref().is_some_and(|w| w.1 == u.call.line)
        {
            evidence.push(g.cite(s, line, role))
        } else if matches!(kind, Contrast::Projection)
            && let Some((site, line)) = u.keyed
        {
            evidence.push(g.cite(site, line, "key_read"))
        } else if let Some((_, line, _, _, _)) = &u.value.wrapper {
            if *line != u.call.line {
                evidence.push(g.cite(s, *line, "wrapper"))
            }
        } else if let Some((role, line)) = u.later {
            evidence.push(g.cite(s, line, role))
        }
        let origin = g
            .doc(s)
            .cite(u.source.line, &u.source.name, "producer_origin");
        if !evidence.contains(&origin) {
            evidence.push(origin)
        }
    };
    cite(&a, true);
    cite(&b, false);
    let left = &g.function(a.edge.owner).name;
    let right = &g.function(b.edge.owner).name;
    let name = &a.source.name;
    let (description, alternative, objection, check) = match kind {
        Contrast::Pipeline(_, _) => (
            format!("Both wrap {name}, then pass the bound name to a common next operation."),
            "Compare the complete preparation sequence. Can an existing intermediate representation feed both consumers?",
            "Options, duplicate handling, mutability and errors at the second stage can differ.",
            "Compare intermediate and final values with reordered and repeated inputs. Check errors and retained memory across both stages.",
        ),
        Contrast::Fallback => (
            format!("Both materialize an input or a fallback from {name} before iteration."),
            "Compare the fallback and replay needs before sharing this stage or dropping its buffer.",
            "An empty collection and an empty iterator can choose different paths. A one-shot input may be exhausted on a second pass.",
            "Count source calls and output order for absent, empty and single-use inputs with multiple outer iterations. Measure retained memory.",
        ),
        Contrast::Projection => (
            format!(
                "{left} wraps {name} and a later expression indexes the bound name. {right} passes an extra positional input to {name}."
            ),
            "Can the extra input select one key? Try computing only distinct requested keys while preserving the original snapshot boundary.",
            "The extra argument may control another behavior. Lazy reads can observe later mutations, move errors or repeat work on dense requests.",
            "Inspect both call signatures and outputs. Compare sparse and dense requests, duplicate and missing keys, one-shot inputs, mutation before consumption, failure order and peak memory.",
        ),
        Contrast::Extract => (
            format!(
                "Both wrap {name} with {}.",
                a.wrapper.as_ref().unwrap().name
            ),
            "Check whether one implementation already provides the entire transformation.",
            "The shared transformation can be reusable even when the surrounding output contracts differ. Compare arguments and defaults.",
            "Compare the intermediate value and the final output separately. Exercise boundary inputs, omitted options, identity and failure timing.",
        ),
        Contrast::Consumption => {
            let (wrapped, other) = if a.wrapper.is_some() {
                (&a, &b)
            } else {
                (&b, &a)
            };
            let wrapper = &wrapped.wrapper.as_ref().unwrap().name;
            let action = if other.value.returned {
                "returns it directly"
            } else if other.later.is_some_and(|(role, _)| role == "iteration") {
                "binds it for iteration"
            } else {
                "binds it without that wrapper"
            };
            (
                format!(
                    "{} wraps {name} with {wrapper}. {} {action}.",
                    g.function(wrapped.edge.owner).name,
                    g.function(other.edge.owner).name
                ),
                "Check whether the producer already supplies the required representation or a single pass can replace the copy.",
                "Dispatch and arguments can change the result type. A snapshot may protect random access, order or isolation.",
                "Trace the producer on both inputs. Compare duplicate keys, repeated reads, concurrent mutation, mid-stream failure and peak memory.",
            )
        }
        Contrast::Unpack => (
            format!(
                "Both unpack {} outputs of {name} with matching keyword slots.",
                a.value.unpack
            ),
            "Compare how each caller handles every output before adding another adapter.",
            "A secondary result can control ownership, cleanup or error handling.",
            "Exercise each output combination. Trace release order and count effects on success, cancellation and failure.",
        ),
        Contrast::Factory => (
            format!(
                "Both bind a result of {name} with shared keyword slots and later use the bound name."
            ),
            "Compare the derived operations and whether an existing one can serve both consumers.",
            "Options and later calls may change normalization, identity or when work runs.",
            "Trace one colliding pair and a missing value. Check which original survives, call order, failures and retained state.",
        ),
    };
    scan::question(
        "consumers",
        format!("Compare {left} and {right}. {description}"),
        alternative,
        objection,
        check,
        evidence,
    )
}
pub(super) fn find(
    g: &Graph<'_>,
    s: Site,
    task: &Task,
    coverage: &mut Coverage,
) -> Option<Finding> {
    if g.pack(s) != Pack::Python || g.test_only(s) {
        return None;
    }
    if let Some(hit) = super::forms::find(g, s, task).or_else(|| receivers(g, s, task)) {
        return Some(hit);
    }
    let mut best = None;
    let mut budget = 768;
    for (index, c) in g.function(s).calls.iter().enumerate() {
        if task
            .location()
            .is_some_and(|(_, lo, hi)| !(lo..=hi).contains(&c.line))
        {
            continue;
        }
        let Some(a) = observe(g, Edge { owner: s, index }) else {
            continue;
        };
        if a.wrapper.is_none() && a.value.unpack < 2 && !a.value.returned && a.later.is_none() {
            continue;
        }
        for edge in [g.callers, g.renamed]
            .into_iter()
            .flat_map(|map| map.get(&a.source.name).into_iter().flatten())
        {
            if edge.owner == s {
                continue;
            }
            if budget == 0 {
                coverage.note("consumer comparison limit");
                break;
            }
            budget -= 1;
            let Some(b) = observe(g, *edge) else { continue };
            if let Some((score, kind)) = compare(g, &a, &b)
                && best.as_ref().is_none_or(|(rank, _, _, _)| score > *rank)
            {
                best = Some((score, a.edge, *edge, kind))
            }
        }
        if budget == 0 {
            break;
        }
    }
    let (_, a, b, kind) = best?;
    Some(describe(g, observe(g, a)?, observe(g, b)?, kind))
}

/// Require an exact rewrite of the selected function. Rebind every
/// unwrapped producer against the proposal. A missing peer proves nothing.
pub(crate) fn change(before: &Snapshot, after: &Snapshot, hit: &Finding) -> Vec<Evidence> {
    let old = Graph::new(before);
    let new = Graph::new(after);
    let Some(at) = hit
        .evidence
        .iter()
        .find(|e| matches!(e.role.as_str(), "definition" | "target"))
    else {
        return vec![];
    };
    let Ok(file) = before.files.binary_search_by(|d| d.path.cmp(&at.path)) else {
        return vec![];
    };
    if !at.path.ends_with(".py")
        || after
            .files
            .get(file)
            .is_none_or(|d| d.path != at.path || d.entry.digest == before.files[file].entry.digest)
    {
        return vec![];
    }
    let Some(s) = old.containing(file, at.line) else {
        return vec![];
    };
    let f = old.function(s);
    if f.name != at.symbol || f.start != at.line || f.calls.len() > 96 {
        return vec![];
    }
    let mut next = after.files[file]
        .entry
        .syntax
        .functions
        .iter()
        .enumerate()
        .filter(|(_, t)| t.name == f.name && t.owner == f.owner);
    let Some((function, t)) = next.next() else {
        return vec![];
    };
    if next.next().is_some() || t.calls.len() > 96 {
        return vec![];
    }
    let dest = Site { file, function };
    let doc = old.doc(s);
    let proposed = new.doc(dest);
    if let Some(proof) = effects(&old, s, &new, dest) {
        return proof;
    }
    let mut expected = doc.range(f.start, f.end).to_owned();
    let start = doc.text.len() - doc.range(f.start, u32::MAX).len();
    let mut proof = Vec::new();
    for index in (0..f.calls.len()).rev() {
        let Some(a) = observe(&old, Edge { owner: s, index }) else {
            continue;
        };
        let Some((name, line, 1, lo, hi)) = &a.value.wrapper else {
            continue;
        };
        if !container(&old, s, name) {
            continue;
        }
        let (x, y) = a.value.span;
        let Some(raw) = doc.text.get(x as usize..y as usize) else {
            return vec![];
        };
        let matching = (0..t.calls.len())
            .filter_map(|i| {
                observe(
                    &new,
                    Edge {
                        owner: dest,
                        index: i,
                    },
                )
            })
            .filter(|b| {
                let (p, q) = b.value.span;
                b.wrapper.is_none()
                    && a.source.matches(&b.source)
                    && a.value.binding == b.value.binding
                    && a.value.returned == b.value.returned
                    && a.value.yielded == b.value.yielded
                    && proposed.text.get(p as usize..q as usize) == Some(raw)
            })
            .collect::<Vec<_>>();
        let [b] = matching.as_slice() else { continue };
        if (*lo as usize) < start || proof.len() >= 8 {
            return vec![];
        }
        let range = (*lo as usize - start)..(*hi as usize - start);
        if expected.get(range.clone()).is_none() {
            return vec![];
        }
        expected.replace_range(range, raw);
        proof.push(doc.cite(*line, name, "original_wrapper"));
        proof.push(proposed.cite(b.call.line, &b.call.name, "proposed_producer"));
    }
    if expected == proposed.range(t.start, t.end) {
        proof
    } else {
        vec![]
    }
}

/// Compare whole functions so a moved comment, unrelated edit, changed
/// argument or a new branch cannot turn into a reordered-effect diagnosis.
fn effects(old: &Graph<'_>, s: Site, new: &Graph<'_>, t: Site) -> Option<Vec<Evidence>> {
    let a = old.function(s);
    let b = new.function(t);
    if !a.calls.iter().any(|c| c.standalone)
        || old.test_only(s)
        || new.test_only(t)
        || old.doc(s).entry.syntax.incomplete
        || new.doc(t).entry.syntax.incomplete
    {
        return None;
    }
    let x = old.doc(s).range(a.start, a.end).lines().collect::<Vec<_>>();
    let y = new.doc(t).range(b.start, b.end).lines().collect::<Vec<_>>();
    let pos = x.iter().zip(&y).position(|(l, r)| l != r)?;
    let at = a.start + pos as u32;
    let to = b.start + pos as u32;
    let resolve = |g: &Graph<'_>, owner: Site, line: u32, role: &str| {
        let c = g
            .function(owner)
            .calls
            .iter()
            .find(|c| c.line == line && c.standalone && !c.deferred)?;
        let key = origin(g, owner, &c.name, c.receiver.as_deref())?;
        Some((key, g.doc(owner).cite(line, &c.name, role)))
    };
    if x.len() == y.len() + 1 && x[pos + 1..] == y[pos..] {
        let (_, removed) = resolve(old, s, at, "removed_call")?;
        return Some(vec![removed, new.cite(t, to, "proposed_next")]);
    }
    if x.len() != y.len()
        || x.get(pos + 1)? != &y[pos]
        || y[pos + 1] != x[pos]
        || x[pos + 2..] != y[pos + 2..]
    {
        return None;
    }
    let (first, one) = resolve(old, s, at, "original_first")?;
    let (second, two) = resolve(old, s, at + 1, "original_second")?;
    let (now, three) = resolve(new, t, to, "proposed_first")?;
    let (then, four) = resolve(new, t, to + 1, "proposed_second")?;
    (first.matches(&then) && second.matches(&now)).then_some(vec![one, two, three, four])
}

/// Compare the next bound transformation too. Two assignments of similarly
/// wrapped values alone are weak evidence in a large project.
fn shared_next(g: &Graph<'_>, a: &Use<'_>, b: &Use<'_>) -> Option<(u32, u32)> {
    let stages = |u: &Use<'_>| {
        let s = u.edge.owner;
        let f = g.function(s);
        let Some(binding) = u.value.binding.as_ref() else {
            return vec![];
        };
        f.calls
            .iter()
            .filter(|c| {
                !c.deferred
                    && c.line > u.call.line
                    && c.receiver.is_none()
                    && c.args.first() == Some(binding)
                    && !f
                        .writes
                        .iter()
                        .any(|(l, n)| n == binding && *l > u.call.line && *l < c.line)
            })
            .take(8)
            .filter_map(|c| Some((origin(g, s, &c.name, None)?, c.line)))
            .collect::<Vec<_>>()
    };
    let right = stages(b);
    for (origin, line) in stages(a) {
        if let Some((_, l)) = right.iter().find(|(later, _)| origin.matches(later)) {
            return Some((line, *l));
        }
    }
    None
}

/// One caller keeps a receiver, another constructs a new one for each
/// operation. Require two distinct methods on the same imported factory.
fn receivers(g: &Graph<'_>, s: Site, task: &Task) -> Option<Finding> {
    let f = g.function(s);
    if f.calls.len() > 64 {
        return None;
    }
    for c in &f.calls {
        let Some(binding) = c
            .consumption
            .as_deref()
            .filter(|v| v.wrapper.is_none() && v.fallback.is_none())
            .and_then(|v| v.binding.as_ref())
        else {
            continue;
        };
        if c.deferred
            || c.args.len() != 1
            || f.writes.iter().filter(|(_, x)| x == binding).count() != 1
        {
            continue;
        }
        let mut methods = f.calls.iter().filter(|m| {
            !m.deferred
                && m.line > c.line
                && m.receiver.as_ref() == Some(binding)
                && m.args.is_empty()
        });
        let (Some(m), Some(n)) = (methods.next(), methods.next()) else {
            continue;
        };
        if m.name == n.name
            || methods.next().is_some()
            || task.location().is_some_and(|(_, lo, hi)| {
                ![m.line, n.line, c.line]
                    .iter()
                    .any(|l| (lo..=hi).contains(l))
            })
        {
            continue;
        }
        let Some(factory) = origin(g, s, &c.name, c.receiver.as_deref()) else {
            continue;
        };
        let mut first = None;
        for e in [g.callers, g.renamed]
            .into_iter()
            .flat_map(|map| map.get(&factory.name).into_iter().flatten())
            .take(96)
        {
            if e.owner == s {
                continue;
            }
            let other = g.call(*e);
            let Some((which, line)) = other.chained.as_deref() else {
                continue;
            };
            if other.args.len() != 1
                || other.deferred
                || g.pack(e.owner) != Pack::Python
                || g.test_only(e.owner)
                || g.doc(e.owner).entry.syntax.incomplete
                || !origin(g, e.owner, &other.name, other.receiver.as_deref())
                    .is_some_and(|v| v.matches(&factory))
            {
                continue;
            }
            if which == &m.name {
                first = Some((e.owner, other.line, *line));
                continue;
            }
            let Some((peer, call, method)) = first else {
                continue;
            };
            if peer != e.owner || which != &n.name || *line <= method {
                continue;
            }
            let mut proof = vec![
                g.cite(s, f.start, "target"),
                g.cite(s, c.line, "producer_call"),
                g.cite(s, m.line, "method_use"),
                g.cite(s, n.line, "method_use"),
                g.cite(peer, g.function(peer).start, "alternative_definition"),
                g.cite(peer, call, "peer_call"),
                g.cite(peer, other.line, "peer_call"),
            ];
            for (a, b) in [(call, method), (other.line, *line)] {
                if a != b {
                    proof.push(g.cite(peer, b, "method_use"))
                }
            }
            if proof.len() > crate::model::MAX_EVIDENCE {
                continue;
            }
            return Some(scan::question(
                "receiver_use",
                format!(
                    "{} uses {} and {} on a single binding from {}. {} applies those methods to separate calls.",
                    f.name,
                    m.name,
                    n.name,
                    factory.name,
                    g.function(peer).name
                ),
                "Compare the adapters before adding another. Can one receiver serve both operations, or are different inputs intentional?",
                "The two calls might inspect different objects or use stateful receivers. Matching method names do not prove runtime dispatch.",
                "Use distinct inputs with different metadata. Trace which object each method reads, cancellation, failure order and retained state.",
                proof,
            ));
        }
    }
    None
}
