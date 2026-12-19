//! Small, conservative pieces of declaration and module syntax for tracing
//! explicit sources. Unsupported shapes do not become global name matches.
use super::{
    Lang, MAX_ARGS, MAX_NAME_CHARS, Node, Walker,
    growth::{code, only, path},
    start_line,
    work::field,
};
use crate::facts::{Call, Callback, Import, KeywordSlots, Signature};
use std::collections::BTreeSet;

// A directory match cannot establish which file an attributed module
// loads. Comments between the attribute and declaration have no effect.
fn plain_module(mut node: Node) -> bool {
    for _ in 0..super::MAX_TAIL_SCAN {
        let Some(prev) = node.prev_named_sibling() else {
            return true;
        };
        if !super::lang::is_comment(prev.kind()) {
            return prev.kind() != "attribute_item";
        }
        node = prev;
    }
    false
}

/// A write to self or one of its immediate objects. Keep both identities.
/// A special attribute can change dispatch for every method on that object.
pub(super) fn receiver_write<'a>(target: Node, src: &'a str) -> Option<(Option<&'a str>, &'a str)> {
    if target.kind() == "identifier" && code(target, src) == "self" {
        return Some((None, "*"));
    }
    let subscript = target.kind() == "subscript";
    let attr = if subscript {
        field(target, "value")?
    } else {
        target
    };
    let object = field(attr, "object")?;
    let key = path(field(attr, "attribute")?, src)?;
    if subscript && key != "__dict__" {
        return None;
    }
    let key = if subscript {
        super::mutations::literal(field(target, "subscript")?, src).unwrap_or("*")
    } else {
        key
    };
    if code(object, src) == "self" {
        return Some((None, key));
    }
    if code(field(object, "object")?, src) != "self" {
        return None;
    }
    Some((Some(path(field(object, "attribute")?, src)?), key))
}

pub(super) fn class_head(node: Node, src: &str) -> Option<crate::facts::ClassHead> {
    let name = path(field(node, "name")?, src)?;
    // Keep the name even when the base is dynamic, so duplicate declarations
    // can never become a unique inheritance path by omission.
    let base = if node.parent()?.kind() == "module" {
        field(node, "superclasses")
            .and_then(only)
            .and_then(|n| path(n, src))
            .map(str::to_owned)
    } else {
        None
    };
    Some(crate::facts::ClassHead {
        name: name.into(),
        line: start_line(node),
        base,
    })
}

/// Follow one receiver copy. Cross only fresh identifier copies and literal
/// assignments, never calls, branches, stores through an alias or escapes.
pub(super) fn construction(
    node: Node,
    receiver: &str,
    src: &str,
) -> Option<((u32, String), Option<u32>)> {
    let ret = node.parent()?;
    let block = ret.parent()?;
    if ret.kind() != "return_statement"
        || block.kind() != "block"
        || block.parent()?.kind() != "function_definition"
    {
        return None;
    }
    let mut stmt = ret;
    let mut wanted = receiver;
    let mut alias = None;
    let mut skipped = Vec::new();
    for _ in 0..6 {
        stmt = stmt.prev_named_sibling()?;
        if stmt.is_extra() {
            continue;
        }
        let assign = only(stmt)?;
        if stmt.kind() != "expression_statement"
            || assign.kind() != "assignment"
            || field(assign, "type").is_some()
        {
            return None;
        }
        let left = field(assign, "left")?;
        let value = field(assign, "right")?;
        if left.kind() != "identifier" {
            return None;
        }
        let name = path(left, src)?;
        if name != wanted {
            if !matches!(value.kind(), "integer" | "true" | "false" | "none") {
                return None;
            }
            skipped.push(name);
            continue;
        }
        if value.kind() == "identifier" && alias.is_none() {
            wanted = path(value, src)?;
            if wanted == receiver || skipped.contains(&wanted) {
                return None;
            }
            alias = Some(start_line(assign));
            continue;
        }
        let ctor = field(value, "function")?;
        if value.kind() != "call"
            || ctor.kind() != "identifier"
            || field(value, "arguments")?.named_child_count() != 0
        {
            return None;
        }
        return Some(((start_line(assign), path(ctor, src)?.to_owned()), alias));
    }
    None
}

