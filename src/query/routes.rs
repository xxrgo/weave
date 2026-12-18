//! Resolve a bounded, explicit source edge against the current snapshot.
//! A path can distinguish two programs with the same entry name. A bare
//! name in a different module is never enough.
use super::{Edge, Graph, Site};
use crate::{
    facts::{Call, Import},
    snapshot::Document,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stop {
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

fn local_sites(sites: &[Site], file: usize) -> &[Site] {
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
        && !g.doc(s).path.ends_with(".pyi")
        && !g.test_only(s)
        && !f.name.starts_with("test_")
        && f.name.len() <= 72
        && same_scope(g, s)
}

fn document<'a>(g: &Graph<'a>, path: &str) -> Option<&'a Document> {
    let files = &g.snapshot.files;
    let i = files.binary_search_by(|d| d.path.as_str().cmp(path)).ok()?;
    Some(&files[i])
}

// Only a simple local Cargo package name, never a dependency with a
// matching last segment. Nonstandard lib roots and renamed libs abstain.
fn local_crate(manifest: &Document, name: &str) -> bool {
    if manifest.text.len() > 65536
        || manifest.text.contains("\"\"\"")
        || manifest.text.contains("'''")
    {
        return false;
    }
    let mut package = false;
    let mut matched = false;
    for line in manifest.text.lines().map(str::trim) {
        if line.starts_with('[') {
            if line == "[lib]" {
                return false;
            }
            package = line == "[package]";
        } else if package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            if matched {
                return false;
            }
            let v = value.trim().replace('-', "_");
            if v != format!("\"{name}\"") && v != format!("'{name}'") {
                return false;
            }
            matched = true;
        }
    }
    matched
}

fn rust_module(g: &Graph<'_>, from: &Document, to: &Document, origin: &str) -> bool {
    let (dir, file) = from.path.rsplit_once('/').unwrap_or(("", &from.path));
    let (prefix, src) = if dir == "src" || dir.starts_with("src/") {
        ("", "src/".to_owned())
    } else if let Some((parent, _)) = from.path.rsplit_once("/src/") {
        (parent, format!("{parent}/src/"))
    } else {
        ("", "".to_owned())
    };
    let (base, mut module, public) = if let Some(path) = origin.strip_prefix("crate::") {
        let doc = if matches!(file, "lib.rs" | "main.rs") {
            from
        } else {
            match (
                document(g, &format!("{src}lib.rs")),
                document(g, &format!("{src}main.rs")),
            ) {
                (Some(d), None) | (None, Some(d)) => d,
                _ => return false,
            }
        };
        (doc, path, false)
    } else if from
        .entry
        .syntax
        .modules
        .iter()
        .any(|(name, _)| origin.split("::").next() == Some(name.as_str()))
    {
        (from, origin, false)
    } else if let Some((name, path)) = origin
        .split_once("::")
        .filter(|(n, _)| *n != "self" && *n != "super")
    {
        let manifest = if prefix.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{prefix}/Cargo.toml")
        };
        let Some(lib) = document(g, &format!("{src}lib.rs")) else {
            return false;
        };
        if src.is_empty()
            || !(from.path == format!("{src}main.rs")
                || from.path.starts_with(&format!("{src}bin/")))
            || !document(g, &manifest).is_some_and(|d| local_crate(d, name))
        {
            return false;
        }
        (lib, path, true)
    } else {
        (from, origin.strip_prefix("self::").unwrap_or(origin), false)
    };
    let mut here = base;
    for _ in 0..6 {
        let (head, tail) = module.split_once("::").unwrap_or((module, ""));
        let sy = &here.entry.syntax;
        if sy.incomplete
            || !sy
                .modules
                .iter()
                .any(|(n, exposed)| n == head && (!public || *exposed))
        {
            return false;
        }
        let (folder, stem) = here.path.rsplit_once('/').unwrap_or(("", &here.path));
        let mut path = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        if !matches!(stem, "main.rs" | "mod.rs" | "lib.rs") {
            path.push_str(stem.trim_end_matches(".rs"));
            path.push('/');
        }
        path.push_str(head);
        let next = match (
            document(g, &format!("{path}.rs")),
            document(g, &format!("{path}/mod.rs")),
        ) {
            (Some(d), None) | (None, Some(d)) => d,
            _ => return false,
        };
        if tail.is_empty() {
            return next.path == to.path;
        }
        here = next;
        module = tail;
    }
    false
}

