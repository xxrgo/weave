//! Follow an unpack into the very next test. Only the first statement on
//! either path can supply evidence. No searching past a write or a call.
use super::{
    Lang, MAX_ARGS, Node,
    growth::{code, first, only, path, peel},
    start_line,
    work::{callee, field},
};
use crate::facts::{BranchUse, ResultBranch};

fn next(stmt: Node) -> Option<Node> {
    let mut n = stmt;
    for _ in 0..8 {
        n = n.next_named_sibling()?;
        if !n.is_extra() {
            return Some(n);
        }
    }
    None
}

fn position(n: Node, names: &[&str], src: &str) -> Option<usize> {
    (n.kind() == "identifier").then_some(())?;
    names.iter().position(|&s| s == code(n, src))
}

// No calls, short-circuit expressions or comparisons of two results.
// Inspect the shape of constants without retaining their text.
fn scalar(n: Node) -> bool {
    match n.kind() {
        "identifier" | "integer" | "integer_literal" | "float" | "float_literal" | "number"
        | "true" | "false" | "boolean_literal" | "none" | "null" | "undefined"
        | "string_literal" | "char_literal" => true,
        "string" => {
            n.child_count() <= 8
                && (0..n.named_child_count()).all(|i| {
                    n.named_child(i as u32).is_some_and(|c| {
                        matches!(
                            c.kind(),
                            "string_start"
                                | "string_content"
                                | "string_end"
                                | "string_fragment"
                                | "escape_sequence"
                        )
                    })
                })
        }
        "unary_operator" | "unary_expression" => only(n).is_some_and(|v| {
            matches!(
                v.kind(),
                "integer" | "number" | "integer_literal" | "float" | "float_literal"
            )
        }),
        _ => false,
    }
}

fn test(n: Node, names: &[&str], src: &str) -> Option<u8> {
    let n = peel(n)?;
    let bit = |v| position(v, names, src).map_or(0, |i| 1 << i);
    match n.kind() {
        "identifier" => Some(bit(n)),
        "not_operator" | "unary_expression"
            if matches!(n.child(0)?.kind(), "not" | "!")
                && peel(only(n)?)?.kind() == "identifier" =>
        {
            Some(bit(peel(only(n)?)?))
        }
        "comparison_operator" | "binary_expression"
            if n.child_count() == 3
                && matches!(
                    n.child(1)?.kind(),
                    "==" | "!=" | "===" | "!==" | "is" | "is not" | "<" | "<=" | ">" | ">="
                ) =>
        {
            let a = peel(n.child(0)?)?;
            let b = peel(n.child(2)?)?;
            if !scalar(a) || !scalar(b) || bit(a) != 0 && bit(b) != 0 {
                return None;
            }
            Some(bit(a) | bit(b))
        }
        _ => None,
    }
}

fn parts(n: Node) -> bool {
    matches!(
        n.kind(),
        "tuple" | "expression_list" | "tuple_expression" | "array" | "array_expression"
    )
}

// On a direct return/assignment count only exposed identifiers. On a
// call count only direct arguments. No deferred expressions or spreads.
fn positions(n: Node, names: &[&str], src: &str, args: bool) -> Option<u8> {
    let bit = |v| position(v, names, src).map_or(0, |i| 1 << i);
    if !args && !parts(n) {
        return (n.kind() == "identifier").then(|| bit(n));
    }
    if n.child_count() as usize > 2 * MAX_ARGS + 4 {
        return None;
    }
    let mut used = 0;
    let mut walk = n.walk();
    for part in n.named_children(&mut walk).filter(|p| !p.is_extra()) {
        let v = if args && part.kind() == "keyword_argument" {
            field(part, "value")?
        } else {
            part
        };
        let v = peel(v)?;
        if scalar(v) {
            used |= bit(v);
        } else if args
            && matches!(
                v.kind(),
                "subscript" | "subscript_expression" | "index_expression"
            )
            && v.named_child_count() == 2
            && v.named_child(0)?.kind() == "identifier"
            && scalar(v.named_child(1)?)
        {
            // A simple lookup can accompany a direct argument, but the
            // value of that lookup isn't itself an unpacked output.
        } else {
            return None;
        }
    }
    Some(used)
}

