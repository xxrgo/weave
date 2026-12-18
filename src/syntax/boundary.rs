//! Recover a small, complete return flow. Never use partial expression text.
use super::{Lang, Node, start_line};
use crate::facts::{DefaultRule, ValueFlow};

fn name(n: Node, src: &str) -> Option<String> {
    (n.kind() == "identifier" && n.byte_range().len() <= 72).then(|| src[n.byte_range()].to_owned())
}
fn children(n: Node) -> impl Iterator<Item = Node> {
    let mut cursor = n.walk();
    let v: Vec<_> = n
        .named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .take(4)
        .collect();
    v.into_iter()
}
fn single(n: Node) -> Option<Node> {
    let mut it = children(n);
    let x = it.next()?;
    it.next().is_none().then_some(x)
}
fn call<'t>(n: Node<'t>, src: &str) -> Option<(String, Node<'t>)> {
    if !matches!(n.kind(), "call" | "call_expression") {
        return None;
    }
    let f = name(n.child_by_field_name("function")?, src)?;
    Some((f, single(n.child_by_field_name("arguments")?)?))
}
fn returned<'t>(n: Node<'t>, lang: Lang, arrow: bool) -> Option<Node<'t>> {
    let mut n = match n.kind() {
        "return_statement" | "return_expression" => single(n)?,
        "expression_statement"
            if lang == Lang::Rust && single(n)?.kind() == "return_expression" =>
        {
            single(single(n)?)?
        }
        "expression_statement" => return None,
        _ if lang == Lang::Rust || arrow => n,
        _ => return None,
    };
    if n.kind() == "parenthesized_expression" {
        n = single(n)?
    }
    Some(n)
}

pub(super) fn flow(node: Node, src: &str, lang: Lang) -> Option<ValueFlow> {
    if node
        .parent()
        .is_some_and(|n| n.kind() == "decorated_definition")
        || (0..node.child_count().min(6))
            .filter_map(|i| node.child(i))
            .any(|n| matches!(n.kind(), "async" | "function_modifiers" | "decorator"))
    {
        return None;
    }
    let body = node.child_by_field_name("body")?;
    let block = matches!(body.kind(), "block" | "statement_block");
    let (expr, binding) = if block {
        if body.named_child_count() > 6 {
            return None;
        }
        let mut stmts = children(body);
        let a = stmts.next()?;
        let b = stmts.next();
        if stmts.next().is_some() {
            return None;
        }
        (returned(b.unwrap_or(a), lang, false)?, b.map(|_| a))
    } else if node.kind() == "arrow_function" {
        (returned(body, lang, true)?, None)
    } else {
        return None;
    };

    let parameter = || {
        let param = match node.child_by_field_name("parameters") {
            Some(params) => single(params)?,
            None => node.child_by_field_name("parameter")?,
        };
        let p = match param.kind() {
            "parameter" | "required_parameter" => param.child_by_field_name("pattern")?,
            "typed_parameter" => param.named_child(0)?,
            _ => param,
        };
        name(p, src)
    };
    if binding.is_none() {
        let decision = |n, rule| {
            let input = name(n, src)?;
            (parameter()? == input).then_some(ValueFlow::Default {
                input,
                line: start_line(expr),
                rule,
            })
        };
        if matches!(expr.kind(), "boolean_operator" | "binary_expression")
            && expr.child_count() == 3
        {
            let rule = match expr.child(1)?.kind() {
                "or" | "||" => DefaultRule::Truthy,
                "??" => DefaultRule::Nullish,
                _ => return None,
            };
            let fallback = expr.child(2)?;
            if !matches!(
                fallback.kind(),
                "integer"
                    | "float"
                    | "number"
                    | "string"
                    | "true"
                    | "false"
                    | "none"
                    | "null"
                    | "list"
                    | "array"
                    | "dictionary"
                    | "object"
            ) || fallback.named_child_count() > 4
            {
                return None;
            }
            return decision(expr.child(0)?, rule);
        }
        if lang == Lang::Rust
            && let Some(method) = expr.child_by_field_name("function")
            && method.kind() == "field_expression"
            && matches!(
                &src[method.child_by_field_name("field")?.byte_range()],
                "unwrap_or" | "unwrap_or_default"
            )
        {
            return decision(method.child_by_field_name("value")?, DefaultRule::Unwrap);
        }
    }
    let (adapter, arg) = call(expr, src)?;
    let producer = if let Some(stmt) = binding {
        let assignment = match stmt.kind() {
            "expression_statement" if lang == Lang::Python => single(stmt)?,
            "lexical_declaration" | "variable_declaration" => single(stmt)?,
            "let_declaration" => stmt,
            _ => return None,
        };
        let (left, right) = match assignment.kind() {
            "assignment" => ("left", "right"),
            "variable_declarator" => ("name", "value"),
            "let_declaration" => ("pattern", "value"),
            _ => return None,
        };
        if name(assignment.child_by_field_name(left)?, src)? != name(arg, src)? {
            return None;
        }
        assignment.child_by_field_name(right)?
    } else {
        if arg.kind() == "identifier" && name(arg, src)? == parameter()? {
            return Some(ValueFlow::Forward { target: adapter });
        }
        arg
    };
    let (source, value) = call(producer, src)?;
    if source == adapter || name(value, src)? != parameter()? {
        return None;
    }
    Some(ValueFlow::Compose { source, adapter })
}
