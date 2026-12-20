//! Resolve a bounded, explicit source edge against the current snapshot.
//! A path can distinguish two programs with the same entry name. A bare
//! name in a different module is never enough.
pub(super) use super::packs::python::unique_module;
use super::{
    Edge, Graph, Site,
    packs::{
        python::{extended, python_origin},
        rust::{rust_module, rust_sibling},
    },
};
use crate::facts::{Call, Pack};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stop {
    Deferred,
    Shadow,
    Receiver,
    Origin,
    Multiple,
    Missing,
    Signature,
    Incomplete,
    Limit,
}

pub(super) fn local_sites(sites: &[Site], file: usize) -> &[Site] {
    let start = sites.partition_point(|s| s.file < file);
    let end = sites.partition_point(|s| s.file <= file);
    &sites[start..end]
}

fn same_scope(g: &Graph<'_>, s: Site) -> bool {
    let f = g.function(s);
    g.definitions.get(f.name.as_str()).is_some_and(|sites| {
        local_sites(sites, s.file)
            .iter()
            .filter(|t| g.function(**t).owner == f.owner)
            .take(2)
            .count()
            == 1
    })
}

pub(super) fn eligible(g: &Graph<'_>, s: Site) -> bool {
    g.function(s).signature.is_some() && declared(g, s)
}

// Direct coordinates do not need a signature. An inferred call always does.
pub(super) fn declared(g: &Graph<'_>, s: Site) -> bool {
    let f = g.function(s);
    !g.doc(s).entry.syntax.incomplete
        && !g.doc(s).declarations_only
        && !g.test_only(s)
        && !f.name.starts_with("test_")
        && f.name.len() <= 72
        && same_scope(g, s)
}

pub(super) fn resolve(g: &Graph<'_>, edge: Edge) -> Result<Site, Stop> {
    // Compact graph edges cannot carry an intermediate receiver binding.
    if g.call(edge).receiver_alias.is_some() {
        return Err(Stop::Receiver);
    }
    resolved_call(g, edge, None)
}

/// A consumer that can cite intermediate imports may follow named re-exports.
/// Edges without space for the provenance use the direct resolver above.
pub(super) fn trace(
    g: &Graph<'_>,
    edge: Edge,
) -> Result<(Site, Vec<crate::model::Evidence>), Stop> {
    if g.call(edge).receiver_alias.is_some() {
        return Err(Stop::Receiver);
    }
    let mut via = Vec::new();
    let site = resolved_call(g, edge, Some(&mut via))?;
    Ok((site, via))
}

fn resolved_call(
    g: &Graph<'_>,
    edge: Edge,
    proof: Option<&mut Vec<crate::model::Evidence>>,
) -> Result<Site, Stop> {
    let f = g.function(edge.owner);
    let call = g.call(edge);
    if g.pack(edge.owner) == Pack::Rust
        && f.owner.as_deref().is_some_and(|v| v.contains("::"))
        && call.receiver.as_deref() != Some("self")
    {
        // A method in an inline module cannot borrow its file's imports.
        return Err(Stop::Origin);
    }
    let sig = f.signature.as_ref().ok_or(Stop::Signature)?;
    if call.receiver.is_none() && (sig.parameters.contains(&call.name) || f.shadows(call)) {
        return Err(Stop::Shadow);
    }
    target_with(g, edge.owner.file, Some(edge.owner), call, proof)
}

pub(super) fn target(
    g: &Graph<'_>,
    file: usize,
    owner: Option<Site>,
    call: &Call,
) -> Result<Site, Stop> {
    target_with(g, file, owner, call, None)
}

