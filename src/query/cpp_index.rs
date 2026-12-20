//! Qualify navigation using only this immutable input. These are source
//! candidates, never runtime dispatch, implementation selection or test results.
use super::atlas::{catalog::Layout, paths::Topology};
use crate::{
    facts::{CppCall, CppDecl, CppDef, CppFile, Site},
    model::{AreaLink, CppNavigation, CppProof, CppRoute, CppWitness, Finding, Follow, Report},
    snapshot::Snapshot,
    terms::Task,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const LINKS: usize = 65536;
const NAV: usize = 256;
type Hits<'a> = BTreeMap<&'a str, Vec<Site>>;
type FieldIndex<'a> = BTreeMap<(&'a str, &'a str), Vec<(usize, &'a str, u32)>>;
type Resolution = (Site, Option<(usize, u32)>, &'static str);
struct Index<'a> {
    s: &'a Snapshot,
    defs: Hits<'a>,
    decls: BTreeMap<&'a str, Vec<(usize, &'a CppDecl)>>,
    fields: FieldIndex<'a>,
    visible: Vec<BTreeSet<usize>>,
    names: BTreeSet<&'a str>,
    ambiguous: BTreeSet<(usize, &'a str)>,
    limited: BTreeSet<usize>,
}
fn unit(s: &Snapshot, i: usize) -> Option<&CppFile> {
    s.files[i].entry.syntax.cpp.as_deref()
}
fn leaf(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}
pub(super) fn selected(name: &str, selector: &str) -> bool {
    name == selector
        || name
            .strip_suffix(selector)
            .is_some_and(|s| s.ends_with("::"))
}
pub(super) fn include(
    s: &Snapshot,
    suffix: &BTreeMap<&str, Option<usize>>,
    from: usize,
    key: &str,
) -> Option<usize> {
    if key.is_empty() || key.starts_with('/') || key.contains(['\\', ':']) {
        return None;
    }
    let mut path = s.files[from].path.split('/').collect::<Vec<_>>();
    path.pop();
    for part in key.split('/') {
        match part {
            "" => return None,
            "." => {}
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    let joined = path.join("/");
    if let Ok(i) = s.files.binary_search_by(|d| d.path.cmp(&joined)) {
        return Some(i);
    }
    if key.split('/').any(|v| v == "..") {
        return None;
    }
    suffix.get(key.trim_start_matches("./")).copied().flatten()
}
impl<'a> Index<'a> {
    fn new(s: &'a Snapshot) -> Self {
        let mut suffix = BTreeMap::new();
        let mut defs = Hits::new();
        let mut decls = BTreeMap::<_, Vec<_>>::new();
        let mut names = BTreeSet::new();
        let mut fields = BTreeMap::<_, Vec<_>>::new();
        let mut native = vec![];
        let mut ambiguous = BTreeSet::new();
        for (file, d) in s.files.iter().enumerate() {
            let Some(u) = unit(s, file) else { continue };
            native.push(file);
            let path = d.path.as_str();
            for part in std::iter::once(path).chain(
                path.match_indices('/')
                    .rev()
                    .take(16)
                    .map(|(i, _)| &path[i + 1..]),
            ) {
                suffix
                    .entry(part)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(file));
            }
            let mut selectors = BTreeSet::new();
            for (function, f) in u.functions.iter().enumerate() {
                // A bare free function name can collide with a method.
                // Require that the selector round-trips under suffix lookup.
                let mut selector = f.decl.name.as_str();
                loop {
                    if !selectors.insert(selector) {
                        ambiguous.insert((file, selector));
                    }
                    let Some((_, rest)) = selector.split_once("::") else {
                        break;
                    };
                    selector = rest;
                }
                defs.entry(&f.decl.name)
                    .or_default()
                    .push(Site { file, function });
                names.insert(leaf(&f.decl.name));
            }
            for (owner, name, ty, number) in &u.fields {
                fields
                    .entry((owner.as_str(), name.as_str()))
                    .or_default()
                    .push((file, ty.as_str(), *number));
            }
            for d in &u.declarations {
                decls.entry(d.name.as_str()).or_default().push((file, d));
            }
        }
        let mut direct = vec![vec![]; s.files.len()];
        for &i in &native {
            for k in &unit(s, i).unwrap().includes {
                if let Some(j) = include(s, &suffix, i, k) {
                    direct[i].push(j)
                }
            }
        }
        let mut visible = vec![BTreeSet::new(); s.files.len()];
        let mut limited = BTreeSet::new();
        let mut total = 2_000_000usize;
        for &i in &native {
            let mut queue = VecDeque::from([i]);
            let reach = &mut visible[i];
            while let Some(f) = queue.pop_front() {
                if total == 0 || reach.len() >= 512 {
                    limited.insert(i);
                    break;
                }
                total -= 1;
                if !reach.insert(f) {
                    continue;
                }
                queue.extend(direct[f].iter().copied());
            }
        }
        Self {
            s,
            defs,
            decls,
            fields,
            visible,
            names,
            ambiguous,
            limited,
        }
    }
    fn definition(&self, site: Site) -> &CppDef {
        &unit(self.s, site.file).unwrap().functions[site.function]
    }
    fn anchor(&self, site: Site) -> String {
        let f = &self.definition(site).decl;
        let path = &self.s.files[site.file].path;
        if self.ambiguous.contains(&(site.file, f.name.as_str())) {
            format!("{path}:{}-{}", f.start, f.end)
        } else {
            format!("{path}#{}", f.name)
        }
    }

    fn field(&self, from: Site, call: &CppCall) -> Option<(usize, &str, u32)> {
        let owner = self.definition(from).decl.name.rsplit_once("::")?.0;
        let mut valid = self
            .fields
            .get(&(owner, call.field.as_deref()?))?
            .iter()
            .filter(|(file, _, _)| self.visible[from.file].contains(file));
        let first = *valid.next()?;
        valid.next().is_none().then_some(first)
    }

    // A visible declaration must agree with the actual definition's signature.
    // Neither an unknown include path nor a global final-name match is enough.
    fn target(&self, from: Site, call: &CppCall) -> Result<Resolution, &'static str> {
        let source = unit(self.s, from.file).unwrap();
        let owner = &self.definition(from).decl;
        if owner.guarded && owner.region.is_none() || call.build {
            return Err("conditional build");
        }
        if call.receiver.as_deref() == Some("") && call.field.is_none() {
            return Err("unknown receiver or shadow");
        }
        if !self.names.contains(leaf(&call.name)) {
            return Err("no local definition");
        }
        if self.limited.contains(&from.file) {
            return Err("include limit");
        }
        if source.macros.contains(&call.name) {
            return Err("macro");
        }
        let mut prefix = owner.name.rsplit_once("::").map_or("", |v| v.0);
        let (suffix, basis) = match call.receiver.as_deref() {
            Some("") => {
                let (_, ty, _) = self.field(from, call).ok_or("unknown receiver or shadow")?;
                (format!("{ty}::{}", call.name), "declared field")
            }
            Some("this") => (call.name.clone(), "explicit this"),
            Some(t) => (format!("{t}::{}", call.name), "declared receiver"),
            None if call.name.contains("::") => (call.name.clone(), "qualified name"),
            None => (call.name.clone(), "lexical scope"),
        };
        let mut keys = vec![];
        if suffix.starts_with("::") {
            keys.push(suffix.trim_start_matches("::").to_owned())
        } else {
            while !prefix.is_empty() {
                keys.push(format!("{prefix}::{suffix}"));
                if call.receiver.as_deref() == Some("this") {
                    break;
                }
                prefix = prefix.rsplit_once("::").map_or("", |v| v.0);
            }
            if call.receiver.as_deref() != Some("this") {
                keys.push(suffix.clone());
                for ns in &source.imports {
                    keys.push(format!("{ns}::{suffix}"));
                }
            }
        }
        let mut found = None;
        for key in keys {
            let definitions = self.defs.get(key.as_str()).map_or(&[][..], Vec::as_slice);
            let prototypes = self.decls.get(key.as_str()).map_or(&[][..], Vec::as_slice);
            if definitions.len() > 96 || prototypes.len() > 96 {
                return Err("candidate limit");
            }
            let mut declared = prototypes
                .iter()
                .filter(|(i, _)| self.visible[from.file].contains(i));
            let visible_decl = declared.next().copied();
            if declared.next().is_some() {
                return Err("ambiguous declaration");
            }
            // Inline definitions are declarations in their own right.
            // A separate prototype for a competitor cannot hide them.
            let visible = definitions
                .iter()
                .filter(|&&v| {
                    let d = &self.definition(v).decl;
                    self.visible[from.file].contains(&v.file)
                        && (v.file == from.file || !d.local)
                        && (d.min..=d.max).contains(&call.arity)
                })
                .take(2)
                .count();
            if visible > 1 {
                return Err("ambiguous overload");
            }
            let mut seen = false;
            for &target in definitions {
                let to = &self.definition(target);
                let d = &to.decl;
                let same = target.file == from.file;
                if !same && (d.local || !source.test && unit(self.s, target.file).unwrap().test) {
                    continue;
                }
                let inline = self.visible[from.file].contains(&target.file);
                let mut proof = None;
                let mut min = d.min;
                if let Some((file, decl)) = visible_decl {
                    if decl.guarded || decl.local && file != from.file {
                        return Err("conditional or local declaration");
                    }
                    if d.max != decl.max || d.signature.is_empty() || d.signature != decl.signature
                    {
                        if inline
                            && (d.min..=d.max).contains(&call.arity)
                            && (decl.min..=decl.max).contains(&call.arity)
                        {
                            return Err("ambiguous overload");
                        }
                        if definitions.len() == 1 {
                            return Err("signature mismatch");
                        }
                        continue;
                    }
                    if !self.visible[target.file].contains(&file) {
                        continue;
                    }
                    min = min.min(decl.min);
                    proof = Some((file, decl.start));
                } else if !inline {
                    continue;
                }
                seen = true;
                if !(min..=d.max).contains(&call.arity) {
                    continue;
                }
                if to.incomplete && !to.variants {
                    return Err("incomplete definition");
                }
                if (d.guarded || owner.guarded)
                    && !(same && owner.region.is_some() && owner.region == d.region)
                {
                    return Err("conditional build");
                }
                if found.is_some() {
                    return Err("ambiguous overload");
                }
                found = Some((target, proof, basis));
            }
            if (seen || visible_decl.is_some())
                && (source.imports.is_empty()
                    || key != suffix
                        && !source
                            .imports
                            .iter()
                            .any(|ns| key == format!("{ns}::{suffix}")))
            {
                break;
            }
        }
        found.ok_or("no visible compatible definition")
    }
    fn proof(
        &self,
        from: Site,
        to: Site,
        call: &CppCall,
        decl: Option<(usize, u32)>,
        basis: &str,
    ) -> CppProof {
        let test = unit(self.s, from.file).unwrap().test;
        let mut checks = vec![];
        if test {
            for check in &self.definition(from).checks {
                let kind = if call.check == Some((check.line, check.column)) {
                    "enclosing"
                } else if let Some((receiver, end)) = &call.callback
                    && receiver == &check.receiver
                    && check.line > *end
                    && check.line <= end.saturating_add(16)
                {
                    "following"
                } else {
                    continue;
                };
                checks.push(CppWitness {
                    line: check.line,
                    column: check.column,
                    name: check.name.clone(),
                    kind: kind.into(),
                });
                if checks.len() >= 6 {
                    break;
                }
            }
        }
        CppProof {
            build_guard: self
                .definition(from)
                .decl
                .region
                .as_ref()
                .map(|g| g.1.clone()),
            guard_line: self.definition(from).decl.region.as_ref().map(|g| g.0),
            caller: self.definition(from).decl.name.clone(),
            callee: self.definition(to).decl.name.clone(),
            expression_line: call.expression_line,
            expression_column: call.expression_column,
            receiver_declaration: self
                .field(from, call)
                .map(|(i, _, l)| format!("{}:{l}", self.s.files[i].path)),
            column: call.column,
            basis: basis.into(),
            test,
            deferred: call.deferred,
            guarded: call.guarded,
            receiver_line: call.bound_at,
            declaration: decl.map(|(i, l)| format!("{}:{l}", self.s.files[i].path)),
            checks,
        }
    }
}

