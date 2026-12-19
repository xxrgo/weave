//! Recognize precise C++ grammar recoveries and compare guarded definitions.
//! Both views use the original bytes and positions. Neither selects a build.
use super::{MAX_NODES, Node, growth::code, parse_with, start_line};
use crate::facts::CppBranches;

fn identifier(name: &str) -> bool {
    name.len() <= 96
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn convention(text: &str) -> bool {
    matches!(
        text,
        "WINAPI"
            | "CALLBACK"
            | "APIENTRY"
            | "NTAPI"
            | "STDMETHODCALLTYPE"
            | "__stdcall"
            | "__cdecl"
            | "__fastcall"
            | "__vectorcall"
    )
}

// In C++ the C qualifier "restrict" can be a method name. On that
// exact recovery only, reparse with a same-width identifier token. Names,
// offsets, checks and fingerprints are always read from the original source.
pub(super) fn parse(src: &str) -> Option<tree_sitter::Tree> {
    let tree = parse_with(tree_sitter_cpp::LANGUAGE.into(), src)?;
    if !tree.root_node().has_error() || !src.contains("restrict") {
        return Some(tree);
    }
    let mut replacements = vec![];
    let mut c = tree.walk();
    for _ in 0..MAX_NODES {
        let n = c.node();
        if n.kind() == "type_qualifier"
            && code(n, src) == "restrict"
            && n.parent()
                .is_some_and(|p| p.kind() == "function_definition")
            && n.next_named_sibling().is_some_and(|v| {
                v.kind() == "parenthesized_declarator" && v.has_error() && code(v, src) == "()"
            })
        {
            replacements.push(n.start_byte());
        }
        if c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                drop(c);
                if replacements.is_empty() {
                    return Some(tree);
                }
                let mut view = src.to_owned();
                for offset in replacements {
                    view.replace_range(offset..offset + 1, "x")
                }
                return parse_with(tree_sitter_cpp::LANGUAGE.into(), &view);
            }
        }
    }
    drop(c);
    Some(tree)
}

// The grammar can split a declaration statement after an unbraced if.
// Require the entire reconstructed span to parse as a single declaration.
fn statement(src: &str) -> bool {
    if src.len() > 4096 || !src.trim_end().ends_with(';') {
        return false;
    }
    let Some(tree) = parse_with(tree_sitter_cpp::LANGUAGE.into(), src) else {
        return false;
    };
    let root = tree.root_node();
    !root.has_error()
        && root.named_child_count() == 1
        && root.named_child(0).is_some_and(|v| {
            v.kind() == "declaration"
                && v.child_by_field_name("declarator")
                    .is_some_and(|d| matches!(d.kind(), "init_declarator" | "function_declarator"))
        })
}
pub(super) fn split_decl(stmt: Node, src: &str) -> bool {
    let Some(branch) = stmt
        .prev_named_sibling()
        .filter(|n| n.kind() == "if_statement" && n.has_error())
    else {
        return false;
    };
    let Some(start) = branch
        .child_by_field_name("consequence")
        .filter(|v| v.kind() == "expression_statement" && v.has_error())
    else {
        return false;
    };
    stmt.kind() == "expression_statement" && statement(&src[start.start_byte()..stmt.end_byte()])
}

fn pointer_member(text: &str) -> bool {
    let t = text
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    t.split_once("->*")
        .or_else(|| t.split_once(".*"))
        .is_some_and(|(lhs, rhs)| {
            identifier(lhs.trim()) && rhs.split('.').all(|v| identifier(v.trim()))
        })
}