pub(super) fn target_with(
    g: &Graph<'_>,
    file: usize,
    owner: Option<Site>,
    call: &Call,
    proof: Option<&mut Vec<crate::model::Evidence>>,
) -> Result<Site, Stop> {
    if call.deferred {
        return Err(Stop::Deferred);
    }
    let from = &g.snapshot.files[file];
    let syntax = &from.entry.syntax;
    if syntax.incomplete {
        return Err(Stop::Incomplete);
    }
    if from.pack == Pack::CSharp {
        return g.csharp_target(owner.ok_or(Stop::Receiver)?, call);
    }
    if from.pack == Pack::Lua {
        return g.lua_target(owner.ok_or(Stop::Receiver)?, call, proof);
    }
    let ctor = call.construction.as_deref().map(|(_, name)| name);
    let local_name = ctor.or_else(|| call.receiver.is_none().then_some(&call.name));
    let mut imports = syntax
        .imports
        .iter()
        .filter(|i| Some(&i.local) == local_name);
    let binding = imports.next();
    if imports.next().is_some() || binding.is_some_and(|i| i.origin.is_none()) {
        return Err(Stop::Shadow);
    }
    let remote = binding.and_then(|i| i.remote.as_ref());
    if let Some(local) = local_name
        && binding.is_some()
        && g.definitions.get(local).is_some_and(|sites| {
            local_sites(sites, file)
                .iter()
                .any(|s| g.function(*s).owner.is_none())
        })
    {
        return Err(Stop::Shadow);
    }
    if from.pack == Pack::JavaScript
        && let Some(import) = binding
    {
        return g.js_target(file, import, call, proof);
    }
    if let Some(name) = ctor {
        let entry = g.function(owner.ok_or(Stop::Receiver)?);
        let sig = entry.signature.as_ref().ok_or(Stop::Signature)?;
        let receiver = call.receiver.as_ref().ok_or(Stop::Receiver)?;
        if sig.parameters.contains(name)
            || sig.parameters.contains(receiver)
            || entry.writes.iter().any(|(_, v)| v == name)
            || entry.writes.iter().filter(|(_, v)| v == receiver).count() != 1
        {
            return Err(Stop::Shadow);
        }
    }
    let name = if ctor.is_some() {
        &call.name
    } else {
        remote.unwrap_or(&call.name)
    };
    let sites = g.definitions.get(name.as_str()).ok_or(Stop::Missing)?;
    let sites = if binding.is_none() && !call.qualified {
        local_sites(sites, file)
    } else {
        sites.as_slice()
    };
    if sites.len() > 64 {
        return Err(Stop::Limit);
    }
    let mut selected = None;
    let mut reason = Stop::Origin;
    let mut local = false;
    for &s in sites {
        let doc = g.doc(s);
        if doc.pack != from.pack || g.test_only(s) || doc.declarations_only {
            continue;
        }
        let dest = g.function(s);
        let matches = if let Some(local) = ctor {
            reason = Stop::Receiver;
            let class = remote.unwrap_or(local);
            dest.owner.as_ref() == Some(class)
                && dest.signature.as_ref().is_some_and(|sig| sig.instance)
                && doc
                    .entry
                    .syntax
                    .plain_classes
                    .iter()
                    .filter(|v| *v == class)
                    .count()
                    == 1
                && binding.map_or(s.file == file, |i| {
                    s.file != file
                        && i.origin
                            .as_deref()
                            .is_some_and(|origin| python_origin(g, from, doc, origin))
                })
        } else if let Some(prefix) = call.receiver.as_deref() {
            reason = Stop::Receiver;
            if let Some(entry) = owner.map(|site| g.function(site))
                && !call.qualified
                && entry.owner.is_some()
                && entry.owner == dest.owner
                && file == s.file
                && entry.signature.as_ref().is_some_and(|sig| sig.instance)
                && prefix == g.pack(s).receiver()
            {
                dest.signature.as_ref().is_some_and(|sig| sig.instance)
            } else if call.qualified && g.pack(s) == Pack::Rust && dest.owner.is_none() {
                if file == s.file {
                    prefix == "self"
                } else {
                    dest.signature.as_ref().is_some_and(|sig| sig.exported)
                        && match prefix.strip_prefix("super::") {
                            Some(name) => {
                                owner.is_some_and(|s| g.function(s).owner.is_none())
                                    && rust_sibling(g, from, doc, name)
                            }
                            None => rust_module(g, from, doc, prefix),
                        }
                }
            } else {
                false
            }
        } else if let Some(binding) = binding {
            dest.owner.is_none()
                && dest.signature.as_ref().is_some_and(|sig| sig.exported)
                && binding
                    .origin
                    .as_ref()
                    .is_some_and(|origin| match from.pack {
                        Pack::Rust => rust_module(g, from, doc, origin),
                        Pack::Python => python_origin(g, from, doc, origin),
                        _ => false,
                    })
        } else {
            file == s.file && dest.owner.is_none()
        };
        if !matches {
            continue;
        }
        if local {
            return Err(Stop::Multiple);
        }
        local = true;
        if doc.entry.syntax.incomplete {
            reason = Stop::Incomplete;
            continue;
        }
        if g.pack(s) == Pack::Python
            && dest
                .owner
                .as_ref()
                .is_some_and(|class| doc.entry.syntax.replaced(class, &dest.name))
        {
            reason = Stop::Receiver;
            continue;
        }
        if !eligible(g, s)
            || dest
                .signature
                .as_ref()
                .is_none_or(|sig| call.omitted(sig) != Some(0))
            || call
                .args
                .iter()
                .any(|s| s.starts_with('*') || s.starts_with("..."))
        {
            reason = Stop::Signature;
            continue;
        }
        if owner == Some(s) {
            return Err(Stop::Multiple);
        }
        selected = Some(s);
    }
    selected.ok_or(reason)
}

