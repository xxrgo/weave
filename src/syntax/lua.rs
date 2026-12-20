//! Lexical Lua observations. Only a chunk's explicit return can publish a
//! binding. Never load the module or consult the host's package.path.
use super::{
    Ctx, MAX_ARGS, MAX_NAME_CHARS, MAX_SITES_PER_FN, Node, Role, Walker,
    growth::{code, only, peel},
    start_line,
    work::field,
};
use crate::facts::{Demand, Function, Import, LuaFile, Signature, Stage, Syntax, Work};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Bindings {
    pub(super) starts: Vec<usize>,
    hidden: BTreeSet<(usize, String)>,
    script: Option<usize>,
    scoped: BTreeMap<usize, Vec<Import>>,
    aliases: Vec<(String, String)>,
    mutated: BTreeSet<String>,
    alternate_return: bool,
}

pub(super) fn role(kind: &str) -> Role {
    match kind {
        "function_declaration" | "function_definition" => Role::Function,
        "function_call" => Role::Call,
        "if_statement" | "elseif_statement" => Role::Guard(&["consequence", "alternative"]),
        "for_statement" | "while_statement" | "repeat_statement" => Role::Loop,
        "return_statement" => Role::Return,
        "string" => Role::Literal,
        _ => Role::Other,
    }
}

pub(super) fn test_path(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with("_spec.lua")
        || path
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|n| n.starts_with("spec_"))
}

fn id<'s>(node: Node, src: &'s str) -> Option<&'s str> {
    (node.kind() == "identifier" && node.byte_range().len() <= MAX_NAME_CHARS)
        .then(|| code(node, src))
}

fn chunk(n: Node) -> bool {
    n.parent().is_some_and(|p| p.kind() == "chunk")
}

fn assignment(n: Node) -> Option<(Node, Node)> {
    if n.kind() != "assignment_statement" {
        return None;
    }
    let mut c = n.walk();
    let mut parts = n.named_children(&mut c).filter(|p| !p.is_extra());
    Some((parts.next()?, parts.next()?))
}

fn bound_value(n: Node) -> Option<Node> {
    let list = n.parent()?;
    if list.kind() != "expression_list" || only(list)? != n {
        return None;
    }
    let assign = list.parent()?;
    let (vars, _) = assignment(assign)?;
    let parent = assign.parent()?;
    (chunk(assign) || parent.kind() == "variable_declaration" && chunk(parent)).then_some(())?;
    only(vars)
}

/// A named function, a single assignment or a literal field. An anonymous
/// callback passed to a function has no such binding.
pub(super) fn identity<'s>(node: Node, src: &'s str) -> Option<(Option<&'s str>, &'s str)> {
    let name = if node.kind() == "function_declaration" {
        chunk(node).then_some(())?;
        field(node, "name")?
    } else if let Some(target) = bound_value(node) {
        target
    } else if let Some(ret) = node.parent().and_then(|n| n.parent())
        && ret.kind() == "return_statement"
        && chunk(ret)
        && only(only(ret)?)? == node
    {
        return Some((None, "return"));
    } else {
        let entry = node.parent()?;
        let table = entry.parent()?;
        if entry.kind() != "field"
            || table.kind() != "table_constructor"
            || field(entry, "value")? != node
        {
            return None;
        }
        let name = field(entry, "name")?;
        if entry.child(0)? != name {
            return None;
        }
        if let Some(binding) = bound_value(table) {
            return Some((Some(id(binding, src)?), id(name, src)?));
        }
        let ret = table.parent()?.parent()?;
        if ret.kind() == "return_statement" && chunk(ret) {
            return Some((Some("return"), id(name, src)?));
        }
        return None;
    };
    match name.kind() {
        "identifier" => Some((None, id(name, src)?)),
        "dot_index_expression" | "method_index_expression" => Some((
            Some(id(field(name, "table")?, src)?),
            id(field(name, "field").or_else(|| field(name, "method"))?, src)?,
        )),
        _ => None,
    }
}

