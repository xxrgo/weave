//! Same-file counterevidence for paired instance calls. Run only after
//! candidate unpacks exist. Unknown computed writes veto the whole owner.
use super::{Node, code, field, member, name, named_args, only};
use std::collections::BTreeSet;

fn receiver<'s>(object: Node, class: Option<&'s str>, src: &'s str) -> Option<&'s str> {
    if object.kind() == "this" {
        return class;
    }
    let (base, key) = member(object)?;
    (code(key, src) == "prototype").then(|| name(base, src))?
}

fn key<'s>(n: Option<Node>, src: &'s str) -> &'s str {
    n.filter(|k| k.kind() == "property_identifier" && k.byte_range().len() <= 72)
        .map(|k| code(k, src))
        .filter(|&s| s != "__proto__")
        .unwrap_or("*")
}

pub(super) fn overrides<'s>(root: Node, src: &'s str) -> Option<BTreeSet<(&'s str, &'s str)>> {
    if root.descendant_count() > 65536 {
        return None;
    }
    let mut writes = BTreeSet::new();
    let mut stack = vec![(root, None)];
    while let Some((n, mut class)) = stack.pop() {
        let target = match n.kind() {
            "class_declaration" | "class" => {
                class = field(n, "name").map(|a| code(a, src));
                None
            }
            "public_field_definition" | "field_definition" => {
                if let Some(owner) = class {
                    let prop = field(n, "name").or_else(|| field(n, "property"));
                    writes.insert((owner, key(prop, src)));
                }
                None
            }
            // A computed or quoted declaration may replace an otherwise
            // unique named method. Do not depend on its spelling.
            "method_definition"
                if field(n, "name")
                    .is_some_and(|p| matches!(p.kind(), "computed_property_name" | "string")) =>
            {
                if let Some(owner) = class {
                    writes.insert((owner, "*"));
                }
                None
            }
            "assignment_expression" | "augmented_assignment_expression" => field(n, "left"),
            "update_expression" => field(n, "argument"),
            "unary_expression" if n.child(0).is_some_and(|c| c.kind() == "delete") => only(n),
            "call_expression" => {
                if let Some((obj, method)) = field(n, "function").and_then(member)
                    && matches!(code(obj, src), "Object" | "Reflect")
                    && matches!(
                        code(method, src),
                        "assign"
                            | "defineProperty"
                            | "defineProperties"
                            | "setPrototypeOf"
                            | "set"
                            | "deleteProperty"
                    )
                    && let Some(dest) = field(n, "arguments").and_then(|a| named_args(a).next())
                    && let Some(owner) = receiver(dest, class, src)
                {
                    writes.insert((owner, "*"));
                }
                None
            }
            _ => None,
        };
        if let Some(lhs) = target
            && let Some(obj) = field(lhs, "object")
        {
            let prop = field(lhs, "property");
            if let Some(owner) = receiver(obj, class, src) {
                writes.insert((owner, key(prop, src)));
            } else if prop.is_some_and(|k| code(k, src) == "prototype")
                && let Some(owner) = name(obj, src)
            {
                writes.insert((owner, "*"));
            }
        }
        let mut cursor = n.walk();
        stack.extend(n.named_children(&mut cursor).map(|child| (child, class)));
    }
    Some(writes)
}
