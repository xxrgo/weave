//! Keep a return field tied to its actual value expression. A matching
//! operation elsewhere is a comparison, never a proof of interchangeable data.
use super::{
    Node,
    growth::{code, member, only, peel},
    named_args, start_line,
    work::{callee, field},
};
use crate::facts::FieldSource;

struct Local<'t> {
    name: Node<'t>,
    value: Node<'t>,
}

/// Only a single initializer immediately followed by the product. Do not
/// step over another statement, including a call with an unused result.
fn local(n: Node<'_>) -> Option<Local<'_>> {
    let (name, value) = match n.kind() {
        "let_declaration"
            if field(n, "alternative").is_none()
                && field(n, "type").is_none()
                && n.named_child_count() == 2 =>
        {
            (field(n, "pattern")?, field(n, "value")?)
        }
        "lexical_declaration" if n.child(0)?.kind() == "const" => {
            let item = only(n)?;
            (field(item, "name")?, field(item, "value")?)
        }
        "expression_statement" => {
            let item = only(n)?;
            if item.kind() != "assignment" || field(item, "type").is_some() {
                return None;
            }
            (field(item, "left")?, field(item, "right")?)
        }
        _ => return None,
    };
    (name.kind() == "identifier" && name.byte_range().len() <= 72).then_some(Local { name, value })
}

fn result(node: Node<'_>) -> Option<(Node<'_>, Option<Local<'_>>)> {
    let body = field(node, "body")?;
    if node.child(0).is_some_and(|n| n.kind() == "async") || node.kind().starts_with("generator_") {
        return None;
    }
    let (stmt, binding) = if matches!(body.kind(), "block" | "statement_block") {
        if body.named_child_count() > 8 {
            return None;
        }
        let mut c = body.walk();
        let mut statements = body.named_children(&mut c).filter(|p| !p.is_extra());
        let first = statements.next()?;
        match (statements.next(), statements.next()) {
            (None, None) => (first, None),
            (Some(last), None) => (last, Some(local(first)?)),
            _ => return None,
        }
    } else if node.kind() == "arrow_function" {
        (body, None)
    } else {
        return None;
    };
    let expr = peel(stmt)?;
    let returned = match expr.kind() {
        "return_statement" | "return_expression" => peel(only(expr)?)?,
        _ if node.kind() == "function_item" && stmt.kind() != "expression_statement" => expr,
        _ if node.kind() == "arrow_function" && body.kind() != "statement_block" => expr,
        _ => return None,
    };
    Some((returned, binding))
}

// Cross-file nominal types can collide. Only compare methods on explicitly
// written primitive types or primitive slices, without resolving user types.
fn primitive(node: Node, src: &str) -> Option<String> {
    let arg = only(field(node, "parameters")?)?;
    let ty = field(arg, "type")?;
    if ty.byte_range().len() > 48 {
        return None;
    }
    let value = match ty.kind() {
        "type_annotation" => only(ty)?,
        "reference_type" if ty.named_child_count() == 1 => field(ty, "type")?,
        _ => ty,
    };
    let leaf = if value.kind() == "array_type" && field(value, "length").is_none() {
        only(value)?
    } else {
        value
    };
    (leaf.kind() == "primitive_type"
        || leaf.kind() == "predefined_type"
            && matches!(
                code(leaf, src),
                "string" | "number" | "bigint" | "boolean" | "symbol"
            ))
    .then(|| code(ty, src).split_whitespace().collect())
}

fn value<'a>(
    expr: Node,
    src: &'a str,
    input: &str,
    node: Node,
) -> Option<(&'a str, u32, Option<String>)> {
    let f = callee(expr)?;
    let args = field(expr, "arguments")?;
    if f.kind() == "identifier" {
        let arg = only(args)?;
        return (arg.kind() == "identifier" && code(arg, src) == input)
            .then(|| (code(f, src), start_line(f), None));
    }
    let (obj, key) = member(f)?;
    if obj.kind() != "identifier"
        || code(obj, src) != input
        || args.named_child_count() != 0
        || f.child_by_field_name("optional_chain").is_some()
        || expr.child_by_field_name("optional_chain").is_some()
    {
        return None;
    }
    Some((code(key, src), start_line(key), Some(primitive(node, src)?)))
}

fn key_value(item: Node) -> Option<(Node, Node)> {
    let (key, kind) = match item.kind() {
        "keyword_argument" => ("name", "identifier"),
        "pair" => ("key", "property_identifier"),
        "field_initializer" => ("field", "field_identifier"),
        "shorthand_field_initializer" => {
            let name = only(item)?;
            return (name.kind() == "identifier").then_some((name, name));
        }
        "shorthand_property_identifier" => return Some((item, item)),
        // A spread or computed property can replace an earlier value.
        _ => return None,
    };
    Some((
        field(item, key).filter(|n| n.kind() == kind)?,
        field(item, "value")?,
    ))
}

pub(super) fn observe(
    node: Node,
    src: &str,
    input: &str,
    function: usize,
    out: &mut Vec<FieldSource>,
) {
    let Some((expr, binding)) = result(node) else {
        return;
    };
    let list = match expr.kind() {
        "call" if callee(expr).is_some_and(|f| f.kind() == "identifier") => {
            field(expr, "arguments")
        }
        "object" => Some(expr),
        "struct_expression" => field(expr, "body"),
        _ => None,
    };
    let Some(list) = list.filter(|n| n.named_child_count() <= super::MAX_ARGS) else {
        return;
    };
    let mut seen = Vec::new();
    let mut fields = Vec::new();
    for item in named_args(list) {
        let Some((name, rhs)) = key_value(item) else {
            return;
        };
        let text = code(name, src);
        if text.len() > 48 || seen.contains(&text) {
            return;
        }
        seen.push(text);
        let (origin, local) = if let Some(b) = &binding {
            let variable = code(b.name, src);
            if !matches!(rhs.kind(), "identifier" | "shorthand_property_identifier")
                || code(rhs, src) != variable
                || variable == input
            {
                continue;
            }
            (b.value, Some((variable.to_owned(), start_line(rhs))))
        } else {
            (rhs, None)
        };
        if let Some((operation, line, receiver_type)) = value(origin, src, input, node)
            && operation.len() <= 72
        {
            fields.push(FieldSource {
                function,
                field: text.into(),
                operation: operation.into(),
                line,
                local,
                receiver_type,
            });
        }
    }
    out.extend(fields);
}
