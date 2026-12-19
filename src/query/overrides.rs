//! A reported self call may reach a subclass. Check the declared base
//! chain, but never use it to infer runtime dispatch for ordinary callers.
use super::{Edge, Graph, Site, experiment::label, routes};
use crate::facts::Pack;
use crate::{facts::ClassHead, model::Evidence};

pub(super) fn head<'a>(g: &Graph<'a>, file: usize, name: &str) -> Option<&'a ClassHead> {
    let syntax = &g.snapshot.files[file].entry.syntax;
    if syntax.incomplete
        || !label(name)
        || syntax.masked.contains(name)
        || syntax.masked.contains("*")
        || syntax.imports.iter().any(|i| i.local == name)
        || syntax.functions.iter().any(|f| {
            f.owner.is_none() && f.name == name
                || f.owner.as_deref() == Some(name) && f.name == "__getattribute__"
        })
    {
        return None;
    }
    let mut classes = syntax.class_heads.iter().filter(|c| c.name == name);
    let h = classes.next()?;
    classes.next().is_none().then_some(h)
}

fn parent<'a>(
    g: &Graph<'a>,
    file: usize,
    h: &'a ClassHead,
    proof: &mut Vec<Evidence>,
) -> Option<(usize, &'a str)> {
    let doc = &g.snapshot.files[file];
    let syntax = &doc.entry.syntax;
    let base = h.base.as_deref()?;
    let (local, member) = base
        .split_once('.')
        .map_or((base, None), |(p, n)| (p, Some(n)));
    if !label(local)
        || syntax.masked.contains(local)
        || syntax
            .functions
            .iter()
            .any(|f| f.owner.is_none() && f.name == local)
    {
        return None;
    }
    let mut imports = syntax.imports.iter().filter(|i| i.local == local);
    let Some(binding) = imports.next() else {
        return (member.is_none() && head(g, file, local)?.line < h.line).then_some((file, local));
    };
    if imports.next().is_some()
        || binding.line >= h.line
        || syntax.class_heads.iter().any(|c| c.name == local)
    {
        return None;
    }
    let remote = binding.remote.as_deref().unwrap_or(local);
    let (module, name) = if let Some(name) = member {
        let module = match (&binding.namespace, binding.origin.as_deref()) {
            (Some(m), _) => m.clone(),
            (_, Some(".")) => format!(".{remote}"),
            _ => return None,
        };
        (module, name)
    } else {
        (binding.origin.as_ref()?.clone(), remote)
    };
    let next = routes::unique_module(g, doc, &module).ok()??;
    if next == file || !g.snapshot.files[next].path.ends_with(".py") {
        return None;
    }
    proof.push(doc.cite(binding.line, local, "base_import"));
    Some((next, name))
}

/// Bound proof length independently of class counts. Names of methods or
/// parameters alone never establish a relationship between two classes.
pub(super) fn chain(g: &Graph<'_>, edge: Edge, base: Site, derived: Site) -> Option<Vec<Evidence>> {
    let c = g.call(edge);
    let f = g.function(derived);
    let origin = g.function(base);
    if base == derived
        || g.pack(base) != Pack::Python
        || g.pack(derived) != Pack::Python
        || c.receiver.as_deref() != Some("self")
        || edge.owner.file != base.file
        || f.name != origin.name
        || !routes::eligible(g, derived)
        || g.doc(derived).entry.syntax.masked.contains(&f.name)
        || !super::experiment::arguments_match(g, edge, derived)
        || !f.signature.as_ref()?.instance
    {
        return None;
    }
    let parent_class = origin.owner.as_deref()?;
    head(g, base.file, parent_class)?;
    let mut file = derived.file;
    let mut name = f.owner.as_deref()?;
    if g.doc(derived).entry.syntax.replaced(name, &f.name) {
        return None;
    }
    let mut proof = Vec::new();
    for _ in 0..2 {
        let h = head(g, file, name)?;
        proof.push(g.snapshot.files[file].cite(h.line, name, "derived_class"));
        (file, name) = parent(g, file, h, &mut proof)?;
        if (file, name) == (base.file, parent_class) {
            return Some(proof);
        }
    }
    None
}

/// A missed lexical target can suggest a counter on a single visible
/// override. If several qualify, let the agent supply the actual receiver.
pub(super) fn control(g: &Graph<'_>, edge: Edge, base: Site) -> Option<(String, Vec<Evidence>)> {
    if g.pack(base) != Pack::Python || g.call(edge).receiver.as_deref() != Some("self") {
        return None;
    }
    let name = &g.function(base).name;
    let sites = g.definitions.get(name)?;
    if sites.len() > routes::BREADTH {
        return None;
    }
    let mut matches = sites
        .iter()
        .filter_map(|&s| Some((s, chain(g, edge, base, s)?)));
    let (site, mut proof) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let f = g.function(site);
    proof.push(g.cite(site, f.start, "possible_override"));
    Some((format!("{}.{}", f.owner.as_ref()?, name), proof))
}
