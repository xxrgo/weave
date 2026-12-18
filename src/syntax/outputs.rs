//! Local value uses. No dependency on naming conventions or known libraries.
use super::{
    MAX_ARGS, MAX_SITES_PER_FN, Node, Walker,
    growth::{code, only, path},
    start_line,
    work::field,
};
use crate::facts::{Consumption, Import, KeywordArgs};

impl Walker<'_> {
    pub(super) fn namespace(&mut self, node: Node) {
        let mut cursor = node.walk();
        for item in node.named_children(&mut cursor).filter(|x| !x.is_extra()) {
            let (name, alias) = if item.kind() == "aliased_import" {
                let (Some(name), Some(alias)) = (field(item, "name"), field(item, "alias")) else {
                    continue;
                };
                (code(name, self.src), code(alias, self.src))
            } else {
                let name = code(item, self.src);
                (name, name.split('.').next().unwrap_or(""))
            };
            if alias.is_empty() || alias.len() > 96 || name.len() > 192 {
                continue;
            }
            if self.imports.len() >= MAX_SITES_PER_FN {
                self.incomplete = true;
                return;
            }
            self.imports.push(Import {
                local: alias.into(),
                line: start_line(item),
                namespace: (node.parent().is_some_and(|p| p.kind() == "module")
                    && (item.kind() == "aliased_import" || name == alias))
                    .then(|| name.into()),
                origin: None,
                remote: None,
                require: false,
            });
        }
    }
}

pub(super) fn forwarding(node: Node, src: &str) -> Option<Vec<u32>> {
    let body = field(node, "body")?;
    if node.child(0)?.kind() == "async" || !(2..=5).contains(&body.named_child_count()) {
        return None;
    }
    let mut cursor = body.walk();
    let mut names = Vec::new();
    let mut lines = Vec::new();
    for stmt in body.named_children(&mut cursor).filter(|s| !s.is_extra()) {
        if stmt.kind() == "return_statement" {
            let value = only(stmt)?;
            if value.kind() != "identifier"
                || names.last() != Some(&code(value, src))
                || stmt.next_named_sibling().is_some()
            {
                return None;
            }
            lines.push(start_line(stmt));
            return Some(lines);
        }
        let a = only(stmt)?;
        if stmt.kind() != "expression_statement"
            || a.kind() != "assignment"
            || field(a, "type").is_some()
        {
            return None;
        }
        let left = field(a, "left")?;
        let right = field(a, "right")?;
        let name = path(left, src)?;
        if left.kind() != "identifier" || names.contains(&name) {
            return None;
        }
        if names.is_empty() {
            if right.kind() != "call" {
                return None;
            }
        } else if right.kind() != "identifier" || names.last() != Some(&code(right, src)) {
            return None;
        }
        names.push(name);
        lines.push(start_line(stmt));
    }
    None
}

// The enclosing use (return, assignment, inline projection, etc.) has no
// bearing on how the arguments bind. Keep this fact on the call itself.
pub(super) fn keywords(args: &[Node], src: &str) -> Option<Box<KeywordArgs>> {
    if args.len() > 16 {
        return Some(Box::new(KeywordArgs::Unsupported));
    }
    let mut names = vec![];
    for &arg in args {
        match arg.kind() {
            "keyword_argument" => {
                let Some(key) = field(arg, "name").and_then(|k| path(k, src)) else {
                    return Some(Box::new(KeywordArgs::Unsupported));
                };
                names.push(key.to_owned());
            }
            "dictionary_splat" | "list_splat" => return Some(Box::new(KeywordArgs::Unsupported)),
            _ if !names.is_empty() => return Some(Box::new(KeywordArgs::Unsupported)),
            _ => {}
        }
    }
    if args.len() >= MAX_ARGS {
        return Some(Box::new(KeywordArgs::Wide {
            positional: args.len() - names.len(),
            names,
        }));
    }
    (!names.is_empty()).then(|| Box::new(KeywordArgs::Named(names)))
}

