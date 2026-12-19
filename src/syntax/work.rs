//! Bounded structural facts about the amount of work and the amount used.
//! Keep expressions local. Binding across functions belongs to discovery.
use super::{
    Node,
    growth::{code, first, iteration, member, method, only, pair, path, peel, root},
    start_line,
};
use crate::facts::{Action, Demand, Stage, Work};

pub(super) fn field<'t>(n: Node<'t>, s: &str) -> Option<Node<'t>> {
    n.child_by_field_name(s)
}
fn ident(n: Node, src: &str) -> Option<String> {
    (n.kind() == "identifier").then_some(())?;
    Some(path(n, src)?.to_owned())
}
pub(super) fn callee<'t>(n: Node<'t>) -> Option<Node<'t>> {
    if !matches!(
        n.kind(),
        "call" | "call_expression" | "invocation_expression"
    ) {
        return None;
    }
    let f = field(n, "function")?;
    if f.kind() == "generic_function" {
        field(f, "function")
    } else {
        Some(f)
    }
}

fn demand<'t>(n: Node<'t>, src: &str) -> Option<(Node<'t>, Demand)> {
    let n = peel(n)?;
    let indexed = match n.kind() {
        "subscript" => Some((field(n, "value")?, field(n, "subscript")?)),
        "subscript_expression" => Some((
            field(n, "object").or_else(|| field(n, "argument"))?,
            field(n, "index").or_else(|| only(field(n, "indices")?))?,
        )),
        "index_expression" => Some((n.named_child(0)?, n.named_child(1)?)),
        "element_access_expression" => super::csharp::index(n),
        _ => None,
    };
    if let Some((obj, key)) = indexed {
        let text = code(key, src);
        let need = match text {
            "0" => Demand::First,
            "-1" => Demand::Last,
            _ if (key.kind() == "slice" && (text.starts_with(':') || text.starts_with("0:"))
                || key.kind() == "range_expression" && text.starts_with(".."))
                && key.named_child_count() == 1
                && matches!(
                    key.named_child(0)?.kind(),
                    "identifier" | "integer" | "integer_literal"
                ) =>
            {
                Demand::Prefix
            }
            _ => return None,
        };
        return Some((obj, need));
    }
    if n.kind() == "member_expression" && code(field(n, "property")?, src) == "length" {
        return Some((field(n, "object")?, Demand::Count));
    }
    if n.kind() == "member_access_expression"
        && matches!(code(field(n, "name")?, src), "Length" | "Count")
    {
        return Some((field(n, "expression")?, Demand::Count));
    }
    let f = callee(n)?;
    let args = field(n, "arguments")?;
    match code(f, src) {
        "len" if n.kind() == "call" => return Some((only(args)?, Demand::Count)),
        "bool" if n.kind() == "call" => return Some((only(args)?, Demand::Exists)),
        "next" if n.kind() == "call" => return Some((args.named_child(0)?, Demand::First)),
        _ => {}
    }
    let (mut obj, m) = member(f)?;
    if n.kind() == "invocation_expression" && args.named_child_count() == 0 {
        let need = match code(m, src) {
            "First" | "FirstOrDefault" => Demand::First,
            "Last" | "LastOrDefault" => Demand::Last,
            "Count" => Demand::Count,
            "Any" => Demand::Exists,
            _ => return None,
        };
        return Some((obj, need));
    }
    let need = match (code(m, src), args.named_child_count()) {
        ("first" | "front" | "next", 0) => Demand::First,
        ("last" | "back", 0) => Demand::Last,
        ("size" | "len" | "count", 0) => Demand::Count,
        ("empty" | "is_empty", 0) => Demand::Exists,
        ("slice", 2)
            if code(args.named_child(0)?, src) == "0"
                && matches!(args.named_child(1)?.kind(), "number" | "identifier") =>
        {
            Demand::Prefix
        }
        ("at" | "get", 1) if code(only(args)?, src) == "0" => Demand::First,
        ("take", 1) => Demand::Prefix,
        _ => return None,
    };
    if let Some((base, method)) = callee(obj).and_then(member)
        && matches!(code(method, src), "iter" | "into_iter")
        && field(obj, "arguments")?.named_child_count() == 0
    {
        obj = base
    }
    Some((obj, need))
}