// A direct super::sibling::function call in a file-level function. Require
// one conventional parent and confirm BOTH module declarations against
// their files. A matching directory or a same-named export is insufficient.
fn rust_sibling(g: &Graph<'_>, from: &Document, to: &Document, name: &str) -> bool {
    if name.is_empty() || name.contains("::") {
        return false;
    }
    let Some(path) = from
        .path
        .strip_suffix("/mod.rs")
        .or_else(|| from.path.strip_suffix(".rs"))
    else {
        return false;
    };
    let (folder, child) = path.rsplit_once('/').unwrap_or(("", path));
    if matches!(child, "lib" | "main" | "mod") || child == name {
        return false;
    }
    let (flat, nested) = if folder.is_empty() {
        ("lib.rs".to_owned(), "main.rs".to_owned())
    } else if folder == "src" || folder.ends_with("/src") {
        (format!("{folder}/lib.rs"), format!("{folder}/main.rs"))
    } else {
        (format!("{folder}.rs"), format!("{folder}/mod.rs"))
    };
    let parent = match (document(g, &flat), document(g, &nested)) {
        (Some(p), None) | (None, Some(p)) => p,
        _ => return false,
    };
    let modules = &parent.entry.syntax.modules;
    let unique = |part: &str| modules.iter().filter(|(m, _)| m == part).take(2).count() == 1;
    unique(child)
        && unique(name)
        && rust_module(g, parent, from, child)
        && rust_module(g, parent, to, name)
}

/// Check competing Python roots before looking at which one happens to
/// define the requested name. An empty competing module matters too.
fn python_origin(g: &Graph<'_>, from: &Document, to: &Document, origin: &str) -> bool {
    if !crate::graph::local_module(&from.path, &to.path, origin, 1) {
        return false;
    }
    if origin.starts_with('.') {
        return true;
    }
    let module = origin.replace('.', "/");
    let parent = from.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let package = parent
        .strip_suffix("/tests")
        .or_else(|| parent.strip_suffix("/test"))
        .or_else(|| parent.strip_suffix("/__tests__"))
        .unwrap_or(parent);
    for prefix in [
        String::new(),
        "src/".into(),
        format!("{package}/"),
        format!("{package}/src/"),
    ] {
        let path = format!("{prefix}{module}.py");
        if path != to.path && document(g, &path).is_some() {
            return false;
        }
    }
    true
}

fn imported(g: &Graph<'_>, from: &Document, dest: Site, binding: &Import) -> bool {
    let Some(origin) = binding.origin.as_deref() else {
        return false;
    };
    let to = g.doc(dest);
    let target = g.function(dest);
    let Some(sig) = target.signature.as_ref() else {
        return false;
    };
    if target.owner.is_some() || from.path == to.path {
        return false;
    }
    if g.family(dest) == 0 {
        return sig.exported && rust_module(g, from, to, origin);
    }
    if g.family(dest) == 1 {
        return sig.exported && python_origin(g, from, to, origin);
    }
    let export = if binding.require {
        to.entry
            .syntax
            .commonjs
            .as_ref()
            .is_some_and(|list| list.iter().filter(|s| **s == target.name).count() == 1)
    } else {
        sig.exported
    };
    export && crate::graph::local_module(&from.path, &to.path, origin, g.family(dest))
}

pub(super) fn resolve(g: &Graph<'_>, edge: Edge) -> Result<Site, Stop> {
    // Compact graph edges cannot carry an intermediate receiver binding.
    if g.call(edge).receiver_alias.is_some() {
        return Err(Stop::Receiver);
    }
    resolved_call(g, edge)
}

fn resolved_call(g: &Graph<'_>, edge: Edge) -> Result<Site, Stop> {
    let f = g.function(edge.owner);
    let call = g.call(edge);
    if g.family(edge.owner) == 0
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
    target(g, edge.owner.file, Some(edge.owner), call)
}

