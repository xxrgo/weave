//! A choice of stored results and a second use of one writer. Restrict the
//! join to one class or inherent impl body. No edges cross into dispatch.
use super::{
    Ctx, Lang, Node,
    growth::{code, member, only, peel},
    start_line,
    work::field,
};
use crate::facts::{FieldUse, Function, Relation, StateChoice};
use std::collections::BTreeMap;

// The offset is only a per-parse identity. Two same-named classes, or two
// impl blocks in different modules, must not exchange fields.
pub(super) fn receiver(node: Node, lang: Lang, f: &Function, src: &str) -> Option<usize> {
    f.owner.as_ref()?;
    let mut parent = node.parent()?;
    if lang == Lang::Python {
        if f.name == "__init__" || f.lexical_params.as_ref()?.first()? != "self" {
            return None;
        }
        if parent.kind() == "decorated_definition" {
            let head = src.get(parent.start_byte()..node.start_byte())?;
            if head.len() > 512 || head.contains("staticmethod") || head.contains("classmethod") {
                return None;
            }
            parent = parent.parent()?;
        }
    } else if !f.signature.as_ref()?.instance {
        return None;
    } else if lang.is_js() {
        // A visibility modifier can precede the static keyword.
        let mut cursor = node.walk();
        if f.name == "constructor"
            || node
                .children(&mut cursor)
                .take_while(|n| !matches!(n.kind(), "formal_parameters" | "statement_block"))
                .any(|n| n.kind() == "static")
        {
            return None;
        }
    }
    let owner = parent.parent()?;
    matches!(
        owner.kind(),
        "class_definition" | "class_declaration" | "impl_item"
    )
    .then(|| owner.start_byte())
}

#[derive(Clone, Copy)]
struct Access<'a> {
    scope: usize,
    function: usize,
    name: &'a str,
    line: u32,
}

