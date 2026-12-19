//! Local C++ control flow can lead to another translation unit only
//! through a directly shared declaration. Header evidence stays on the
//! report. No namespace resolution, compiler settings or linking inferred.
use super::{Finding, Site, Task, growth, scan};
use crate::{
    facts::{Function, Prototype},
    model::Evidence,
    snapshot::{Document, Snapshot},
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone)]
pub(super) struct Link {
    pub from: Site,
    pub to: Site,
    pub line: u32,
    pub declaration: Option<Evidence>,
}

fn header<'a>(d: &'a Document, name: &str) -> Option<&'a Prototype> {
    let mut rows = d
        .entry
        .syntax
        .header
        .as_ref()?
        .declarations
        .iter()
        .filter(|e| e.name == name);
    let first = rows.next()?;
    (rows.next().is_none() && !first.digest.is_empty()).then_some(first)
}
fn includes<'a>(s: &'a Snapshot, doc: &Document) -> Vec<&'a Document> {
    let Some(unit) = doc.entry.syntax.header.as_ref() else {
        return vec![];
    };
    let dir = doc
        .path
        .rsplit_once('/')
        .map(|(d, _)| format!("{d}/"))
        .unwrap_or_default();
    unit.includes
        .iter()
        .filter_map(|path| {
            let name = format!("{dir}{}", path.trim_start_matches("./"));
            if path.split('/').any(|p| matches!(p, ".." | "")) {
                return None;
            }
            let i = s.files.binary_search_by(|d| d.path.cmp(&name)).ok()?;
            Some(s.files[i].as_ref())
        })
        .collect()
}

