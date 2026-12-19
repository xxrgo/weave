//! Lexical evidence, deliberately separate from the call resolver.
use super::cpp_index::{include, selected};
use crate::{
    facts::CppFile,
    model::{CppBuild, CppData, CppDataSite, Report, compact},
    snapshot::Snapshot,
    terms::Task,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// An admitted source line can still contain arbitrary string payloads.
fn preview(line: &str) -> String {
    let prefix = line.split(['"', '\'']).next().unwrap_or_default();
    if prefix.len() == line.len() {
        compact(line, 112)
    } else {
        format!("{}…", compact(prefix, 111))
    }
}
fn leaf(s: &str) -> &str {
    s.rsplit("::").next().unwrap_or(s)
}
fn tokens<'a>(
    s: &'a Snapshot,
    i: usize,
    u: &'a CppFile,
) -> impl Iterator<Item = (&'a str, u32, u32, bool, Option<u32>)> {
    u.tokens
        .iter()
        .filter_map(move |&(off, len, line, shadow, guard)| {
            let a = off as usize;
            Some((
                s.files[i].text.get(a..a + len as usize)?,
                off,
                line,
                shadow,
                guard,
            ))
        })
}

pub(super) fn attach(s: &Snapshot, t: &Task, r: &mut Report) {
    if t.anchor.is_none() || t.scope.is_none() {
        return;
    }
    let (path, selector) = t.source().unwrap_or((&t.raw, ""));
    let whole = t.source().is_none();
    let mut files = s.files.iter().enumerate().filter(|(_, d)| {
        if whole {
            d.path == path
        } else {
            d.path.to_lowercase() == path
        }
    });
    let Some((root, _)) = files.next() else {
        return;
    };
    let unit = |i: usize| s.files[i].entry.syntax.cpp.as_deref();
    let Some(u) = unit(root) else { return };
    if files.next().is_some() {
        return;
    }
    let range = t.location().map(|(_, a, b)| (a, b));
    let matches = |name: &str, a: u32, b: u32| {
        whole
            || range.map_or_else(
                || selected(name, selector),
                |(lo, hi)| lo > 0 && lo <= hi && a <= hi && lo <= b,
            )
    };
    let focused: Vec<_> = u
        .marks
        .iter()
        .filter(|m| matches(&m.name, m.line, m.end))
        .collect();
    let bodies: Vec<_> = u
        .functions
        .iter()
        .filter(|f| matches(&f.decl.name, f.decl.start, f.decl.end))
        .collect();
    if !whole && focused.is_empty() && bodies.len() != 1 {
        return;
    }
    // One selection may span several declarations. Merge overlapping ranges
    // once so each identifier can check its line without walking every mark.
    let mut spans = Vec::<(u32, u32)>::new();
    if !whole && range.is_none() {
        spans.extend(focused.iter().map(|m| (m.line, m.end)));
        spans.extend(bodies.iter().map(|f| (f.decl.start, f.decl.end)));
        spans.sort_unstable();
        spans.dedup_by(|later, earlier| {
            if later.0 > earlier.1 {
                return false;
            }
            earlier.1 = earlier.1.max(later.1);
            true
        });
    }
    let in_selection = |line: u32| {
        whole
            || range.map_or_else(
                || {
                    spans
                        .get(spans.partition_point(|&(_, end)| end < line))
                        .is_some_and(|&(start, _)| start <= line)
                },
                |(lo, hi)| (lo..=hi).contains(&line),
            )
    };
    let mut names = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    for m in &focused {
        if !matches!(m.kind.as_str(), "include" | "pragma") {
            names.insert(leaf(&m.name));
        }
    }
    for (name, _, line, shadow, _) in tokens(s, root, u) {
        if !shadow && in_selection(line) {
            inputs.insert(name);
        }
    }
    // Keep include directions distinct. A sibling translation unit cannot supply
    // definitions merely because it consumes the same header.
    let mut reverse = BTreeMap::<usize, Vec<usize>>::new();
    let mut forward = BTreeMap::<usize, Vec<usize>>::new();
    let mut includes = BTreeMap::<_, Vec<u32>>::new();
    let mut limited = u.truncated || u.partial;
    let mut budget = 100_000usize;
    let suffix = BTreeMap::new();
    'files: for i in 0..s.files.len() {
        let Some(v) = unit(i) else { continue };
        for m in &v.marks {
            if budget == 0 {
                limited = true;
                break 'files;
            }
            budget -= 1;
            if m.kind == "include"
                && let Some(key) = m.name.strip_prefix('"').and_then(|n| n.strip_suffix('"'))
                && let Some(j) = include(s, &suffix, i, key)
                && unit(j).is_some()
            {
                let lines = includes.entry((i, j)).or_default();
                if lines.is_empty() {
                    forward.entry(i).or_default().push(j);
                    reverse.entry(j).or_default().push(i);
                }
                lines.push(m.line);
            }
        }
    }
    let mut related = vec![root];
    let mut routes = Vec::new();
    for (back, graph) in [(false, &forward), (true, &reverse)] {
        let mut queue = VecDeque::from([root]);
        let mut seen = BTreeSet::from([root]);
        while let Some(i) = queue.pop_front() {
            for &j in graph.get(&i).into_iter().flatten() {
                if seen.insert(j) {
                    if seen.len() > 128 {
                        limited = true;
                        queue.clear();
                        break;
                    }
                    let (from, to) = if !back { (i, j) } else { (j, i) };
                    routes.push((i, j, from, to));
                    related.push(j);
                    queue.push_back(j);
                }
            }
        }
        if names.is_empty() && !whole && focused.is_empty() {
            break;
        }
    }
    let mut sites = vec![];
    let mut used = BTreeSet::new();
    let mut declarations = BTreeSet::new();
    let mut relevant = BTreeSet::from([root]);
    for &i in &related {
        let v = unit(i).unwrap();
        limited |= v.truncated || v.partial;
        if !names.is_empty() && tokens(s, i, v).any(|(name, ..)| names.contains(name)) {
            relevant.insert(i);
        }
        for m in &v.marks {
            if !matches!(m.kind.as_str(), "include" | "pragma")
                && (names.contains(leaf(&m.name)) || inputs.contains(leaf(&m.name)))
            {
                relevant.insert(i);
                declarations.insert(leaf(&m.name));
            }
        }
    }
    if !whole && focused.is_empty() && declarations.is_empty() {
        return;
    }
    let mut links = BTreeSet::new();
    // Trace only paths leading to matching declarations or consumers.
    for &(parent, child, from, to) in routes.iter().rev() {
        if !relevant.contains(&child) && (!names.is_empty() || (focused.is_empty() && !whole)) {
            continue;
        }
        relevant.insert(parent);
        links.extend(includes[&(from, to)].iter().map(|&line| (from, line)));
    }
    for i in related {
        let v = unit(i).unwrap();
        let doc = &s.files[i];
        let mut push = |line, end, kind: &str, name: &str, guard: Option<u32>| {
            if sites.len() >= 32 {
                limited = true;
                return;
            }
            if !used.insert((i, line, kind.to_owned(), name.to_owned())) {
                return;
            }
            sites.push(CppDataSite {
                path: doc.path.clone(),
                line,
                end,
                kind: kind.into(),
                name: compact(name, 128),
                test: v.test,
                conditional: guard.is_some(),
                guard,
                condition: guard.map(|line| preview(doc.line(line))),
                preview: if kind == "include" {
                    String::new()
                } else {
                    preview(doc.line(line))
                },
            });
        };
        // Spend the bounded sample on the actual selection first. Earlier
        // same-spelling declarations must not crowd out a qualified anchor.
        if i == root {
            for m in &focused {
                push(m.line, m.end, &m.kind, &m.name, m.guard);
            }
        }
        for m in &v.marks {
            if i == root && matches(&m.name, m.line, m.end) {
                continue;
            }
            if match m.kind.as_str() {
                "include" => links.contains(&(i, m.line)),
                "pragma" => false,
                _ => declarations.contains(leaf(&m.name)),
            } {
                push(m.line, m.end, &m.kind, &m.name, m.guard)
            }
        }
        let offsets = v.marks.iter().map(|m| m.offset).collect::<BTreeSet<_>>();
        for (name, offset, line, shadow, guard) in tokens(s, i, v) {
            if !declarations.contains(name) || offsets.contains(&offset) {
                continue;
            }
            if i == root && focused.is_empty() && !in_selection(line) {
                continue;
            }
            if i != root && !names.contains(name) {
                continue;
            }
            push(
                line,
                line,
                if shadow { "local_or_macro" } else { "use" },
                name,
                guard,
            );
        }
    }
    sites.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    if !focused.is_empty()
        && bodies.is_empty()
        && !whole
        && let Some(scope) = r.coverage.scope.as_mut()
    {
        scope.entry = Some(
            if focused
                .iter()
                .filter(|m| !matches!(m.kind.as_str(), "condition" | "undef"))
                .count()
                > 1
            {
                "ambiguous"
            } else {
                "cpp_data"
            }
            .into(),
        );
        scope.next =
            Some("Check directive order, scope and the active build before editing.".into());
    }
    if !sites.is_empty() && r.status == "no_match" {
        r.status = "found".into()
    }
    let basis = "Spelling candidates along relative quoted includes. Verify scope, order, guards, #undef and build flags. Test source does not prove execution.";
    r.cpp_data = Some(Box::new(CppData {
        category: u.category().into(),
        limited,
        sites,
        basis: basis.into(),
    }));
}

