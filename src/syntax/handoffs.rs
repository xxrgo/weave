//! Bounded C++ observations. An event handler and a later frame can have
//! different call stacks even though they both consult the same getter.
use super::{
    Node,
    growth::{code, only, path},
    start_line,
    work::field,
};
use crate::facts::{Dispatch, MemberField, MemberFile, MemberFlow};
use std::collections::{BTreeMap, BTreeSet};

fn qualified(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 144
        && name
            .split("::")
            .all(|part| !part.is_empty() && part.chars().all(|c| c == '_' || c.is_alphanumeric()))
}
fn namespace(mut node: Node, src: &str) -> Option<String> {
    let mut names = Vec::new();
    for _ in 0..12 {
        node = node.parent()?;
        match node.kind() {
            "translation_unit" => {
                names.reverse();
                return Some(names.join("::"));
            }
            "namespace_definition" => {
                let name = code(field(node, "name")?, src);
                if !qualified(name) {
                    return None;
                }
                names.push(name);
            }
            "declaration_list" | "preproc_ifdef" => (),
            _ => return None,
        }
    }
    None
}
fn ident<'a>(node: Node, src: &'a str) -> Option<&'a str> {
    let s = code(node, src);
    (s.len() <= 72 && !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then_some(s)
}
fn owner(node: Node, src: &str) -> Option<String> {
    let name = ident(field(node, "name")?, src)?;
    let ns = namespace(node, src)?;
    Some(if ns.is_empty() {
        name.into()
    } else {
        format!("{ns}::{name}")
    })
}
fn leaf(mut node: Node) -> Option<Node> {
    for _ in 0..5 {
        if matches!(node.kind(), "identifier" | "field_identifier") {
            return Some(node);
        }
        if !matches!(
            node.kind(),
            "pointer_declarator" | "reference_declarator" | "init_declarator"
        ) {
            return None;
        }
        node = field(node, "declarator").or_else(|| only(node))?;
    }
    None
}
fn member(n: Node, src: &str) -> Option<MemberField> {
    let parent = n.parent()?.parent()?;
    if !matches!(parent.kind(), "class_specifier" | "struct_specifier") || n.has_error() {
        return None;
    }
    let class = owner(parent, src)?;
    let field_name = ident(leaf(field(n, "declarator")?)?, src)?;
    let raw = code(field(n, "type")?, src);
    let ty = raw
        .strip_prefix("std::unique_ptr<")
        .or_else(|| raw.strip_prefix("std::shared_ptr<"))
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(raw)
        .trim();
    if !qualified(ty) {
        return None;
    }
    Some(MemberField {
        class,
        field: field_name.into(),
        ty: ty.into(),
        line: start_line(n),
    })
}
pub(super) fn surface(root: Node, src: &str) -> Option<MemberFile> {
    let mut out = MemberFile::default();
    let mut cursor = root.walk();
    for _ in 0..super::MAX_NODES {
        let n = cursor.node();
        let mut descend = false;
        match n.kind() {
            "translation_unit"
            | "declaration_list"
            | "namespace_definition"
            | "field_declaration_list"
            | "preproc_ifdef" => descend = true,
            "preproc_include" if n.parent() == Some(root) && !n.has_error() => {
                if let Some(path) = field(n, "path")
                    .filter(|p| p.kind() == "string_literal" && p.byte_range().len() <= 180)
                {
                    let text = code(path, src).strip_prefix('"')?.strip_suffix('"')?;
                    if text
                        .chars()
                        .all(|c| c.is_alphanumeric() || "./_-".contains(c))
                    {
                        out.includes.push(text.into())
                    }
                }
            }
            "class_specifier" | "struct_specifier" if field(n, "body").is_some() => {
                if let Some(name) = owner(n, src) {
                    out.classes.push((name, start_line(n)));
                    descend = true
                }
            }
            "field_declaration" => {
                if let Some(f) = member(n, src) {
                    out.fields.push(f)
                }
            }
            _ => (),
        }
        if out.classes.len() > 128 || out.fields.len() > 2048 || out.includes.len() > 96 {
            return None;
        }
        if descend && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return (!out.includes.is_empty() || !out.classes.is_empty()).then_some(out);
            }
        }
    }
    None
}
fn getter<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    if n.kind() != "call_expression" || field(n, "arguments")?.named_child_count() != 0 {
        return None;
    }
    let f = field(n, "function")?;
    if f.kind() != "identifier" {
        return None;
    }
    path(f, src)
}
fn inputs<'a>(n: Node, src: &'a str) -> Vec<(&'a str, u32, bool)> {
    let mut found = Vec::new();
    let mut stack = vec![n];
    for _ in 0..10 {
        let Some(x) = stack.pop() else { return found };
        if let Some(name) = getter(x, src) {
            found.push((name, start_line(x), x != n))
        } else if x.kind() == "conditional_expression" {
            stack.extend(field(x, "consequence"));
            stack.extend(field(x, "alternative"))
        }
    }
    vec![]
}
fn send<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str, &'a str, usize)> {
    let callee = field(n, "function")?;
    if callee.kind() != "field_expression" {
        return None;
    }
    let recv = field(callee, "argument")?;
    if recv.kind() != "identifier" {
        return None;
    }
    let op = field(callee, "field")?;
    if op.kind() != "field_identifier" {
        return None;
    }
    let args = field(n, "arguments")?;
    let mut arg = args.named_child(0)?;
    if arg.kind() == "pointer_expression" && arg.child(0)?.kind() == "*" {
        arg = field(arg, "argument")?
    }
    if arg.kind() != "identifier" || args.named_child_count() > 8 {
        return None;
    }
    Some((
        path(recv, src)?,
        ident(op, src)?,
        path(arg, src)?,
        args.named_child_count(),
    ))
}
fn input_type(n: Node, ns: &str, src: &str) -> Option<String> {
    let t = field(n, "type")?;
    if !matches!(t.kind(), "type_identifier" | "qualified_identifier") {
        return None;
    }
    let name = code(t, src);
    if !qualified(name) {
        return None;
    }
    Some(if name.contains("::") || ns.is_empty() {
        name.into()
    } else {
        format!("{ns}::{name}")
    })
}