/// Record only the written bound, never ownership, allocation or length.
pub(super) fn prefix_assignment(
    node: Node,
    f: &crate::facts::Function,
    src: &str,
) -> Option<usize> {
    let (left, rhs) = if node.kind() == "assignment_expression" {
        (field(node, "left")?, field(node, "right")?)
    } else {
        assign(node)?
    };
    if left.kind() != "identifier" || rhs.byte_range().len() > 256 {
        return None;
    }
    let right = if rhs.kind() == "reference_expression" {
        only(rhs)?
    } else {
        rhs
    };
    match right.kind() {
        "subscript" => {
            let key = field(right, "subscript")?;
            if right.named_child_count() != 2
                || key.kind() != "slice"
                || code(key, src).matches(':').count() != 1
            {
                return None;
            }
        }
        "index_expression" => (),
        "call_expression"
            if node.kind() == "assignment_expression"
                && code(member(callee(right)?)?.1, src) == "slice" => {}
        _ => return None,
    }
    let (obj, Demand::Prefix) = demand(right, src)? else {
        return None;
    };
    if obj.kind() != "identifier" || code(left, src) != code(obj, src) {
        return None;
    }
    let params = f
        .signature
        .as_ref()
        .map(|s| &s.parameters)
        .or(f.lexical_params.as_ref())?;
    params.iter().position(|p| p == code(left, src))
}

fn stage(n: Node, src: &str) -> Option<Stage> {
    let n = peel(n)?;
    if matches!(
        n.kind(),
        "list_comprehension" | "set_comprehension" | "dictionary_comprehension"
    ) {
        return Some(Stage::Materialize);
    }
    let f = callee(n)?;
    if n.kind() == "invocation_expression" {
        return match member(f) {
            Some((_, method))
                if matches!(code(method, src), "ToList" | "ToArray")
                    && field(n, "arguments")?.named_child_count() == 0 =>
            {
                Some(Stage::Materialize)
            }
            _ => ident(f, src).map(Stage::Call),
        };
    }
    let full = code(f, src);
    if n.kind() == "call" && full == "sorted" {
        return Some(Stage::Order);
    }
    if (n.kind() == "call" && matches!(full, "list" | "tuple"))
        || (f.kind() == "member_expression" && matches!(full, "Array.from" | "Array.fromAsync"))
    {
        return Some(Stage::Materialize);
    }
    if let Some((_, m)) = member(f) {
        match code(m, src) {
            "sort" | "toSorted" | "sorted" => return Some(Stage::Order),
            "collect" | "to_vec" | "toArray" | "readlines" | "fetchall" | "map" | "filter"
            | "toList"
                if f.kind() == "member_expression" || !matches!(code(m, src), "map" | "filter") =>
            {
                return Some(Stage::Materialize);
            }
            _ => {}
        }
    }
    ident(f, src).map(Stage::Call)
}