pub(super) fn signature(node: Node, src: &str) -> Option<Signature> {
    let params = field(node, "parameters")?;
    if params.named_child_count() >= MAX_ARGS {
        return None;
    }
    let mut c = params.walk();
    let parameters = params
        .named_children(&mut c)
        .filter(|p| !p.is_extra())
        .map(|p| id(p, src).map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let instance = field(node, "name").is_some_and(|n| n.kind() == "method_index_expression");
    Some(Signature {
        parameters,
        instance,
        exported: false,
        defaults: vec![],
        invoked: None,
    })
}

fn required<'s>(n: Node, src: &'s str) -> Option<&'s str> {
    if n.kind() != "function_call" || id(field(n, "name")?, src)? != "require" {
        return None;
    }
    let arg = only(field(n, "arguments")?)?;
    if arg.kind() != "string" || arg.byte_range().len() > 194 {
        return None;
    }
    let path = code(field(arg, "content")?, src);
    path.split(['.', '/'])
        .all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        })
        .then_some(path)
}

fn import(n: Node, src: &str, name: &str) -> Option<Import> {
    let (call, remote) = if n.kind() == "dot_index_expression" {
        (
            field(n, "table")?,
            Some(id(field(n, "field")?, src)?.to_owned()),
        )
    } else {
        (n, None)
    };
    Some(Import {
        local: name.into(),
        origin: Some(required(call, src)?.into()),
        line: start_line(n),
        remote,
        namespace: None,
        require: true,
    })
}

fn table_alias<'s>(n: Node, src: &'s str) -> Option<(&'s str, &'s str, &'s str)> {
    let (lhs, rhs) = assignment(n)?;
    let key = only(lhs)?;
    if key.kind() != "dot_index_expression" {
        return None;
    }
    Some((
        id(field(key, "table")?, src)?,
        id(field(key, "field")?, src)?,
        id(only(rhs)?, src)?,
    ))
}

/// Recognize a pair of nested traversals only for explicit collection
/// iterators. The value binding is the second variable, never the key.
pub(super) fn iteration<'s>(n: Node, src: &'s str) -> Option<(&'s str, &'s str)> {
    let clause = field(n, "clause")?;
    if clause.kind() != "for_generic_clause" {
        return None;
    }
    let names = clause.named_child(0)?;
    if names.named_child_count() != 2 {
        return None;
    }
    let item = id(names.named_child(1)?, src)?;
    let call = only(clause.named_child(1)?)?;
    if call.kind() != "function_call"
        || !matches!(id(field(call, "name")?, src)?, "pairs" | "ipairs")
    {
        return None;
    }
    let seq = only(field(call, "arguments")?)?;
    Some((item, super::growth::path(seq, src)?))
}

/// Lua sequences start at one. Index zero is an ordinary table key.
pub(super) fn output(n: Node, src: &str) -> Option<Work> {
    let body = if n.kind() == "chunk" {
        n
    } else {
        field(n, "body")?
    };
    if body.named_child_count() > 128 || body.byte_range().len() > 32768 {
        return None;
    }
    let mut cursor = body.walk();
    let mut rows = body
        .named_children(&mut cursor)
        .filter(|r| !r.is_extra() && r.kind() != "empty_statement");
    let mut last = rows.next()?;
    let mut prev = None;
    for row in rows {
        prev = Some(last);
        last = row
    }
    if last.kind() != "return_statement" {
        return None;
    }
    let expr = peel(only(only(last)?)?)?;
    let (value, demand) = if expr.kind() == "bracket_index_expression" {
        if code(field(expr, "field")?, src) != "1" {
            return None;
        }
        (
            field(expr, "table")?,
            Some((start_line(expr), Demand::First)),
        )
    } else {
        (expr, None)
    };
    if value.kind() == "function_call" && demand.is_some() {
        let name = field(value, "name")?;
        let leaf = field(name, "field")
            .or_else(|| field(name, "method"))
            .unwrap_or(name);
        return Some(Work::Output {
            stage: Stage::Call(id(leaf, src)?.into()),
            line: start_line(leaf),
            demand,
        });
    }
    let sort = prev?;
    if sort.kind() != "function_call" || code(field(sort, "name")?, src) != "table.sort" {
        return None;
    }
    let args = field(sort, "arguments")?;
    if !(1..=2).contains(&args.named_child_count())
        || id(args.named_child(0)?, src)? != id(value, src)?
    {
        return None;
    }
    Some(Work::Output {
        stage: Stage::Order,
        line: start_line(sort),
        demand,
    })
}

