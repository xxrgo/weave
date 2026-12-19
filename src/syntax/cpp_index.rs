//! C++ source locations, separate from runtime dispatch and general language edges.
//! Keep both the receiver and the test context. A spelling alone is not a target.
use super::{
    MAX_FUNCTIONS, MAX_NODES, MAX_SOURCE_BYTES, Node, growth::code, lang, line, native, start_line,
};
use crate::facts::{CppCall, CppCheck, CppDecl, CppDef, CppFile, Function};

pub(super) fn bare(path: &str, src: &str) -> Option<Box<CppFile>> {
    if src.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let t = native::parse(src)?;
    Some(Box::new(extract(
        t.root_node(),
        src,
        lang::is_test_path(path),
    )))
}

pub(super) fn finish(mut file: Option<Box<CppFile>>, focused: &[Function]) -> Option<Box<CppFile>> {
    let unit = file.as_mut()?;
    for f in focused.iter().filter(|f| f.cpp_branches.is_some()) {
        if let Some(fun) = unit.functions.iter_mut().find(|d| {
            d.decl.start == f.start
                && d.decl.end == f.end
                && d.decl.name.rsplit("::").next() == Some(&f.name)
        }) {
            fun.variants = true;
        }
    }
    file
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn valid(s: &str) -> bool {
    s.len() <= 196 && s.trim_start_matches("::").split("::").all(ident)
}
fn at(n: Node) -> u32 {
    n.start_position().column as u32 + 1
}
fn named(n: Node, src: &str) -> Option<String> {
    if n.byte_range().len() > 240 {
        return None;
    }
    let text = code(n, src);
    if valid(text) {
        return Some(text.into());
    }
    None
}

// Header guards are not platform selection. Every other conditional
// declaration or call remains withheld from ordinary navigation.
fn conditional(n: Node, src: &str) -> bool {
    if !matches!(
        n.kind(),
        "preproc_if" | "preproc_ifdef" | "preproc_else" | "preproc_elif"
    ) {
        return false;
    }
    if n.kind() != "preproc_ifdef" || n.parent().is_none_or(|p| p.kind() != "translation_unit") {
        return true;
    }
    let Some(guard) = n.child_by_field_name("name") else {
        return true;
    };
    let Some(def) = guard.next_named_sibling() else {
        return true;
    };
    !(code(n, src).starts_with("#ifndef")
        && def.kind() == "preproc_def"
        && def
            .child_by_field_name("name")
            .is_some_and(|id| code(id, src) == code(guard, src))
        && n.child_by_field_name("alternative").is_none())
}
fn context(n: Node, src: &str) -> Option<(String, bool, bool)> {
    let (mut parts, mut local, mut guard) = (vec![], false, false);
    let mut parent = n.parent();
    for _ in 0..48 {
        let Some(p) = parent else {
            parts.reverse();
            return Some((parts.join("::"), local, guard));
        };
        match p.kind() {
            "namespace_definition" | "class_specifier" | "struct_specifier" | "union_specifier" => {
                if let Some(id) = p.child_by_field_name("name") {
                    parts.push(named(id, src)?)
                } else {
                    local = true
                }
            }
            "function_definition" | "lambda_expression" | "ERROR" => return None,
            _ => guard |= conditional(p, src),
        }
        parent = p.parent();
    }
    None
}

// Match declarations by source types, excluding argument names and defaults.
// Unknown declarators make a signature unsuitable for cross-file navigation.
fn signature(f: Node, decl: Node, params: Node, src: &str) -> Option<String> {
    let mut parts = vec![];
    let text = |s: &str| s.split_whitespace().collect::<String>();
    if let Some(t) = f.child_by_field_name("type") {
        let mut return_type = text(code(t, src));
        if let Some(wrapper) = f.child_by_field_name("declarator") {
            let before = src.get(wrapper.start_byte()..decl.start_byte())?;
            if before
                .chars()
                .all(|s| s.is_whitespace() || s == '&' || s == '*')
            {
                return_type.push_str(&text(before));
            }
        }
        parts.push(return_type)
    }
    let mut cur = params.walk();
    for p in params
        .named_children(&mut cur)
        .filter(|p| p.kind() != "comment")
    {
        let mut end = p
            .child_by_field_name("default_value")
            .map_or(p.end_byte(), |v| v.start_byte());
        if let Some(mut d) = p.child_by_field_name("declarator") {
            for _ in 0..6 {
                if matches!(d.kind(), "identifier" | "field_identifier") {
                    end = d.start_byte();
                    break;
                }
                if !matches!(
                    d.kind(),
                    "reference_declarator"
                        | "pointer_declarator"
                        | "abstract_reference_declarator"
                        | "abstract_pointer_declarator"
                ) {
                    return None;
                }
                let Some(v) = d
                    .child_by_field_name("declarator")
                    .or_else(|| d.named_child(0))
                else {
                    break;
                };
                d = v
            }
        }
        parts.push(
            text(&src[p.start_byte()..end])
                .trim_end_matches('=')
                .to_owned(),
        );
    }
    if let Some(tail) = src.get(params.end_byte()..decl.end_byte()) {
        parts.push(
            tail.split_whitespace()
                .filter(|p| matches!(*p, "const" | "&" | "&&" | "volatile"))
                .collect::<String>(),
        );
    }
    let result = parts.join("|");
    (result.len() <= 1024).then_some(result)
}

fn region(n: Node, src: &str) -> Option<(u32, String)> {
    let mut outer = n.parent();
    let mut result = None;
    for _ in 0..48 {
        let Some(p) = outer else { return result };
        if conditional(p, src) {
            if result.is_some() || !matches!(p.kind(), "preproc_if" | "preproc_ifdef") {
                return None;
            }
            let directive = code(p, src)
                .lines()
                .next()?
                .strip_prefix('#')?
                .split("//")
                .next()?
                .trim();
            let (name, positive) = native::flag(directive)?;
            result = Some((
                start_line(p),
                format!("{}defined({name})", if positive { "" } else { "!" }),
            ));
        }
        outer = p.parent();
    }
    None
}

fn decl(n: Node, src: &str) -> Option<CppDecl> {
    let mut d = n.child_by_field_name("declarator")?;
    for _ in 0..8 {
        if d.kind() == "function_declarator" {
            break;
        }
        d = d.child_by_field_name("declarator").or_else(|| {
            (d.kind() == "reference_declarator")
                .then(|| d.named_child(0))
                .flatten()
        })?;
    }
    if d.kind() != "function_declarator" || !native::clear(d, src, false) {
        return None;
    }
    let dn = d.child_by_field_name("declarator")?;
    if !matches!(
        dn.kind(),
        "qualified_identifier" | "identifier" | "field_identifier"
    ) {
        return None;
    }
    let suffix = named(dn, src)?;
    let (scope, mut local, guarded) = context(n, src)?;
    let name = if scope.is_empty() || suffix.starts_with("::") {
        suffix.trim_start_matches("::").into()
    } else {
        format!("{scope}::{suffix}")
    };
    if !valid(&name) {
        return None;
    }
    let mut cur = n.walk();
    local |= n
        .named_children(&mut cur)
        .take(16)
        .any(|x| x.kind() == "storage_class_specifier" && code(x, src) == "static")
        && n.parent()
            .is_none_or(|p| p.kind() != "field_declaration_list");
    let params = d.child_by_field_name("parameters")?;
    if params.named_child_count() > 96 {
        return None;
    }
    let (mut min, mut max) = (0, 0);
    let mut c = params.walk();
    for a in params.named_children(&mut c) {
        match a.kind() {
            "optional_parameter_declaration" => max += 1,
            "parameter_declaration" if code(a, src) != "void" => {
                min += 1;
                max += 1
            }
            "parameter_declaration" | "comment" => {}
            _ => return None,
        }
    }
    if code(params, src).contains("...") {
        return None;
    }
    Some(CppDecl {
        name,
        signature: signature(n, d, params, src).unwrap_or_default(),
        region: guarded.then(|| region(n, src)).flatten(),
        start: start_line(n),
        end: line(n.end_position()),
        min,
        max,
        local,
        guarded,
    })
}

struct Binding<'s> {
    name: &'s str,
    ty: Option<String>,
    start: usize,
    end: usize,
    line: u32,
}

