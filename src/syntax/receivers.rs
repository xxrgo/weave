//! A typed argument assigned to a member in the constructor. Never make a
//! runtime import out of a conditional declaration used for type checking.
use super::{
    Node,
    growth::{code, only, path},
    start_line,
    work::field,
};
use crate::facts::{Function, Import, Receiver, Relation, Syntax};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn typing(node: Node, src: &str, imports: &[Import]) -> bool {
    let Some(block) = node.parent() else {
        return false;
    };
    let Some(gate) = block.parent().filter(|n| {
        n.kind() == "if_statement"
            && n.parent().is_some_and(|p| p.kind() == "module")
            && field(*n, "consequence") == Some(block)
    }) else {
        return false;
    };
    let Some(name) = field(gate, "condition").and_then(|n| path(n, src)) else {
        return false;
    };
    imports
        .iter()
        .any(|binding| match name.strip_suffix(".TYPE_CHECKING") {
            Some(qualifier) => {
                binding.local == qualifier && binding.namespace.as_deref() == Some("typing")
            }
            None => {
                binding.local == name
                    && binding.origin.as_deref() == Some("typing")
                    && binding.remote.as_deref().unwrap_or(&binding.local) == "TYPE_CHECKING"
            }
        })
}

#[derive(Default)]
pub(super) struct Catalog {
    possible: BTreeMap<(String, String), Option<(Receiver, String)>>,
    uncertain: BTreeSet<String>,
    installations: BTreeMap<String, Option<Install>>,
    nested: BTreeMap<(String, String), BTreeSet<String>>,
    nested_count: usize,
    full: bool,
}
struct Install {
    function: usize,
    line: u32,
    input: String,
}

/// Replacing the whole dictionary can affect subsequent calls, including
/// ones that look like ordinary method dispatch. It never proves a target.
fn installed(target: Node, src: &str, id: usize, f: &Function) -> Option<Install> {
    if f.name == "__init__" || path(target, src) != Some("self.__dict__") {
        return None;
    }
    let store = target.parent()?;
    let right = field(store, "right")?;
    let sig = f.signature.as_ref()?;
    if store.kind() != "assignment"
        || field(store, "left") != Some(target)
        || store.parent()?.parent()?.parent()?.kind() != "function_definition"
        || right.kind() != "identifier"
        || !sig.instance
    {
        return None;
    }
    let input = path(right, src)?;
    sig.parameters.iter().any(|p| p == input).then(|| Install {
        function: id,
        line: start_line(store),
        input: input.into(),
    })
}

fn assigned(n: Node, src: &str, init: usize, member: &str) -> Option<(Receiver, String)> {
    let stmt = n.parent()?;
    let right = field(stmt, "right")?;
    let def = stmt.parent()?.parent()?.parent()?;
    if stmt.kind() != "assignment"
        || right.kind() != "identifier"
        || def.kind() != "function_definition"
        || def.parent()?.kind() != "block"
        || def.parent()?.parent()?.kind() != "class_definition"
    {
        return None;
    }
    let input = path(right, src)?;
    let params = field(def, "parameters")?;
    if params.named_child_count() > 32 || code(params.named_child(0)?, src) != "self" {
        return None;
    }
    let mut c = params.walk();
    let arg = params.named_children(&mut c).find(|p| {
        p.kind() == "typed_parameter" && p.named_child(0).is_some_and(|n| code(n, src) == input)
    })?;
    let ty = only(field(arg, "type")?)?;
    if ty.kind() != "identifier" {
        return None;
    }
    Some((
        Receiver {
            init,
            field: member.into(),
            ty: path(ty, src)?.into(),
            annotation: start_line(arg),
            assignment: start_line(n),
            replaced: BTreeSet::new(),
        },
        input.into(),
    ))
}

impl Catalog {
    pub(super) fn nested(&mut self, f: &Function, member: &str, method: &str) {
        let Some(owner) = &f.owner else { return };
        if self.nested_count >= super::MAX_FUNCTIONS {
            self.full = true;
            return;
        }
        if self
            .nested
            .entry((owner.clone(), member.into()))
            .or_default()
            .insert(method.into())
        {
            self.nested_count += 1;
        }
    }