pub(crate) fn map(s: &Snapshot, layout: &Layout, selected: &[bool], out: &mut Topology) {
    if s.coverage.cpp.is_none() {
        return;
    }
    let index = Index::new(s);
    let mut budget = 500_000usize;
    // Other language packs cannot spend the C++ navigation allowance.
    let first = out.links.len();
    for file in 0..s.files.len() {
        let Some(record) = unit(s, file) else {
            continue;
        };
        for (function, f) in record.functions.iter().enumerate() {
            let from = Site { file, function };
            for c in &f.calls {
                if budget == 0 || out.links.len() - first >= LINKS {
                    out.skipped += 1;
                    continue;
                }
                budget -= 1;
                let (to, d, basis) = match index.target(from, c) {
                    Ok(v) => v,
                    Err(why) => {
                        if selected[file] {
                            *out.unresolved.entry(format!("C++ {why}")).or_default() += 1;
                        }
                        continue;
                    }
                };
                if !selected[file] && !selected[to.file] {
                    continue;
                }
                let a = layout.at(file);
                let b = layout.at(to.file);
                out.links.push(AreaLink {
                    via: Vec::new(),
                    from_area: a.id.clone(),
                    to_area: b.id.clone(),
                    from: index.anchor(from),
                    line: c.line,
                    to: index.anchor(to),
                    kind: if record.test { "test" } else { "call" }.into(),
                    restricted: !record.test && layout.restricts(a, b),
                    cpp: Some(Box::new(index.proof(from, to, c, d, basis))),
                });
            }
        }
    }
}