pub(super) fn parameters(node: Node, src: &str) -> Option<Vec<String>> {
    let mut names = vec![];
    if let Some(arg) = field(node, "parameter") {
        return Some(vec![path(arg, src)?.to_owned()]);
    }
    let args = field(node, "parameters")?;
    if args.named_child_count() > 32 || args.byte_range().len() > 4096 {
        return None;
    }
    let mut c = args.walk();
    for arg in args.named_children(&mut c).filter(|a| !a.is_extra()) {
        let name = match arg.kind() {
            "self_parameter" => "self",
            "identifier" => path(arg, src)?,
            "typed_parameter" => path(arg.named_child(0)?, src)?,
            // Resolution still requires the caller to supply every slot.
            "default_parameter" | "typed_default_parameter" => path(field(arg, "name")?, src)?,
            "parameter" | "required_parameter" if field(arg, "value").is_none() => {
                path(field(arg, "pattern")?, src)?
            }
            _ => return None,
        };
        names.push(name.to_owned());
    }
    Some(names)
}

/// Preserve the positional boundary and required slots without making
/// existing positional analyses accept keyword-only arguments.
pub(super) fn keyword_only(node: Node, names: &[String]) -> Option<Box<KeywordSlots>> {
    if node.parent()?.kind() != "module" || node.child(0)?.kind() == "async" {
        return None;
    }
    let params = field(node, "parameters")?;
    if params.named_child_count() > 32 || params.byte_range().len() > 4096 {
        return None;
    }
    let mut cursor = params.walk();
    let (mut required, mut count, mut positional) = (0u32, 0usize, None);
    for p in params.named_children(&mut cursor).filter(|p| !p.is_extra()) {
        match p.kind() {
            "keyword_separator" if positional.is_none() => {
                positional = Some(count);
                continue;
            }
            "identifier" | "typed_parameter" => required |= 1 << count,
            "default_parameter" | "typed_default_parameter" => (),
            _ => return None,
        }
        count += 1;
    }
    let positional = positional?;
    if count != names.len() || count >= 32 {
        return None;
    }
    // Store only small indices, once per declaration. Keep the required
    // mask in the original parameter order, including positional names.
    let mut by_name = (0..count as u8).collect::<Vec<_>>();
    by_name.sort_unstable_by_key(|&i| &names[usize::from(i)]);
    if by_name
        .windows(2)
        .any(|w| names[usize::from(w[0])] == names[usize::from(w[1])])
    {
        return None;
    }
    Some(Box::new(KeywordSlots {
        positional,
        required,
        by_name: by_name.into_boxed_slice(),
    }))
}

pub(super) fn signature(node: Node, lang: Lang, src: &str, member: bool) -> Option<Signature> {
    if lang == Lang::CSharp {
        return super::csharp::signature(node, src);
    }
    let mut parent = node.parent()?;
    let mut parameters = parameters(node, src)?;
    let mut exported = false;
    if member {
        let owner = parent.parent()?;
        let inline_module = lang == Lang::Rust
            && owner.parent()?.kind() == "declaration_list"
            && owner
                .parent()?
                .parent()
                .is_some_and(|n| n.kind() == "mod_item");
        if !matches!(
            owner.kind(),
            "impl_item" | "class_declaration" | "class_definition"
        ) || field(owner, "trait").is_some()
            || !inline_module
                && !matches!(
                    owner.parent()?.kind(),
                    "source_file" | "module" | "program" | "export_statement"
                )
        {
            return None;
        }
        if lang.is_js() {
            if node.child(0)?.kind() == "static" {
                return None;
            }
        } else if parameters.first().map(String::as_str) == Some("self") {
            parameters.remove(0);
        } else {
            return None;
        }
    } else {
        if parent.kind() == "variable_declarator" {
            parent = parent.parent()?.parent()?;
        }
        if parent.kind() == "export_statement" {
            exported = !super::javascript::default_export(parent);
            parent = parent.parent()?;
        }
        match parent.kind() {
            "module" => exported = true,
            "program" => (),
            "source_file" => {
                exported = node
                    .named_child(0)
                    .is_some_and(|n| n.kind() == "visibility_modifier")
            }
            _ => return None,
        }
    }
    let invoked = (!member
        && matches!(node.kind(), "function_definition" | "function_declaration")
        && node.child(0)?.kind() != "async")
        .then(|| {
            let body = field(node, "body")?;
            let invocation =
                if lang == Lang::Python && super::outputs::forwarding(node, src).is_some() {
                    field(only(body.named_child(0)?)?, "right")?
                } else {
                    let ret = only(body)?;
                    if ret.kind() != "return_statement" {
                        return None;
                    }
                    only(ret)?
                };
            if !matches!(invocation.kind(), "call" | "call_expression") {
                return None;
            }
            let name = field(invocation, "function")?;
            if name.kind() != "identifier" {
                return None;
            }
            let mut slots = parameters
                .iter()
                .enumerate()
                .filter(|(_, v)| *v == code(name, src));
            let (slot, _) = slots.next()?;
            slots.next().is_none().then_some(slot)
        })
        .flatten();
    let mut defaults = Vec::new();
    if lang == Lang::Python
        && let Some(params) = field(node, "parameters")
    {
        let mut cursor = params.walk();
        for p in params.named_children(&mut cursor).filter(|p| !p.is_extra()) {
            if matches!(p.kind(), "default_parameter" | "typed_default_parameter") {
                defaults.push(start_line(p))
            } else {
                defaults.clear()
            }
        }
    }
    Some(Signature {
        defaults,
        invoked,
        parameters,
        exported,
        instance: member,
    })
}