pub(super) struct Index<'a> {
    snapshot: &'a Snapshot,
    definitions: BTreeMap<&'a str, Option<Site>>,
    headers: BTreeMap<usize, Vec<&'a Document>>,
}
impl<'a> Index<'a> {
    pub(super) fn new(snapshot: &'a Snapshot) -> Self {
        let mut definitions = BTreeMap::new();
        let mut headers = BTreeMap::new();
        for (file, d) in snapshot.files.iter().enumerate() {
            if d.focused_functions().is_empty() {
                continue;
            }
            for (function, f) in d.focused_functions().iter().enumerate() {
                if f.owner.is_none() {
                    definitions
                        .entry(f.name.as_str())
                        .and_modify(|v| *v = None)
                        .or_insert(Some(Site { file, function }));
                }
            }
            let list = includes(snapshot, d);
            if !list.is_empty() {
                headers.insert(file, list);
            }
        }
        Self {
            snapshot,
            definitions,
            headers,
        }
    }
    pub(super) fn at(&self, site: Site) -> (&'a Document, &'a Function) {
        let doc = &self.snapshot.files[site.file];
        (doc, &doc.focused_functions()[site.function])
    }
    fn external(&self, owner: Site, name: &str, argc: usize, line: u32) -> Option<Link> {
        let site = (*self.definitions.get(name)?)?;
        if site.file == owner.file {
            return None;
        }
        let (source, caller) = self.at(owner);
        let (doc, f) = self.at(site);
        if caller.owner.is_some()
            || f.pipeline.is_none()
            || source
                .entry
                .syntax
                .header
                .as_ref()?
                .declarations
                .iter()
                .any(|e| e.name == name)
        {
            return None;
        }
        let body = header(doc, name)?;
        if !body.definition || body.arity != argc || body.line != f.start {
            return None;
        }
        let mut headers = self.headers.get(&owner.file)?.iter().filter(|h| {
            h.entry
                .syntax
                .header
                .as_ref()
                .is_some_and(|u| u.declarations.iter().any(|e| e.name == name))
        });
        let shared = *headers.next()?;
        let decl = header(shared, name)?;
        if headers.next().is_some()
            || decl.definition
            || decl.digest != body.digest
            || !self
                .headers
                .get(&site.file)?
                .iter()
                .any(|h| h.path == shared.path)
        {
            return None;
        }
        Some(Link {
            from: owner,
            to: site,
            line,
            declaration: Some(shared.cite(decl.line, name, "declaration")),
        })
    }
    pub(super) fn edges(&self, site: Site) -> Vec<Link> {
        let (_, f) = self.at(site);
        let Some(flow) = &f.pipeline else {
            return vec![];
        };
        if flow.calls.len() + flow.external.len() > 64 {
            return vec![];
        }
        let local = flow.calls.iter().map(|&(line, function)| Link {
            from: site,
            to: Site {
                file: site.file,
                function,
            },
            line,
            declaration: None,
        });
        let other = flow
            .external
            .iter()
            .filter_map(|(n, a, l)| self.external(site, n, *a, *l));
        local.chain(other).collect()
    }
    pub(super) fn incoming(&self, site: Site) -> Vec<Link> {
        let (doc, f) = self.at(site);
        if f.owner.is_some() || doc.entry.syntax.header.is_none() {
            return vec![];
        }
        let mut out = vec![];
        for &file in self.headers.keys() {
            if file == site.file {
                continue;
            }
            for (function, caller) in self.snapshot.files[file]
                .focused_functions()
                .iter()
                .enumerate()
            {
                let Some(p) = caller.pipeline.as_ref().filter(|p| !p.ambiguous_anchor) else {
                    continue;
                };
                for (name, count, line) in &p.external {
                    if name == &f.name
                        && let Some(edge) =
                            self.external(Site { file, function }, name, *count, *line)
                        && edge.to == site
                    {
                        out.push(edge);
                        if out.len() == 6 {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }
    pub(super) fn downstream(&self, root: Site, task: &Task) -> Option<Finding> {
        task.scope.as_ref()?;
        let mut queue = VecDeque::from([(root, Vec::<Link>::new())]);
        let mut best = None;
        let mut budget = 32;
        while let Some((site, via)) = queue.pop_front() {
            for edge in self.edges(site) {
                if edge.to == root
                    || via.iter().any(|e| e.from == edge.to)
                    || via.is_empty()
                        && task
                            .location()
                            .is_some_and(|(_, lo, hi)| !(lo..=hi).contains(&edge.line))
                {
                    continue;
                }
                if budget == 0 {
                    return best;
                }
                budget -= 1;
                let dest = edge.to;
                let mut path = via.clone();
                path.push(edge);
                if path.len() == 1 {
                    queue.push_back((dest, path.clone()))
                }
                let (doc, f) = self.at(dest);
                if f.pipeline.is_none() {
                    continue;
                }
                let Some(mut hit) =
                    growth::local(doc, f, None).or_else(|| scan::local(doc, f, None, false))
                else {
                    continue;
                };
                if hit.evidence.iter().filter(|e| e.role == "via_call").count() + path.len() > 2 {
                    continue;
                }
                let mut names = vec![];
                let mut extra = vec![];
                for hop in path {
                    let (d, caller) = self.at(hop.from);
                    names.push(caller.name.as_str());
                    extra.push(d.cite(hop.line, &caller.name, "via_call"));
                    if let Some(decl) = hop.declaration {
                        extra.push(decl)
                    }
                }
                if hit.evidence.len() + extra.len() + usize::from(task.location().is_some())
                    > crate::model::MAX_EVIDENCE
                {
                    continue;
                }
                names.push(&f.name);
                if extra.iter().any(|e| e.role == "declaration") {
                    hit.objection.insert_str(
                        0,
                        "Verify the header, build configuration and linked definition. ",
                    );
                }
                let index = hit
                    .evidence
                    .iter()
                    .position(|e| e.role == "via_call")
                    .unwrap_or(hit.evidence.len());
                hit.evidence.splice(index..index, extra);
                hit.summary = format!("Possible path {}. {}", names.join(" -> "), hit.summary);
                hit.check
                    .insert_str(0, "Confirm this path on the active build. ");
                best = scan::prefer(best, Some(hit.finish()), task);
            }
        }
        best
    }
}

pub(super) fn focused(
    s: &Snapshot,
    doc: &Document,
    selector: Option<&str>,
    range: Option<(u32, u32)>,
    task: &Task,
) -> Option<Finding> {
    let local = growth::focused(doc, selector, range);
    if task.scope.is_none() {
        return local;
    }
    let mut found = doc.focused_functions().iter().enumerate().filter(|(_, f)| {
        selector.is_some_and(|v| f.selected_by(v))
            || range.is_some_and(|(lo, hi)| lo >= f.start && hi <= f.end)
    });
    let (function, f) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    if let Some(v) = &f.cpp_branches {
        return variants(doc, f.start, &f.name, v);
    }
    let file = s.files.binary_search_by(|d| d.path.cmp(&doc.path)).ok()?;
    let site = Site { file, function };
    let direct = scan::prefer(local, Index::new(s).downstream(site, task), task);
    scan::prefer(direct, super::dispatch::find(s, site, range), task)
}

pub(super) fn rollback(doc: &Document, range: Option<(u32, u32)>) -> Option<Finding> {
    let g = doc
        .entry
        .syntax
        .member_file
        .as_ref()?
        .rollbacks
        .iter()
        .find(|g| {
            range.is_none_or(|(lo, hi)| {
                [g.first, g.cleanup, g.guard, g.second, g.release]
                    .iter()
                    .any(|l| (lo..=hi).contains(l))
            })
        })?;
    Some(scan::question(
        "rollback",
        "A local guard can pop the first append if a second container update fails before release."
            .into(),
        "Check whether both updates can be prepared before publication. Preserve cleanup if a later step can still fail.",
        "A successful return can hide an extra entry retained after an earlier failure. Verify the actual container operations and exception guarantees.",
        "Fail the second append. Inspect both container sizes and existing values before retrying. Compare the retry result and cleanup count.",
        vec![
            doc.cite(g.first, "", "first_write"),
            doc.cite(g.cleanup, "", "cleanup"),
            doc.cite(g.guard, "", "guard"),
            doc.cite(g.second, "", "second_write"),
            doc.cite(g.release, "", "release"),
        ],
    ))
}

pub(super) fn variants(
    doc: &Document,
    start: u32,
    name: &str,
    v: &crate::facts::CppBranches,
) -> Option<Finding> {
    let mut evidence = vec![
        doc.cite(start, name, "target"),
        doc.cite(v.line, &v.flag, "build_guard"),
    ];
    if let Some((l, flag)) = &v.second {
        evidence.push(doc.cite(*l, flag, "build_guard"));
        if let Some((line, name)) = &v.shared {
            evidence.push(doc.cite(*line, name, "in_all_views"));
        }
        return Some(scan::question(
            "cpp_variants",
            format!(
                "{} parses in all four source views of {} and {}.",
                name, v.flag, flag
            ),
            "Compare responsibilities inside each branch with work shared by the four views.",
            "Source projections do not select a target, expand macros or establish runtime execution.",
            "Verify the actual build configuration and check the entry in each supported mode.",
            evidence,
        ));
    }
    let mut clauses = Vec::new();
    for (site, role, label) in [
        (&v.defined, "when_defined", "when defined"),
        (&v.absent, "when_absent", "when absent"),
        (&v.shared, "in_both", "in both views"),
    ] {
        if let Some((line, name)) = site {
            evidence.push(doc.cite(*line, name, role));
            clauses.push(format!("{name} {label}"));
        }
    }
    Some(scan::question(
        "cpp_variants",
        format!(
            "{} parses with and without {}. Examples include {}.",
            name,
            v.flag,
            clauses.join(", ")
        ),
        "Compare what each build must preserve. Could the common operation move outside the platform-specific step?",
        "Both source views parsed. A shared location may run under a different condition. Macro expansion, active flags and execution remain unverified.",
        "Check the selected build flags and compare the cited calls or writes in both builds, including fallback and cleanup.",
        evidence,
    ))
}