impl Walker<'_> {
    fn lua_mutation(&mut self, var: Node) {
        if self.lua.mutated.len() >= MAX_SITES_PER_FN {
            self.incomplete = true;
            return;
        }
        let mut base = var;
        for _ in 0..8 {
            let Some(table) = field(base, "table") else {
                break;
            };
            base = table;
        }
        let Some(name) = id(base, self.src) else {
            return;
        };
        // A write to M.version does not replace M.pick. An unknown key
        // or a change to a loader can invalidate all of the table's uses.
        if var.kind() == "dot_index_expression"
            && field(var, "table") == Some(base)
            && !matches!(name, "package" | "_ENV" | "_G")
            && let Some(key) = field(var, "field").and_then(|v| id(v, self.src))
        {
            self.lua.mutated.insert(format!("{name}.{key}"));
        } else {
            self.lua.mutated.insert(name.into());
        }
    }

    /// A nested body is not an immediate call. It can still write a
    /// captured module binding. Scan only negative evidence within it.
    fn lua_nested_writes(&mut self, node: Node) {
        let mut cursor = node.walk();
        loop {
            self.nodes += 1;
            if self.nodes > super::MAX_NODES {
                self.incomplete = true;
                return;
            }
            let n = cursor.node();
            match n.kind() {
                "assignment_statement"
                    if n.parent()
                        .is_none_or(|p| p.kind() != "variable_declaration") =>
                {
                    if let Some((vars, _)) = assignment(n) {
                        let mut c = vars.walk();
                        for target in vars.named_children(&mut c) {
                            self.lua_mutation(target)
                        }
                    }
                }
                "function_declaration" if n.child(0).is_some_and(|t| t.kind() != "local") => {
                    if let Some(name) = field(n, "name") {
                        self.lua_mutation(name)
                    }
                }
                "function_call"
                    if field(n, "name")
                        .is_some_and(|v| matches!(self.text(v), "rawset" | "setmetatable")) =>
                {
                    if let Some(arg) = field(n, "arguments").and_then(|a| a.named_child(0)) {
                        self.lua_mutation(arg)
                    }
                }
                _ => (),
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return;
                }
            }
        }
    }

    /// A Lua file can be an executable chunk. Expose its final statements
    /// after declarations without creating a second owner for method ranges.
    pub(super) fn lua_script(&mut self, root: Node) -> Option<(usize, Rc<Ctx>)> {
        if root.named_child_count() > MAX_SITES_PER_FN {
            return None;
        }
        let mut cursor = root.walk();
        let mut start = None;
        let mut last_decl = 0;
        let mut end = 0;
        for n in root.named_children(&mut cursor).filter(|n| !n.is_extra()) {
            end = super::line(n.end_position());
            let value = match n.kind() {
                "variable_declaration" => only(n).and_then(assignment).and_then(|(_, v)| only(v)),
                "assignment_statement" => assignment(n).and_then(|(_, v)| only(v)),
                "return_statement" => only(n).and_then(only),
                _ => None,
            };
            if n.kind() == "function_declaration"
                || value.is_some_and(|v| {
                    matches!(v.kind(), "function_definition" | "table_constructor")
                })
            {
                if identity(n, self.src).is_some_and(|(_, name)| name == "chunk") {
                    return None;
                }
                start = None;
                last_decl = end;
                continue;
            }
            if n.kind() == "function_call"
                && self.test_path
                && field(n, "name")
                    .is_some_and(|v| matches!(self.text(v), "describe" | "it" | "test" | "specify"))
            {
                return None;
            }
            if matches!(
                n.kind(),
                "function_call"
                    | "for_statement"
                    | "if_statement"
                    | "while_statement"
                    | "repeat_statement"
                    | "do_statement"
            ) || value
                .is_some_and(|v| v.kind() == "function_call" && required(v, self.src).is_none())
            {
                start.get_or_insert(n);
            }
        }
        let first = start?;
        if last_decl >= start_line(first) {
            return None;
        }
        let function = Function {
            name: "chunk".into(),
            start: start_line(first),
            end,
            is_test: self.test_path,
            signature: Some(Box::new(Signature {
                parameters: vec![],
                instance: false,
                exported: false,
                invoked: None,
                defaults: vec![],
            })),
            work: output(root, self.src).into_iter().collect(),
            ..Default::default()
        };
        let index = self.push_function(root, function);
        self.lua.script = Some(index);
        self.lua.starts.push(first.start_byte());
        Some((
            first.start_byte(),
            Rc::new(Ctx {
                func: Some(index),
                body: Some(root.id()),
                exits: true,
                ..Ctx::default()
            }),
        ))
    }

    fn lua_write(&mut self, n: Node, ctx: &Ctx) {
        let mut target = n;
        for _ in 0..8 {
            if let Some(base) = field(target, "table") {
                target = base
            } else {
                break;
            }
        }
        if let Some(name) = id(target, self.src) {
            if ctx.func.is_some() {
                self.write_target(n, target, ctx);
            } else if self.module_writes.len() < MAX_SITES_PER_FN {
                self.module_writes.insert(name.into());
            } else {
                self.incomplete = true
            }
        }
    }

    pub(super) fn lua_skip(&mut self, n: Node, ctx: &Ctx) -> bool {
        match n.kind() {
            "return_statement"
                if !chunk(n) && (ctx.func.is_none() || ctx.func == self.lua.script) =>
            {
                self.lua.alternate_return = true;
            }
            "function_call"
                if field(n, "name")
                    .is_some_and(|v| matches!(self.text(v), "rawset" | "setmetatable")) =>
            {
                if let Some(arg) = field(n, "arguments")
                    .and_then(|a| a.named_child(0))
                    .and_then(|v| id(v, self.src))
                {
                    if self.lua.mutated.len() >= MAX_SITES_PER_FN {
                        self.incomplete = true
                    } else {
                        self.lua.mutated.insert(arg.into());
                    }
                }
            }
            "function_declaration" if !chunk(n) => {
                if let Some(name) = field(n, "name") {
                    self.lua_write(name, ctx)
                }
                self.lua_nested_writes(n);
                return true;
            }
            "function_definition"
                if identity(n, self.src).is_none()
                    && !self.test_callbacks.contains_key(&n.id()) =>
            {
                // Let a test suite register its cases, but never mix a
                // deferred callback's work into the enclosing operation.
                if self.test_path
                    && ctx.func.is_none()
                    && n.parent()
                        .and_then(|a| a.parent())
                        .and_then(|c| field(c, "name"))
                        .is_some_and(|v| self.text(v) == "describe")
                {
                    return false;
                }
                self.lua_nested_writes(n);
                return true;
            }
            "variable_list" => {
                let Some(parent) = n.parent() else {
                    return false;
                };
                if parent.kind() == "assignment_statement" {
                    if let Some((var, value)) =
                        assignment(parent).and_then(|(a, b)| Some((only(a)?, only(b)?)))
                        && let Some(local) = id(var, self.src)
                    {
                        if let Some(alias) = id(value, self.src) {
                            if self.lua.aliases.len() >= MAX_SITES_PER_FN {
                                self.incomplete = true
                            } else {
                                self.lua.aliases.push((local.into(), alias.into()));
                            }
                        }
                        if let Some(i) = ctx.func
                            && Some(i) != self.lua.script
                            && let Some(decl) = parent.parent()
                            && decl.kind() == "variable_declaration"
                            && decl.parent().map(|p| p.id()) == ctx.body
                            && let Some(b) = import(value, self.src, local)
                        {
                            if self.functions[i]
                                .calls
                                .iter()
                                .any(|call| call.receiver.as_ref().unwrap_or(&call.name) == local)
                            {
                                self.lua.hidden.insert((i, local.into()));
                            }
                            let imports = self.lua.scoped.entry(i).or_default();
                            if imports.len() >= 64 {
                                self.incomplete = true
                            } else {
                                imports.push(b)
                            }
                            return false;
                        }
                    }
                    if parent
                        .parent()
                        .is_some_and(|p| p.kind() == "variable_declaration" && chunk(p))
                    {
                        return false;
                    }
                    if chunk(parent)
                        && assignment(parent)
                            .and_then(|(_, v)| only(v))
                            .is_some_and(|v| {
                                v.kind() == "function_definition" && identity(v, self.src).is_some()
                            })
                    {
                        return false;
                    }
                    if chunk(parent) && table_alias(parent, self.src).is_some() {
                        return false;
                    }
                }
                let mut c = n.walk();
                for var in n.named_children(&mut c).filter(|v| !v.is_extra()) {
                    if parent.kind() == "assignment_statement"
                        && parent
                            .parent()
                            .is_some_and(|p| p.kind() != "variable_declaration")
                    {
                        self.lua_mutation(var);
                        if var.kind() == "dot_index_expression" {
                            continue;
                        }
                    }
                    self.lua_write(var, ctx)
                }
            }
            "for_numeric_clause" => {
                if let Some(var) = field(n, "name") {
                    self.lua_write(var, ctx)
                }
            }
            _ => (),
        }
        false
    }
}

