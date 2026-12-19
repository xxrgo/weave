//! Join a reported member call to the supplied target. The caller owns
//! the runtime observation. An annotation alone is not a dispatch edge.
use super::{Edge, Graph, Site, experiment::label, overrides, routes};
use crate::facts::Pack;
use crate::model::Evidence;

pub(super) fn reported(
    g: &Graph<'_>,
    caller: Site,
    target: Site,
    line: u32,
) -> Option<(Edge, Vec<Evidence>)> {
    if g.pack(caller) != Pack::Python
        || g.pack(target) != Pack::Python
        || !routes::eligible(g, caller)
        || !routes::eligible(g, target)
    {
        return None;
    }
    let sender = g.function(caller);
    let dest = g.function(target);
    let mut hits = sender
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.line == line);
    let (index, call) = hits.next()?;
    let member = call.receiver.as_ref()?.strip_prefix("self.")?;
    if hits.next().is_some() || call.deferred || call.name != dest.name || !label(member) {
        return None;
    }
    let owner = sender.owner.as_deref()?;
    overrides::head(g, caller.file, owner)?;
    let from = g.doc(caller);
    let sy = &from.entry.syntax;
    let mut fields = sy.receivers.iter().filter(|r| {
        r.field == member
            && sy
                .functions
                .get(r.init)
                .is_some_and(|init| init.owner == sender.owner)
    });
    let binding = fields.next()?;
    let ty = &binding.ty;
    let init = Site {
        file: caller.file,
        function: binding.init,
    };
    if fields.next().is_some()
        || binding.replaced.contains("*")
        || binding.replaced.contains(&call.name)
        || sy.replaced(owner, "__init__")
        || !label(ty)
        || !routes::declared(g, init)
        || sy.masked.contains(ty)
        || sy.masked.contains("*")
    {
        return None;
    }
    let mut proof = vec![
        from.cite(binding.annotation, ty, "receiver_type"),
        from.cite(binding.assignment, member, "receiver_store"),
    ];
    let mut imports = sy
        .imports
        .iter()
        .enumerate()
        .filter(|(_, i)| i.local == *ty);
    let name = if let Some((index, i)) = imports.next() {
        if imports.next().is_some()
            || i.line >= binding.annotation
            || target.file == caller.file
            || sy.class_heads.iter().any(|c| c.name == *ty)
        {
            return None;
        }
        let (role, module) = if let Some(origin) = &i.origin {
            ("receiver_import", origin)
        } else {
            (
                "annotation_import",
                &sy.type_imports.iter().find(|(slot, _)| *slot == index)?.1,
            )
        };
        if routes::unique_module(g, from, module).ok()?? != target.file {
            return None;
        }
        proof.push(from.cite(i.line, ty, role));
        i.remote.as_ref().unwrap_or(ty)
    } else {
        if target.file != caller.file {
            return None;
        }
        ty
    };
    if dest.owner.as_ref() != Some(name) || g.doc(target).entry.syntax.replaced(name, &dest.name) {
        return None;
    }
    let class = overrides::head(g, target.file, name)?;
    proof.push(g.doc(target).cite(class.line, name, "receiver_class"));
    let sig = dest.signature.as_ref()?;
    if !sig.instance {
        return None;
    }
    let skipped = call.omitted(sig)?;
    if skipped > 0 {
        let start = sig.defaults.len() - skipped;
        let mut omitted = g.cite(target, sig.defaults[start], "receiver_defaults");
        omitted.end_line = sig.defaults.last().copied();
        proof.push(omitted);
    }
    Some((
        Edge {
            owner: caller,
            index,
        },
        proof,
    ))
}