fn bind<'s>(n: Node, src: &'s str, root: Node, out: &mut Vec<Binding<'s>>) {
    let mut cursor = n.walk();
    let field = if n.kind() == "lambda_capture_initializer" {
        "left"
    } else {
        "declarator"
    };
    for d in n.children_by_field_name(field, &mut cursor) {
        one_binding(n, d, src, root, out);
    }
}

fn one_binding<'s>(n: Node, mut d: Node, src: &'s str, root: Node, out: &mut Vec<Binding<'s>>) {
    let mut callable = false;
    for _ in 0..8 {
        if d.kind() == "identifier" {
            break;
        }
        callable |= d.kind() == "function_declarator";
        let Some(child) = d
            .child_by_field_name("declarator")
            .or_else(|| d.named_child(0))
        else {
            return;
        };
        d = child;
    }
    if d.kind() != "identifier" {
        return;
    }
    let name = code(d, src);
    if !ident(name) {
        return;
    }
    let ty = n
        .child_by_field_name("type")
        .and_then(|v| named(v, src))
        .filter(|s| !callable && s != "auto");
    let mut end = root.end_byte();
    let mut cur = n.parent();
    for _ in 0..32 {
        let Some(a) = cur else { break };
        if matches!(
            a.kind(),
            "compound_statement"
                | "for_statement"
                | "for_range_loop"
                | "lambda_expression"
                | "function_definition"
                | "if_statement"
                | "catch_clause"
        ) {
            end = a.end_byte();
            break;
        }
        cur = a.parent();
    }
    out.push(Binding {
        name,
        ty,
        // An init-capture names the new closure member in the body, not
        // in its initializer (e.g. [get = get()] { return get; }).
        start: if n.kind() == "lambda_capture_initializer" {
            n.end_byte()
        } else {
            d.start_byte()
        },
        end,
        line: start_line(d),
    });
}

