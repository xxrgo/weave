//! Bounded, deterministic Tree-sitter adapter producing [`Syntax`] facts for
//! the built-in language packs.
//!
//! The tree is walked with an explicit stack (no recursion). Parsing, node
//! visits and every per-file/per-function list are capped; hitting a cap or
//! a syntax error sets [`Syntax::incomplete`]. Facts are lexical: call names
//! come from call syntax only, never from comments or string contents.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::rc::Rc;

use tree_sitter::{Node, ParseOptions, ParseState, Parser, Point, Tree};

use crate::facts::{Call, Function, Import, Literal, Syntax};

mod after_call;
mod alternatives;
mod attribute_names;
mod bindings;
mod boundary;
mod checks;
mod choices;
mod cleanup;
mod collections;
mod comparisons;
mod conditions;
mod cpp_index;
mod csharp;
mod demand;
mod effects;
mod forms;
mod growth;
mod inputs;
mod work;
pub use growth::focused_cpp;
mod handoffs;
mod headers;
mod items;
mod javascript;
mod keys;
mod lang;
mod lua;
mod mutations;
mod native;
mod outputs;
pub(crate) mod packs;
mod patterns;
mod pipeline;
mod platform;
mod policies;
mod prepared;
mod ranges;
mod receivers;
mod representations;
mod result_branches;
mod result_parts;
mod result_use;
mod setup;
mod state;
#[cfg(test)]
mod tests;
mod text;
mod views;

use lang::{Lang, Role};
use text::compact;

const MAX_SOURCE_BYTES: usize = 4 << 20;
/// Parser progress callbacks fire about every 100 parser operations.
const PARSE_TICKS_BASE: usize = 1_000;
const MAX_NODES: usize = 4_000_000;
const MAX_FUNCTIONS: usize = 4_096;
const MAX_CALLS_PER_FN: usize = 1_024;
const MAX_SITES_PER_FN: usize = 1_024;
const MAX_CALL_GUARDS: usize = 16;
const MAX_ARGS: usize = 8;
const MAX_ARG_CHARS: usize = 96;
const MAX_NAME_CHARS: usize = 96;
const MAX_LITERALS: usize = 4_096;
const MAX_LITERAL_CHARS: usize = 250;
/// Siblings inspected when deciding whether a `return` is the final statement.
const MAX_TAIL_SCAN: usize = 64;

/// C++ observations use their own qualified, source-only resolver.
pub(crate) fn cpp(path: &str) -> bool {
    packs::for_path(path).id == crate::facts::Pack::Cpp
}
/// Whether the general call and declaration graph covers this file.
#[cfg(test)]
fn supports(path: &str) -> bool {
    packs::for_path(path).shared_graph()
}

/// Extracts syntax facts. Unsupported paths, oversized sources and aborted
/// parses yield empty facts marked incomplete.
pub fn extract(path: &str, source: &str) -> Syntax {
    let pack = packs::for_path(path);
    if pack.id == crate::facts::Pack::Cpp {
        let mut header = None;
        let mut member_file = None;
        let mut native_file = None;
        let functions =
            if source.contains('#') || headers::header(path) || source.contains("unique_ptr") {
                growth::unit(
                    path,
                    source,
                    &mut header,
                    &mut member_file,
                    Some(&mut native_file),
                )
            } else {
                // Bare translation units still have direct calls.
                native_file = cpp_index::bare(path, source);
                focused_cpp(path, source)
            };
        let cpp_partial = functions.iter().any(|f| f.pipeline.is_none());
        return Syntax {
            member_file,
            cpp_items: if functions.is_empty() {
                native::declarations(path, source)
            } else {
                vec![]
            },
            cpp: cpp_index::finish(native_file, &functions),
            cpp_work: functions,
            cpp_partial,
            header,
            ..Default::default()
        };
    }
    let incomplete = Syntax {
        incomplete: true,
        ..Syntax::default()
    };
    let Some(lang) = pack.language(path) else {
        return incomplete;
    };
    if source.len() > MAX_SOURCE_BYTES {
        return incomplete;
    }
    let Some(tree) = parse(lang, source) else {
        return incomplete;
    };
    let root = tree.root_node();
    let mut walker = Walker::new(
        lang,
        source,
        lang::is_test_path(path) || lang == Lang::Lua && lua::test_path(path),
    );
    walker.incomplete = root.has_error();
    walker.walk(root);
    walker.finish(root)
}

fn parse(lang: Lang, source: &str) -> Option<Tree> {
    parse_with(lang.language(), source)
}

fn parse_with(language: tree_sitter::Language, source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&language).ok()?;
    // Deterministic work budget: counts operations, not wall time.
    let budget = PARSE_TICKS_BASE + source.len() / 2;
    let mut ticks = 0usize;
    let mut progress = |_: &ParseState| {
        ticks += 1;
        if ticks > budget {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let bytes = source.as_bytes();
    let mut input = |offset: usize, _: Point| bytes.get(offset..).unwrap_or(&[]);
    let options = ParseOptions::new().progress_callback(&mut progress);
    parser.parse_with_options(&mut input, None, Some(options))
}

/// Lexical context inherited by a subtree.
#[derive(Clone, Default)]
struct Ctx {
    func: Option<usize>,
    receiver: Option<usize>,
    test_params: Option<std::ops::Range<usize>>,
    /// Node id of the current function's body, for tail-return detection.
    body: Option<usize>,
    guards: Vec<u32>,
    loop_line: Option<u32>,
    region: u32,
    choice: Option<u32>,
    /// False inside closures, whose returns do not leave the function.
    exits: bool,
}

/// How a visited node's children inherit context.
enum Plan {
    Skip,
    Same(Rc<Ctx>),
    /// `inner` for children in `fields` (all children if empty), else `outer`.
    Split {
        inner: Rc<Ctx>,
        outer: Rc<Ctx>,
        fields: &'static [&'static str],
    },
}

