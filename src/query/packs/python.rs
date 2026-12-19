//! Resolve packages against the selected snapshot including rival roots.
use super::document;
use crate::{
    facts::{Edge, Import, Pack, Site},
    graph::Graph,
    query::routes::{Stop, eligible, local_sites, target},
    snapshot::Document,
};

/// Check competing Python roots before looking at which one happens to
/// define the requested name. An empty competing module matters too.
pub(in crate::query) fn python_origin(
    g: &Graph<'_>,
    from: &Document,
    to: &Document,
    origin: &str,
) -> bool {
    if !Pack::Python.local_module(&from.path, &to.path, origin) {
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

/// Locate a single Python source or package before considering its symbols.
/// Unknown roots, competing files and parent traversals stay unresolved.
fn module_file(g: &Graph<'_>, from: &Document, module: &str) -> Option<usize> {
    unique_module(g, from, module).ok().flatten()
}

pub(in crate::query) fn unique_module(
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
    if g.pack(owner) != Pack::Python || c.deferred {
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

/// Only the explicit walk can carry a facade or omitted arguments. A
/// selected decorated body may supply outgoing lexical uses without
/// becoming a dispatch target for its callers.
pub(in crate::query) fn extended(
    g: &Graph<'_>,
    edge: Edge,
) -> Option<(Site, Vec<crate::model::Evidence>)> {
    let s = edge.owner;
    if g.pack(s) != Pack::Python {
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