// Only ignore grammar errors with a known shape. Never accept a missing
// parameter, statement or delimiter. A malformed sibling still blocks its scope.
fn known(n: Node, src: &str) -> bool {
    let Some(p) = n.parent() else { return false };
    let raw = code(n, src);
    match p.kind() {
        "compound_literal_expression" => {
            n.is_missing()
                && n.kind() == "type_identifier"
                && p.parent().is_some_and(|x| {
                    x.kind() == "optional_parameter_declaration"
                        && x.child_by_field_name("default_value") == Some(p)
                })
                && p.child_by_field_name("value").is_some_and(|v| {
                    v.kind() == "initializer_list"
                        && !v.has_error()
                        && code(v, src).starts_with('{')
                        && code(v, src).ends_with('}')
                })
        }
        "enum_specifier" if n.is_missing() && n.kind() == "type_identifier" => {
            p.child_by_field_name("name") == Some(n)
                && p.child_by_field_name("base").is_some_and(|v| {
                    !v.has_error()
                        && src[p.start_byte()..v.start_byte()]
                            .split_whitespace()
                            .collect::<String>()
                            == "enum:"
                })
                && p.child_by_field_name("body")
                    .is_some_and(|v| !v.has_error())
        }
        "if_statement" if n.is_error() && raw.trim().split("::").all(identifier) => {
            p.child_by_field_name("consequence").is_some_and(|v| {
                v.kind() == "expression_statement"
                    && v.start_byte() >= n.end_byte()
                    && statement(&src[n.start_byte()..v.end_byte()])
            })
        }
        "expression_statement" if n.is_missing() && n.kind() == ";" => p
            .parent()
            .filter(|v| {
                v.kind() == "if_statement" && v.child_by_field_name("consequence") == Some(p)
            })
            .and_then(|v| v.next_named_sibling())
            .is_some_and(|v| split_decl(v, src)),
        "field_expression" | "parenthesized_expression"
            if n.is_error() && pointer_member(code(p, src)) =>
        {
            true
        }
        "enum_specifier" => {
            n.is_error()
                && raw == ":"
                && code(p, src).starts_with("enum")
                && src[p.start_byte()..n.start_byte()].trim() == "enum"
                && p.child_by_field_name("name")
                    .is_some_and(|v| v.kind() == "qualified_identifier" && !v.has_error())
                && p.child_by_field_name("body")
                    .is_some_and(|v| !v.has_error())
        }
        "field_declaration" if n.is_error() && matches!(raw, ":" | "::") => {
            // A pointer-to-member declaration has a qualified type, then
            // ::*field, optionally initialized with a null pointer.
            let Some((before, tail)) = code(p, src).split_once("::*") else {
                return false;
            };
            let name = tail.trim().trim_end_matches(';').trim_end();
            let name = name
                .strip_suffix("nullptr")
                .and_then(|v| v.trim_end().strip_suffix('='))
                .unwrap_or(name)
                .trim();
            let Some(owner) = before.split_whitespace().next_back() else {
                return false;
            };
            before.split_whitespace().count() >= 2
                && owner.split("::").all(identifier)
                && identifier(name)
                && code(p, src).ends_with(';')
        }
        "field_expression" if n.is_error() && raw == "*" => {
            let Some(before) = src.get(p.start_byte()..n.start_byte()) else {
                return false;
            };
            (before.ends_with("->") || before.ends_with('.'))
                && p.child_by_field_name("field")
                    .is_some_and(|v| identifier(code(v, src)) && v.start_byte() >= n.end_byte())
        }
        "qualified_identifier" if n.is_error() && identifier(raw) => {
            // In dependent braced initializers the grammar can take
            // 'typename' as the scope, making the real scope an extra token.
            p.parent()
                .is_some_and(|parent| parent.kind() == "compound_literal_expression")
                && src[p.start_byte()..n.start_byte()].trim() == "typename"
                && src[n.end_byte()..p.end_byte()]
                    .trim_start()
                    .starts_with("::")
        }
        "assignment_expression" if n.is_error() => {
            // (field = value, true) is a comma expression. Only accept a
            // standalone identifier and a boolean literal in parentheses.
            p.parent()
                .is_some_and(|parent| parent.kind() == "parenthesized_expression")
                && raw
                    .trim()
                    .strip_suffix(',')
                    .is_some_and(|v| identifier(v.trim()))
                && src[p.start_byte()..n.start_byte()]
                    .trim_end()
                    .ends_with('=')
                && matches!(src[n.end_byte()..p.end_byte()].trim(), "true" | "false")
        }
        "function_definition" => {
            n.is_error()
                && convention(raw)
                && p.child_by_field_name("type")
                    .is_some_and(|v| v.end_byte() <= n.start_byte())
                && p.child_by_field_name("declarator")
                    .is_some_and(|v| v.start_byte() >= n.end_byte() && !v.has_error())
        }
        _ => false,
    }
}

pub(super) fn clear(node: Node, src: &str, skip_functions: bool) -> bool {
    if !node.has_error() {
        return true;
    }
    let mut c = node.walk();
    for _ in 0..MAX_NODES {
        let n = c.node();
        if n.is_error() || n.is_missing() {
            if !known(n, src) {
                return false;
            }
        } else if n.has_error()
            && !(skip_functions && n.kind() == "function_definition")
            && c.goto_first_child()
        {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return true;
            }
        }
    }
    false
}

pub(super) fn flag(raw: &str) -> Option<(&str, bool)> {
    let (name, positive) = if let Some(name) = raw.strip_prefix("ifdef ") {
        (name.trim(), true)
    } else if let Some(name) = raw.strip_prefix("ifndef ") {
        (name.trim(), false)
    } else {
        let expr = raw.strip_prefix("if ")?.trim();
        let (expr, positive) = expr
            .strip_prefix('!')
            .map(|e| (e.trim(), false))
            .unwrap_or((expr, true));
        let key = expr.strip_prefix("defined")?.trim();
        (key.strip_prefix('(')?.strip_suffix(')')?.trim(), positive)
    };
    identifier(name).then_some((name, positive))
}

