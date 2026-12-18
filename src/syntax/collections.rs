//! Relate an iteration's source to the work done in its body. Each
//! observation stays within a syntax tree and a bounded lexical scope.
use super::{
    Node,
    growth::{code, member, method, only, pair, path, peel},
    start_line,
    work::{callee, field, inspect_call, ordered, predicate},
};
use crate::facts::{Action, Work};

// A method called contains or erase does not establish a linear sequence.
// Accept a simple typed parameter, never a suffix of another identifier.
pub(super) fn sequence(n: Node, name: &str, src: &str) -> bool {
    fn declared(mut n: Node, name: &str, src: &str) -> Option<bool> {
        for _ in 0..24 {
            if matches!(
                n.kind(),
                "function_item"
                    | "function_definition"
                    | "function_declaration"
                    | "method_definition"
                    | "arrow_function"
            ) {
                let params = field(n, "parameters")
                    .or_else(|| field(field(n, "declarator")?, "parameters"))?;
                let mut c = params.walk();
                for p in params.named_children(&mut c).take(24) {
                    let Some(mut id) = field(p, "pattern")
                        .or_else(|| field(p, "declarator"))
                        .or_else(|| p.named_child(0))
                    else {
                        continue;
                    };
                    if matches!(id.kind(), "reference_declarator" | "pointer_declarator") {
                        id = only(id)?
                    }
                    if path(id, src) != Some(name) {
                        continue;
                    }
                    let typ = field(p, "type")?;
                    if typ.byte_range().len() > 256 {
                        return None;
                    }
                    let ty = code(typ, src).split_whitespace().collect::<String>();
                    let ty = ty.trim_start_matches('&').trim_start_matches("mut");
                    return Some(
                        ty.starts_with("Vec<")
                            || ty.starts_with('[')
                            || ty.starts_with("std::vector<")
                            || ty == "list"
                            || ty.starts_with("list[")
                            || ty.starts_with("List[")
                            || ty.starts_with("tuple["),
                    );
                }
                return None;
            }
            if matches!(
                n.kind(),
                "lambda" | "lambda_expression" | "closure_expression"
            ) {
                return None;
            }
            n = n.parent()?;
        }
        None
    }
    declared(n, name, src).unwrap_or(false)
}

pub(super) fn callback(expr: Node, src: &str) -> Option<Work> {
    let expr = peel(expr)?;
    let (action, subject, body) = match expr.kind() {
        "list_comprehension" | "set_comprehension" | "generator_expression" => {
            if expr.named_child_count() != 3 {
                return None;
            }
            let clause = expr.named_child(1)?;
            let input = path(field(clause, "right")?, src)?;
            let var = path(field(clause, "left")?, src)?;
            let condition = only(expr.named_child(2)?)?;
            let (left, right) = pair(condition, "in").or_else(|| pair(condition, "not in"))?;
            let seq = path(right, src)?;
            if seq == input || seq == var || path(left, src)? != var || !sequence(expr, seq, src) {
                return None;
            }
            (Action::Search, seq, condition)
        }
        "call_expression" => {
            let (input, name, args) = method(expr, src)?;
            if !matches!(
                name,
                "filter" | "map" | "some" | "every" | "find" | "forEach" | "any" | "all"
            ) {
                return None;
            }
            let (var, body) = predicate(only(args)?)?;
            let mut body = peel(body)?;
            if matches!(body.kind(), "unary_expression" | "not_operator") {
                body = peel(only(body)?)?
            }
            let (action, subject) = inspect_call(body, src, path(var, src)?, input)?;
            if !matches!(
                action,
                Action::Search | Action::Predicate(_) | Action::Wait | Action::PerItem
            ) {
                return None;
            }
            (action, subject, body)
        }
        _ => return None,
    };
    Some(Work::Loop {
        outer: start_line(expr),
        line: start_line(body),
        action,
        subject: subject.to_owned(),
    })
}

fn draining<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    let mut test = peel(field(n, "condition")?)?;
    if let Some((lhs, rhs)) = pair(test, ">")
        .or_else(|| pair(test, "!="))
        .or_else(|| pair(test, "!=="))
    {
        if code(rhs, src) != "0" {
            return None;
        }
        test = lhs;
    }
    if matches!(test.kind(), "unary_expression" | "not_operator")
        && code(test.child(0)?, src) == "!"
    {
        let (obj, m, args) = method(only(test)?, src)?;
        return (matches!(m, "is_empty" | "empty") && args.named_child_count() == 0).then_some(obj);
    }
    if let Some((obj, m)) = member(test)
        && code(m, src) == "length"
    {
        return path(obj, src);
    }
    if let Some(call) = callee(test) {
        if code(call, src) == "len" {
            return path(only(field(test, "arguments")?)?, src);
        }
        let (obj, m, args) = method(test, src)?;
        return (matches!(m, "len" | "size") && args.named_child_count() == 0).then_some(obj);
    }
    path(test, src)
}