pub(super) fn consumption(node: Node, src: &str) -> Option<Consumption> {
    let mut parent = node.parent()?;
    let mut expression = node;
    let fallback = if parent.kind() == "boolean_operator"
        && field(parent, "right") == Some(node)
        && code(field(parent, "operator")?, src) == "or"
        && field(parent, "left")?.kind() == "identifier"
    {
        expression = parent;
        parent = parent.parent()?;
        Some(path(field(expression, "left")?, src)?.to_owned())
    } else {
        None
    };
    let wrapper = if parent.kind() == "argument_list"
        && parent.named_child(0) == Some(expression)
        && parent.named_child_count() <= MAX_ARGS
    {
        let outer = parent.parent()?;
        let func = field(outer, "function")?;
        if outer.kind() != "call" || func.kind() != "identifier" {
            return None;
        }
        let info = (
            path(func, src)?.to_owned(),
            start_line(outer),
            parent.named_child_count(),
            outer.start_byte() as u32,
            outer.end_byte() as u32,
        );
        parent = outer.parent()?;
        Some(info)
    } else {
        None
    };
    let mut binding = None;
    let mut unpack = 0;
    match parent.kind() {
        "assignment" => {
            let left = field(parent, "left")?;
            match left.kind() {
                "identifier" => binding = Some(path(left, src)?.to_owned()),
                "pattern_list" | "tuple_pattern" => unpack = left.named_child_count(),
                _ => return None,
            }
        }
        "yield" | "return_statement" => (),
        _ => return None,
    }
    let args = field(node, "arguments")?;
    if args.named_child_count() >= MAX_ARGS || args.byte_range().len() > 4096 {
        return None;
    }
    Some(Consumption {
        local_import: local_import(node, src),
        fallback,
        span: (node.start_byte() as u32, node.end_byte() as u32),
        wrapper,
        binding,
        unpack,
        returned: parent.kind() == "return_statement",
        yielded: parent.kind() == "yield",
    })
}

/// A complete statement on its own line, directly in the function body.
pub(super) fn statement(node: Node, src: &str) -> bool {
    let Some(stmt) = node.parent() else {
        return false;
    };
    if stmt.kind() != "expression_statement"
        || only(stmt) != Some(node)
        || stmt
            .parent()
            .and_then(|p| p.parent())
            .is_none_or(|f| f.kind() != "function_definition")
        || node.start_position().row != node.end_position().row
        || node.byte_range().len() > 1024
    {
        return false;
    }
    let start = node.start_byte() - node.start_position().column;
    src[start..node.start_byte()].trim().is_empty()
        && src
            .as_bytes()
            .get(node.end_byte())
            .is_none_or(|b| matches!(b, b'\n' | b'\r'))
}

/// An explicit import in an enclosing block before this statement can disambiguate
/// consumers even when unrelated functions import a different provider.
fn local_import(node: Node, src: &str) -> Option<(String, u32)> {
    let callee = field(node, "function")?;
    if callee.kind() != "identifier" {
        return None;
    }
    let name = path(callee, src)?;
    let mut stmt = node;
    for _ in 0..8 {
        if stmt.parent()?.kind() == "block" {
            break;
        }
        stmt = stmt.parent()?;
    }
    if stmt.parent()?.kind() != "block" {
        return None;
    }
    for _ in 0..24 {
        if let Some(prev) = stmt.prev_named_sibling() {
            stmt = prev;
        } else {
            // Walk outward only along enclosing suites. A sibling arm's
            // import is never on this path.
            let mut inner = stmt.parent()?;
            for _ in 0..6 {
                if inner.kind() == "function_definition" {
                    return None;
                }
                if inner.parent()?.kind() == "block" {
                    break;
                }
                inner = inner.parent()?;
            }
            if inner.parent()?.kind() != "block" {
                return None;
            }
            stmt = inner;
            continue;
        }
        if stmt.kind() != "import_from_statement" || stmt.byte_range().len() > 512 {
            continue;
        }
        let Some((module, binding)) = code(stmt, src)
            .strip_prefix("from ")
            .and_then(|x| x.split_once(" import "))
        else {
            continue;
        };
        if binding == name
            && !module.is_empty()
            && module.len() < 192
            && module
                .chars()
                .all(|v| v.is_alphanumeric() || v == '_' || v == '.')
        {
            return Some((module.into(), start_line(stmt)));
        }
    }
    None
}