fn independent_target(n: Node, names: &[&str], src: &str) -> bool {
    let plain = |v: Node| v.kind() == "identifier" && position(v, names, src).is_none();
    if plain(n) {
        return true;
    }
    if !matches!(n.kind(), "pattern_list" | "tuple_pattern" | "array_pattern")
        || n.child_count() as usize > 2 * MAX_ARGS + 4
    {
        return false;
    }
    let mut walk = n.walk();
    n.named_children(&mut walk).all(plain)
}

struct Use {
    line: u32,
    action: BranchUse,
    positions: u8,
    exits: bool,
}

// A Rust block can be used for its effects alone. Follow at most one
// tail if/else to the function body, stopping at a semicolon or later work.
fn returns_tail(mut n: Node) -> Option<()> {
    for _ in 0..2 {
        let block = n.parent()?;
        if block.kind() != "block" || next(n).is_some() {
            return None;
        }
        let mut parent = block.parent()?;
        if parent.kind() == "function_item" {
            return Some(());
        }
        if parent.kind() == "else_clause" {
            parent = parent.parent()?;
        }
        if parent.kind() != "if_expression" {
            return None;
        }
        n = parent;
        if n.parent()?.kind() == "expression_statement" {
            let stmt = n.parent()?;
            if stmt.end_byte() != n.end_byte() {
                return None;
            }
            n = stmt;
        }
    }
    None
}

fn usage(n: Node, names: &[&str], src: &str, lang: Lang) -> Option<Use> {
    if lang.is_js() && n.kind() == "statement_block" {
        // Even a later declaration can shadow a name throughout the block.
        only(n)?;
    }
    let n = first(n)?;
    let exits = matches!(n.kind(), "return_statement" | "return_expression");
    let (value, direct) = match n.kind() {
        "return_statement" | "return_expression" => (only(n)?, BranchUse::Return),
        "assignment" | "assignment_expression" => {
            if !independent_target(field(n, "left")?, names, src) {
                return None;
            }
            (field(n, "right")?, BranchUse::Assign)
        }
        // Only a tail expression, never a discarded call with a semicolon.
        _ if lang == Lang::Rust && returns_tail(n).is_some() => (n, BranchUse::Return),
        _ => return None,
    };
    let value = peel(value)?;
    let (action, positions) = if let Some(function) = callee(value) {
        let name = path(function, src)?;
        if names.contains(&name.split('.').next()?) {
            return None;
        }
        (
            BranchUse::Pass(name.into()),
            positions(field(value, "arguments")?, names, src, true)?,
        )
    } else {
        (direct, positions(value, names, src, false)?)
    };
    Some(Use {
        line: start_line(value),
        action,
        positions,
        exits,
    })
}

pub(super) fn observe(
    stmt: Node,
    names: &[&str],
    src: &str,
    site: (usize, usize),
    lang: Lang,
) -> Option<ResultBranch> {
    let after = next(stmt)?;
    let branch = peel(after)?;
    if !matches!(branch.kind(), "if_statement" | "if_expression") {
        return None;
    }
    let condition = field(branch, "condition")?;
    let gate = test(condition, names, src)?;
    if gate.count_ones() != 1 {
        return None;
    }
    let yes = usage(field(branch, "consequence")?, names, src, lang)?;
    let mut other = if let Some(alt) = field(branch, "alternative") {
        if alt.kind() != "else_clause" {
            return None;
        }
        only(alt)?
    } else if yes.exits {
        peel(next(after)?)?
    } else {
        return None;
    };
    // After an early return, a second independent test can select
    // one use. It says nothing about the other arms of that test.
    if matches!(other.kind(), "if_statement" | "if_expression") {
        if test(field(other, "condition")?, names, src)? != 0 {
            return None;
        }
        other = field(other, "consequence")?;
    }
    let other = usage(other, names, src, lang)?;
    let shared = yes.positions & other.positions & !gate;
    if shared == 0
        || yes.action == other.action
        || !matches!(yes.action, BranchUse::Pass(_)) && !matches!(other.action, BranchUse::Pass(_))
    {
        return None;
    }
    Some(ResultBranch {
        site,
        width: names.len(),
        tested: gate.trailing_zeros() as usize,
        condition: start_line(condition),
        shared,
        yes: (yes.line, yes.action),
        other: (other.line, other.action),
    })
}