fn assign(n: Node) -> Option<(Node, Node)> {
    let n = peel(n)?;
    match n.kind() {
        "local_declaration_statement" => {
            let declaration = only(n)?;
            if declaration.kind() != "variable_declaration" || declaration.named_child_count() != 2
            {
                return None;
            }
            let var = declaration.named_child(1)?;
            if var.kind() != "variable_declarator" || var.named_child_count() != 2 {
                return None;
            }
            Some((field(var, "name")?, var.named_child(1)?))
        }
        "assignment" => Some((field(n, "left")?, field(n, "right")?)),
        "lexical_declaration" | "variable_declaration" | "declaration" => {
            assign(only(n).or_else(|| field(n, "declarator"))?)
        }
        "variable_declarator" => Some((field(n, "name")?, field(n, "value")?)),
        "let_declaration" => Some((field(n, "pattern")?, field(n, "value")?)),
        "init_declarator" => Some((field(n, "declarator")?, field(n, "value")?)),
        _ => None,
    }
}
pub(super) fn iterator_pair<'a>(args: Node, src: &'a str) -> Option<&'a str> {
    let (start, a, sa) = method(args.named_child(0)?, src)?;
    let (end, b, sb) = method(args.named_child(1)?, src)?;
    (start == end
        && matches!((a, b), ("begin", "end") | ("cbegin", "cend"))
        && sa.named_child_count() + sb.named_child_count() == 0)
        .then_some(start)
}
pub(super) fn ordered<'a>(n: Node, src: &'a str) -> Option<&'a str> {
    let n = peel(n)?;
    if n.kind() == "invocation_expression" {
        return super::csharp::ordered(n, src);
    }
    let f = callee(n)?;
    let args = field(n, "arguments")?;
    match code(f, src) {
        "std::sort" | "std::stable_sort" => iterator_pair(args, src),
        "std::ranges::sort" | "std::ranges::stable_sort" => path(args.named_child(0)?, src),
        _ => {
            let (obj, m) = member(f)?;
            matches!(
                code(m, src),
                "sort"
                    | "sort_unstable"
                    | "sort_by_key"
                    | "sort_unstable_by_key"
                    | "sort_by"
                    | "sort_unstable_by"
            )
            .then_some(())?;
            path(obj, src)
        }
    }
}

pub(super) fn builtin(s: &str) -> bool {
    matches!(
        s,
        "sorted" | "list" | "tuple" | "len" | "bool" | "next" | "Array"
    )
}

pub(super) fn builtin_parameters(node: Node, src: &str) -> Vec<String> {
    let Some(params) = field(node, "parameters").or_else(|| field(node, "parameter")) else {
        return Vec::new();
    };
    if params.kind() == "identifier" && builtin(code(params, src)) {
        return vec![code(params, src).into()];
    }
    let mut c = params.walk();
    params
        .named_children(&mut c)
        .take(64)
        .filter_map(|p| {
            let id = field(p, "pattern")
                .or_else(|| field(p, "name"))
                .or_else(|| p.named_child(0))
                .unwrap_or(p);
            builtin(code(id, src)).then(|| code(id, src).into())
        })
        .collect()
}

/// Follow a returned expression or the immediately preceding producer.
/// A reordered binding, extra statement or unrelated variable breaks it.
pub(super) fn output(node: Node, src: &str) -> Option<Work> {
    let body = field(node, "body")?;
    let block = matches!(
        body.kind(),
        "block" | "statement_block" | "compound_statement"
    );
    let (prev, last) = if block {
        if body.named_child_count() > 128 {
            return None;
        }
        let mut cur = body.walk();
        let mut statements = body.named_children(&mut cur).filter(|x| !x.is_extra());
        let mut last = statements.next()?;
        let mut prev = None;
        for child in statements {
            prev = Some(last);
            last = child
        }
        (prev, last)
    } else if body.kind() == "arrow_expression_clause" {
        (None, only(body)?)
    } else if node.kind() == "arrow_function" {
        (None, body)
    } else {
        return None;
    };
    let mut expr = peel(last)?;
    if matches!(expr.kind(), "return_statement" | "return_expression") {
        expr = peel(only(expr)?)?
    } else if block && (node.kind() != "function_item" || last.kind() == "expression_statement") {
        return None;
    }
    if let Some(fact) = super::collections::callback(expr, src) {
        return Some(fact);
    }
    let nonempty = pair(expr, ">")
        .or_else(|| pair(expr, "!="))
        .or_else(|| pair(expr, "!=="))
        .or_else(|| pair(expr, "=="))
        .or_else(|| pair(expr, "==="))
        .filter(|(_, zero)| code(*zero, src) == "0")
        .and_then(|(sized, _)| demand(sized, src))
        .filter(|(_, d)| *d == Demand::Count)
        .map(|(n, _)| (n, Demand::Exists));
    let (value, need) = if let Some((obj, want)) = nonempty.or_else(|| demand(expr, src)) {
        (obj, Some((start_line(expr), want)))
    } else {
        (expr, None)
    };
    let (line, stage) = if let Some(s) = stage(value, src) {
        (start_line(value), s)
    } else {
        let before = prev?;
        let name = path(value, src)?;
        if ordered(before, src) == Some(name) {
            (start_line(before), Stage::Order)
        } else {
            let (left, right) = assign(before)?;
            if path(left, src)? != name {
                return None;
            }
            (start_line(right), stage(right, src)?)
        }
    };
    if matches!(stage, Stage::Call(_)) && need.is_none() {
        return None;
    }
    Some(Work::Output {
        line,
        stage,
        demand: need,
    })
}