fn view(
    src: &str,
    origin: u32,
    modes: &[Option<bool>],
    expected: &str,
) -> Option<Vec<(u32, String)>> {
    let t = parse_with(tree_sitter_cpp::LANGUAGE.into(), src)?;
    let root = t.root_node();
    if root.has_error() || root.named_child_count() != 1 {
        return None;
    }
    let f = root.named_child(0)?;
    if f.kind() != "function_definition"
        || super::growth::cpp_name(f, src)?.0 != expected
        || f.child_by_field_name("body").is_none()
        || super::pipeline::collect(f, src).is_none()
    {
        return None;
    }
    let mut points = vec![];
    let mut secondary = vec![];
    let mut c = f.walk();
    for _ in 0..65000 {
        let n = c.node();
        let label = match n.kind() {
            "call_expression" => n.child_by_field_name("function"),
            "assignment_expression" => n.child_by_field_name("left"),
            "field_initializer" => n.named_child(0),
            _ => None,
        };
        if let Some(v) = label {
            let text = code(v, src);
            let row = v.start_position().row;
            if v.end_position().row == row
                && row < modes.len()
                && text.len() <= 96
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_:.->".contains(&b))
            {
                let at = (origin + row as u32, text.to_owned());
                if n.kind() == "call_expression" {
                    points.push(at);
                    if let Some(args) = n.child_by_field_name("arguments")
                        && n.start_position().row != n.end_position().row
                    {
                        let mut cur = args.walk();
                        for argument in args.named_children(&mut cur).take(64) {
                            let r = argument.start_position().row;
                            if modes.get(r).is_some_and(Option::is_some)
                                && r != row
                                && argument.kind() != "comment"
                            {
                                secondary.push((origin + r as u32, format!("argument of {text}")));
                                break;
                            }
                        }
                    }
                } else {
                    secondary.push(at);
                }
                if points.len() + secondary.len() > 1024 {
                    return None;
                }
            }
        }
        if !matches!(
            n.kind(),
            "lambda_expression" | "class_specifier" | "struct_specifier"
        ) && c.goto_first_child()
        {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                points.extend(secondary);
                return Some(points);
            }
        }
    }
    None
}

// Project both choices for up to two named flags. A different build
// configuration is never silently used as the selected program.
pub(super) fn branches(node: Node, text: &str, name: &str) -> Option<Box<CppBranches>> {
    if !node.has_error() || node.byte_range().len() > 256 * 1024 {
        return None;
    }
    let src = code(node, text);
    if !src.contains("#if")
        || src
            .lines()
            .any(|s| s.rfind("/*").is_some_and(|a| !s[a + 2..].contains("*/")))
        || src.contains("\\\n")
        || src.contains("\\\r\n")
        || src.match_indices("R\"").any(|(pos, _)| {
            src[pos + 2..]
                .chars()
                .take(17)
                .take_while(|ch| !ch.is_whitespace() && *ch != '\"')
                .any(|ch| ch == '(')
        })
    {
        return None;
    }
    let origin = start_line(node);
    let mut keys = Vec::<(u32, &str)>::new();
    let mut stack = Vec::<(u8, bool)>::new();
    let mut mask = 0b1111u8;
    let mut rows = vec![];
    for (i, raw) in src.split_inclusive('\n').enumerate() {
        let directive = raw
            .trim()
            .strip_prefix('#')
            .map(|v| v.split_once("//").map_or(v, |x| x.0).trim());
        match directive {
            Some("endif") => mask = stack.pop()?.0,
            Some("else") => {
                let (prior, seen) = stack.last_mut()?;
                if *seen {
                    return None;
                }
                *seen = true;
                mask = *prior & !mask;
            }
            Some(d) => {
                let (key, positive) = flag(d)?;
                if stack.len() >= 8 {
                    return None;
                }
                let slot = if let Some(index) = keys.iter().position(|v| v.1 == key) {
                    index
                } else {
                    if keys.len() >= 2 {
                        return None;
                    }
                    keys.push((origin + i as u32, key));
                    keys.len() - 1
                };
                let choices = if slot == 0 { 0b1010u8 } else { 0b1100u8 };
                stack.push((mask, false));
                mask &= if positive { choices } else { !choices };
            }
            None => {}
        }
        rows.push((raw, if directive.is_some() { 0 } else { mask }));
    }
    if !stack.is_empty() || keys.is_empty() {
        return None;
    }
    let mut views = vec![];
    let modes = rows
        .iter()
        .map(|(_, m)| if *m == 15 { None } else { Some(true) })
        .collect::<Vec<_>>();
    for bits in 0..(1 << keys.len()) {
        let mut input = String::with_capacity(src.len());
        for &(raw, mask) in &rows {
            if mask & (1 << bits) != 0 {
                input.push_str(raw)
            } else {
                input.extend(raw.bytes().map(|c| if c == b'\n' { '\n' } else { ' ' }))
            }
        }
        views.push(view(&input, origin, &modes, name)?);
    }
    let (line, flag) = keys[0];
    let best = |enabled: bool| {
        views
            .iter()
            .enumerate()
            .filter(|(b, _)| (*b & 1 != 0) == enabled)
            .flat_map(|(_, sites)| sites.iter())
            .filter(|(l, _)| {
                let m = rows[(*l - origin) as usize].1;
                m != 0 && m & (if enabled { 0b0101 } else { 0b1010 }) == 0
            })
            .min_by_key(|(_, v)| (!v.contains("->"), !v.contains('.'), !v.contains("::")))
            .cloned()
    };
    let defined = best(true);
    let absent = best(false);
    let second = keys.get(1).map(|(l, v)| (*l, (*v).to_owned()));
    let later = defined
        .iter()
        .chain(&absent)
        .map(|v| v.0)
        .max()
        .unwrap_or(line);
    let shared = views[0]
        .iter()
        .find(|(l, _)| *l > later && rows[(*l - origin) as usize].1 == 15)
        .filter(|v| views.iter().skip(1).all(|sites| sites.contains(v)))
        .cloned();
    if defined.is_none() && absent.is_none() {
        return None;
    }
    Some(Box::new(CppBranches {
        flag: flag.into(),
        second,
        line,
        defined,
        absent,
        shared,
    }))
}