fn call_label<'s>(n: Node, src: &'s str) -> Option<(&'s str, Option<&'s str>, u32)> {
    let f = n.child_by_field_name("function")?;
    let (label, receiver) = match f.kind() {
        "identifier" | "qualified_identifier" => (f, None),
        "field_expression" => (
            f.child_by_field_name("field")?,
            Some(code(f.child_by_field_name("argument")?, src)),
        ),
        "template_function" => (f.child_by_field_name("name")?, None),
        _ => return None,
    };
    let s = code(label, src);
    valid(s).then_some((
        s,
        receiver,
        at(label) + (s.len() - s.rsplit("::").next()?.len()) as u32,
    ))
}

fn assertion(label: &str) -> bool {
    let s = label.rsplit("::").next().unwrap_or(label);
    matches!(
        s,
        "expect"
            | "assert"
            | "check"
            | "require"
            | "CHECK"
            | "REQUIRE"
            | "ASSERT"
            | "EXPECT"
            | "CHECK_FALSE"
            | "static_assert"
    ) || ["EXPECT_", "ASSERT_", "CHECK_", "REQUIRE_", "BOOST_CHECK"]
        .iter()
        .any(|p| s.starts_with(p))
}

fn observe(n: Node, root: Node, src: &str, bindings: &[Binding<'_>], test: bool, fun: &mut CppDef) {
    let Some((name, object, column)) = call_label(n, src) else {
        return;
    };
    let Some(args) = n.child_by_field_name("arguments") else {
        return;
    };
    if args.named_child_count() > 128 {
        return;
    }
    let mut ac = args.walk();
    let arity = args
        .named_children(&mut ac)
        .filter(|v| v.kind() != "comment")
        .count() as u16;
    let mut cur = n;
    let (mut deferred, mut guarded, mut build, mut check, mut callback) =
        (false, false, false, None, None);
    for _ in 0..96 {
        let Some(p) = cur.parent() else { break };
        if p == root {
            break;
        }
        match p.kind() {
            "expression_statement"
                if native::split_decl(p, src)
                    || p.parent().is_some_and(|x| {
                        x.kind() == "if_statement"
                            && x.has_error()
                            && p.prev_named_sibling().is_some_and(|v| v.is_error())
                    }) =>
            {
                if cur == n {
                    return;
                }
                guarded = true;
            }
            // Capture initializers execute when this lambda is created.
            // An enclosing callback body still makes that creation deferred.
            "lambda_expression" if cur.kind() != "lambda_capture_specifier" => deferred = true,
            "compound_statement" => {
                let mut sibling = cur.prev_named_sibling();
                for _ in 0..8 {
                    let Some(prior) = sibling else { break };
                    if prior.kind() == "if_statement"
                        && prior.child_by_field_name("consequence").is_some_and(|v| {
                            matches!(
                                v.kind(),
                                "return_statement"
                                    | "throw_statement"
                                    | "break_statement"
                                    | "continue_statement"
                            )
                        })
                    {
                        guarded = true;
                        break;
                    }
                    sibling = prior.prev_named_sibling();
                }
            }
            "if_statement"
            | "conditional_expression"
            | "while_statement"
            | "for_statement"
            | "for_range_loop"
            | "switch_statement"
            | "case_statement" => guarded = true,
            "binary_expression"
                if p.child_by_field_name("operator")
                    .is_some_and(|op| matches!(op.kind(), "&&" | "||")) =>
            {
                guarded = true
            }
            "sizeof_expression"
            | "decltype"
            | "noexcept_expression"
            | "requires_expression"
            | "type_descriptor"
            | "static_assert_declaration" => return,
            "call_expression" if test => {
                if let Some((outer, recv, col)) = call_label(p, src) {
                    if deferred && callback.is_none() {
                        if let Some(receiver) = recv.filter(|v| ident(v)) {
                            callback = Some((receiver.to_owned(), line(p.end_position())))
                        }
                    } else if !deferred && check.is_none() && assertion(outer) {
                        check = Some((start_line(p), col))
                    }
                }
            }
            _ => build |= conditional(p, src),
        }
        cur = p;
    }
    if test && assertion(name) && !build {
        fun.checks.push(CppCheck {
            name: name.into(),
            receiver: object.filter(|s| ident(s)).unwrap_or("").into(),
            line: start_line(n),
            column,
        });
    }
    let binding = |value: &str| {
        bindings
            .iter()
            .rev()
            .find(|b| b.name == value && b.start < n.start_byte() && n.start_byte() < b.end)
    };
    let (receiver, bound_at) = match object {
        None if binding(name).is_some() => (Some(String::new()), None),
        None => (None, None),
        Some("this") => (Some("this".into()), None),
        Some(key) => {
            let b = binding(key);
            (
                Some(b.and_then(|v| v.ty.clone()).unwrap_or_default()),
                b.map(|v| v.line),
            )
        }
    };
    let field = object.and_then(|key| {
        let name = if let Some(field) = key.strip_prefix("this->") {
            field
        } else if key != "this" && binding(key).is_none() {
            key
        } else {
            return None;
        };
        ident(name).then(|| name.to_owned())
    });
    let call_line = n
        .child_by_field_name("function")
        .map_or(start_line(n), |v| line(v.end_position()));
    fun.calls.push(CppCall {
        field,
        expression_line: start_line(n),
        expression_column: at(n),
        name: name.into(),
        line: call_line,
        column,
        arity,
        receiver,
        bound_at,
        deferred,
        guarded,
        build,
        check,
        callback,
    });
}

fn token(n: Node, src: &str, shadow: bool, out: &mut CppFile) {
    if !ident(code(n, src)) {
        return;
    }
    if out.tokens.len() >= 4096 {
        out.truncated = true;
        return;
    }
    out.tokens.push((
        n.start_byte() as u32,
        n.byte_range().len() as u8,
        start_line(n),
        shadow,
        guard_line(n),
    ));
}
fn guard_line(n: Node) -> Option<u32> {
    let mut guard = None;
    let mut parent = n.parent();
    for _ in 0..48 {
        let Some(p) = parent else { break };
        if matches!(
            p.kind(),
            "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_else"
        ) {
            guard = Some(start_line(p));
            break;
        }
        parent = p.parent();
    }
    guard
}
fn mark(n: Node, id: Node, kind: &str, src: &str, out: &mut CppFile) {
    if out.marks.len() >= 1024 || id.byte_range().len() > 384 {
        out.truncated = true;
        return;
    }
    let mut name = code(id, src).trim().to_owned();
    if kind == "pragma" {
        name = name
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default()
            .into();
        if name == "once" {
            return;
        }
    }
    if kind == "undef" {
        name = name.split_whitespace().next().unwrap_or("").to_owned();
    }
    if kind != "include" && !valid(&name) {
        return;
    }
    let guard = guard_line(n);
    let kind = if kind == "define"
        && n.parent().is_some_and(|p| {
            p.kind() == "preproc_ifdef"
                && !conditional(p, src)
                && p.child_by_field_name("name")
                    .is_some_and(|v| code(v, src) == name)
        }) {
        "header_guard"
    } else {
        kind
    };
    if kind == "enum"
        && let Some(id) = n
            .parent()
            .and_then(|v| v.parent())
            .and_then(|e| e.child_by_field_name("name"))
            .and_then(|id| named(id, src))
    {
        name = format!("{id}::{name}");
    }
    if matches!(kind, "data" | "enum")
        && let Some((scope, _, _)) = context(n, src)
        && !scope.is_empty()
    {
        name = format!("{scope}::{name}");
    }
    let end = n.end_position();
    out.marks.push(crate::facts::CppMark {
        name,
        kind: kind.into(),
        line: start_line(n),
        end: line(end).saturating_sub(u32::from(end.column == 0)),
        guard,
        offset: id.start_byte() as u32,
    });
}

// Keep the macro stream separate from call qualification. A directive
// inside a body can also change preprocessing after that body.
fn directive(n: Node, src: &str, out: &mut CppFile) {
    match n.kind() {
        "preproc_include" => {
            if let Some(p) = n.child_by_field_name("path") {
                mark(n, p, "include", src, out)
            }
        }
        "preproc_if" | "preproc_ifdef" | "preproc_elif" => {
            if let Some(id) = n
                .child_by_field_name("condition")
                .or_else(|| n.child_by_field_name("name"))
                && id.kind() == "identifier"
                && conditional(n, src)
            {
                mark(id, id, "condition", src, out);
            }
        }
        "preproc_def" | "preproc_function_def" => {
            if let Some(id) = n.child_by_field_name("name") {
                mark(n, id, "define", src, out);
                // Only a single bare alias is an identifier. Avoid turning
                // strings, token pasting or comments into references.
                if n.kind() == "preproc_def"
                    && let Some(alias) = n.child_by_field_name("value")
                {
                    token(alias, src, false, out);
                }
            }
        }
        "preproc_call"
            if n.child_by_field_name("directive").is_some_and(|d| {
                code(d, src).split_whitespace().collect::<String>() == "#pragma"
            }) =>
        {
            if let Some(id) = n.child_by_field_name("argument") {
                mark(n, id, "pragma", src, out);
            }
        }
        "preproc_call"
            if n.child_by_field_name("directive").is_some_and(|d| {
                code(d, src).split_whitespace().collect::<String>() == "#undef"
            }) =>
        {
            if let Some(id) = n.child_by_field_name("argument") {
                mark(n, id, "undef", src, out);
            }
        }

        _ => {}
    }
}

fn body(node: Node, src: &str, d: CppDecl, test: bool, out: &mut CppFile) -> CppDef {
    let mut fun = CppDef {
        decl: d,
        ..Default::default()
    };
    if !native::clear(node, src, false) {
        fun.incomplete = true;
        return fun;
    }
    let mut bindings = vec![];
    let mut c = node.walk();
    for _ in 0..150_000 {
        let n = c.node();
        directive(n, src, out);
        match n.kind() {
            "declaration"
            | "parameter_declaration"
            | "optional_parameter_declaration"
            | "for_range_loop"
            | "lambda_capture_initializer" => bind(n, src, node, &mut bindings),
            "identifier"
                if node
                    .child_by_field_name("body")
                    .is_some_and(|b| n.start_byte() >= b.start_byte()) =>
            {
                if out.tokens.len() >= 4096 {
                    out.truncated = true;
                } else {
                    let shadow = n
                        .parent()
                        .is_none_or(|p| p.kind() != "qualified_identifier")
                        && bindings.iter().rev().any(|b| {
                            b.start <= n.start_byte()
                                && n.start_byte() < b.end
                                && b.name == code(n, src)
                        });
                    token(n, src, shadow, out);
                }
            }
            "call_expression" => observe(n, node, src, &bindings, test, &mut fun),
            _ => {}
        }
        if bindings.len() > 2048 || fun.calls.len() > 4096 || fun.checks.len() > 1024 {
            break;
        }
        let skip = matches!(
            n.kind(),
            "class_specifier"
                | "struct_specifier"
                | "preproc_function_def"
                | "preproc_def"
                | "comment"
                | "string_literal"
                | "raw_string_literal"
        ) || (n.kind() == "function_definition" && n != node);
        if !skip && c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return fun;
            }
        }
    }
    fun.incomplete = true;
    fun.calls.clear();
    fun.checks.clear();
    fun
}