    pub(super) fn write(&mut self, target: Node, src: &str, id: usize, f: &Function, member: &str) {
        let Some(class) = &f.owner else {
            return;
        };
        if member == "*" {
            self.uncertain.insert(class.clone());
            self.installations
                .entry(class.clone())
                .and_modify(|v| *v = None)
                .or_insert_with(|| installed(target, src, id, f));
            return;
        }
        if self.possible.len() >= super::MAX_FUNCTIONS {
            self.full = true;
            return;
        }
        self.possible
            .entry((class.clone(), member.to_owned()))
            .and_modify(|v| *v = None)
            .or_insert_with(|| {
                (f.name == "__init__")
                    .then(|| assigned(target, src, id, member))
                    .flatten()
            });
    }

    fn state_checks(&self, sy: &mut Syntax) {
        if self.installations.is_empty() {
            return;
        }
        let mut methods = BTreeMap::new();
        for f in &sy.functions {
            if let Some(owner) = &f.owner {
                methods
                    .entry((owner, &f.name))
                    .and_modify(|v| *v = None)
                    .or_insert(f.signature.as_ref());
            }
        }
        for (caller, f) in sy.functions.iter().enumerate() {
            let Some(owner) = &f.owner else { continue };
            let Some(Some(installation)) = self.installations.get(owner) else {
                continue;
            };
            let installer = installation.function;
            if caller == installer
                || f.is_test
                || !f.signature.as_ref().is_some_and(|s| s.instance)
                || sy.functions[installer]
                    .writes
                    .iter()
                    .any(|(_, n)| n == &installation.input)
            {
                continue;
            }
            for (index, c) in f.calls.iter().enumerate() {
                if c.standalone
                    && c.region == 0
                    && !c.deferred
                    && !c.receiver_changed
                    && c.receiver.as_deref() == Some("self")
                    && !self.possible.contains_key(&(owner.clone(), c.name.clone()))
                    && let Some(Some(sig)) = methods.get(&(owner, &c.name))
                    && sig.instance
                    && c.omitted(sig) == Some(0)
                {
                    sy.relations.push(Relation::StateInstall {
                        installer,
                        line: installation.line,
                        caller,
                        index,
                    });
                    break;
                }
            }
        }
    }

    pub(super) fn finish(mut self, syntax: &mut Syntax) {
        if self.full {
            syntax.incomplete = true;
            return;
        }
        self.state_checks(syntax);
        for owner in &self.uncertain {
            syntax
                .replaced_methods
                .entry(owner.clone())
                .or_default()
                .insert("*".into());
        }
        for f in &syntax.functions {
            if let Some(owner) = &f.owner
                && self.possible.contains_key(&(owner.clone(), f.name.clone()))
            {
                syntax
                    .replaced_methods
                    .entry(owner.clone())
                    .or_default()
                    .insert(f.name.clone());
            }
        }
        // A quoted key is useful only if a member call really has this
        // spelling. Never add arbitrary dictionary contents to a receiver.
        let mut used = BTreeSet::new();
        if !self.nested.is_empty() {
            for call in syntax.functions.iter().flat_map(|f| &f.calls) {
                if call
                    .receiver
                    .as_deref()
                    .is_some_and(|n| n.starts_with("self."))
                {
                    used.insert(call.name.as_str());
                }
            }
        }
        syntax.receivers = self
            .possible
            .into_iter()
            .filter_map(|(key, candidate)| {
                let (mut receiver, param) = candidate?;
                let init = syntax.functions.get(receiver.init)?;
                if self.uncertain.contains(&key.0) || init.writes.iter().any(|(_, n)| n == &param) {
                    return None;
                }
                receiver.replaced = self.nested.remove(&key).unwrap_or_default();
                receiver
                    .replaced
                    .retain(|n| n == "*" || used.contains(n.as_str()));
                Some(receiver)
            })
            .collect();
    }
}