pub(super) fn flow(n: Node, src: &str) -> Option<MemberFlow> {
    if n.has_error() {
        return None;
    }
    let mut decl = field(n, "declarator")?;
    for _ in 0..5 {
        if decl.kind() == "function_declarator" {
            break;
        }
        decl = field(decl, "declarator")?;
    }
    let name = field(decl, "declarator")?;
    if name.kind() != "qualified_identifier" {
        return None;
    }
    let params = field(decl, "parameters")?;
    if params.named_child_count() > 32 {
        return None;
    }
    let body = field(n, "body")?;
    let mut result = MemberFlow {
        namespace: namespace(n, src)?,
        arity: params.named_child_count(),
        ..Default::default()
    };
    result.first_input = params
        .named_child(0)
        .filter(|p| {
            p.kind() == "parameter_declaration"
                && field(*p, "declarator").is_none_or(|d| d.kind() != "pointer_declarator")
        })
        .and_then(|p| input_type(p, &result.namespace, src));
    let mut local = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    let mut sources = BTreeMap::new();
    let mut pc = params.walk();
    for p in params.named_children(&mut pc) {
        if let Some(id) = field(p, "declarator")
            .and_then(leaf)
            .and_then(|n| path(n, src))
        {
            local.insert(id);
        }
    }
    let mut c = body.walk();
    for _ in 0..65000 {
        let x = c.node();
        let mut descend = true;
        match x.kind() {
            "lambda_expression"
            | "class_specifier"
            | "struct_specifier"
            | "function_definition"
            | "preproc_def"
            | "preproc_function_def"
            | "unevaluated_operand"
            | "sizeof_expression"
            | "decltype"
            | "noexcept_expression" => descend = false,
            "return_statement" if result.arity == 0 => {
                if let Some(value) = only(x)
                    && let Some(g) = getter(value, src)
                {
                    result.returns.push((g.into(), start_line(value)))
                }
            }
            "declaration" => {
                if let Some(init) = field(x, "declarator")
                    && let Some(var) = leaf(init).and_then(|v| path(v, src))
                {
                    if !local.insert(var) {
                        invalid.insert(var);
                        sources.remove(var);
                    }
                    if x.parent() == Some(body)
                        && init.kind() == "init_declarator"
                        && !invalid.contains(var)
                        && let Some(value) = field(init, "value")
                    {
                        let list = inputs(value, src);
                        if !list.is_empty() {
                            let ty = input_type(x, &result.namespace, src);
                            let ptr = field(init, "declarator")
                                .is_some_and(|d| d.kind() == "pointer_declarator");
                            sources.insert(var, (list, ty, ptr));
                        }
                    }
                }
            }
            "assignment_expression" | "update_expression" => {
                if let Some(var) = field(x, "left")
                    .or_else(|| field(x, "argument"))
                    .and_then(|v| path(v, src))
                {
                    sources.remove(var);
                    invalid.insert(var);
                }
            }
            "call_expression" => {
                if let Some((receiver, method, arg, arity)) = send(x, src)
                    && !local.contains(receiver)
                    && !invalid.contains(receiver)
                    && let Some((list, ty, ptr)) = sources.get(arg)
                {
                    let deref =
                        field(x, "arguments")?.named_child(0)?.kind() == "pointer_expression";
                    let input = if *ptr == deref { ty.clone() } else { None };
                    for &(source, read, conditional) in list {
                        if !local.contains(source) {
                            result.dispatches.push(Dispatch {
                                input: input.clone(),
                                source: source.into(),
                                read,
                                receiver: receiver.into(),
                                method: method.into(),
                                send: start_line(x),
                                arity,
                                conditional,
                            })
                        }
                    }
                }
            }
            _ => (),
        }
        if result.dispatches.len() > 64 || result.returns.len() > 16 || local.len() > 512 {
            return None;
        }
        if descend && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                result
                    .returns
                    .retain(|(name, _)| !local.contains(name.as_str()));
                return Some(result);
            }
        }
    }
    None
}