fn counted<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    if n.kind() != "for_statement" {
        return None;
    }
    let condition = field(n, "condition")?;
    let (index, end) = pair(condition, "<")?;
    let id = path(index, src)?;
    let bound = if let Some((a, method, args)) = method(end, src) {
        if !matches!(method, "size" | "len" | "length") || args.named_child_count() != 0 {
            return None;
        }
        a
    } else if end.kind() == "member_expression" && code(field(end, "property")?, src) == "length" {
        path(field(end, "object")?, src)?
    } else {
        return None;
    };
    let update = field(n, "update")?;
    if update.kind() != "update_expression"
        || path(field(update, "argument")?, src)? != id
        || !code(update, src).contains("++")
    {
        return None;
    }
    Some((id, bound))
}
fn iteration_info<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    iteration(n, src).or_else(|| counted(n, src))
}

pub(super) fn visit(n: Node, src: &str) -> Option<crate::facts::Visit> {
    let (item, input) = if let Some((var, seq)) = iteration(n, src) {
        (Some(var.to_owned()), seq)
    } else if n.kind() == "for_expression" {
        // A tuple pattern can still identify the collection being visited.
        let value = field(n, "value")?;
        let inner = if value.kind() == "reference_expression" {
            field(value, "value")?
        } else {
            value
        };
        (None, path(inner, src)?)
    } else {
        return None;
    };
    Some(crate::facts::Visit {
        line: start_line(n),
        input: input.into(),
        item,
    })
}

fn direct_dispatch(body: Node, call: Node, item: &str, src: &str) -> bool {
    let statement = if matches!(
        body.kind(),
        "block" | "statement_block" | "compound_statement"
    ) {
        only(body).and_then(peel)
    } else {
        peel(body)
    };
    statement == Some(call)
        && callee(call).is_some_and(|n| n.kind() == "identifier")
        && field(call, "arguments")
            .and_then(only)
            .and_then(|v| path(v, src))
            == Some(item)
}