fn exported_fields(table: Node, owner: &str, src: &str, lua: &mut LuaFile) -> Option<()> {
    if table.named_child_count() > MAX_SITES_PER_FN {
        return None;
    }
    let mut c = table.walk();
    let mut keys = BTreeSet::new();
    for entry in table.named_children(&mut c).filter(|v| !v.is_extra()) {
        let key = field(entry, "name")?;
        if entry.child(0)? != key {
            return None;
        }
        let name = id(key, src)?;
        if !keys.insert(name) {
            return None;
        }
        let value = field(entry, "value")?;
        let target = match value.kind() {
            "function_definition" => format!("{owner}::{name}"),
            "identifier" => id(value, src)?.into(),
            "dot_index_expression" => format!(
                "{}::{}",
                id(field(value, "table")?, src)?,
                id(field(value, "field")?, src)?
            ),
            _ => continue,
        };
        if lua
            .exports
            .insert(name.into(), (target, start_line(entry)))
            .is_some()
        {
            return None;
        }
    }
    Some(())
}

/// Gather only chunk-level bindings. Competing declarations and assignments
/// remain negative evidence even when one has the expected spelling.
impl Bindings {
    pub(super) fn finish(mut self, root: Node, src: &str, sy: &mut Syntax) {
        // Defining a method on an alias writes through to the original table.
        // The same syntax on a fresh local table is a declaration.
        let owners = sy
            .functions
            .iter()
            .filter_map(|f| f.owner.as_ref())
            .collect::<BTreeSet<_>>();
        for (alias, _) in &self.aliases {
            if owners.contains(alias) {
                self.mutated.insert(alias.clone());
            }
        }
        sy.masked.extend(self.mutated);
        let mut lua = LuaFile {
            hidden: self.hidden,
            script: self.script,
            scoped: self.scoped,
            ..Default::default()
        };
        let mut constructors = BTreeMap::new();
        let mut aliases = Vec::new();
        let mut declared = BTreeSet::new();
        let mut visible_after = BTreeMap::new();
        let mut c = root.walk();
        if root.named_child_count() > MAX_SITES_PER_FN {
            sy.incomplete = true;
            return;
        }
        for node in root.named_children(&mut c).filter(|n| !n.is_extra()) {
            if let Some((table, name, target)) = table_alias(node, src) {
                if lua.tables.contains_key(table) {
                    aliases.push((table, name, target, start_line(node)))
                } else {
                    sy.masked.insert(table.into());
                }
            }
            if node.kind() == "function_declaration"
                && let Some((None, name)) = identity(node, src)
            {
                if !declared.insert(name) {
                    sy.masked.insert(name.into());
                }
                if node.child(0).is_some_and(|c| c.kind() == "local") {
                    visible_after.insert(name, node.start_byte());
                    lua.locals.insert(name.into());
                }
            }
            if node.kind() == "variable_declaration"
                && let Some((vars, values)) = only(node).and_then(assignment)
            {
                if vars.named_child_count() > 64 {
                    sy.incomplete = true;
                    return;
                }
                let mut v = vars.walk();
                for (index, var) in vars
                    .named_children(&mut v)
                    .filter(|v| !v.is_extra())
                    .enumerate()
                {
                    let Some(name) = id(var, src) else { continue };
                    visible_after.insert(name, node.end_byte());
                    if !declared.insert(name) {
                        sy.masked.insert(name.into());
                    }
                    let value = values.named_child(index as u32);
                    if let Some(n) = value
                        && vars.named_child_count() == values.named_child_count()
                    {
                        if n.kind() == "table_constructor" {
                            lua.tables.insert(name.into(), start_line(node));
                            constructors.insert(name, n);
                        } else if let Some(binding) = import(n, src, name) {
                            if sy.imports.len() >= MAX_SITES_PER_FN {
                                sy.incomplete = true;
                                return;
                            }
                            sy.imports.push(binding);
                        } else if n.kind() == "function_definition" {
                            lua.locals.insert(name.into());
                        }
                    }
                    if matches!(name, "table" | "require" | "ipairs" | "pairs" | "_ENV") {
                        sy.masked.insert(name.into());
                    }
                }
            }
            if node.kind() == "return_statement"
                && let Some(value) = only(node).and_then(only)
            {
                let line = start_line(node);
                if let Some(name) = id(value, src) {
                    if let Some(table) = constructors.get(name) {
                        lua.returned_table = Some((name.into(), line));
                        if exported_fields(*table, name, src, &mut lua).is_none() {
                            sy.masked.insert(name.into());
                        }
                        for &(owner, key, target, at) in &aliases {
                            if name == owner
                                && lua
                                    .exports
                                    .insert(key.into(), (target.into(), at))
                                    .is_some()
                            {
                                sy.masked.insert(name.into());
                            }
                        }
                    } else {
                        lua.exports.insert(String::new(), (name.into(), line));
                    }
                } else if value.kind() == "function_definition" {
                    lua.exports.insert(String::new(), ("return".into(), line));
                } else if value.kind() == "table_constructor"
                    && exported_fields(value, "return", src, &mut lua).is_none()
                {
                    lua.exports.clear();
                }
            }
        }
        if self.alternate_return {
            lua.returned_table = None;
            lua.exports.clear();
        }
        // Propagate writes through short local alias chains in either order.
        let changed_tables = sy
            .masked
            .iter()
            .filter_map(|n| n.split_once('.').map(|(base, _)| base.to_owned()))
            .collect::<BTreeSet<_>>();
        for depth in 0..8 {
            let count = sy.masked.len();
            for (alias, source) in &self.aliases {
                if sy.masked.contains(alias) || changed_tables.contains(alias) {
                    sy.masked.insert(source.clone());
                }
            }
            if sy.masked.len() == count {
                break;
            }
            if depth == 7 {
                sy.incomplete = true;
            }
        }

        // A cached module may be assigned to several local names. A write
        // through one of them can replace the field used by another.
        let imports = || sy.imports.iter().chain(lua.scoped.values().flatten());
        let mut changed_modules = BTreeSet::new();
        for binding in imports() {
            if (changed_tables.contains(&binding.local)
                || sy.masked.contains(&binding.local)
                || owners.contains(&binding.local))
                && let Some(path) = &binding.origin
            {
                changed_modules.insert(path);
            }
        }
        for binding in imports() {
            if binding
                .origin
                .as_ref()
                .is_some_and(|n| changed_modules.contains(n))
            {
                sy.masked.insert(binding.local.clone());
            }
        }
        for (index, f) in sy.functions.iter_mut().enumerate() {
            if Some(index) != lua.script {
                for call in &f.calls {
                    let name = call.receiver.as_ref().unwrap_or(&call.name);
                    if visible_after
                        .get(name.as_str())
                        .is_some_and(|at| *at > self.starts[index])
                    {
                        lua.hidden.insert((index, name.clone()));
                    }
                }
            }
            let shadow = |name: &str| {
                sy.masked.contains(name)
                    || declared.contains(name)
                    || f.signature
                        .as_ref()
                        .is_none_or(|sig| sig.parameters.iter().any(|p| p == name))
                    || f.writes.iter().any(|(_, n)| n == name)
            };
            if shadow("table") || shadow("_ENV") || sy.masked.contains("table.sort") {
                f.work.retain(|w| {
                    !matches!(
                        w,
                        Work::Output {
                            stage: Stage::Order,
                            ..
                        }
                    )
                });
            }
            if shadow("ipairs") || shadow("pairs") || shadow("_ENV") {
                f.growth.clear();
            }
        }
        if declared.contains("require")
            || ["require", "_ENV", "package", "_G"]
                .iter()
                .any(|n| sy.masked.contains(*n))
        {
            for i in sy
                .imports
                .iter_mut()
                .chain(lua.scoped.values_mut().flatten())
            {
                i.origin = None;
            }
        }
        sy.lua = Some(Box::new(lua));
    }
}