fn removes_front(node: Node, src: &str, seq: &str) -> Option<bool> {
    let (receiver, m, args) = method(node, src)?;
    if receiver != seq {
        return None;
    }
    Some(match m {
        "shift" => args.named_child_count() == 0,
        "pop" => node.kind() == "call" && code(only(args)?, src) == "0",
        "remove" => code(only(args)?, src) == "0" && sequence(node, seq, src),
        "erase" => {
            let (other, begin, empty) = method(only(args)?, src)?;
            other == seq
                && matches!(begin, "begin" | "cbegin")
                && empty.named_child_count() == 0
                && sequence(node, seq, src)
        }
        _ => false,
    })
}

pub(super) fn drain(node: Node, src: &str) -> Option<Work> {
    let seq = draining(node, src)?;
    let mut cursor = field(node, "body")?.walk();
    let mut order = None;
    let mut removal = None;
    for _ in 0..256 {
        let n = cursor.node();
        match n.kind() {
            "break_statement"
            | "break_expression"
            | "return_statement"
            | "return_expression"
            | "yield_expression"
            | "function_definition" => return None,
            "call" | "call_expression" => {
                if ordered(n, src) == Some(seq) {
                    order = Some(start_line(n))
                }
                if removes_front(n, src, seq) == Some(true) {
                    removal = Some(start_line(n))
                }
            }
            "assignment" | "assignment_expression"
                if field(n, "left").and_then(|x| path(x, src)) == Some(seq) =>
            {
                return None;
            }
            _ => {}
        }
        if !matches!(
            n.kind(),
            "lambda_expression"
                | "closure_expression"
                | "arrow_function"
                | "lambda"
                | "while_statement"
                | "while_expression"
                | "for_expression"
                | "for_statement"
                | "for_in_statement"
                | "for_range_loop"
        ) && cursor.goto_first_child()
        {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                let line = removal?;
                return Some(Work::Loop {
                    outer: start_line(node),
                    line,
                    action: Action::Drain(order.filter(|at| *at <= line)),
                    subject: seq.into(),
                });
            }
        }
    }
    None
}

/// Establish a monotone prefix of the very sequence that bounds the loop.
/// A moving lower bound, other input or constant endpoint defeats this fact.
pub(super) fn prefix(node: Node, src: &str) -> Option<Work> {
    if node.kind() != "for_statement" {
        return None;
    }
    let index = path(field(node, "left")?, src)?;
    let range = field(node, "right")?;
    if code(callee(range)?, src) != "range" {
        return None;
    }
    let length = only(field(range, "arguments")?)?;
    if code(callee(length)?, src) != "len" {
        return None;
    }
    let input = path(only(field(length, "arguments")?)?, src)?;
    let mut c = field(node, "body")?.walk();
    for _ in 0..128 {
        let n = c.node();
        if n.kind() == "call"
            && let Some(f) = callee(n)
            && code(f, src) == "sum"
            && let Some(part) = field(n, "arguments").and_then(only)
            && part.kind() == "subscript"
            && path(field(part, "value")?, src) == Some(input)
        {
            let key = field(part, "subscript")?;
            if key.kind() != "slice"
                || !code(key, src).starts_with(':')
                || key.named_child_count() != 1
            {
                return None;
            }
            let end = only(key)?;
            let literal = path(end, src) == Some(index);
            let next = end.kind() == "binary_operator"
                && end.child_count() == 3
                && end.child(1)?.kind() == "+"
                && path(end.child(0)?, src) == Some(index)
                && code(end.child(2)?, src) == "1";
            if literal || next {
                return Some(Work::Loop {
                    outer: start_line(node),
                    line: start_line(n),
                    action: Action::Overlap,
                    subject: input.to_owned(),
                });
            }
        }
        if matches!(
            n.kind(),
            "lambda"
                | "function_definition"
                | "for_statement"
                | "list_comprehension"
                | "while_statement"
        ) {
            return None;
        }
        if c.goto_first_child() {
            continue;
        }
        loop {
            if c.goto_next_sibling() {
                break;
            }
            if !c.goto_parent() {
                return None;
            }
        }
    }
    None
}