/// A callback belongs to the caller's lexical environment. Resolve it only
/// for this argument list, never as a global edge out of the adapter.
fn invocation(g: &Graph<'_>, via: Edge, edge: Edge) -> Result<Site, Stop> {
    let adapter = g.function(edge.owner);
    let sig = adapter.signature.as_ref().ok_or(Stop::Signature)?;
    let slot = sig.invoked.ok_or(Stop::Shadow)?;
    let call = g.call(edge);
    let supplied = g.call(via);
    let name = supplied.args.get(slot).ok_or(Stop::Signature)?;
    let caller = g.function(via.owner);
    if adapter.calls.len() != 1
        || call.deferred
        || !(call.returned || call.assigned && !adapter.forwarding.is_empty())
        || call.receiver.is_some()
        || sig.parameters.get(slot) != Some(&call.name)
        || !adapter.writes.is_empty() && adapter.forwarding.is_empty()
        || supplied.receiver.is_some()
        || supplied.named.is_some()
        || g.pack(via.owner) != Pack::Python && supplied.args.iter().any(|s| s.contains('='))
        || name.is_empty()
        || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
        || caller
            .signature
            .as_ref()
            .is_none_or(|s| s.parameters.contains(name))
        || caller.writes.iter().any(|(_, n)| n == name)
    {
        return Err(Stop::Shadow);
    }
    let forwarded = Call {
        name: name.clone(),
        args: call.args.clone(),
        named: call.named.clone(),
        ..Default::default()
    };
    let dest = target(g, via.owner.file, Some(via.owner), &forwarded)?;
    if dest == edge.owner {
        return Err(Stop::Multiple);
    }
    Ok(dest)
}

pub(super) const BREADTH: usize = 32;

/// Cheap necessary condition before reserving one of the bounded walks.
/// An import or receiver binding can change the spelling. Let the full
/// resolver decide those cases, including ambiguous and over-budget files.
pub(super) fn possible(g: &Graph<'_>, site: Site, c: &Call) -> bool {
    if c.deferred {
        return false;
    }
    let imports = &g.doc(site).entry.syntax.imports;
    if g.pack(site) == Pack::Lua {
        return g.definitions.contains_key(&c.name) || g.lua_import(site, c);
    }
    c.method_binding.is_some()
        || c.construction.is_some()
        || g.definitions.contains_key(&c.name)
        || imports.len() > BREADTH
        || imports
            .iter()
            .any(|i| i.local == c.name || c.receiver.as_ref() == Some(&i.local))
}