// One claim per invocation. Preserve unresolved source alternatives even when
// an external collector reports a target for one configuration.
pub(crate) fn validate(s: &Snapshot, t: &Task, b: &CppBuild, config: &str) -> bool {
    if b.version != 1
        || b.snapshot != s.id
        || b.config != config
        || config.len() != 64
        || !config.bytes().all(|c| c.is_ascii_hexdigit())
        || b.compiler.is_empty()
        || b.compiler.len() > 64
        || !b
            .compiler
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
    {
        return false;
    }
    let Some((path, sel)) = t.source() else {
        return false;
    };
    if path != b.source.to_lowercase() {
        return false;
    }
    let find = |path: &str| {
        s.files
            .iter()
            .find(|d| d.path == path)?
            .entry
            .syntax
            .cpp
            .as_deref()
    };
    let (Some(src), Some(dst)) = (find(&b.source), find(&b.target)) else {
        return false;
    };
    let mut owners = src.functions.iter().filter(|f| {
        t.location().map_or_else(
            || selected(&f.decl.name, sel),
            |(_, lo, hi)| lo <= b.line && b.line <= hi && f.decl.start <= lo && hi <= f.decl.end,
        )
    });
    let Some(f) = owners.next() else { return false };
    let mut calls = f
        .calls
        .iter()
        .filter(|c| c.line == b.line && c.column == b.column);
    let Some(c) = calls.next() else { return false };
    let mut targets = dst
        .functions
        .iter()
        .filter(|f| f.decl.start == b.start && f.decl.end == b.end);
    let Some(target) = targets.next() else {
        return false;
    };
    owners.next().is_none()
        && calls.next().is_none()
        && targets.next().is_none()
        && selected(&target.decl.name, c.name.trim_start_matches("::"))
        && (target.decl.min..=target.decl.max).contains(&c.arity)
}