// Definitions for navigation never supply production call edges or work counts.
pub(super) fn declarations(path: &str, src: &str) -> Vec<crate::facts::NamedItem> {
    if src.len() > super::MAX_SOURCE_BYTES {
        return vec![];
    }
    let test = super::lang::is_test_path(path);
    let Some(t) = parse(src) else {
        return vec![];
    };
    let root = t.root_node();
    if !clear(root, src, true) {
        return vec![];
    }
    let mut c = root.walk();
    let mut out = vec![];
    for _ in 0..MAX_NODES {
        let n = c.node();
        if let Some(item) = declaration(n, src, test) {
            if out.len() == super::MAX_FUNCTIONS {
                return vec![];
            }
            out.push(item);
        }
        if !matches!(
            n.kind(),
            "function_definition" | "lambda_expression" | "preproc_def" | "preproc_function_def"
        ) && c.goto_first_child()
        {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return out;
            }
        }
    }
    vec![]
}

fn declaration(n: Node, src: &str, test: bool) -> Option<crate::facts::NamedItem> {
    let (kind, name) = match n.kind() {
        "function_definition"
            if test && clear(n, src, false) && n.child_by_field_name("body").is_some() =>
        {
            ("test_definition", super::growth::cpp_name(n, src)?.0)
        }
        "struct_specifier" | "class_specifier" | "enum_specifier"
            if n.child_by_field_name("body").is_some() && !n.has_error() =>
        {
            let id = code(n.child_by_field_name("name")?, src);
            if !identifier(id) {
                return None;
            }
            ("type_declaration", id.to_owned())
        }
        "declaration" | "field_declaration"
            if n.child_by_field_name("declarator")
                .is_some_and(|d| d.kind() == "function_declarator")
                && clear(n, src, false) =>
        {
            ("function_declaration", super::growth::cpp_name(n, src)?.0)
        }
        _ => return None,
    };
    let mut parts = vec![name];
    if kind != "type_declaration"
        && let Some(d) = n.child_by_field_name("declarator")
        && let Some(qualifier) = d
            .child_by_field_name("declarator")
            .filter(|x| x.kind() == "qualified_identifier")
    {
        let scope = code(qualifier.child_by_field_name("scope")?, src);
        if !identifier(scope) {
            return None;
        }
        parts.push(scope.to_owned());
    }
    let mut parent = n.parent();
    for _ in 0..32 {
        let Some(scope) = parent else { break };
        if matches!(
            scope.kind(),
            "namespace_definition" | "class_specifier" | "struct_specifier"
        ) {
            if let Some(node) = scope.child_by_field_name("name") {
                let text = code(node, src);
                if !text.split("::").all(identifier) {
                    return None;
                }
                parts.push(text.to_owned());
            }
        } else if matches!(scope.kind(), "function_definition" | "lambda_expression") {
            return None;
        }
        parent = scope.parent();
    }
    if parent.is_some() {
        return None;
    }
    parts.reverse();
    let name = parts.join("::");
    if name.len() > super::MAX_NAME_CHARS {
        return None;
    }
    Some(crate::facts::NamedItem {
        name,
        kind: kind.into(),
        start: start_line(n),
        end: super::line(n.end_position()),
    })
}