fn projected(n: Node, variable: &str, input: &str, src: &str) -> bool {
    if let Some(p) = path(n, src) {
        return root(p) == variable;
    }
    if matches!(
        n.kind(),
        "subscript" | "subscript_expression" | "index_expression"
    ) {
        let object = field(n, "value")
            .or_else(|| field(n, "object"))
            .or_else(|| n.named_child(0));
        let key = field(n, "subscript")
            .or_else(|| field(n, "index"))
            .or_else(|| n.named_child(1));
        if let (Some(owner), Some(key)) = (object, key)
            && matches!(
                key.kind(),
                "string" | "string_literal" | "integer" | "integer_literal" | "number"
            )
            && path(owner, src) == Some(variable)
            && !code(key, src).contains(['{', '}', '$'])
        {
            return true;
        }
    }
    let mut n = n;
    for _ in 0..4 {
        if let Some((object, _)) = member(n) {
            n = object
        } else {
            break;
        }
    }
    if n.kind() != "subscript_expression" {
        return false;
    }
    let Some(v) = field(n, "argument").or_else(|| field(n, "object")) else {
        return false;
    };
    let Some(idx) = field(n, "index").or_else(|| only(field(n, "indices")?)) else {
        return false;
    };
    path(v, src) == Some(input) && path(idx, src) == Some(variable)
}
fn comparison(n: Node, src: &str, item: &str, input: &str, other: &str, seq: &str) -> bool {
    let Some((a, b)) = pair(n, "==").or_else(|| pair(n, "===")) else {
        return false;
    };
    let test = |x, y| projected(x, item, input, src) && projected(y, other, seq, src);
    test(a, b) || test(b, a)
}
pub(super) fn predicate(n: Node) -> Option<(Node, Node)> {
    let mut var = field(n, "parameter")
        .or_else(|| only(field(n, "parameters")?))
        .or_else(|| only(field(field(n, "declarator")?, "parameters")?))?;
    if var.kind() == "parameter_declaration" {
        var = field(var, "declarator")?
    }
    if matches!(var.kind(), "reference_declarator" | "reference_pattern") {
        var = only(var)?
    }
    if var.kind() != "identifier" {
        return None;
    }
    let mut expr = field(n, "body")?;
    if matches!(
        expr.kind(),
        "compound_statement" | "statement_block" | "block"
    ) {
        expr = only(expr)?
    }
    if matches!(expr.kind(), "return_statement" | "return_expression") {
        expr = only(expr)?
    }
    Some((var, peel(expr)?))
}