struct Walker<'s> {
    lua: lua::Bindings,
    lang: Lang,
    src: &'s str,
    test_path: bool,
    functions: Vec<Function>,
    assigned_results: Vec<(usize, usize, &'s str)>,
    try_statements: std::collections::BTreeSet<(usize, usize)>,
    input_prefixes: std::collections::BTreeMap<usize, Vec<(usize, u32)>>,
    items: Vec<crate::facts::NamedItem>,
    call_bindings: HashMap<(usize, &'s str), usize>,
    scopes: patterns::Scopes<'s>,
    receiver_writes: HashMap<usize, std::collections::BTreeSet<Cow<'s, str>>>,
    name_budget: usize,
    /// Enclosing function, right operand node, directly compared left call.
    pending_comparison: Option<(usize, usize, usize)>,
    alternatives: alternatives::Catalog,
    field_sources: Vec<crate::facts::FieldSource>,
    setup: setup::Catalog,
    state: state::Catalog<'s>,
    ranges: ranges::Catalog,
    policies: policies::Catalog,
    parts: result_parts::Catalog,
    inputs: inputs::Catalog,
    receivers: receivers::Catalog,
    type_imports: Vec<(usize, String)>,
    builtin_params: HashMap<usize, Vec<String>>,
    literals: Vec<Literal>,
    imports: Vec<Import>,
    reexports: Vec<Import>,
    serial_steps: Vec<crate::facts::SerialStep>,
    array_uses: Vec<crate::facts::ArrayUse>,
    plain_classes: Vec<String>,
    class_heads: Vec<crate::facts::ClassHead>,
    modules: Vec<(String, bool)>,
    commonjs: Option<Vec<String>>,
    module_writes: std::collections::BTreeSet<String>,
    callbacks: Vec<crate::facts::Callback>,
    test_inputs: Vec<(usize, usize)>,
    asserted: Option<(usize, std::ops::Range<usize>)>,
    incomplete: bool,
    /// JS callback node id -> test title, registered by `it(...)`/`test(...)`.
    test_callbacks: HashMap<usize, String>,
    nodes: usize,
}

fn line(point: Point) -> u32 {
    u32::try_from(point.row).unwrap_or(u32::MAX - 1) + 1
}

fn start_line(node: Node) -> u32 {
    line(node.start_position())
}

fn children<'t>(node: Node<'t>) -> Vec<(Node<'t>, Option<&'t str>)> {
    let mut cursor = node.walk();
    let mut out = Vec::new();
    if cursor.goto_first_child() {
        loop {
            out.push((cursor.node(), cursor.field_name()));
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

fn named_args(args: Node) -> impl Iterator<Item = Node> {
    let mut cursor = args.walk();
    let list: Vec<Node> = args.named_children(&mut cursor).collect();
    list.into_iter().filter(|n| !lang::is_comment(n.kind()))
}

impl<'s> Walker<'s> {
    fn new(lang: Lang, src: &'s str, test_path: bool) -> Self {
        Self {
            lua: Default::default(),
            lang,
            src,
            test_path,
            functions: Vec::new(),
            assigned_results: Vec::new(),
            try_statements: Default::default(),
            input_prefixes: Default::default(),
            items: Vec::new(),
            call_bindings: HashMap::new(),
            scopes: Default::default(),
            receiver_writes: HashMap::new(),
            name_budget: 65536,
            pending_comparison: None,
            alternatives: alternatives::Catalog::default(),
            field_sources: Vec::new(),
            setup: setup::Catalog::default(),
            state: state::Catalog::default(),
            ranges: Default::default(),
            policies: policies::Catalog::default(),
            parts: result_parts::Catalog::default(),
            inputs: inputs::Catalog::default(),
            receivers: receivers::Catalog::default(),
            type_imports: Vec::new(),
            builtin_params: HashMap::new(),
            literals: Vec::new(),
            imports: Vec::new(),
            reexports: Vec::new(),
            serial_steps: Vec::new(),
            array_uses: Vec::new(),
            plain_classes: Vec::new(),
            class_heads: Vec::new(),
            modules: Vec::new(),
            commonjs: None,
            module_writes: Default::default(),
            callbacks: Vec::new(),
            test_inputs: Vec::new(),
            asserted: None,
            incomplete: false,
            test_callbacks: HashMap::new(),
            nodes: 0,
        }
    }

    fn text(&self, node: Node) -> &'s str {
        self.src.get(node.byte_range()).unwrap_or("")
    }

    fn finish(mut self, root: Node) -> Syntax {
        self.incomplete |= !self.scopes.finish(&mut self.functions);
        if self.lang.is_js() {
            let shadowed = |name: &str| {
                self.module_writes.contains(name)
                    || self
                        .functions
                        .iter()
                        .any(|f| f.owner.is_none() && f.name == name)
                    || self.imports.iter().any(|i| i.local == name)
            };
            if shadowed("module") {
                self.commonjs = None;
            } else if let Some(names) = &mut self.commonjs {
                names.retain(|name| !self.module_writes.contains(name));
            }
            if shadowed("require") {
                for import in self.imports.iter_mut().filter(|i| i.require) {
                    import.origin = None;
                }
            }
        }
        if self.lang == Lang::Python {
            self.plain_classes.retain(|c| {
                !self.module_writes.contains(c)
                    && !self.imports.iter().any(|i| &i.local == c)
                    && !self.functions.iter().any(|f| {
                        f.owner.is_none() && &f.name == c
                            || f.owner.as_ref() == Some(c)
                                && matches!(
                                    f.name.as_str(),
                                    "__new__" | "__getattribute__" | "__init__"
                                )
                    })
            });
        }
        self.alternatives
            .finish(&mut self.functions, root, self.src);
        // A same-named import matters only if this function actually
        // uses that built-in. Rust methods and JS properties are distinct.
        let shadowed: std::collections::BTreeSet<String> = self
            .imports
            .iter()
            .map(|i| &i.local)
            .chain(self.functions.iter().map(|f| &f.name))
            .filter(|s| work::builtin(s))
            .cloned()
            .collect();
        for (idx, f) in self.functions.iter_mut().enumerate() {
            let masked = f
                .work
                .iter()
                .any(|w| matches!(w, crate::facts::Work::Output { .. }))
                && f.calls.iter().any(|c| {
                    let name = if self.lang == Lang::Python
                        && c.receiver.is_none()
                        && work::builtin(&c.name)
                    {
                        c.name.as_str()
                    } else if self.lang.is_js()
                        && c.receiver.as_deref() == Some("Array")
                        && matches!(c.name.as_str(), "from" | "fromAsync")
                    {
                        "Array"
                    } else {
                        return false;
                    };
                    shadowed.contains(name)
                        || f.writes.iter().any(|(_, n)| n == name)
                        || self
                            .builtin_params
                            .get(&idx)
                            .is_some_and(|v| v.iter().any(|n| n == name))
                });
            if masked {
                f.work
                    .retain(|w| !matches!(w, crate::facts::Work::Output { .. }));
            }
            // `guards` lists conditions, assertion sites and early exits.
            f.assertions.sort_unstable();
            f.assertions.dedup();
            if f.assertions.is_empty() {
                f.listed.clear()
            }
            f.exits.sort_unstable();
            f.exits.dedup();
            f.guards.extend_from_slice(&f.assertions);
            f.guards.extend_from_slice(&f.exits);
            f.guards.sort_unstable();
            f.guards.dedup();
        }
        let mut relations = if self.lang == Lang::Python {
            self.policies.finish(&self.functions)
        } else {
            self.setup.finish(&self.functions)
        };
        if self.lang == Lang::Rust {
            self.ranges.finish(&self.functions, &mut relations);
        }
        self.state
            .finish(self.lang, &self.functions, &mut relations, |i| {
                self.receiver_writes
                    .get(&i)
                    .is_some_and(|names| names.contains("*"))
            });
        let mut syntax = Syntax {
            lua: None,
            result_uses: result_use::uses(
                &self.functions,
                self.assigned_results,
                &self.try_statements,
            ),
            input_prefixes: self.input_prefixes,
            result_branches: Vec::new(),
            result_branch_limit: false,
            receivers: Vec::new(),
            replaced_methods: Default::default(),
            type_imports: self.type_imports,
            masked: self.module_writes,
            relations,
            field_sources: self.field_sources,
            functions: self.functions,
            items: self.items,
            cpp: None,
            cpp_work: vec![],
            cpp_items: vec![],
            member_file: None,
            header: None,
            cpp_partial: false,
            literals: self.literals,
            imports: self.imports,
            reexports: self.reexports,
            serial_steps: self.serial_steps,
            array_uses: self.array_uses,
            plain_classes: self.plain_classes,
            class_heads: self.class_heads,
            modules: self.modules,
            commonjs: self.commonjs,
            callbacks: self.callbacks,
            test_inputs: self.test_inputs,
            incomplete: self.incomplete,
        };
        if self.lang == Lang::Python {
            self.receivers.finish(&mut syntax);
        }
        self.parts.finish(&mut syntax, self.lang, root, self.src);
        self.inputs.finish(&mut syntax, self.lang);
        if self.lang == Lang::Lua {
            self.lua.finish(root, self.src, &mut syntax);
        }
        syntax
    }

    fn walk(&mut self, root: Node) {
        let script = (self.lang == Lang::Lua)
            .then(|| self.lua_script(root))
            .flatten();
        let mut stack = vec![(root, Rc::new(Ctx::default()))];
        while let Some((node, ctx)) = stack.pop() {
            self.nodes += 1;
            if self.nodes > MAX_NODES {
                self.incomplete = true;
                return;
            }
            let ctx = if let Some((offset, ref script)) = script
                && node.parent() == Some(root)
                && node.start_byte() >= offset
            {
                script.clone()
            } else {
                ctx
            };
            let plan = if node.is_named() {
                self.visit(node, &ctx)
            } else {
                Plan::Same(ctx)
            };
            let kids = match plan {
                Plan::Skip => continue,
                Plan::Same(c) => children(node)
                    .into_iter()
                    .map(|(n, _)| (n, c.clone()))
                    .collect::<Vec<_>>(),
                Plan::Split {
                    inner,
                    outer,
                    fields,
                } => children(node)
                    .into_iter()
                    .map(|(n, f)| {
                        let guarded = fields.is_empty() || f.is_some_and(|f| fields.contains(&f));
                        (
                            n,
                            if guarded && n.is_named() {
                                let decision =
                                    matches!(
                                        node.kind(),
                                        "if_statement" | "if_expression" | "ternary_expression"
                                    ) && matches!(f, Some("consequence" | "alternative"));
                                Rc::new(Ctx {
                                    region: n.start_byte() as u32 + 1,
                                    choice: decision.then_some(node.start_byte() as u32),
                                    ..(*inner).clone()
                                })
                            } else {
                                outer.clone()
                            },
                        )
                    })
                    .collect(),
            };
            stack.extend(kids.into_iter().rev());
        }
    }

    /// Use actual assignment and import nodes as negative evidence.
    fn bindings(&mut self, node: Node, ctx: &Ctx) {
        let field = match node.kind() {
            "global_statement" | "nonlocal_statement" if self.lang == Lang::Python => {
                if let Some(i) = ctx.func {
                    self.inputs.nonlocal.insert(i);
                }
                return;
            }
            "for_statement" | "for_in_clause" if self.lang == Lang::Python => "left",
            "for_in_statement" if self.lang.is_js() => "left",
            "catch_clause" if self.lang.is_js() => "parameter",
            "for_expression" | "let_condition" | "match_arm" if self.lang == Lang::Rust => {
                "pattern"
            }
            "assignment"
            | "assignment_expression"
            | "augmented_assignment"
            | "augmented_assignment_expression"
            | "compound_assignment_expr" => "left",
            "as_pattern" if self.lang == Lang::Python => "alias",
            "let_declaration" => "pattern",
            "class_definition" | "class_declaration"
                if node
                    .child_by_field_name("name")
                    .is_some_and(|n| work::builtin(self.text(n))) =>
            {
                "name"
            }
            "variable_declarator" | "named_expression" => "name",
            "update_expression" => "argument",
            "use_declaration" | "import_from_statement" | "import_statement" => {
                // An import can replace a local argument. The module in
                // `from x import y` is not the binding, and an alias wins.
                if self.lang == Lang::Python
                    && let Some(i) = ctx.func
                {
                    let mut cursor = node.walk();
                    for name in node.children_by_field_name("name", &mut cursor) {
                        let target = name.child_by_field_name("alias").unwrap_or(name);
                        let local = self
                            .text(target)
                            .split('.')
                            .next()
                            .unwrap_or_default()
                            .trim();
                        // A new local import has its own origin. Only count
                        // it as a parameter write when that name is rebound.
                        if self.functions[i]
                            .signature
                            .as_ref()
                            .is_some_and(|s| s.parameters.iter().any(|n| n == local))
                        {
                            self.write_target(node, target, ctx);
                        }
                    }
                }
                if node.byte_range().len() <= 4096 {
                    self.import(node)
                }
                return;
            }
            _ => return,
        };
        let Some(target) = node.child_by_field_name(field) else {
            return;
        };
        if ctx.func.is_none()
            && self.lang.is_js()
            && node.kind() == "variable_declarator"
            && target.kind() == "object_pattern"
            && bindings::require(node, self.src).is_some()
        {
            // module_item already recorded this explicit CommonJS import.
            return;
        }
        self.write_pattern(node, target, ctx);
    }

    // Ordinary writes through self still matter for effects. For a direct
    // call, track separately whether the method binding itself might change.
    fn note_receiver_write(&mut self, target: Node, ctx: &Ctx) {
        if self.lang != Lang::Python {
            return;
        }
        let Some(id) = ctx.func else { return };
        let Some((object, member)) = bindings::receiver_write(target, self.src) else {
            return;
        };
        self.attribute_write(id, target, object, member);
    }
    fn attribute_write(
        &mut self,
        id: usize,
        target: Node,
        object: Option<&str>,
        key: impl Into<Cow<'s, str>>,
    ) {
        let mut member = key.into();
        if matches!(
            member.as_ref(),
            "__class__" | "__dict__" | "__getattribute__"
        ) {
            member = Cow::Borrowed("*");
        }
        if let Some(field) = object {
            self.receivers.nested(&self.functions[id], field, &member);
            return;
        }
        self.receivers
            .write(target, self.src, id, &self.functions[id], &member);
        let writes = self.receiver_writes.entry(id).or_default();
        if writes.len() < MAX_SITES_PER_FN {
            writes.insert(member);
        } else {
            writes.insert(Cow::Borrowed("*"));
        }
    }
    fn write_target(&mut self, node: Node, target: Node, ctx: &Ctx) {
        let name = self
            .text(target)
            .trim()
            .split(['.', '['])
            .next()
            .unwrap_or_default();
        let name = if self.lang == Lang::Rust {
            name.strip_prefix("r#").unwrap_or(name)
        } else {
            name
        };
        if name.is_empty()
            || name.len() > MAX_NAME_CHARS
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || self.lang.is_js() && c == '$')
        {
            return;
        }
        let Some(id) = ctx.func else {
            if matches!(
                target.kind(),
                "identifier" | "shorthand_property_identifier_pattern"
            ) || self.lang == Lang::Python && target.kind() == "attribute"
            {
                if matches!(self.lang, Lang::Python | Lang::CSharp)
                    || self.lang.is_js()
                        && (node.kind() != "variable_declarator"
                            || node.child_by_field_name("name") != Some(target)
                            || matches!(name, "module" | "require" | "Array"))
                {
                    if self.module_writes.len() >= MAX_SITES_PER_FN {
                        self.incomplete = true;
                        return;
                    }
                    self.module_writes.insert(name.to_owned());
                }
                for import in &mut self.imports {
                    if import.local == name {
                        import.origin = None;
                    }
                }
            }
            return;
        };
        self.call_bindings.remove(&(id, name));
        let writes = &mut self.functions[id].writes;
        if writes.len() < MAX_SITES_PER_FN {
            if self.lang == Lang::Rust {
                self.scopes.binding(id, name, node);
            }
            writes.push((start_line(node), name.into()))
        } else {
            self.incomplete = true;
        }
    }

    fn import(&mut self, node: Node) {
        if self.lang.is_js() {
            self.es_bindings(node);
            return;
        }
        if node.kind() == "use_declaration" {
            self.rust_use(node);
            return;
        }
        if self.lang == Lang::Python && node.kind() == "import_statement" {
            self.namespace(node);
            return;
        }
        let raw = self.text(node).trim().trim_end_matches(';').trim();
        let Some((module, names)) = (match node.kind() {
            "import_from_statement" => raw
                .strip_prefix("from ")
                .and_then(|s| s.split_once(" import ")),
            _ => None,
        }) else {
            return;
        };
        if self.lang == Lang::Python && names.trim() == "*" {
            self.module_writes.insert("*".into());
        }
        let source = module.trim().trim_matches(['\'', '"']);
        let direct = node
            .parent()
            .is_some_and(|n| matches!(n.kind(), "module" | "program" | "source_file"))
            && !source.is_empty()
            && source.len() <= 192
            && source
                .chars()
                .all(|c| c.is_alphanumeric() || "_./:-".contains(c));
        let annotation = self.lang == Lang::Python
            && !direct
            && source.len() <= 192
            && receivers::typing(node, self.src, &self.imports);
        for binding in names.trim_matches(['{', '}', '(', ')']).split(',') {
            let binding = binding.trim();
            let (remote, name) = match binding.split_once(" as ") {
                Some((original, local))
                    if !original.is_empty()
                        && original.len() <= 96
                        && original.chars().all(|c| c.is_alphanumeric() || c == '_') =>
                {
                    (Some(original.to_owned()), local)
                }
                _ => (None, binding),
            };
            if name.is_empty()
                || name.len() > 96
                || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                continue;
            }
            if self.imports.len() == MAX_SITES_PER_FN {
                self.incomplete = true;
                return;
            }
            if annotation {
                self.type_imports
                    .push((self.imports.len(), source.to_owned()));
            }
            self.imports.push(Import {
                namespace: None,
                line: start_line(node),
                local: name.into(),
                remote,
                origin: direct.then(|| source.into()),
                require: false,
            });
        }
    }

    fn visit(&mut self, node: Node, ctx: &Rc<Ctx>) -> Plan {
        let here = start_line(node);
        if self.lang == Lang::Lua && self.lua_skip(node, ctx) {
            return Plan::Skip;
        }
        if self.lang == Lang::CSharp && self.csharp_skip(node, ctx) {
            return Plan::Skip;
        }
        if ctx.receiver.is_some() && ctx.exits {
            self.state.observe(node, ctx, self.lang, self.src);
        }
        if ctx.func.is_none() {
            self.named_item(node);
            if self.lang == Lang::Rust && node.kind() == "struct_item" {
                self.ranges.layout(node, self.src);
            }
            if self.lang == Lang::Python
                && node.kind() == "class_definition"
                && let Some(head) = bindings::class_head(node, self.src)
            {
                if self.class_heads.len() < MAX_FUNCTIONS {
                    self.class_heads.push(head);
                } else {
                    self.incomplete = true;
                }
            }
            if node.kind() == "class_definition"
                && self.lang == Lang::Python
                && node.parent().is_some_and(|p| p.kind() == "module")
                && node.child_by_field_name("superclasses").is_none()
                && let Some(name) = node.child_by_field_name("name").map(|n| self.text(n))
                && name.len() <= MAX_NAME_CHARS
                && self.plain_classes.len() < MAX_FUNCTIONS
            {
                for binding in self.imports.iter_mut().filter(|i| i.local == name) {
                    binding.origin = None;
                }
                self.plain_classes.push(name.into());
            }
        }
        if self.lang.is_js() && node.kind() == "export_statement" {
            self.es_bindings(node);
        }
        if ctx.func.is_none()
            && matches!(
                node.kind(),
                "mod_item" | "variable_declarator" | "assignment_expression"
            )
        {
            self.module_item(node);
        }
        self.bindings(node, ctx);
        if matches!(
            node.kind(),
            "assignment" | "assignment_expression" | "let_declaration"
        ) && ctx.region == 0
            && ctx.exits
            && let Some(i) = ctx.func
            && let Some(slot) = work::prefix_assignment(node, &self.functions[i], self.src)
        {
            let prefixes = self.input_prefixes.entry(i).or_default();
            if prefixes.len() < MAX_ARGS {
                prefixes.push((slot, here));
            }
        }
        if self.lang == Lang::Python && node.kind() == "delete_statement" {
            let mut cursor = node.walk();
            for target in node.named_children(&mut cursor) {
                self.write_pattern(node, target, ctx);
            }
        }
        if self.lang.is_js()
            && node.kind() == "for_in_statement"
            && let Some(step) = platform::serial(node, self.src)
        {
            if self.serial_steps.len() < MAX_SITES_PER_FN {
                self.serial_steps.push(step)
            } else {
                self.incomplete = true
            }
        }
        if self.lang == Lang::Python
            && let Some(i) = ctx.func
        {
            if node.kind() == "assignment" {
                forms::storage(&mut self.functions[i], node, self.src)
            }
            if node.kind() == "with_statement" && self.functions[i].recovery.is_none() {
                self.functions[i].recovery = forms::recovery(node, self.src);
            }
        }
        if self.lang == Lang::Python
            && node.kind() == "yield"
            && let Some(i) = ctx.func
            && let Some(form) = forms::projection(node, self.src)
        {
            let forms = &mut self.functions[i].yielded;
            if forms.len() < MAX_SITES_PER_FN {
                forms.push(form)
            } else {
                self.incomplete = true
            }
        }
        if self.lang == Lang::Python
            && node.kind() == "subscript"
            && let Some(i) = ctx.func
            && node.named_child_count() == 2
            && node
                .child_by_field_name("subscript")
                .is_some_and(|v| v.kind() == "identifier")
            && let Some(value) = node.child_by_field_name("value")
            && value.kind() == "identifier"
            && let Some(name) = growth::path(value, self.src)
            && node.parent().is_some_and(|p| {
                !matches!(p.kind(), "delete_statement" | "augmented_assignment")
                    && p.child_by_field_name("left") != Some(node)
            })
        {
            let uses = &mut self.functions[i].indexed;
            if uses.len() < MAX_SITES_PER_FN {
                uses.push((name.into(), here));
            } else {
                self.incomplete = true
            }
        }
        if self.lang == Lang::Python
            && let Some(i) = ctx.func
            && matches!(node.kind(), "for_in_clause" | "for_statement")
            && let Some(input) = node.child_by_field_name("right")
            && input.kind() == "identifier"
            && let Some(name) = growth::path(input, self.src)
        {
            let uses = &mut self.functions[i].iterated;
            if uses.len() < MAX_SITES_PER_FN {
                uses.push((name.into(), here))
            } else {
                self.incomplete = true
            }
        }
        if matches!(node.kind(), "binary_expression" | "comparison_operator") {
            self.comparison(node, ctx);
        }
        if let Some(i) = ctx.func
            && matches!(node.kind(), "for_in_clause" | "for_statement")
            && let Some(items) = node.child_by_field_name("right")
            && matches!(items.kind(), "list" | "tuple")
            && items.named_child_count() <= 32
            && self.functions[i].listed.len() < 32
        {
            let mut cur = items.walk();
            for id in items.named_children(&mut cur) {
                if id.kind() == "identifier" && id.byte_range().len() <= MAX_NAME_CHARS {
                    let name = self.text(id).to_owned();
                    self.functions[i].listed.push(name)
                }
            }
        }
        if matches!(
            node.kind(),
            "match_arm"
                | "switch_case"
                | "switch_default"
                | "case_clause"
                | "except_clause"
                | "catch_clause"
                | "finally_clause"
        ) {
            return Plan::Same(Rc::new(Ctx {
                region: node.start_byte() as u32 + 1,
                choice: None,
                ..(**ctx).clone()
            }));
        }
        match self.lang.role(node.kind()) {
            Role::Comment => Plan::Skip,
            Role::Function | Role::Closure => self.enter_function(node, ctx),
            Role::Call => {
                self.call(node, ctx);
                Plan::Same(ctx.clone())
            }
            Role::Macro => {
                self.rust_macro(node, ctx);
                Plan::Same(ctx.clone())
            }
            Role::Guard(fields) => {
                if node.kind() == "let_declaration"
                    && node.child_by_field_name("alternative").is_none()
                {
                    return Plan::Same(ctx.clone());
                }
                self.site(ctx, |f| &mut f.guards, here);
                if ctx.exits
                    && let Some(i) = ctx.func
                    && self.functions[i].decisions.len() < MAX_SITES_PER_FN
                    && let Some(decision) =
                        conditions::observe(node, ctx, &self.functions[i], self.src)
                {
                    self.functions[i].decisions.push(decision);
                }
                let mut inner = (**ctx).clone();
                if inner.guards.len() >= MAX_CALL_GUARDS {
                    self.incomplete = true;
                    inner.guards.remove(0);
                }
                inner.guards.push(here);
                Plan::Split {
                    inner: Rc::new(inner),
                    outer: ctx.clone(),
                    fields,
                }
            }
            Role::Loop => {
                self.site(ctx, |f| &mut f.loops, here);
                if ctx.exits
                    && let Some(i) = ctx.func
                    && self.functions[i].loops.len() <= MAX_SITES_PER_FN
                    && !self.incomplete
                {
                    self.alternatives.loop_site(i, node, self.src);
                    if let Some(visit) = work::visit(node, self.src) {
                        self.functions[i].visits.push(visit);
                    }
                    if let Some(work) = work::loop_body(node, self.src) {
                        self.functions[i].work.push(work)
                    }
                    if let Some(fact) = growth::observe(node, self.src) {
                        self.functions[i].growth.push(fact);
                    } else if let Some(pass) = growth::pass(node, self.src) {
                        self.functions[i].passes.push(pass);
                    }
                }
                let inner = Ctx {
                    loop_line: Some(here),
                    ..(**ctx).clone()
                };
                Plan::Split {
                    inner: Rc::new(inner),
                    outer: ctx.clone(),
                    fields: &["body"],
                }
            }
            Role::Return => {
                if ctx.exits && !self.is_tail(node, ctx.body) {
                    self.site(ctx, |f| &mut f.exits, here);
                }
                Plan::Same(ctx.clone())
            }
            Role::Throw => {
                if ctx.exits {
                    self.site(ctx, |f| &mut f.exits, here);
                }
                Plan::Same(ctx.clone())
            }
            Role::Try => {
                if ctx.exits {
                    // The `?` sits at the end of a possibly multi-line chain.
                    self.site(ctx, |f| &mut f.exits, line(node.end_position()));
                }
                Plan::Same(ctx.clone())
            }
            Role::AssertStmt => {
                self.site(ctx, |f| &mut f.assertions, here);
                if let Some(actual) = node.named_child(0) {
                    self.assert_input(ctx, actual.byte_range());
                }
                Plan::Same(ctx.clone())
            }
            Role::Literal => {
                self.literal(node);
                Plan::Same(ctx.clone())
            }
            Role::Other => Plan::Same(ctx.clone()),
        }
    }

    /// Records a line in a per-function site list, respecting the cap.
    fn site(&mut self, ctx: &Ctx, list: impl Fn(&mut Function) -> &mut Vec<u32>, at: u32) {
        let Some(f) = ctx.func.and_then(|i| self.functions.get_mut(i)) else {
            return;
        };
        let sites = list(f);
        if sites.len() >= MAX_SITES_PER_FN {
            self.incomplete = true;
        } else {
            sites.push(at);
        }
    }

    // Loop comparisons use function indices. Even a parameterless Lua
    // chunk needs its own entry before we visit any declared functions.
    fn push_function(&mut self, node: Node, function: Function) -> usize {
        let index = self.functions.len();
        self.alternatives.add(node, self.src);
        self.functions.push(function);
        index
    }

    fn enter_function(&mut self, node: Node, ctx: &Rc<Ctx>) -> Plan {
        let named = if let Some(title) = self.test_callbacks.remove(&node.id()) {
            Some((title, true))
        } else {
            self.function_name(node).map(|name| {
                let is_test = self.is_test_function(node, &name);
                (name, is_test)
            })
        };
        let body = node.child_by_field_name("body");
        let Some((name, is_test)) = named.filter(|_| body.is_some() || self.lang == Lang::Lua)
        else {
            if ctx.func.is_none()
                && self.lang.is_js()
                && !self.test_path
                && let Some(callback) = bindings::callback(node, self.src)
            {
                if self.callbacks.len() < MAX_FUNCTIONS {
                    self.callbacks.push(callback)
                } else {
                    self.incomplete = true
                }
            }
            // Anonymous: calls belong to the enclosing function, returns do not.
            return Plan::Same(Rc::new(Ctx {
                exits: false,
                region: node.start_byte() as u32 + 1,
                choice: None,
                ..(**ctx).clone()
            }));
        };
        if self.functions.len() >= MAX_FUNCTIONS {
            self.incomplete = true;
            return Plan::Same(Rc::new(Ctx {
                exits: false,
                ..(**ctx).clone()
            }));
        }
        if self.lang != Lang::Rust {
            let names = work::builtin_parameters(node, self.src);
            if !names.is_empty() {
                self.builtin_params.insert(self.functions.len(), names);
            }
        }
        let owner = self.enclosing_type(node);
        let lexical_params = if self.lang == Lang::Python {
            bindings::parameters(node, self.src).or_else(|| forms::parameters(node, self.src))
        } else {
            None
        };
        let mut function = Function {
            keyword_only: lexical_params
                .as_deref()
                .and_then(|names| bindings::keyword_only(node, names)),
            lexical_params,
            handoff: result_use::observe(node, self.src, self.lang).map(Box::new),
            selection_form: if self.lang == Lang::Python {
                forms::selection(node, self.src).map(Box::new)
            } else {
                None
            },
            forwarding: if self.lang == Lang::Python {
                outputs::forwarding(node, self.src).unwrap_or_default()
            } else {
                vec![]
            },
            name,
            collection: if self.lang.is_js() {
                keys::collection(node, self.src).map(Box::new)
            } else {
                None
            },
            signature: if self.lang == Lang::Lua {
                lua::signature(node, self.src)
            } else {
                bindings::signature(node, self.lang, self.src, owner.is_some())
            }
            .map(Box::new),
            owner,
            step: growth::step(node, self.src).map(Box::new),
            flow: boundary::flow(node, self.src, self.lang).map(Box::new),
            work: if self.lang == Lang::Lua {
                lua::output(node, self.src)
            } else {
                work::output(node, self.src)
            }
            .into_iter()
            .collect(),
            start: start_line(node),
            end: line(node.end_position()),
            is_test,
            ..Function::default()
        };
        if self.lang == Lang::Rust {
            self.setup
                .observe(node, self.src, self.functions.len(), &function);
            demand::observe(node, self.src, &mut function)
        }
        function.ordered_input = after_call::ordered_input(node, self.lang, self.src, &function);
        let receiver = state::receiver(node, self.lang, &function, self.src);
        if !is_test
            && node.byte_range().len() <= 32768
            && function.signature.as_ref().is_some_and(|sig| sig.instance)
            && (self.lang == Lang::Python || receiver.is_some())
        {
            // Both comparisons use the same bounded list of direct statements.
            let rows = node.child_by_field_name("body").and_then(setup::statements);
            let i = self.functions.len();
            self.parts
                .observe(node, self.src, i, &function, self.lang, rows.as_deref());
            if self.lang == Lang::Python
                && let Some(block) = rows
            {
                self.policies.observe(&block, self.src, i, &function);
            }
        }
        if let Some(sig) = &function.signature
            && let [input] = sig.parameters.as_slice()
            && !sig.instance
            && !is_test
        {
            views::observe(
                node,
                self.src,
                input,
                self.functions.len(),
                &mut self.field_sources,
            );
        }
        if let Some(scope) = receiver {
            self.state.methods.push((scope, self.functions.len()));
        }
        if self.lang == Lang::Lua {
            self.lua.starts.push(node.start_byte());
        }
        let index = self.push_function(node, function);
        Plan::Same(Rc::new(Ctx {
            func: Some(index),
            receiver,
            test_params: if is_test {
                node.child_by_field_name("parameters")
                    .or_else(|| node.child_by_field_name("parameter"))
                    .map(|n| n.byte_range())
            } else {
                None
            },
            body: body.map(|b| b.id()),
            guards: Vec::new(),
            loop_line: None,
            region: 0,
            choice: None,
            exits: true,
        }))
    }

    fn enclosing_type(&self, node: Node) -> Option<String> {
        if self.lang == Lang::Lua {
            return lua::identity(node, self.src)?.0.map(str::to_owned);
        }
        if self.lang == Lang::CSharp {
            return csharp::owner(node, self.src);
        }
        let mut parent = node.parent()?;
        // Decorators preserve the lexical owner. Signature resolution still
        // rejects a wrapped callable, which may have arbitrary dispatch.
        if self.lang == Lang::Python && parent.kind() == "decorated_definition" {
            parent = parent.parent()?;
        }
        if matches!(parent.kind(), "declaration_list" | "block" | "class_body") {
            parent = parent.parent()?;
        }
        if self.lang == Lang::Rust && matches!(parent.kind(), "impl_item" | "trait_item") {
            return self.rust_parent(node).filter(|name| !name.is_empty());
        }
        let field = match parent.kind() {
            "impl_item" => "type",
            "trait_item" | "class_declaration" | "class_definition" | "class" => "name",
            _ => return None,
        };
        let name = self
            .text(parent.child_by_field_name(field)?)
            .split('<')
            .next()?
            .trim();
        (!name.is_empty()
            && name.len() <= MAX_NAME_CHARS
            && name.chars().all(|c| c == '_' || c.is_alphanumeric()))
        .then(|| name.into())
    }

    fn function_name(&self, node: Node) -> Option<String> {
        if self.lang == Lang::Lua {
            return Some(lua::identity(node, self.src)?.1.to_owned());
        }
        if let Some(name) = node.child_by_field_name("name") {
            return Some(compact(self.text(name), MAX_NAME_CHARS));
        }
        if !self.lang.is_js() {
            return None;
        }
        // Anonymous JS function bound to a name.
        let parent = node.parent()?;
        let target = match parent.kind() {
            "variable_declarator" | "public_field_definition" => parent.child_by_field_name("name"),
            "field_definition" => parent.child_by_field_name("property"),
            "pair" => parent.child_by_field_name("key"),
            "assignment_expression" => parent
                .child_by_field_name("left")
                .map(|left| left.child_by_field_name("property").unwrap_or(left)),
            _ => None,
        }?;
        let simple = matches!(
            target.kind(),
            "identifier" | "property_identifier" | "private_property_identifier"
        );
        simple.then(|| compact(self.text(target), MAX_NAME_CHARS))
    }

    fn is_test_function(&self, node: Node, name: &str) -> bool {
        match self.lang {
            Lang::Rust => self.has_rust_test_attribute(node),
            Lang::Python => self.test_path && name.starts_with("test"),
            Lang::CSharp => csharp::test(node, self.src) || self.test_path,
            Lang::Lua => self.test_path || name.starts_with("test_"),
            _ => false,
        }
    }

    fn has_rust_test_attribute(&self, node: Node) -> bool {
        let mut prev = node.prev_named_sibling();
        while let Some(n) = prev {
            match n.kind() {
                "attribute_item" => {
                    let path = n
                        .named_child(0)
                        .and_then(|attr| attr.named_child(0))
                        .map(|p| self.text(p));
                    if path.is_some_and(lang::is_test_attribute) {
                        return true;
                    }
                }
                k if lang::is_comment(k) => {}
                _ => return false,
            }
            prev = n.prev_named_sibling();
        }
        false
    }

    fn is_tail(&self, node: Node, body: Option<usize>) -> bool {
        let stmt = match node.parent() {
            Some(p) if p.kind() == "expression_statement" => p,
            _ => node,
        };
        if stmt.parent().map(|p| p.id()) != body || body.is_none() {
            return false;
        }
        let mut next = stmt.next_named_sibling();
        for _ in 0..MAX_TAIL_SCAN {
            match next {
                None => return true,
                Some(n) if lang::is_comment(n.kind()) => next = n.next_named_sibling(),
                Some(_) => return false,
            }
        }
        false
    }

    /// Final callee name node and lexical receiver, if the callee is a plain path.
    fn callee<'t>(&self, mut f: Node<'t>) -> Option<(Node<'t>, Option<String>)> {
        for _ in 0..4 {
            let (name, receiver) = match f.kind() {
                "identifier" => return Some((f, None)),
                "generic_function" => {
                    f = f.child_by_field_name("function")?;
                    continue;
                }
                "field_expression" => (
                    f.child_by_field_name("field")?,
                    f.child_by_field_name("value"),
                ),
                "scoped_identifier" => (
                    f.child_by_field_name("name")?,
                    f.child_by_field_name("path"),
                ),
                "attribute" => (
                    f.child_by_field_name("attribute")?,
                    f.child_by_field_name("object"),
                ),
                "member_expression" => (
                    f.child_by_field_name("property")?,
                    f.child_by_field_name("object"),
                ),
                "dot_index_expression" | "method_index_expression" if self.lang == Lang::Lua => (
                    f.child_by_field_name("field")
                        .or_else(|| f.child_by_field_name("method"))?,
                    f.child_by_field_name("table"),
                ),
                "member_access_expression" if self.lang == Lang::CSharp => (
                    f.child_by_field_name("name")?,
                    f.child_by_field_name("expression"),
                ),
                _ => return None,
            };
            let receiver = receiver.map(|r| compact(self.text(r), MAX_NAME_CHARS));
            return Some((name, receiver));
        }
        None
    }

    fn call(&mut self, node: Node, ctx: &Ctx) {
        if matches!(self.lang, Lang::TypeScript | Lang::Tsx)
            && let Some(fact) = platform::observe(node, self.src)
        {
            if self.array_uses.len() < MAX_SITES_PER_FN {
                self.array_uses.push(fact)
            } else {
                self.incomplete = true
            }
        }
        let func_field = if node.kind() == "new_expression" {
            "constructor"
        } else if self.lang == Lang::Lua {
            "name"
        } else {
            "function"
        };
        let Some(callee) = node.child_by_field_name(func_field) else {
            return;
        };
        let Some((name_node, receiver)) = self.callee(callee) else {
            return;
        };
        let name = compact(self.text(name_node), MAX_NAME_CHARS);
        let at = start_line(name_node);
        let arg_nodes: Vec<Node> = node
            .child_by_field_name("arguments")
            .map(|a| {
                if a.kind() == "generator_expression" {
                    vec![a]
                } else {
                    named_args(a).collect()
                }
            })
            .unwrap_or_default();

        if (self.lang.is_js() || self.lang == Lang::Lua && self.test_path)
            && lang::is_test_registrar(&name, receiver.as_deref())
        {
            self.register_test_callback(&arg_nodes);
        }
        if self.lang == Lang::Python
            && let Some(id) = ctx.func
        {
            self.alias_write(id, callee, &name, &arg_nodes);
        }
        if lang::is_assertion(&name, receiver.as_deref())
            || self.lang == Lang::Lua
                && receiver
                    .as_deref()
                    .is_some_and(|r| r.starts_with("assert."))
            || self.lang == Lang::CSharp && receiver.as_deref() == Some("Assert")
        {
            self.site(ctx, |f| &mut f.assertions, at);
            let actual = if self.lang == Lang::CSharp {
                csharp::assertion_input(&name, &arg_nodes)
            } else if self.lang == Lang::Lua
                && matches!(name.as_str(), "equal" | "equals" | "same" | "near")
            {
                arg_nodes.get(1).copied()
            } else {
                arg_nodes.first().copied()
            };
            if let Some(actual) = actual {
                self.assert_input(ctx, actual.byte_range());
            }
        } else {
            self.check_call(ctx, name_node.start_byte(), &name);
        }
        let args = arg_nodes
            .iter()
            .take(MAX_ARGS)
            .map(|a| compact(self.text(*a), MAX_ARG_CHARS))
            .collect();
        let named = if self.lang == Lang::Python {
            outputs::keywords(&arg_nodes, self.src)
        } else if self.lang == Lang::CSharp && arg_nodes.iter().any(|n| !csharp::positional(*n)) {
            Some(Box::new(crate::facts::KeywordArgs::Unsupported))
        } else {
            None
        };
        self.result_use(node, ctx);
        let qualified = callee.kind() == "scoped_identifier"
            || callee
                .child_by_field_name("function")
                .is_some_and(|f| f.kind() == "scoped_identifier");
        let returned = node.parent().is_some_and(|parent| {
            if self.lang == Lang::Lua {
                return parent.kind() == "expression_list"
                    && growth::only(parent) == Some(node)
                    && parent
                        .parent()
                        .is_some_and(|n| n.kind() == "return_statement");
            }
            matches!(
                parent.kind(),
                "return_statement" | "return_expression" | "arrow_expression_clause"
            ) || self.lang == Lang::Rust
                && parent.kind() == "block"
                && node.next_sibling().is_some_and(|next| next.kind() == "}")
        });
        let construction = (self.lang == Lang::Python && returned)
            .then(|| bindings::construction(node, receiver.as_deref()?, self.src))
            .flatten();
        let receiver_changed = receiver.as_deref() == Some("self")
            && ctx
                .func
                .and_then(|i| self.receiver_writes.get(&i))
                .is_some_and(|written| written.contains("*") || written.contains(name.as_str()));
        if self.lang == Lang::Rust
            && let Some(id) = ctx.func
            && self.functions[id].calls.len() < MAX_CALLS_PER_FN
        {
            if receiver.is_none() {
                self.scopes
                    .call(id, self.functions[id].calls.len(), name_node.start_byte());
            } else if matches!(name.as_str(), "push" | "pop") {
                self.ranges
                    .observe(node, self.src, id, &self.functions[id], &name);
            }
        }
        let assigned = node.parent().is_some_and(|p| {
            matches!(
                p.kind(),
                "let_declaration" | "assignment" | "variable_declarator"
            ) && p
                .child_by_field_name("value")
                .or_else(|| p.child_by_field_name("right"))
                == Some(node)
        });
        if ctx.exits
            && ctx.region == 0
            && let (Some(id), Some(body)) = (ctx.func, ctx.body)
            && self.functions[id].calls.len() < 32
        {
            // Rust's ? can carry the successful value to a direct local
            // or exit with an error. Preserve the exit, and do not turn
            // the call into an unconditional statement for other queries.
            let index = self.functions[id].calls.len();
            let success = node
                .parent()
                .filter(|n| n.kind() == "try_expression" && growth::only(*n) == Some(node));
            if (assigned || success.is_some())
                && let Some(local) = result_use::assigned(success.unwrap_or(node), body, self.src)
            {
                self.assigned_results.push((id, index, local));
            }
            if let Some(wrapper) = success
                && let Some(parent) = wrapper.parent()
                && parent.kind() == "expression_statement"
                && growth::only(parent) == Some(wrapper)
                && parent.parent().is_some_and(|n| n.id() == body)
            {
                self.try_statements.insert((id, index));
            }
        }
        if arg_nodes.len() == 2
            && receiver.is_none()
            && ctx.exits
            && ctx.region == 0
            && let (Some(id), Some(body)) = (ctx.func, ctx.body)
            && self.functions[id].shared_reads.len() < MAX_ARGS
            && let Some(read) =
                result_use::shared_read(node, &arg_nodes, body, self.src, &self.functions[id].calls)
        {
            self.functions[id].shared_reads.push(read);
        }
        let range_input = if (returned || assigned)
            && let Some(i) = ctx.func
            && ctx.exits
            && !self.functions[i].is_test
            && self.functions[i].calls.len() < MAX_CALLS_PER_FN
        {
            self.inputs
                .observe(self.lang, self.src, node, &arg_nodes, i, &self.functions[i])
        } else {
            None
        };
        self.push_call(
            ctx,
            Call {
                after_call: ctx.body.and_then(|body| {
                    after_call::observe(node, body, &arg_nodes, self.lang, self.src).map(Box::new)
                }),
                implicit_self: callee.kind() == "method_index_expression",
                range_input,
                receiver_changed,
                name,
                line: at,
                method_binding: if self.lang == Lang::Python && receiver.is_none() {
                    result_use::method_binding(node, self.src).map(Box::new)
                } else {
                    None
                },
                consumption: if self.lang == Lang::Python
                    && !matches!(
                        named.as_deref(),
                        Some(
                            crate::facts::KeywordArgs::Unsupported
                                | crate::facts::KeywordArgs::Wide { .. }
                        )
                    ) {
                    outputs::consumption(node, self.src).map(Box::new)
                } else {
                    None
                },
                named,
                chained: if self.lang == Lang::Python {
                    forms::chained(node, self.src).map(Box::new)
                } else {
                    None
                },
                standalone: if self.lang == Lang::Python {
                    outputs::statement(node, self.src)
                } else {
                    node.parent().is_some_and(|s| {
                        s.kind() == "expression_statement"
                            && s.parent().map(|b| b.id()) == ctx.body
                            && growth::only(s) == Some(node)
                    })
                },
                receiver_alias: construction.as_ref().and_then(|c| c.1),
                construction: construction.map(|c| Box::new(c.0)),
                receiver,
                args,
                qualified,
                returned,
                assigned,
                ..Default::default()
            },
        );
    }

    fn register_test_callback(&mut self, args: &[Node]) {
        let Some(first) = args.first() else { return };
        if !matches!(first.kind(), "string" | "template_string") {
            return;
        }
        let Some(callback) = args.last().filter(|a| {
            matches!(
                a.kind(),
                "arrow_function" | "function_expression" | "function" | "function_definition"
            )
        }) else {
            return;
        };
        let title = self
            .literal_text(*first)
            .map(|(t, _)| text::truncate(&t, MAX_NAME_CHARS))
            .unwrap_or_default();
        self.test_callbacks.insert(callback.id(), title);
    }

    fn push_call(&mut self, ctx: &Ctx, call: Call) {
        let Some(f) = ctx.func.and_then(|i| self.functions.get_mut(i)) else {
            return;
        };
        if f.calls.len() >= MAX_CALLS_PER_FN {
            self.incomplete = true;
            return;
        }
        f.calls.push(Call {
            guards: ctx.guards.clone(),
            loop_line: ctx.loop_line,
            deferred: !ctx.exits,
            region: ctx.region,
            choice: ctx.choice,
            ..call
        });
    }

    /// Records a Rust macro as a call named `name!`, plus call-shaped tokens
    /// inside its token tree (Tree-sitter leaves macro bodies unparsed).
    fn rust_macro(&mut self, node: Node, ctx: &Ctx) {
        let Some(path) = node.child_by_field_name("macro") else {
            return;
        };
        let (name_node, receiver) = match path.kind() {
            "scoped_identifier" => match path.child_by_field_name("name") {
                Some(n) => (
                    n,
                    path.child_by_field_name("path")
                        .map(|p| compact(self.text(p), MAX_NAME_CHARS)),
                ),
                None => return,
            },
            _ => (path, None),
        };
        let tree = children(node)
            .into_iter()
            .map(|(n, _)| n)
            .find(|n| n.kind() == "token_tree");
        let name = self.text(name_node).to_string();
        let at = start_line(name_node);
        let args = tree.map(|t| self.split_token_args(t)).unwrap_or_default();
        self.macro_site(ctx, &name, receiver.as_deref(), at);
        if let Some(tokens) = tree
            && lang::is_assertion(&name, receiver.as_deref())
        {
            // A Rust assertion's trailing format arguments are diagnostics.
            let end = children(tokens)
                .into_iter()
                .find(|(n, _)| n.kind() == ",")
                .map_or(tokens.end_byte(), |(n, _)| n.start_byte());
            self.assert_input(ctx, tokens.start_byte()..end);
        }
        self.push_call(
            ctx,
            Call {
                name: format!("{name}!"),
                line: at,
                receiver,
                args,
                qualified: true,
                ..Default::default()
            },
        );
        if let Some(tree) = tree {
            self.scan_token_tree(tree, ctx);
        }
    }

    fn macro_site(&mut self, ctx: &Ctx, name: &str, receiver: Option<&str>, at: u32) {
        if lang::is_assertion(name, receiver) {
            self.site(ctx, |f| &mut f.assertions, at);
        }
        if ctx.exits && lang::is_exit_macro(name) {
            self.site(ctx, |f| &mut f.exits, at);
        }
    }

    /// Finds `path(args)`, `recv.method(args)` and `name!(args)` patterns in a
    /// token tree, iteratively, and records them in source order.
    fn scan_token_tree(&mut self, root: Node, ctx: &Ctx) {
        // (start byte, name, line, receiver, args)
        type Pending = (usize, String, u32, Option<String>, Vec<String>, bool);
        let mut found: Vec<Pending> = Vec::new();
        let mut stack = vec![root];
        while let Some(tree) = stack.pop() {
            let kids: Vec<Node> = children(tree).into_iter().map(|(n, _)| n).collect();
            self.nodes += kids.len();
            if self.nodes > MAX_NODES {
                self.incomplete = true;
                return;
            }
            for (i, kid) in kids.iter().enumerate() {
                if kid.kind() != "token_tree" {
                    continue;
                }
                stack.push(*kid);
                let Some(call) = self.token_call(&kids, i) else {
                    continue;
                };
                let (name_idx, is_macro) = call;
                let name_node = kids[name_idx];
                let raw = self.text(name_node);
                let receiver = self.token_receiver(&kids, name_idx);
                let at = start_line(name_node);
                if is_macro {
                    self.macro_site(ctx, raw, receiver.as_deref(), at);
                } else if lang::is_assertion(raw, receiver.as_deref()) {
                    self.site(ctx, |f| &mut f.assertions, at);
                }
                let name = if is_macro {
                    format!("{raw}!")
                } else {
                    raw.to_string()
                };
                let args = self.split_token_args(*kid);
                let qualified = name_idx > 0 && kids[name_idx - 1].kind() == "::";
                found.push((name_node.start_byte(), name, at, receiver, args, qualified));
            }
        }
        found.sort_by_key(|f| f.0);
        for (start, name, at, receiver, args, qualified) in found {
            self.check_call(ctx, start, &name);
            self.push_call(
                ctx,
                Call {
                    name,
                    line: at,
                    receiver,
                    args,
                    qualified,
                    ..Default::default()
                },
            );
        }
    }

    /// For token tree `kids[i]`, returns the index of the callee identifier and
    /// whether it is a macro.
    fn token_call(&self, kids: &[Node], i: usize) -> Option<(usize, bool)> {
        let prev = kids.get(i.checked_sub(1)?)?;
        if prev.kind() == "!" {
            let name = i.checked_sub(2)?;
            return lang::is_rust_path_token(kids[name].kind()).then_some((name, true));
        }
        let parenthesized = kids[i].child(0).is_some_and(|d| d.kind() == "(");
        if !parenthesized || prev.kind() != "identifier" {
            return None;
        }
        let text = self.text(*prev);
        if lang::is_rust_keyword(text) {
            return None;
        }
        // `fn name(...)` inside a macro body is a definition, not a call.
        if i >= 2 && self.text(kids[i - 2]) == "fn" {
            return None;
        }
        Some((i - 1, false))
    }

    /// Lexical `a.b` / `a::b` prefix before the callee token.
    fn token_receiver(&self, kids: &[Node], name: usize) -> Option<String> {
        let mut start = None;
        let mut j = name;
        while j >= 2
            && matches!(kids[j - 1].kind(), "." | "::")
            && lang::is_rust_path_token(kids[j - 2].kind())
        {
            start = Some(j - 2);
            j -= 2;
        }
        let from = kids[start?].start_byte();
        let to = kids[name - 1].start_byte();
        Some(compact(self.src.get(from..to)?, MAX_NAME_CHARS))
    }

    /// Splits a delimited token tree on top-level commas.
    fn split_token_args(&self, tree: Node) -> Vec<String> {
        let kids: Vec<Node> = children(tree).into_iter().map(|(n, _)| n).collect();
        if kids.len() < 2 {
            return Vec::new();
        }
        let inner = &kids[1..kids.len() - 1];
        let mut args = Vec::new();
        let mut start: Option<usize> = None;
        let mut end = 0usize;
        for kid in inner {
            if args.len() >= MAX_ARGS {
                return args;
            }
            if kid.kind() == "," {
                if let Some(s) = start.take() {
                    args.push(compact(self.src.get(s..end).unwrap_or(""), MAX_ARG_CHARS));
                }
                continue;
            }
            if lang::is_comment(kid.kind()) {
                continue;
            }
            start.get_or_insert(kid.start_byte());
            end = kid.end_byte();
        }
        if let Some(s) = start.filter(|_| args.len() < MAX_ARGS) {
            args.push(compact(self.src.get(s..end).unwrap_or(""), MAX_ARG_CHARS));
        }
        args
    }

    fn literal(&mut self, node: Node) {
        if self.lang == Lang::Python && self.is_docstring(node) {
            return;
        }
        let Some((content, raw)) = self.literal_text(node) else {
            return;
        };
        if content.trim().is_empty() {
            return;
        }
        if self.literals.len() >= MAX_LITERALS {
            self.incomplete = true;
            return;
        }
        let content = if raw {
            content
        } else {
            text::unescape_quotes(&content)
        };
        self.literals.push(Literal {
            line: start_line(node),
            text: text::truncate(&content, MAX_LITERAL_CHARS),
        });
    }

    /// Python string statements (docstrings and bare strings) are documentation.
    fn is_docstring(&self, node: Node) -> bool {
        let mut parent = node.parent();
        if parent.is_some_and(|p| p.kind() == "concatenated_string") {
            parent = parent.and_then(|p| p.parent());
        }
        parent.is_some_and(|p| p.kind() == "expression_statement" && p.named_child_count() == 1)
    }

    /// Literal body (bounded) and whether it is a raw string.
    fn literal_text(&self, node: Node) -> Option<(String, bool)> {
        let raw = self.text(node);
        // Bound work on huge literals before unescaping.
        let bound = |s: &str| text::truncate(s, MAX_LITERAL_CHARS * 2);
        if self.lang == Lang::Lua {
            return Some((
                bound(self.text(node.child_by_field_name("content")?)),
                raw.starts_with('['),
            ));
        }
        match node.kind() {
            "raw_string_literal" => Some((bound(text::between_quotes(raw, &['"'])?), true)),
            "string_literal" => Some((bound(text::between_quotes(raw, &['"'])?), false)),
            "template_string" => Some((bound(text::between_quotes(raw, &['`'])?), false)),
            "string" if self.lang == Lang::Python => {
                let open = node.child(0).filter(|c| c.kind() == "string_start")?;
                let close = node
                    .child(node.child_count().checked_sub(1)?)
                    .filter(|c| c.kind() == "string_end")?;
                let body = self.src.get(open.end_byte()..close.start_byte())?;
                let is_raw = self.text(open).contains(['r', 'R']);
                Some((bound(body), is_raw))
            }
            "string" => Some((bound(text::between_quotes(raw, &['"', '\''])?), false)),
            _ => None,
        }
    }
}