impl Walker<'_> {
    fn add_binding(
        &mut self,
        local: &str,
        origin: Option<String>,
        remote: Option<String>,
        require: bool,
    ) {
        if local.is_empty() || local.len() > MAX_NAME_CHARS {
            return;
        }
        if self.imports.len() >= super::MAX_SITES_PER_FN {
            self.incomplete = true;
            return;
        }
        self.imports.push(Import {
            line: 0,
            namespace: None,
            local: local.into(),
            remote,
            origin,
            require,
        });
    }

    /// Extract explicit leaves, keeping the source spelling of each rename.
    pub(super) fn rust_use(&mut self, node: Node) {
        let Some(root) = field(node, "argument") else {
            return;
        };
        let direct = node.parent().is_some_and(|p| p.kind() == "source_file");
        let mut stack = vec![(root, String::new())];
        while let Some((n, base)) = stack.pop() {
            if base.len() > 192 {
                self.incomplete = true;
                return;
            }
            match n.kind() {
                "scoped_use_list" => {
                    if let (Some(prefix), Some(list)) = (field(n, "path"), field(n, "list")) {
                        stack.push((list, format!("{base}{}::", code(prefix, self.src))));
                    }
                }
                "use_list" => {
                    let mut c = n.walk();
                    stack.extend(n.named_children(&mut c).map(|v| (v, base.clone())));
                }
                "use_as_clause" => {
                    if let Some(alias) = field(n, "alias") {
                        let local = code(alias, self.src);
                        let full = field(n, "path").map(|p| format!("{base}{}", code(p, self.src)));
                        if direct
                            && let Some((origin, remote)) =
                                full.as_deref().and_then(|s| s.rsplit_once("::"))
                            && !remote.is_empty()
                            && remote.len() <= MAX_NAME_CHARS
                            && origin
                                .chars()
                                .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
                            && remote.chars().all(|c| c.is_alphanumeric() || c == '_')
                            && !matches!(remote, "self" | "super" | "crate")
                            && local != "_"
                        {
                            self.add_binding(
                                local,
                                Some(origin.into()),
                                Some(remote.into()),
                                false,
                            );
                        } else {
                            self.add_binding(local, None, None, false);
                        }
                    }
                }
                "scoped_identifier" | "identifier" => {
                    let full = format!("{base}{}", code(n, self.src));
                    let Some((origin, local)) = full.rsplit_once("::") else {
                        continue;
                    };
                    let simple = origin
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'));
                    self.add_binding(
                        local,
                        (direct && simple).then(|| origin.into()),
                        None,
                        false,
                    );
                }
                _ => {}
            }
        }
    }

    pub(super) fn module_item(&mut self, node: Node) {
        let parent = node.parent().map(|p| p.kind());
        if self.lang == Lang::Rust
            && node.kind() == "mod_item"
            && parent == Some("source_file")
            && field(node, "body").is_none()
            && plain_module(node)
            && let Some(id) = field(node, "name").and_then(|v| path(v, self.src))
        {
            if self.modules.len() >= super::MAX_SITES_PER_FN {
                self.incomplete = true;
                return;
            }
            self.modules
                .push((id.to_owned(), self.text(node).starts_with("pub mod ")));
        }
        if !self.lang.is_js() {
            return;
        }
        match node.kind() {
            "variable_declarator" => {
                let Some((origin, names)) = require(node, self.src) else {
                    return;
                };
                for name in names {
                    self.add_binding(name, Some(origin.into()), None, true)
                }
            }
            "assignment_expression" => {
                let Some(lhs) = field(node, "left") else {
                    return;
                };
                if !self.text(lhs).starts_with("module.exports") {
                    return;
                }
                // Only one explicit object of shorthand named exports.
                let names = (self.commonjs.is_none()
                    && self.text(lhs) == "module.exports"
                    && parent == Some("expression_statement")
                    && node
                        .parent()
                        .and_then(|p| p.parent())
                        .is_some_and(|p| p.kind() == "program"))
                .then(|| export_names(field(node, "right")?, self.src))
                .flatten();
                self.commonjs = Some(names.unwrap_or_default());
            }
            _ => {}
        }
    }
}