pub(super) fn target(
    g: &Graph<'_>,
    file: usize,
    owner: Option<Site>,
    call: &Call,
) -> Result<Site, Stop> {
    if call.deferred {
        return Err(Stop::Deferred);
    }
    let from = &g.snapshot.files[file];
    let syntax = &from.entry.syntax;
    if syntax.incomplete {
        return Err(Stop::Incomplete);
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
        if doc.path.rsplit_once('.').map(|p| p.1) != from.path.rsplit_once('.').map(|p| p.1)
            || g.test_only(s)
            || doc.path.ends_with(".pyi")
        {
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
                && prefix == if g.family(s) == 2 { "this" } else { "self" }
            {
                dest.signature.as_ref().is_some_and(|sig| sig.instance)
            } else if call.qualified && g.family(s) == 0 && dest.owner.is_none() {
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
            imported(g, from, s, binding)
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
        if g.family(s) == 1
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
        || g.family(via.owner) != 1 && supplied.args.iter().any(|s| s.contains('='))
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
        && g.family(root) == 1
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
                _ => resolved_call(g, edge)
                    .or_else(|reason| extended(g, edge).map(|r| r.0).ok_or(reason)),
            };
            let dest = match resolved {
                Ok(s) => s,
                Err(reason) => {
                    let syntax = &g.doc(site).entry.syntax;
                    let imported = call.construction.is_some()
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

/// Locate a single Python source or package before considering its symbols.
/// Unknown roots, competing files and parent traversals stay unresolved.
fn module_file(g: &Graph<'_>, from: &Document, module: &str) -> Option<usize> {
    unique_module(g, from, module).ok().flatten()
}

pub(super) fn unique_module(
    g: &Graph<'_>,
    from: &Document,
    module: &str,
) -> Result<Option<usize>, Stop> {
    let parent = from.path.rsplit_once('/').map_or("", |p| p.0);
    let mut roots = std::collections::BTreeSet::new();
    let name = if let Some(relative) = module.strip_prefix('.') {
        if relative.starts_with('.') || relative.is_empty() {
            return Err(Stop::Origin);
        }
        roots.insert(parent.to_owned());
        relative
    } else {
        roots.extend([
            String::new(),
            "src".to_owned(),
            parent.to_owned(),
            format!("{parent}/src"),
        ]);
        module
    };
    let base = name.replace('.', "/");
    let mut found = None;
    for root in roots {
        let root = if root.is_empty() {
            root
        } else {
            format!("{root}/")
        };
        for ext in [".py", "/__init__.py"] {
            let path = format!("{root}{base}{ext}");
            if let Ok(i) = g.snapshot.files.binary_search_by(|d| d.path.cmp(&path))
                && found.replace(i).is_some()
            {
                return Err(Stop::Origin);
            }
        }
    }
    Ok(found)
}

/// Resolve one explicit forwarding import. Keep this out of graph-wide
/// dispatch so consumers unable to carry the extra evidence cannot use it.
fn forwarded(
    g: &Graph<'_>,
    edge: Edge,
) -> Option<(Site, crate::model::Evidence, crate::model::Evidence)> {
    let owner = edge.owner;
    let from = g.doc(owner);
    let f = g.function(owner);
    let c = g.call(edge);
    if g.family(owner) != 1 || c.deferred {
        return None;
    }
    let local = if let Some((_, n)) = c.construction.as_deref() {
        n
    } else if c.receiver.is_none() {
        &c.name
    } else {
        return None;
    };
    if f.signature.as_ref()?.parameters.contains(local) || f.writes.iter().any(|(_, v)| v == local)
    {
        return None;
    }
    fn unique<'a>(d: &'a Document, name: &str) -> Option<&'a Import> {
        let sy = &d.entry.syntax;
        if sy.incomplete
            || sy.masked.contains("*")
            || sy.masked.contains(name)
            || sy
                .functions
                .iter()
                .any(|f| f.owner.is_none() && f.name == name)
            || sy.items.iter().any(|i| i.name == name)
        {
            return None;
        }
        let mut candidates = sy.imports.iter().filter(|i| i.local == name);
        let i = candidates.next()?;
        (candidates.next().is_none() && i.origin.is_some()).then_some(i)
    }
    let outer = unique(from, local)?;
    let facade = module_file(g, from, outer.origin.as_ref()?)?;
    if facade == owner.file {
        return None;
    }
    let doc = &g.snapshot.files[facade];
    let exported = outer.remote.as_ref().unwrap_or(local);
    let inner = unique(doc, exported)?;
    let leaf = module_file(g, doc, inner.origin.as_ref()?)?;
    if leaf == facade || leaf == owner.file {
        return None;
    }
    let mut forwarded = c.clone();
    if let Some((_, n)) = forwarded.construction.as_deref_mut() {
        n.clone_from(exported)
    } else {
        forwarded.name.clone_from(exported)
    }
    let dest = target(g, facade, Some(owner), &forwarded).ok()?;
    if dest.file != leaf {
        return None;
    }
    Some((
        dest,
        from.cite(outer.line, local, "import"),
        doc.cite(inner.line, exported, "reexport"),
    ))
}

/// Value provenance in addition to the invocation site itself.
pub(super) fn support(g: &Graph<'_>, edge: Edge) -> Vec<crate::model::Evidence> {
    let mut out = Vec::new();
    if g.family(edge.owner) != 1 {
        return out;
    }
    let c = g.call(edge);
    if resolved_call(g, edge).is_err()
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

/// Only the explicit walk can carry a facade or omitted arguments. A
/// selected decorated body may supply outgoing lexical uses without
/// becoming a dispatch target for its callers.
fn extended(g: &Graph<'_>, edge: Edge) -> Option<(Site, Vec<crate::model::Evidence>)> {
    let s = edge.owner;
    if g.family(s) != 1 {
        return None;
    }
    if let Some((dest, a, b)) = forwarded(g, edge) {
        return Some((dest, vec![a, b]));
    }
    let call = g.call(edge);
    if call.deferred
        || call.construction.is_some()
        || call.args.len() >= 8
        || !call.keywords()?.is_empty()
    {
        return None;
    }
    let from = g.doc(s);
    let f = g.function(s);
    let local = call.receiver.as_ref().unwrap_or(&call.name);
    let syntax = &from.entry.syntax;
    if syntax.incomplete
        || syntax.masked.contains("*")
        || syntax.masked.contains(local)
        || f.lexical_params.as_ref()?.contains(local)
        || f.writes.iter().any(|(_, n)| n == local)
        || !from.path.ends_with(".py")
    {
        return None;
    }
    let mut imports = syntax.imports.iter().filter(|i| i.local == *local);
    let binding = imports.next();
    if imports.next().is_some() {
        return None;
    }
    let mut evidence = vec![];
    let (file, name) = if let Some(i) = binding {
        if syntax
            .functions
            .iter()
            .any(|f| f.owner.is_none() && f.name == *local)
            || syntax.items.iter().any(|item| item.name == *local)
        {
            return None;
        }
        let (module, name) = if call.receiver.is_some() {
            (i.namespace.as_deref()?, &call.name)
        } else {
            (
                i.origin.as_deref()?,
                i.remote.as_ref().unwrap_or(&call.name),
            )
        };
        let file = module_file(g, from, module)?;
        if file == s.file {
            return None;
        }
        evidence.push(from.cite(i.line, local, "import"));
        (file, name)
    } else if call.receiver.is_none() && eligible(g, s) {
        (s.file, &call.name)
    } else {
        return None;
    };
    let mut sites = local_sites(g.definitions.get(name)?, file)
        .iter()
        .copied()
        .filter(|t| g.function(*t).owner.is_none());
    let dest = sites.next()?;
    let sy = &g.doc(dest).entry.syntax;
    if sites.next().is_some()
        || !eligible(g, dest)
        || dest == s
        || sy.masked.contains("*")
        || sy.masked.contains(name)
        || sy.imports.iter().any(|i| i.local == *name)
    {
        return None;
    }
    let sig = g.function(dest).signature.as_ref()?;
    let missing = call.omitted(sig)?;
    if !sig.exported
        || missing > 2
        || missing == 0 && call.receiver.is_none() && f.signature.is_some()
    {
        return None;
    }
    for &line in &sig.defaults[sig.defaults.len() - missing..] {
        evidence.push(g.cite(dest, line, "default_argument"));
    }
    Some((dest, evidence))
}