pub(super) fn extract(root: Node, src: &str, test: bool) -> CppFile {
    let mut out = CppFile {
        test,
        ..Default::default()
    };
    out.empty = root.named_child_count() == 0 || src.trim().is_empty();
    if !native::clear(root, src, true) {
        out.partial = true;
        return out;
    }
    let mut c = root.walk();
    for _ in 0..MAX_NODES {
        let n = c.node();
        directive(n, src, &mut out);
        match n.kind() {
            "identifier" => token(n, src, false, &mut out),
            "enumerator" => {
                if let Some(id) = n.child_by_field_name("name") {
                    mark(n, id, "enum", src, &mut out);
                }
            }
            "function_definition" if n.child_by_field_name("body").is_some() => {
                if let Some(d) = decl(n, src) {
                    let mut f = body(n, src, d, test, &mut out);
                    if test
                        && f.incomplete
                        && let Some(name) = f.decl.name.rsplit("::").next()
                    {
                        f.test_views = native::branches(n, src, name);
                        f.variants = f.test_views.is_some();
                    }
                    out.functions.push(f)
                } else {
                    out.unavailable += 1
                }
            }
            "declaration" | "field_declaration" => {
                let declaration = decl(n, src);
                let callable = declaration.is_some();
                if let Some(d) = declaration {
                    out.declarations.push(d)
                } else if n.kind() == "declaration"
                    || n.children(&mut n.walk())
                        .any(|v| v.kind() == "storage_class_specifier" && code(v, src) == "static")
                {
                    let mut cur = n.walk();
                    for mut id in n.children_by_field_name("declarator", &mut cur) {
                        for _ in 0..8 {
                            if matches!(
                                id.kind(),
                                "identifier" | "field_identifier" | "qualified_identifier"
                            ) {
                                mark(n, id, "data", src, &mut out);
                                break;
                            }
                            if !matches!(
                                id.kind(),
                                "init_declarator"
                                    | "array_declarator"
                                    | "pointer_declarator"
                                    | "reference_declarator"
                            ) {
                                break;
                            }
                            let Some(inner) = id
                                .child_by_field_name("declarator")
                                .or_else(|| id.named_child(0))
                            else {
                                break;
                            };
                            id = inner;
                        }
                    }
                }
                if n.kind() == "field_declaration"
                    && !callable
                    && !n.has_error()
                    && let Some((owner, _, false)) = context(n, src)
                    && let Some(ty) = n.child_by_field_name("type").and_then(|t| named(t, src))
                    && let Some(field) = n.child_by_field_name("declarator")
                {
                    let mut item = field;
                    for _ in 0..5 {
                        if item.kind() == "field_identifier" {
                            break;
                        }
                        if !matches!(item.kind(), "pointer_declarator" | "reference_declarator") {
                            break;
                        }
                        let Some(next) = item
                            .child_by_field_name("declarator")
                            .or_else(|| item.named_child(0))
                        else {
                            break;
                        };
                        item = next;
                    }
                    if item.kind() == "field_identifier"
                        && let Some(name) = named(item, src)
                    {
                        out.fields.push((owner, name, ty, start_line(item)));
                    }
                }
            }
            "class_specifier" | "struct_specifier" | "enum_specifier"
                if n.child_by_field_name("body").is_some() =>
            {
                if let Some(name) = n.child_by_field_name("name").and_then(|v| named(v, src))
                    && let Some((scope, _, false)) = context(n, src)
                {
                    out.types.push(if scope.is_empty() {
                        name
                    } else {
                        format!("{scope}::{name}")
                    });
                }
            }
            "using_declaration" if n.parent() == Some(root) => {
                let raw = code(n, src).trim_end_matches(';').trim();
                if let Some(name) = raw
                    .strip_prefix("using namespace ")
                    .map(str::trim)
                    .filter(|s| valid(s))
                {
                    out.imports.push(name.into());
                }
            }
            "preproc_include" => {
                if let Some(v) = n
                    .child_by_field_name("path")
                    .filter(|p| p.kind() == "string_literal" && p.byte_range().len() <= 384)
                    && let Some((_, _, false)) = context(n, src)
                {
                    out.includes.push(code(v, src).trim_matches('"').into());
                }
            }
            "preproc_def" | "preproc_function_def" => {
                if let Some(id) = n.child_by_field_name("name").and_then(|v| named(v, src)) {
                    out.macros.insert(id);
                }
            }
            _ => {}
        }
        if out.functions.len() > MAX_FUNCTIONS
            || out.declarations.len() > 8192
            || out.includes.len() > 256
            || out.imports.len() > 48
            || out.types.len() > 4096
            || out.fields.len() > 16384
            || out.macros.len() > 4096
        {
            break;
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
    CppFile {
        test,
        partial: true,
        ..Default::default()
    }
}