pub(super) fn attach(s: &Snapshot, task: &Task, r: &mut Report) {
    super::cpp_data::attach(s, task, r);
    let Some((path, name)) = task.source() else {
        return;
    };
    if name.starts_with('@') || task.scope.is_none() {
        return;
    }
    let mut files = s
        .files
        .iter()
        .enumerate()
        .filter(|(_, d)| d.path.to_lowercase() == path);
    let Some((file, doc)) = files.next() else {
        return;
    };
    if files.next().is_some() {
        return;
    }
    let Some(u) = unit(s, file) else { return };
    let range = task.location().map(|(_, a, b)| (a, b));
    let matches = u
        .functions
        .iter()
        .enumerate()
        .filter(|(_, fun)| {
            let d = &fun.decl;
            range.map_or_else(
                || selected(&d.name, name),
                |(lo, hi)| lo > 0 && lo <= hi && d.start <= lo && hi <= d.end,
            )
        })
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return;
    }
    let mut nav = CppNavigation::default();
    if matches.len() != 1 {
        if let Some(scope) = r.coverage.scope.as_mut() {
            scope.entry = Some("ambiguous".into());
            scope.next = Some(
                "Choose one declaration range. Calls to distinct overloads stay separate.".into(),
            );
        }
        for (_, f) in matches.iter().take(16) {
            nav.overloads
                .push(format!("{}:{}-{}", doc.path, f.decl.start, f.decl.end));
        }
        nav.omitted = matches.len().saturating_sub(nav.overloads.len());
        r.follow.clear();
        r.cpp = Some(Box::new(nav));
        return;
    }
    let (function, f) = matches[0];
    let focus = Site { file, function };
    let d = &f.decl;
    r.follow
        .retain(|v| !matches!(v.relation.as_str(), "caller" | "callee" | "test_caller"));
    if d.guarded && d.region.is_none() || f.incomplete && !f.variants {
        if let Some(scope) = r.coverage.scope.as_mut() {
            scope.entry = Some("incomplete".into());
            scope.next=Some(if d.guarded && d.region.is_none(){
                "This definition depends on unresolved preprocessor conditions. Confirm the active build before following calls."
            }else{"The body could not be analyzed reliably. Inspect the source around this definition."}.into());
        }
        return;
    }
    if let Some(scope) = r.coverage.scope.as_mut() {
        scope.entry = Some(
            if f.variants {
                "conditional_cpp"
            } else if u.test {
                "cpp_test"
            } else {
                "local_cpp"
            }
            .into(),
        );
        if u.test {
            scope.next = Some(
                "Test source. Assertion sites are lexical evidence. Confirm execution separately."
                    .into(),
            )
        } else if !f.variants {
            scope.next = None;
        }
    }
    if !f.variants
        && let Some((line, guard)) = &d.region
        && let Some(scope) = r.coverage.scope.as_mut()
    {
        scope.entry = Some("guarded_cpp".into());
        scope.next = Some(format!(
            "This source is guarded by {guard} at line {line}. Verify the build independently."
        ));
    }
    let full = range.is_none_or(|(lo, hi)| (lo..=hi).contains(&d.start));
    let index = Index::new(s);
    nav.selected = index.anchor(focus);
    if let Some(v) = f.test_views.as_deref()
        && let Some(question) = super::cpp::variants(doc, d.start, &d.name, v)
        && (full
            || question
                .evidence
                .iter()
                .any(|e| range.is_some_and(|(lo, hi)| (lo..=hi).contains(&e.line))))
    {
        if r.findings.is_empty() {
            r.findings.push(question)
        } else if matches!(
            r.findings[0].kind.as_str(),
            "lookup" | "text" | "span" | "file"
        ) {
            r.findings[0] = question
        }
    }
    if r.findings.is_empty() && range.is_none() {
        let mut e = doc.cite(
            d.start,
            &d.name,
            if u.test {
                "test_definition"
            } else {
                "definition"
            },
        );
        e.end_line = Some(d.end);
        r.findings.push(
            Finding {
                kind: "lookup".into(),
                standing: "observed".into(),
                summary: format!("C++ definition {} in {}.", d.name, doc.path),
                evidence: vec![e],
                ..Default::default()
            }
            .finish(),
        );
        if r.status == "no_match" {
            r.status = "found".into()
        }
    }
    let mut follows = vec![];
    let mut budget = 200_000usize;
    for i in std::iter::once(file).chain((0..s.files.len()).filter(|&i| i != file)) {
        let Some(other) = unit(s, i) else { continue };
        for (j, def) in other.functions.iter().enumerate() {
            let from = Site {
                file: i,
                function: j,
            };
            let outgoing = from == focus;
            if !outgoing && !full {
                continue;
            }
            for c in &def.calls {
                if outgoing && !full && range.is_some_and(|(a, b)| !(a..=b).contains(&c.line)) {
                    continue;
                }
                if !outgoing && leaf(&c.name) != leaf(&d.name) {
                    continue;
                }
                if budget == 0 {
                    nav.omitted += 1;
                    continue;
                }
                budget -= 1;
                let (to, decl, basis) = match index.target(from, c) {
                    Ok(v) => v,
                    Err(reason) => {
                        if outgoing {
                            *nav.unresolved.entry(reason.into()).or_default() += 1;
                            if nav.unresolved_sites.len() < 64 {
                                nav.unresolved_sites.push(crate::model::CppUnresolved {
                                    name: c.name.clone(),
                                    line: c.line,
                                    column: c.column,
                                    reason: reason.into(),
                                });
                            } else {
                                nav.omitted += 1
                            }
                        }
                        continue;
                    }
                };
                if !outgoing && to != focus {
                    continue;
                }
                let rows = if outgoing {
                    &mut nav.callees
                } else {
                    &mut nav.callers
                };
                if rows.len() >= NAV {
                    nav.omitted += 1;
                    continue;
                }
                let proof = index.proof(from, to, c, decl, basis);
                let from_anchor = index.anchor(from);
                let to_anchor = index.anchor(to);
                let relation = if outgoing {
                    "callee"
                } else if other.test {
                    "test_caller"
                } else {
                    "caller"
                };
                let mut site = s.files[i].cite(
                    c.line,
                    &def.decl.name,
                    if other.test { "test_call" } else { "call" },
                );
                site.column = Some(c.column);
                let dest = &index.definition(to).decl;
                let link = Follow {
                    relation: relation.into(),
                    from: site,
                    to: s.files[to.file].cite(dest.start, &dest.name, "definition"),
                    anchor: if outgoing {
                        to_anchor.clone()
                    } else {
                        from_anchor.clone()
                    },
                    via: Vec::new(),
                    also_from: decl.map(|(h, l)| s.files[h].cite(l, &dest.name, "declaration")),
                };
                follows.push(link);
                rows.push(CppRoute {
                    from: from_anchor,
                    to: to_anchor,
                    line: c.line,
                    proof,
                });
            }
        }
    }
    // Keep graph navigation compact. The structured evidence preserves all
    // occurrences including separate expressions on the same source line.
    if !follows.is_empty() {
        let mut merged = vec![];
        for kind in ["callee", "caller", "test_caller"] {
            if let Some(e) = follows.iter().find(|e| e.relation == kind) {
                super::trail::add(&mut merged, e.clone());
            }
        }
        for edge in follows.into_iter().chain(std::mem::take(&mut r.follow)) {
            super::trail::add(&mut merged, edge);
        }
        r.follow = merged;
    }
    r.cpp = Some(Box::new(nav));
}