#[derive(Default)]
pub(super) struct Walk {
    pub reached: Vec<(Site, Vec<Edge>)>,
    pub stopped: Vec<(Option<Edge>, Edge, Stop)>,
}
/// Use the same selection, binding and work bounds for the explanation
/// of a missing edge as for a successful downstream finding.
pub(super) fn walk(g: &Graph<'_>, root: Site, task: &super::Task) -> Walk {
    use std::collections::{BTreeSet, VecDeque};
    let mut walk = Walk::default();
    let selected_body = task.source().is_some()
        && g.pack(root) == Pack::Python
        && !g.test_only(root)
        && !g.doc(root).entry.syntax.incomplete
        && g.function(root).lexical_params.is_some()
        && same_scope(g, root);
    if !(eligible(g, root) || selected_body) {
        return walk;
    }
    let mut seen = BTreeSet::from([root]);
    let mut pending = VecDeque::from([(root, None::<Edge>)]);
    while let Some((site, via)) = pending.pop_front() {
        let owner = g.function(site);
        let mut candidates = owner.calls.iter().enumerate().filter(|(_, call)| {
            via.is_some()
                || task
                    .location()
                    .is_none_or(|(_, lo, hi)| (lo..=hi).contains(&call.line))
        });
        if candidates.clone().take(BREADTH + 1).count() > BREADTH {
            walk.stopped.push((
                via,
                Edge {
                    owner: site,
                    index: 0,
                },
                Stop::Limit,
            ));
            continue;
        }
        // A blocked or ambiguous recursive path does not restore a
        // complete survey of an entry that already exceeded the budget.
        if via.is_none() && super::through::cyclic(g, root, &[]) {
            continue;
        }
        for (index, call) in &mut candidates {
            let edge = Edge { owner: site, index };
            let resolved = match via {
                Some(parent)
                    if owner
                        .signature
                        .as_ref()
                        .is_some_and(|s| s.invoked.is_some()) =>
                {
                    invocation(g, parent, edge)
                }
                _ => resolved_call(g, edge, Some(&mut Vec::new()))
                    .or_else(|reason| extended(g, edge).map(|r| r.0).ok_or(reason)),
            };
            let dest = match resolved {
                Ok(s) => s,
                Err(reason) => {
                    let syntax = &g.doc(site).entry.syntax;
                    let imported = call.construction.is_some()
                        || g.pack(site) == Pack::Lua && g.lua_import(site, call)
                        || call.receiver.is_none()
                            && syntax.imports.iter().any(|b| b.local == call.name)
                            && !owner.calls.iter().any(|c| {
                                c.construction.as_deref().is_some_and(|(line, name)| {
                                    *line == call.line && name == &call.name
                                })
                            });
                    let local = g
                        .definitions
                        .get(call.name.as_str())
                        .is_some_and(|all| !local_sites(all, site.file).is_empty());
                    let module = call.qualified
                        && call
                            .receiver
                            .as_deref()
                            .and_then(|s| s.split("::").next())
                            .is_some_and(|prefix| {
                                prefix == "crate" || syntax.modules.iter().any(|(n, _)| n == prefix)
                            });
                    if walk.stopped.len() < 6
                        && (imported || module || local && !super::reuse::common_name(&call.name))
                    {
                        walk.stopped.push((via, edge, reason))
                    }
                    continue;
                }
            };
            if seen.contains(&dest) {
                // Different calls to the adapter can supply different functions.
                if via.is_none()
                    && dest != root
                    && g.function(dest)
                        .signature
                        .as_ref()
                        .is_some_and(|s| s.invoked.is_some())
                {
                    pending.push_back((dest, Some(edge)));
                }
                continue;
            }
            let path = via.into_iter().chain([edge]).collect::<Vec<_>>();
            if super::through::cyclic(g, dest, &path) {
                continue;
            }
            if walk.reached.len() >= BREADTH {
                walk.stopped.push((via, edge, Stop::Limit));
                return walk;
            }
            seen.insert(dest);
            if via.is_none() {
                pending.push_back((dest, Some(edge)))
            }
            walk.reached.push((dest, path));
        }
    }
    walk
}

/// Value provenance in addition to the invocation site itself.
pub(super) fn support(g: &Graph<'_>, edge: Edge) -> Vec<crate::model::Evidence> {
    let mut out = Vec::new();
    if matches!(g.pack(edge.owner), Pack::JavaScript | Pack::Lua) {
        return trace(g, edge).map(|(_, via)| via).unwrap_or_default();
    }
    if g.pack(edge.owner) != Pack::Python {
        return out;
    }
    let c = g.call(edge);
    if resolved_call(g, edge, None).is_err()
        && let Some((_, proof)) = extended(g, edge)
    {
        out.extend(proof)
    }
    if let Some((line, _)) = c.construction.as_deref() {
        out.push(g.cite(edge.owner, *line, "construction"))
    }
    if let Some(line) = c.receiver_alias {
        out.push(g.cite(edge.owner, line, "receiver_alias"))
    }
    if g.function(edge.owner)
        .signature
        .as_ref()
        .is_some_and(|s| s.invoked.is_some())
    {
        for &line in g.function(edge.owner).forwarding.iter().skip(1) {
            out.push(g.cite(edge.owner, line, "forwarded_result"))
        }
    }
    out
}