pub(super) fn inspect_call<'a>(
    call: Node,
    src: &'a str,
    item: &str,
    input: &str,
) -> Option<(Action, &'a str)> {
    let f = callee(call)?;
    let args = field(call, "arguments")?;
    let name = code(f, src);
    let independent = |seq: &str| root(seq) != item && seq != input;
    let uses_item = |n| projected(n, item, input, src);
    // A filter alone may be lazy. A consumed count over the input
    // itself can repeatedly establish a multiplicity or uniqueness.
    if let Some((filtered, method_name)) = member(f)
        && code(method_name, src) == "count"
        && args.named_child_count() == 0
        && let Some((iter, filter)) = callee(filtered).and_then(member)
        && code(filter, src) == "filter"
        && let Some((seq, "iter", iter_args)) = method(iter, src)
        && iter_args.named_child_count() == 0
        && seq == input
        && let Some((var, cmp)) = predicate(only(field(filtered, "arguments")?)?)
        && let Some(other) = path(var, src)
        && other != item
    {
        let related = |expr| comparison(expr, src, item, input, other, seq);
        if related(cmp) || pair(cmp, "&&").is_some_and(|(a, b)| related(a) && related(b)) {
            return Some((Action::CountMatches(start_line(cmp)), seq));
        }
    }
    if matches!(
        name,
        "std::find"
            | "std::find_if"
            | "std::any_of"
            | "std::none_of"
            | "std::count"
            | "std::count_if"
    ) && args.named_child_count() == 3
    {
        let seq = iterator_pair(args, src)?;
        if !independent(seq) {
            return None;
        }
        let key = args.named_child(2)?;
        if matches!(name, "std::find" | "std::count") {
            return uses_item(key).then_some((Action::Search, seq));
        }
        let (var, cmp) = predicate(key)?;
        let other = path(var, src)?;
        return (other != item && comparison(cmp, src, item, input, other, seq))
            .then_some((Action::Predicate(start_line(cmp)), seq));
    }
    if let Some((obj, prop)) = member(f) {
        let method_name = code(prop, src);
        let mut base = obj;
        if let Some((seq, m, iter_args)) = method(obj, src)
            && matches!(m, "iter" | "iter_mut")
            && iter_args.named_child_count() == 0
        {
            if !independent(seq) {
                return None;
            }
            base = member(callee(obj)?)?.0;
        }
        if let Some(seq) = path(base, src)
            && method_name == "clone"
            && args.named_child_count() == 0
            && root(seq) != item
            && super::collections::sequence(call, seq, src)
        {
            return Some((Action::Rebuild, seq));
        }
        if let Some(seq) = path(base, src)
            && independent(seq)
        {
            if method_name == "contains" && super::collections::sequence(call, seq, src) {
                let mut key = only(args)?;
                if key.kind() == "reference_expression" {
                    key = field(key, "value")?
                }
                if uses_item(key) {
                    return Some((Action::Search, seq));
                }
            }
            if matches!(method_name, "includes" | "indexOf" | "lastIndexOf")
                && uses_item(only(args)?)
            {
                return Some((Action::Search, seq));
            }
            if matches!(
                method_name,
                "find" | "findIndex" | "some" | "any" | "position" | "filter"
            ) {
                let (var, cmp) = predicate(only(args)?)?;
                let other = path(var, src)?;
                return (other != item && comparison(cmp, src, item, input, other, seq))
                    .then_some((Action::Predicate(start_line(cmp)), seq));
            }
            if matches!(
                method_name,
                "to_vec" | "toSorted" | "split" | "toArray" | "to_owned"
            ) && args.named_child_count() == 0
            {
                return Some((Action::Rebuild, seq));
            }
        }
    }
    if matches!(
        name,
        "set"
            | "list"
            | "tuple"
            | "sorted"
            | "Array.from"
            | "std::regex"
            | "re.compile"
            | "Regex::new"
    ) && let Some(seq) = path(only(args)?, src)
        && independent(seq)
    {
        return Some((Action::Rebuild, seq));
    }
    let short = member(f).map_or(f, |(_, m)| m);
    let label = code(short, src);
    if matches!(short.kind(), "primitive_type" | "type_identifier")
        || matches!(label, "Some" | "Ok" | "Err")
        || label.len() > 72
        || label.len() < 3
        || !label.chars().all(|c| c.is_alphanumeric() || c == '_')
        || matches!(
            label,
            "append"
                | "push"
                | "push_back"
                | "insert"
                | "add"
                | "emplace_back"
                | "len"
                | "get"
                | "set"
                | "contains"
                | "size"
                | "print"
                | "log"
                | "debug"
                | "find"
                | "index"
                | "erase"
                | "remove"
        )
    {
        return None;
    }
    if args.named_child_count() > 8
        || !(0..args.named_child_count()).any(|i| args.named_child(i as u32).is_some_and(uses_item))
    {
        return None;
    }
    let wait = call
        .parent()
        .is_some_and(|n| matches!(n.kind(), "await_expression" | "await"));
    Some((if wait { Action::Wait } else { Action::PerItem }, label))
}

fn nested<'a>(node: Node, src: &'a str, item: &str, input: &str) -> Option<(Action, &'a str)> {
    let (other, seq) = iteration_info(node, src)?;
    if other == item || root(seq) == item || seq == input || root(seq) == other {
        return None;
    }
    let guard = first(field(node, "body")?)?;
    if !matches!(guard.kind(), "if_expression" | "if_statement") {
        return None;
    }
    let test = peel(field(guard, "condition")?)?;
    comparison(test, src, item, input, other, seq).then_some((Action::Pairs(start_line(test)), seq))
}
fn generator<'a>(node: Node, src: &'a str, item: &str, input: &str) -> Option<(Action, &'a str)> {
    if node.named_child_count() != 3 {
        return None;
    }
    let iter = node.named_child(1)?;
    let guard = node.named_child(2)?;
    if iter.kind() != "for_in_clause" || guard.kind() != "if_clause" {
        return None;
    }
    let other = path(field(iter, "left")?, src)?;
    let seq = path(field(iter, "right")?, src)?;
    if other == item || root(seq) == item || seq == input {
        return None;
    }
    let cmp = only(guard)?;
    comparison(cmp, src, item, input, other, seq)
        .then_some((Action::Predicate(start_line(cmp)), seq))
}