pub(super) fn require<'a>(node: Node, src: &'a str) -> Option<(&'a str, Vec<&'a str>)> {
    let decl = node.parent()?;
    if decl.parent()?.kind() != "program" || decl.child(0)?.kind() != "const" {
        return None;
    }
    let names = field(node, "name")?;
    let call = field(node, "value")?;
    if names.kind() != "object_pattern"
        || names.named_child_count() > 64
        || call.kind() != "call_expression"
        || code(field(call, "function")?, src) != "require"
    {
        return None;
    }
    let arg = only(field(call, "arguments")?)?;
    if arg.kind() != "string" || arg.byte_range().len() > 192 {
        return None;
    }
    let module = code(arg, src).trim_matches(['\'', '"']);
    if !module.starts_with('.')
        || !module
            .chars()
            .all(|c| c.is_alphanumeric() || "./-_".contains(c))
    {
        return None;
    }
    let mut c = names.walk();
    let names = names
        .named_children(&mut c)
        .map(|n| (n.kind() == "shorthand_property_identifier_pattern").then(|| code(n, src)))
        .collect::<Option<Vec<_>>>()?;
    Some((module, names))
}
fn export_names(n: Node, src: &str) -> Option<Vec<String>> {
    if n.kind() != "object" || n.named_child_count() > 128 {
        return None;
    }
    let mut c = n.walk();
    n.named_children(&mut c)
        .map(|v| {
            (v.kind() == "shorthand_property_identifier" && v.byte_range().len() <= MAX_NAME_CHARS)
                .then(|| code(v, src).to_owned())
        })
        .collect()
}

/// A registration callback has no callable declaration. Its own range
/// can be a root. Never assign nested callbacks to that root.
pub(super) fn callback(node: Node, src: &str) -> Option<Callback> {
    let args = node.parent()?;
    if args.kind() != "arguments" {
        return None;
    }
    let registration = args.parent()?;
    if registration.kind() != "call_expression" {
        return None;
    }
    let mut outer = registration.parent()?;
    if outer.kind() == "variable_declarator" {
        outer = outer.parent()?;
    }
    if !matches!(
        outer.kind(),
        "expression_statement" | "lexical_declaration" | "variable_declaration"
    ) || outer.parent()?.kind() != "program"
    {
        return None;
    }
    let mut locals: BTreeSet<_> = parameters(node, src)?.into_iter().collect();
    let mut calls = Vec::new();
    let mut c = field(node, "body")?.walk();
    for _ in 0..4096 {
        let n = c.node();
        match n.kind() {
            "variable_declarator"
            | "assignment_expression"
            | "augmented_assignment_expression"
            | "for_in_statement"
            | "catch_clause"
            | "update_expression" => {
                let lhs = field(n, "name")
                    .or_else(|| field(n, "left"))
                    .or_else(|| field(n, "parameter"))
                    .or_else(|| field(n, "argument"))?;
                if lhs.kind() == "identifier" {
                    locals.insert(path(lhs, src)?.to_owned());
                } else if lhs.kind() != "member_expression" {
                    return None;
                }
            }
            "function_declaration" | "class_declaration" => return None,
            "call_expression" => {
                if let (Some(callee), Some(args)) = (field(n, "function"), field(n, "arguments"))
                    && callee.kind() == "identifier"
                    && args.named_child_count() < MAX_ARGS
                {
                    let mut cur = args.walk();
                    let args = args
                        .named_children(&mut cur)
                        .map(|n| super::compact(code(n, src), super::MAX_ARG_CHARS))
                        .collect();
                    calls.push(Call {
                        name: path(callee, src)?.into(),
                        line: start_line(callee),
                        args,
                        ..Default::default()
                    });
                }
            }
            _ => {}
        }
        if !matches!(
            n.kind(),
            "arrow_function" | "function_expression" | "generator_function" | "method_definition"
        ) && c.goto_first_child()
        {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                calls.retain(|call| !locals.contains(&call.name));
                return (!calls.is_empty() && calls.len() <= 32).then(|| Callback {
                    start: start_line(node),
                    end: super::line(node.end_position()),
                    calls,
                });
            }
        }
    }
    None
}
