//! Map C# syntax into the same observations consumed by the other packs.
//! No project evaluation, type inference or overload selection.
use super::{
    Ctx, MAX_ARGS, MAX_FUNCTIONS, MAX_NAME_CHARS, Node, Role, Walker,
    growth::{code, only, path},
    line, start_line,
    work::field,
};
use crate::facts::{NamedItem, Signature};

pub(super) fn role(kind: &str) -> Role {
    match kind {
        "method_declaration" => Role::Function,
        "invocation_expression" => Role::Call,
        "if_statement" | "conditional_expression" => Role::Guard(&["consequence", "alternative"]),
        "switch_statement" => Role::Guard(&["body"]),
        "for_statement" | "foreach_statement" | "while_statement" | "do_statement" => Role::Loop,
        "return_statement" => Role::Return,
        "throw_statement" | "throw_expression" => Role::Throw,
        "string_literal" | "raw_string_literal" => Role::Literal,
        _ => Role::Other,
    }
}

fn parts(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i as u32))
        .filter(|c| !c.is_extra())
}

fn simple(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && name.chars().all(|c| c == '_' || c.is_alphanumeric())
}

pub(super) fn owner(node: Node, src: &str) -> Option<String> {
    let parent = node.parent()?.parent()?;
    if !matches!(
        parent.kind(),
        "class_declaration" | "struct_declaration" | "record_declaration"
    ) {
        return None;
    }
    type_name(parent, src)
}

fn type_name(parent: Node, src: &str) -> Option<String> {
    let name = code(field(parent, "name")?, src);
    if !simple(name) {
        return None;
    }
    let mut path = vec![name];
    let mut outer = parent.parent()?;
    for _ in 0..8 {
        if outer.kind() == "declaration_list" {
            outer = outer.parent()?;
        }
        if outer.kind() == "compilation_unit" {
            path.reverse();
            let name = path.join("::").replace('.', "::");
            return (name.len() <= MAX_NAME_CHARS && name.split("::").all(simple)).then_some(name);
        }
        if !matches!(
            outer.kind(),
            "namespace_declaration" | "file_scoped_namespace_declaration"
        ) {
            return None;
        }
        let segment = code(field(outer, "name")?, src);
        if segment.len() > MAX_NAME_CHARS {
            return None;
        }
        path.push(segment);
        outer = outer.parent()?;
    }
    None
}

pub(super) fn signature(node: Node, src: &str) -> Option<Signature> {
    owner(node, src)?;
    let class = node.parent()?.parent()?;
    if field(node, "type_parameters").is_some()
        || parts(class)
            .take_while(|n| n.kind() != "declaration_list")
            .any(|n| {
                n.kind() == "type_parameter_list"
                    || n.kind() == "modifier" && code(n, src) == "partial"
            })
    {
        return None;
    }
    let mut instance = true;
    let mut exported = false;
    for child in parts(node) {
        if child.kind() == "explicit_interface_specifier" {
            return None;
        }
        if child.kind() == "modifier" {
            match code(child, src) {
                "static" => instance = false,
                "public" | "internal" => exported = true,
                "virtual" | "override" | "partial" | "abstract" | "protected" | "extern" => {
                    return None;
                }
                _ => (),
            }
        }
    }
    let params = field(node, "parameters")?;
    if params.byte_range().len() > 2048 || params.named_child_count() >= MAX_ARGS {
        return None;
    }
    let mut parameters = Vec::new();
    for p in parts(params) {
        if p.kind() != "parameter"
            || parts(p).any(|n| n.kind() == "modifier")
            || code(p, src).contains('=')
        {
            return None;
        }
        let name = code(field(p, "name")?, src);
        if !simple(name) {
            return None;
        }
        parameters.push(name.into());
    }
    Some(Signature {
        parameters,
        instance,
        exported,
        invoked: None,
        defaults: vec![],
    })
}

pub(super) fn positional(n: Node) -> bool {
    n.kind() == "argument" && n.child_count() == 1 && field(n, "name").is_none()
}

pub(super) fn test(node: Node, src: &str) -> bool {
    parts(node)
        .filter(|n| n.kind() == "attribute_list")
        .flat_map(parts)
        .filter_map(|n| field(n, "name"))
        .any(|n| {
            let name = code(n, src).rsplit('.').next().unwrap_or("");
            matches!(
                name.strip_suffix("Attribute").unwrap_or(name),
                "Fact"
                    | "Theory"
                    | "Test"
                    | "TestCase"
                    | "TestMethod"
                    | "DataTestMethod"
                    | "UnityTest"
            )
        })
}

/// Normalize C#'s bracketed argument without treating a range or a named
/// argument as a positional element index.
pub(super) fn index(n: Node) -> Option<(Node, Node)> {
    let key = only(field(n, "subscript")?)?;
    positional(key).then_some(())?;
    Some((field(n, "expression")?, only(key)?))
}

pub(super) fn ordered<'a>(call: Node, src: &'a str) -> Option<&'a str> {
    let function = field(call, "function")?;
    let args = field(call, "arguments")?;
    if code(field(function, "name")?, src) != "Sort" {
        return None;
    }
    let receiver = field(function, "expression")?;
    if matches!(code(receiver, src), "Array" | "System.Array") {
        let arg = only(args)?;
        positional(arg).then_some(())?;
        path(only(arg)?, src)
    } else if args.named_child_count() == 0 {
        path(receiver, src)
    } else {
        None
    }
}

pub(super) fn assertion_input<'t>(name: &str, args: &[Node<'t>]) -> Option<Node<'t>> {
    let slot = usize::from(matches!(
        name,
        "Equal"
            | "NotEqual"
            | "AreEqual"
            | "AreNotEqual"
            | "Same"
            | "NotSame"
            | "AreSame"
            | "AreNotSame"
    ));
    args.get(slot).copied().filter(|n| positional(*n))
}

impl Walker<'_> {
    /// Keep declarations separate from executable bodies. A conditional
    /// compilation branch cannot establish which implementation is in use.
    pub(super) fn csharp_skip(&mut self, node: Node, ctx: &Ctx) -> bool {
        match node.kind() {
            "lambda_expression" | "anonymous_method_expression" | "attribute_list" => return true,
            "preproc_if" | "preproc_elif" | "preproc_else" => {
                self.incomplete = true;
                return true;
            }
            "local_function_statement"
            | "using_directive"
            | "property_declaration"
            | "declaration_pattern"
            | "catch_declaration"
            | "foreach_statement" => {
                let field = if node.kind() == "foreach_statement" {
                    "left"
                } else {
                    "name"
                };
                if let Some(name) = node.child_by_field_name(field) {
                    self.write_target(node, name, ctx);
                }
                return matches!(node.kind(), "local_function_statement" | "using_directive");
            }
            _ => (),
        }
        let kind = match node.kind() {
            "class_declaration" => "class",
            "struct_declaration" => "struct",
            "record_declaration" => "record",
            "interface_declaration" => "interface",
            "enum_declaration" => "enum",
            _ => return false,
        };
        if let Some(name) = type_name(node, self.src) {
            if self.items.len() >= MAX_FUNCTIONS {
                self.incomplete = true;
                return true;
            }
            self.items.push(NamedItem {
                name,
                kind: kind.to_owned(),
                start: start_line(node),
                end: line(node.end_position()),
            });
        }
        false
    }
}