fn leading_skip(body: Node, src: &str, item: &str, input: &str) -> Option<u32> {
    let guard = first(body)?;
    if !matches!(guard.kind(), "if_statement" | "if_expression")
        || field(guard, "alternative").is_some()
    {
        return None;
    }
    let action = first(field(guard, "consequence")?)?;
    if !matches!(action.kind(), "continue_expression" | "continue_statement")
        || action.named_child_count() != 0
    {
        return None;
    }
    let mut test = peel(field(guard, "condition")?)?;
    if matches!(test.kind(), "not_operator" | "unary_expression") {
        test = peel(only(test)?)?
    }
    projected(test, item, input, src).then_some(start_line(guard))
}

fn priority(a: Action) -> u8 {
    match a {
        Action::Drain(_) | Action::Overlap => 6,
        Action::Pairs(_) | Action::Predicate(_) | Action::CountMatches(_) => 5,
        Action::Search => 4,
        Action::Rebuild => 3,
        Action::Wait => 2,
        Action::PerItem | Action::Dispatch | Action::Selected(_) => 1,
    }
}

/// Examine actual named nodes, never string contents or calls under a
/// different loop or a deferred callback. Work stays bounded per loop.
pub(super) fn loop_body(n: Node, src: &str) -> Option<Work> {
    if matches!(n.kind(), "while_expression" | "while_statement") {
        return super::collections::drain(n, src);
    }
    if let Some(fact) = super::collections::prefix(n, src) {
        return Some(fact);
    }
    let (item, input) = iteration_info(n, src)?;
    let body = field(n, "body")?;
    let mut cursor = body.walk();
    let mut best = None;
    let mut score = 0;
    let mut names = Vec::new();
    for _ in 0..256 {
        let node = cursor.node();
        if matches!(node.kind(), "identifier" | "self" | "this") {
            names.push(code(node, src))
        }
        let mut descend = true;
        let candidate = match node.kind() {
            "for_expression" | "for_statement" | "for_in_statement" | "for_range_loop"
            | "foreach_statement" => {
                descend = false;
                nested(node, src, item, input)
            }
            "arrow_function"
            | "closure_expression"
            | "lambda"
            | "lambda_expression"
            | "anonymous_method_expression"
            | "local_function_statement"
            | "function_expression"
            | "function_definition"
            | "function_declaration"
            | "function_item"
            | "while_statement"
            | "while_expression"
            | "loop_expression"
            | "class_definition"
            | "string"
            | "comment"
            | "macro_invocation" => {
                descend = false;
                None
            }
            "generator_expression" | "list_comprehension" | "set_comprehension" => {
                descend = false;
                generator(node, src, item, input)
            }
            "call" | "call_expression" | "invocation_expression" => {
                inspect_call(node, src, item, input)
            }
            _ => None,
        };
        if let Some((mut action, subject)) = candidate
            && priority(action) > score
        {
            if action == Action::PerItem && direct_dispatch(body, node, item, src) {
                action = Action::Dispatch;
            }
            score = priority(action);
            best = Some(Work::Loop {
                outer: start_line(n),
                line: start_line(node),
                action,
                subject: subject.into(),
            })
        }
        if descend && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                if let Some(Work::Loop {
                    action: Action::Rebuild,
                    subject,
                    ..
                }) = &best
                {
                    // Even a second use could be an assignment or mutation.
                    // Never infer invariance for an item-derived local.
                    if names.iter().filter(|s| **s == root(subject)).count() != 1 {
                        return None;
                    }
                }
                if let Some(Work::Loop { action, line, .. }) = &mut best
                    && *action == Action::PerItem
                    && let Some(at) = leading_skip(body, src, item, input)
                    && at <= *line
                {
                    *action = Action::Selected(at);
                }
                return best;
            }
        }
    }
    // No independence claim from a truncated body.
    None
}
