//! Preserve arm boundaries, including multi-line expressions. A literal
//! passed by one caller can inform its experiment without a project type model.
use super::{
    Ctx, Node,
    growth::{code, only, peel},
    start_line,
};
use crate::facts::{Decision, Function};

fn parameter(node: Node, f: &Function, source: &str) -> Option<(usize, bool)> {
    let condition = peel(node.child_by_field_name("condition")?)?;
    let (leaf, positive) = match condition.kind() {
        "not_operator" => (peel(only(condition)?)?, false),
        "unary_expression" if condition.child(0)?.kind() == "not" => {
            (peel(only(condition)?)?, false)
        }
        "unary_expression" | "prefix_unary_expression" if condition.child(0)?.kind() == "!" => {
            (peel(only(condition)?)?, false)
        }
        "identifier" => (condition, true),
        _ => return None,
    };
    if leaf.kind() != "identifier" || leaf.byte_range().len() > 96 {
        return None;
    }
    let params = &f.signature.as_ref()?.parameters;
    let mut slots = params
        .iter()
        .enumerate()
        .filter(|(_, p)| p.as_str() == code(leaf, source));
    let slot = slots.next()?.0;
    slots.next().is_none().then_some((slot, positive))
}

fn exits(mut arm: Node) -> bool {
    if matches!(arm.kind(), "else_clause" | "else_statement") {
        let Some(body) = only(arm) else { return false };
        arm = body;
    }
    if matches!(arm.kind(), "block" | "statement_block") {
        // A direct terminal statement still exits after earlier work.
        // Do not descend through a loop, callback or nested condition.
        let mut cursor = arm.walk();
        let Some(stmt) = arm
            .named_children(&mut cursor)
            .filter(|n| !n.is_extra())
            .last()
        else {
            return false;
        };
        arm = stmt;
    }
    peel(arm).is_some_and(|n| {
        matches!(
            n.kind(),
            "return_statement" | "return_expression" | "raise_statement" | "throw_statement"
        )
    })
}

pub(super) fn observe(
    node: Node,
    ctx: &Ctx,
    function: &Function,
    source: &str,
) -> Option<Decision> {
    if !matches!(
        node.kind(),
        "if_statement" | "if_expression" | "elif_clause" | "elseif_statement"
    ) {
        return None;
    }
    let then = node.child_by_field_name("consequence")?;
    let parent = node.parent()?;
    let container = if parent.kind() == "expression_statement" {
        parent.parent()?
    } else {
        parent
    };
    let top = Some(container.id()) == ctx.body;
    Some(Decision {
        line: start_line(node),
        condition_end: node
            .child_by_field_name("condition")
            .map(|n| n.end_position().row as u32 + 1)
            .filter(|&end| end > start_line(node)),
        then_end: then.end_position().row as u32 + 1,
        // Python elif clauses are siblings of one another. A true arm
        // skips all remaining clauses, even for a guard inside that arm.
        end: if matches!(node.kind(), "elif_clause" | "elseif_statement") {
            parent
        } else {
            node
        }
        .end_position()
        .row as u32
            + 1,
        flag: top.then(|| parameter(node, function, source)).flatten(),
        then_exits: exits(then),
        // Python has one alternative field per elif or else. A single
        // elif with an early return cannot establish an exit for all others.
        else_exits: node
            .child_by_field_name("alternative")
            .is_some_and(|n| matches!(n.kind(), "else_clause" | "else_statement") && exits(n)),
    })
}
