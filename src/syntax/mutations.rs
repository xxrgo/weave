//! Explicit Python attribute operations that can defeat a receiver proof.
//! Unknown keys invalidate the object. No value expression is evaluated.
use super::{
    MAX_ARGS, MAX_NAME_CHARS, Node, Walker,
    growth::{code, path},
    work::field,
};

pub(super) fn literal<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    if n.kind() != "string"
        || n.named_child_count() != 3
        || n.byte_range().len() > MAX_NAME_CHARS + 2
    {
        return None;
    }
    let text = code(n, src);
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let key = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!key.is_empty() && key.chars().all(|ch| ch.is_alphanumeric() || ch == '_')).then_some(key)
}

impl<'s> Walker<'s> {
    pub(super) fn alias_write(&mut self, id: usize, callee: Node, name: &str, args: &[Node]) {
        let (object, key, update) = match name {
            "setattr" | "delattr" if callee.kind() == "identifier" => {
                (args.first().copied(), args.get(1), false)
            }
            "__setattr__" | "__delattr__" => {
                let target = field(callee, "object");
                if target.is_some_and(|n| code(n, self.src) == "object") {
                    (args.first().copied(), args.get(1), false)
                } else {
                    (target, args.first(), false)
                }
            }
            "update" | "clear" | "pop" | "popitem" | "__setitem__" | "__delitem__" => {
                let Some(dict) = field(callee, "object") else {
                    return;
                };
                if field(dict, "attribute").and_then(|n| path(n, self.src)) != Some("__dict__") {
                    return;
                }
                (field(dict, "object"), args.first(), name == "update")
            }
            _ => return,
        };
        let Some(target) = object else { return };
        let field_name = if code(target, self.src) == "self" {
            None
        } else if field(target, "object").is_some_and(|n| code(n, self.src) == "self")
            && let Some(key) = field(target, "attribute").and_then(|n| path(n, self.src))
        {
            Some(key)
        } else {
            return;
        };
        if update && args.len() <= MAX_ARGS {
            for &arg in args {
                let slot = field(arg, "name")
                    .and_then(|n| path(n, self.src))
                    .unwrap_or("*");
                self.attribute_write(id, target, field_name, slot);
            }
        } else if matches!(name, "setattr" | "__setattr__")
            && let Some(&arg) = key
            && let Some(keys) = super::attribute_names::keys(
                callee,
                arg,
                self.src,
                &self.functions[id],
                &mut self.name_budget,
            )
        {
            for key in keys {
                self.attribute_write(id, target, field_name, key);
            }
        } else {
            let slot = key.and_then(|&arg| literal(arg, self.src)).unwrap_or("*");
            self.attribute_write(id, target, field_name, slot);
        }
    }
}