impl Access<'_> {
    fn from(self, write: Self) -> FieldUse {
        FieldUse {
            name: self.name.into(),
            writer: write.function,
            write: write.line,
            reader: self.function,
            read: self.line,
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Assign,
    Invalidate,
    Return(bool),
    Guard,
}

#[derive(Default)]
pub(super) struct Catalog<'a> {
    accesses: Vec<(Kind, Access<'a>)>,
    pub(super) methods: Vec<(usize, usize)>,
}

const LIMIT: usize = 1024;

impl<'a> Catalog<'a> {
    pub(super) fn observe(&mut self, node: Node, ctx: &Ctx, lang: Lang, src: &'a str) {
        if self.accesses.len() > LIMIT {
            return;
        }
        let (Some(scope), Some(function)) = (ctx.receiver, ctx.func) else {
            return;
        };
        let mut record = |kind, expr: Node| {
            let Some((object, name)) = member(expr) else {
                return;
            };
            if code(object, src) != if lang.is_js() { "this" } else { "self" } {
                return;
            }
            let line = start_line(name);
            let name = code(name, src);
            if !name.is_empty() && name.len() <= 72 {
                self.accesses.push((
                    kind,
                    Access {
                        scope,
                        function,
                        name,
                        line,
                    },
                ));
            }
        };
        match node.kind() {
            "assignment" | "assignment_expression" if field(node, "right").is_some() => {
                let Some(left) = field(node, "left") else {
                    return;
                };
                if lang == Lang::Python && matches!(left.kind(), "pattern_list" | "tuple_pattern") {
                    if left.named_child_count() <= 8 {
                        let mut c = left.walk();
                        for item in left.named_children(&mut c) {
                            record(Kind::Assign, item);
                        }
                    }
                } else {
                    record(Kind::Assign, left);
                }
            }
            "augmented_assignment"
            | "augmented_assignment_expression"
            | "compound_assignment_expr" => {
                if let Some(left) = field(node, "left") {
                    record(Kind::Invalidate, left);
                }
            }
            "delete_statement" | "update_expression" | "unary_expression"
                if node.kind() != "unary_expression"
                    || node.child(0).is_some_and(|op| op.kind() == "delete") =>
            {
                if let Some(target) = only(node) {
                    record(Kind::Invalidate, target);
                }
            }
            "return_statement" | "return_expression" => {
                let Some(mut expr) = only(node).and_then(peel) else {
                    return;
                };
                // A projection still reads the carrier, not necessarily its whole value.
                if expr.kind() == "subscript" || expr.kind() == "subscript_expression" {
                    let Some(value) = field(expr, if lang.is_js() { "object" } else { "value" })
                    else {
                        return;
                    };
                    expr = value;
                }
                record(Kind::Return(ctx.choice.is_some()), expr);
            }
            "field_expression"
                if lang == Lang::Rust
                    && node.parent().map(|p| p.id()) == ctx.body
                    && node.next_named_sibling().is_none() =>
            {
                record(Kind::Return(false), node);
            }
            "if_statement" | "if_expression" | "elif_clause" => {
                let Some(mut condition) = field(node, "condition").and_then(peel) else {
                    return;
                };
                if matches!(condition.kind(), "not_operator" | "unary_expression")
                    && let Some(value) = only(condition).and_then(peel)
                {
                    condition = value;
                }
                record(Kind::Guard, condition);
            }
            _ => {}
        }
    }

    pub(super) fn finish(
        self,
        lang: Lang,
        functions: &[Function],
        relations: &mut Vec<Relation>,
        rebound: impl Fn(usize) -> bool,
    ) {
        // A truncated set of producers cannot establish a unique source.
        if self.accesses.len() > LIMIT {
            return;
        }
        let choice = self
            .accesses
            .iter()
            .any(|(k, _)| matches!(k, Kind::Return(true)));
        if !choice && self.methods.len() < 2 {
            return;
        }
        let mut writes = BTreeMap::new();
        for &(kind, a) in &self.accesses {
            if matches!(kind, Kind::Assign | Kind::Invalidate) {
                writes
                    .entry((a.scope, a.name))
                    .and_modify(|v| *v = None)
                    .or_insert(matches!(kind, Kind::Assign).then_some(a));
            }
        }
        super::effects::collect(
            lang,
            &self.methods,
            functions,
            relations,
            |scope, i, field| rebound(i) || writes.contains_key(&(scope, field)),
        );
        if !choice {
            return;
        }
        let mut results = BTreeMap::<usize, Vec<_>>::new();
        let mut checks = BTreeMap::<usize, Vec<_>>::new();
        for (kind, read) in self.accesses {
            if matches!(kind, Kind::Assign | Kind::Invalidate) {
                continue;
            }
            let Some(&Some(write)) = writes.get(&(read.scope, read.name)) else {
                continue;
            };
            if write.function == read.function || rebound(read.function) || rebound(write.function)
            {
                continue;
            }
            match kind {
                Kind::Return(branch) => results
                    .entry(read.function)
                    .or_default()
                    .push((read, write, branch)),
                Kind::Guard => checks
                    .entry(write.function)
                    .or_default()
                    .push((read, write)),
                Kind::Assign | Kind::Invalidate => {}
            }
        }
        let mut left = 128;
        for (reader, choices) in results {
            if !(2..=8).contains(&choices.len()) {
                continue;
            }
            'choice: for &(result, primary, in_branch) in &choices {
                let Some(guards) = checks.get(&primary.function) else {
                    continue;
                };
                for &(alternate, second, conditional) in &choices {
                    if primary.function == second.function || !(in_branch || conditional) {
                        continue;
                    }
                    for &(guard, write) in guards {
                        if left == 0 {
                            return;
                        }
                        left -= 1;
                        if guard.function == reader
                            || guard.function == second.function
                            || result.name == guard.name
                        {
                            continue;
                        }
                        relations.push(Relation::StateChoice(Box::new(StateChoice {
                            alternate: alternate.from(second),
                            result: result.from(primary),
                            guard: guard.from(write),
                        })));
                        break 'choice;
                    }
                }
            }
        }
    }
}
