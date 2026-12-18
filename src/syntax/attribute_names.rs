//! Keep an explicit setter from masking unrelated methods when the loop
//! names are visible. Unknown inputs, escapes and exhausted checks fall
//! back to the caller's whole-object veto.
use super::{
    MAX_NAME_CHARS, Node,
    growth::{code, path},
    mutations::literal,
    start_line,
    work::field,
};
use crate::facts::Function;

fn values(n: Node, src: &str, prefix: &str) -> Option<Vec<String>> {
    if !matches!(n.kind(), "tuple" | "list") || !(1..=16).contains(&n.named_child_count()) {
        return None;
    }
    let mut c = n.walk();
    n.named_children(&mut c)
        .filter(|s| !s.is_extra())
        .map(|s| {
            let key = literal(s, src)?;
            (prefix.len() + key.len() <= MAX_NAME_CHARS).then(|| format!("{prefix}{key}"))
        })
        .collect()
}

// Accept a single module-level class whose literal field is used only as
// the collection of a for statement. A competing binding or a reference
// which can leak or modify the collection makes the proof unavailable.
fn declared<'t>(value: Node<'t>, src: &str, budget: &mut usize) -> Option<Node<'t>> {
    let base = field(value, "object")?;
    if base.kind() != "identifier" {
        return None;
    }
    let owner = path(base, src)?;
    let attr = path(field(value, "attribute")?, src)?;
    if matches!(owner, "self" | "cls") || owner == attr {
        return None;
    }
    let mut root = value;
    for _ in 0..12 {
        if root.kind() == "module" {
            break;
        }
        root = root.parent()?;
    }
    if root.kind() != "module" {
        return None;
    }
    let mut class = None;
    let mut init = None;
    let mut c = root.walk();
    loop {
        *budget = budget.checked_sub(1)?;
        let n = c.node();
        if n.kind() == "identifier" {
            let name = code(n, src);
            let p = n.parent()?;
            if name == owner {
                match p.kind() {
                    "class_definition"
                        if p.parent() == Some(root)
                            && field(p, "name") == Some(n)
                            && field(p, "superclasses")
                                .is_none_or(|s| code(s, src) == "(object)") =>
                    {
                        if class.replace(p).is_some() {
                            return None;
                        }
                    }
                    "attribute"
                        if field(p, "object") == Some(n)
                            && field(p, "attribute").is_some_and(|v| code(v, src) == attr) => {}
                    "call" if field(p, "function") == Some(n) => {}
                    _ => return None,
                }
            } else if name == attr {
                match p.kind() {
                    "assignment"
                        if field(p, "left") == Some(n)
                            && p.parent()?.parent()?.parent() == Some(class?)
                            && field(p, "type").is_none() =>
                    {
                        if init.replace(field(p, "right")?).is_some() {
                            return None;
                        }
                    }
                    "attribute"
                        if field(p, "attribute") == Some(n)
                            && p.parent()?.kind() == "for_statement"
                            && field(p.parent()?, "right") == Some(p) => {}
                    _ => return None,
                }
            }
        }
        if c.goto_first_child() {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                return init;
            }
        }
    }
}

pub(super) fn keys(
    callee: Node,
    key: Node,
    src: &str,
    f: &Function,
    budget: &mut usize,
) -> Option<Vec<String>> {
    let (prefix, variable) = match key.kind() {
        "identifier" => ("", key),
        "binary_operator" if field(key, "operator")?.kind() == "+" => {
            (literal(field(key, "left")?, src)?, field(key, "right")?)
        }
        _ => return None,
    };
    if variable.kind() != "identifier" {
        return None;
    }
    let local = path(variable, src)?;
    let statement = callee.parent()?.parent()?;
    let body = statement.parent()?;
    let iteration = body.parent()?;
    if statement.kind() != "expression_statement"
        || iteration.kind() != "for_statement"
        || field(iteration, "body") != Some(body)
        || code(field(iteration, "left")?, src) != local
    {
        return None;
    }
    let mut bindings = f.writes.iter().filter(|(_, name)| name == local);
    if bindings.next()?.0 != start_line(iteration) || bindings.next().is_some() {
        return None;
    }
    let mut collection = field(iteration, "right")?;
    if collection.kind() == "attribute" {
        collection = declared(collection, src, budget)?;
    }
    values(collection, src, prefix)
}
