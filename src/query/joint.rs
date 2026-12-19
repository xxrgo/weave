//! Follow one direct call to a function that consumes an earlier result
//! together with its input. A full keyword binding is useful here even
//! when capped argument *values* cannot support a comparison or reuse.
use super::{Edge, Graph, Site, Task, experiment, remaining, routes, through, trail};
use crate::facts::Pack;
use crate::{
    facts::{Call, Function, KeywordArgs},
    model::Observation,
};

fn accepts(f: &Function, call: &Call) -> bool {
    let Some(slots) = f.keyword_only.as_deref() else {
        return f
            .signature
            .as_ref()
            .is_some_and(|s| call.omitted(s) == Some(0));
    };
    let Some(parameters) = f.lexical_params.as_ref() else {
        return false;
    };
    let (positional, names) = match call.named.as_deref() {
        Some(KeywordArgs::Wide { positional, names }) => (*positional, names.as_slice()),
        Some(KeywordArgs::Named(names)) if names.len() <= call.args.len() => {
            (call.args.len() - names.len(), names.as_slice())
        }
        None => (call.args.len(), &[][..]),
        _ => return false,
    };
    if positional > slots.positional
        || slots.positional > parameters.len()
        || parameters.len() >= 32
        || slots.by_name.len() != parameters.len()
    {
        return false;
    }
    let mut filled = (1u32 << positional) - 1;
    for name in names {
        let Ok(index) = slots
            .by_name
            .binary_search_by_key(&Some(name), |&slot| parameters.get(usize::from(slot)))
        else {
            return false;
        };
        let bit = 1u32 << slots.by_name[index];
        if filled & bit != 0 {
            return false;
        }
        filled |= bit;
    }
    filled & slots.required == slots.required
}

/// A narrow extension for undecorated, module-level Python functions only.
/// Never treat a shadow, star import or a matching final name as a binding.
fn keyword_target(g: &Graph<'_>, e: Edge) -> Option<Site> {
    let owner = e.owner;
    let from = g.doc(owner);
    let sy = &from.entry.syntax;
    let f = g.function(owner);
    let c = g.call(e);
    if g.pack(owner) != Pack::Python
        || f.owner.is_some()
        || !routes::declared(g, owner)
        || f.signature.is_none() && f.keyword_only.is_none()
        || !experiment::label(&c.name)
        || c.receiver.is_some()
        || c.deferred
        || c.region != 0
        || c.method_binding.is_some()
        || c.construction.is_some()
        || sy.masked.contains("*")
        || sy.masked.contains(&c.name)
        || f.lexical_params.as_ref()?.contains(&c.name)
        || f.shadows(c)
    {
        return None;
    }
    let mut imports = sy.imports.iter().filter(|i| i.local == c.name);
    let (file, name) = if let Some(i) = imports.next() {
        if imports.next().is_some()
            || i.namespace.is_some()
            || sy
                .functions
                .iter()
                .any(|v| v.owner.is_none() && v.name == c.name)
        {
            return None;
        }
        let file = routes::unique_module(g, from, i.origin.as_deref()?).ok()??;
        if file == owner.file {
            return None;
        }
        (file, i.remote.as_ref().unwrap_or(&c.name))
    } else {
        (owner.file, &c.name)
    };
    let options = g.definitions.get(name.as_str())?;
    if options.len() > 64 {
        return None;
    }
    let mut choices = options
        .iter()
        .copied()
        .filter(|&s| s.file == file && g.function(s).owner.is_none());
    let site = choices.next()?;
    let dest = g.function(site);
    let target = &g.doc(site).entry.syntax;
    if site == owner
        || choices.next().is_some()
        || !routes::declared(g, site)
        || target.masked.contains("*")
        || target.masked.contains(name)
        || f.keyword_only.is_none() && dest.keyword_only.is_none()
        || !experiment::label(name)
        || !accepts(dest, c)
        || through::cyclic(g, site, &[e])
    {
        return None;
    }
    Some(site)
}

pub(super) fn bind(g: &Graph<'_>, owner: Site, name: &str, line: u32) -> Option<(Edge, Site)> {
    if let Some(result) = experiment::bind_call(g, owner, name, line, None, false) {
        return Some(result);
    }
    let mut calls = g
        .function(owner)
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.name == name && c.line == line);
    let edge = Edge {
        owner,
        index: calls.next()?.0,
    };
    if calls.next().is_some() {
        return None;
    }
    Some((edge, keyword_target(g, edge)?))
}

pub(super) fn calls(f: &Function, second: usize) -> Option<(&Call, &Call)> {
    Some((f.calls.get(second.checked_sub(1)?)?, f.calls.get(second)?))
}

pub(super) fn endpoints(
    g: &Graph<'_>,
    owner: Site,
    read: (&Call, &Call),
) -> Option<[(Edge, Site); 2]> {
    let first = bind(g, owner, &read.0.name, read.0.line)?;
    let next = bind(g, owner, &read.1.name, read.1.line)?;
    (first.1 != next.1).then_some([first, next])
}

/// Prefer the direct evidence on a selected operation. Only examine a
/// single-hop destination when the caller has no such pair of its own.
pub(super) fn downstream(g: &Graph<'_>, entry: Site, task: &Task) -> Option<Observation> {
    let f = g.function(entry);
    if f.calls.len() > routes::BREADTH || !routes::declared(g, entry) {
        return None;
    }
    let (lo, hi) = experiment::selection(g, entry, task);
    let mut found = None;
    for c in f.calls.iter().filter(|c| {
        (lo..=hi).contains(&c.line) && c.receiver.is_none() && !c.deferred && c.region == 0
    }) {
        let Some((_, site)) = bind(g, entry, &c.name, c.line) else {
            continue;
        };
        let dest = g.function(site);
        if dest.shared_reads.len() != 1 {
            continue;
        }
        let next = task.selected(&trail::anchor(g.doc(site), dest));
        let Some(mut q) = remaining::shared(g, site, &next) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        q.evidence
            .insert(0, g.cite(site, dest.start, "entry_definition"));
        q.evidence
            .insert(0, g.doc(entry).cite(c.line, &c.name, "entry_call"));
        q.check.insert_str(0, &format!("{} → ", f.name));
        if experiment::fits(&q.check, &q.follow_up, &q.evidence, 64) {
            found = Some(q);
        }
    }
    found
}
