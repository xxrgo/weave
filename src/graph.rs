//! Name edges are candidates. A unique syntactic declaration is still not a resolver.
use crate::{
    facts::{Call, Function},
    model::Evidence,
    snapshot::{Document, Snapshot},
};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::facts::{Edge, Site};

pub struct Graph<'a> {
    pub snapshot: &'a Snapshot,
    test_files: &'a BTreeSet<usize>,
    pub definitions: &'a BTreeMap<String, Vec<Site>>,
    pub(crate) renamed: &'a BTreeMap<String, Vec<Edge>>,
    pub callers: &'a BTreeMap<String, Vec<Edge>>,
    pub(crate) field_sources: &'a BTreeMap<String, Vec<(usize, usize)>>,
}

/// Follow ordinary external Rust modules explicitly gated on tests. A helper need
/// not be a test entry point. Keep same-named modules in other packages separate.
fn rust_fixture_files(snapshot: &Snapshot) -> BTreeSet<usize> {
    let mut files = BTreeSet::new();
    for doc in &snapshot.files {
        if !doc.path.ends_with(".rs") || !doc.text.contains("cfg") {
            continue;
        }
        let base = doc.path.trim_end_matches(".rs");
        let (parent, stem) = base.rsplit_once('/').unwrap_or(("", base));
        let dir = if matches!(stem, "lib" | "main" | "mod") {
            parent
        } else {
            base
        };
        let mut gated = false;
        for line in doc.text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if line.starts_with("#[") {
                gated |= line.split_whitespace().collect::<String>() == "#[cfg(test)]";
                continue;
            }
            if !std::mem::take(&mut gated) {
                continue;
            }
            let decl = line
                .trim_start_matches("pub ")
                .trim_start_matches("pub(crate) ");
            let Some(name) = decl
                .strip_prefix("mod ")
                .and_then(|m| m.split_once(';'))
                .map(|v| v.0.trim())
            else {
                continue;
            };
            if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let prefix = if dir.is_empty() {
                name.to_owned()
            } else {
                format!("{dir}/{name}")
            };
            for path in [format!("{prefix}.rs"), format!("{prefix}/mod.rs")] {
                if let Ok(i) = snapshot
                    .files
                    .binary_search_by_key(&path.as_str(), |d| d.path.as_str())
                {
                    files.insert(i);
                }
            }
        }
    }
    files
}

/// An explicit import must identify the relative module. The final segment alone
/// cannot distinguish ./payments from ./unrelated/payments.
pub(crate) fn local_module(from: &str, to: &str, module: &str, family: u8) -> bool {
    let dest = to.rsplit_once('.').map_or(to, |(path, _)| path);
    let parent = from.rsplit_once('/').map_or("", |(dir, _)| dir);
    let package = if matches!(parent, "test" | "tests" | "__tests__") {
        ""
    } else {
        parent
            .strip_suffix("/tests")
            .or_else(|| parent.strip_suffix("/test"))
            .or_else(|| parent.strip_suffix("/__tests__"))
            .unwrap_or(parent)
    };
    let relative = |path: &str| {
        let mut parts: Vec<_> = parent.split('/').filter(|p| !p.is_empty()).collect();
        for p in path.split('/') {
            match p {
                "." => (),
                "" => return None,
                ".." => {
                    parts.pop()?;
                }
                name => parts.push(name),
            }
        }
        Some(parts.join("/"))
    };
    let target = match family {
        0 => {
            let Some(path) = module.strip_prefix("crate::") else {
                return false;
            };
            let path = path.replace("::", "/");
            let path = format!("src/{path}");
            let prefix = parent
                .split_once("/src/")
                .map(|(s, _)| s)
                .unwrap_or(package);
            if prefix == "src" || prefix.is_empty() {
                path
            } else {
                format!("{prefix}/{path}")
            }
        }
        1 => {
            if module.starts_with("..") {
                return false;
            }
            if let Some(name) = module.strip_prefix('.') {
                let Some(path) = relative(&name.replace('.', "/")) else {
                    return false;
                };
                path
            } else {
                let path = module.replace('.', "/");
                if dest == path || dest == format!("src/{path}") {
                    return true;
                }
                if package.is_empty() {
                    return false;
                }
                let qualified = format!("{package}/{path}");
                if dest == qualified {
                    return true;
                }
                format!("{package}/src/{path}")
            }
        }
        _ => {
            if !module.starts_with("./") && !module.starts_with("../") {
                return false;
            }
            let Some(path) = relative(module) else {
                return false;
            };
            if to == path {
                return true;
            }
            path
        }
    };
    dest == target
}

impl<'a> Graph<'a> {
    pub fn new(snapshot: &'a Snapshot) -> Self {
        let index = snapshot.names.get_or_init(|| {
            let mut names = crate::facts::NameIndex {
                test_files: rust_fixture_files(snapshot),
                ..Default::default()
            };
            for (file, doc) in snapshot.files.iter().enumerate() {
                let renames = doc
                    .entry
                    .syntax
                    .imports
                    .iter()
                    .filter_map(|i| Some((i.local.as_str(), i.remote.as_ref()?)))
                    .collect::<BTreeMap<_, _>>();
                for (i, source) in doc.entry.syntax.field_sources.iter().enumerate() {
                    let mut key = &source.operation;
                    if source.receiver_type.is_none()
                        && let Some(name) = renames.get(key.as_str())
                    {
                        key = name;
                    }
                    names
                        .field_sources
                        .entry(key.clone())
                        .or_default()
                        .push((file, i));
                }
                for (function, f) in doc.entry.syntax.functions.iter().enumerate() {
                    let owner = Site { file, function };
                    names
                        .definitions
                        .entry(f.name.clone())
                        .or_default()
                        .push(owner);
                    for (index, c) in f.calls.iter().enumerate() {
                        let edge = Edge { owner, index };
                        if c.receiver.is_none()
                            && let Some(remote) = renames.get(c.name.as_str())
                            && *remote != &c.name
                        {
                            names
                                .renamed
                                .entry((*remote).clone())
                                .or_default()
                                .push(edge);
                        }
                        if let Some(v) = names.callers.get_mut(&c.name) {
                            v.push(edge);
                        } else {
                            names.callers.insert(c.name.clone(), vec![edge]);
                        }
                    }
                }
            }
            names
        });
        Self {
            snapshot,
            test_files: &index.test_files,
            definitions: &index.definitions,
            callers: &index.callers,
            renamed: &index.renamed,
            field_sources: &index.field_sources,
        }
    }

    pub fn doc(&self, site: Site) -> &'a Document {
        &self.snapshot.files[site.file]
    }
    /// Resolve an unqualified tool reference only if the entire selected
    /// snapshot has one matching definition, across values and functions.
    pub(crate) fn declaration_file(&self, selector: &str) -> Result<Option<usize>, ()> {
        let leaf = selector.rsplit("::").next().unwrap_or(selector);
        let functions = self
            .definitions
            .get(leaf)
            .into_iter()
            .flatten()
            .filter(|site| self.function(**site).selected_by(selector))
            .map(|site| site.file);
        let items = self.snapshot.files.iter().enumerate().flat_map(|(i, d)| {
            d.entry
                .syntax
                .items
                .iter()
                .filter(move |item| item.selected_by(selector))
                .map(move |_| i)
        });
        let mut hits = functions.chain(items);
        let first = hits.next();
        if hits.next().is_some() {
            return Err(());
        }
        Ok(first)
    }
    pub fn function(&self, site: Site) -> &'a Function {
        &self.doc(site).entry.syntax.functions[site.function]
    }
    pub fn call(&self, edge: Edge) -> &'a Call {
        &self.function(edge.owner).calls[edge.index]
    }
    pub fn cite(&self, site: Site, line: u32, role: &str) -> Evidence {
        self.doc(site).cite(line, &self.function(site).name, role)
    }
    pub fn family(&self, site: Site) -> u8 {
        let ext = self.doc(site).path.rsplit('.').next().unwrap_or_default();
        match ext.to_ascii_lowercase().as_str() {
            "rs" => 0,
            "py" | "pyi" | "pyw" => 1,
            _ => 2,
        }
    }

    /// Helper functions in a test file also stay out of the production graph.
    pub fn test_only(&self, site: Site) -> bool {
        let path = self.doc(site).path.as_str();
        if self.test_files.contains(&site.file) || self.function(site).is_test {
            return true;
        }
        if self.family(site) == 0 {
            let doc = self.doc(site);
            let start = self.function(site).start;
            for line in (start.saturating_sub(8)..start).rev() {
                let attr = doc.line(line);
                if attr.is_empty() || attr.starts_with("//") {
                    continue;
                }
                if !attr.starts_with("#[") {
                    break;
                }
                if attr.split_whitespace().collect::<String>() == "#[cfg(test)]" {
                    return true;
                }
            }
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        path.split('/').any(|p| {
            matches!(
                p,
                "test"
                    | "tests"
                    | "__tests__"
                    | "spec"
                    | "specs"
                    | "benches"
                    | "benchmarks"
                    | "examples"
                    | "fixtures"
            )
        }) || name.contains(".test.")
            || name.contains(".spec.")
            || name.starts_with("test_")
            || name.contains("_test.")
            || name.ends_with("_tests.rs")
            || name == "tests.rs"
    }

    pub fn condition(&self, site: Site, line: u32) -> bool {
        let f = self.function(site);
        if !f.exits.contains(&line) && !f.assertions.contains(&line) {
            return true;
        }
        let text = self.doc(site).line(line);
        ["if ", "if(", "elif ", "match ", "switch ", "switch("]
            .iter()
            .any(|s| text.starts_with(s))
    }

    pub fn plausible_call(&self, edge: Edge, target: Site) -> bool {
        let call = self.call(edge);
        if let Some(owner) = &self.function(target).owner {
            let from = self.function(edge.owner);
            let receiver = if self.family(target) == 2 {
                "this"
            } else {
                "self"
            };
            return edge.owner.file == target.file
                && from.owner.as_ref() == Some(owner)
                && !call.qualified
                && !call.deferred
                && call.receiver.as_deref() == Some(receiver)
                && from.signature.as_ref().is_some_and(|sig| sig.instance)
                && self
                    .function(target)
                    .signature
                    .as_ref()
                    .is_some_and(|sig| sig.instance && sig.parameters.len() == call.args.len());
        }
        let file = self.doc(target).path.as_str();
        let mut parts = file.rsplit('/');
        let stem = parts
            .next()
            .unwrap_or_default()
            .split('.')
            .next()
            .unwrap_or_default();
        let module = if matches!(stem, "mod" | "__init__" | "index") {
            parts.next().unwrap_or(stem)
        } else {
            stem
        };
        if let Some(prefix) = call.receiver.as_deref() {
            if self.family(target) != 0 || !call.qualified {
                return false;
            }
            let qualifier = prefix.rsplit("::").next().unwrap_or_default();
            return qualifier == module
                || (matches!(qualifier, "self" | "crate" | "super")
                    && edge.owner.file == target.file);
        }
        let document = self.doc(edge.owner);
        let mut imports = document
            .entry
            .syntax
            .imports
            .iter()
            .filter(|binding| binding.local == call.name);
        let Some(binding) = imports.next() else {
            return true;
        };
        imports.next().is_none()
            && binding
                .remote
                .as_ref()
                .is_none_or(|remote| remote == &self.function(target).name)
            && binding.origin.as_deref().is_some_and(|origin| {
                local_module(&document.path, file, origin, self.family(target))
            })
    }

    pub fn single_target(&self, source: Site, name: &str) -> Option<Site> {
        let mut candidates = self
            .definitions
            .get(name)?
            .iter()
            .copied()
            .filter(|&s| self.family(s) == self.family(source) && !self.test_only(s));
        let one = candidates.next()?;
        candidates.next().is_none().then_some(one)
    }

    pub fn incoming(&self, site: Site) -> impl Iterator<Item = Edge> + '_ {
        let name = self.function(site).name.as_str();
        self.callers
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |e| self.family(e.owner) == self.family(site) && e.owner != site)
    }

    /// Prefer local callers. Include explicit renames and constructed
    /// receivers only for consumers that re-resolve each edge.
    pub fn nearby_callers(&self, site: Site) -> impl Iterator<Item = Edge> + '_ {
        let f = self.function(site);
        let calls = self
            .callers
            .get(f.name.as_str())
            .map_or(&[][..], Vec::as_slice);
        let left = calls.partition_point(|e| e.owner.file < site.file);
        let right = calls.partition_point(|e| e.owner.file <= site.file);
        calls[left..right]
            .iter()
            .chain(self.renamed.get(&f.name).into_iter().flatten())
            .chain(calls[..left].iter().chain(&calls[right..]))
            .copied()
            .filter(move |e| e.owner != site && self.family(e.owner) == self.family(site))
    }

    /// Nearest assertion in a test containing a same-name call. Never certifies execution.
    pub fn assertion(&self, site: Site) -> Option<Evidence> {
        if self.single_target(site, &self.function(site).name) != Some(site) {
            return None;
        }
        let guarded = self
            .function(site)
            .guards
            .iter()
            .any(|&n| self.condition(site, n));
        let mut best = None;
        for e in self.incoming(site).take(512) {
            let f = self.function(e.owner);
            let call = self.call(e);
            if !f.is_test
                || !self.plausible_call(e, site)
                || self.doc(e.owner).entry.syntax.incomplete
                || call.receiver.is_none()
                    && (f
                        .signature
                        .as_ref()
                        .is_some_and(|sig| sig.parameters.contains(&call.name))
                        || f.shadows(call)
                        || self
                            .definitions
                            .get(call.name.as_str())
                            .is_some_and(|sites| {
                                sites.iter().any(|s| s.file == e.owner.file && *s != site)
                            }))
            {
                continue;
            }
            let line = self.call(e).line;
            for &at in f.assertions.iter().take(64) {
                let distance = at.abs_diff(line);
                if distance > 10 {
                    continue;
                }
                let assertion = self.doc(e.owner).line(at);
                let negative = guarded
                    && [
                        "assertRaises",
                        "assertThrows",
                        "raises(",
                        ".is_err()",
                        "toThrow",
                        "assert.throws",
                        "assertFalse",
                    ]
                    .iter()
                    .any(|t| assertion.contains(t));
                let candidate = (!negative, distance, e.owner, at);
                if best.is_none_or(|b| candidate < b) {
                    best = Some(candidate)
                }
            }
        }
        best.map(|(_, _, s, line)| self.cite(s, line, "assertion"))
    }

    pub fn containing(&self, file: usize, line: u32) -> Option<Site> {
        self.snapshot.files[file]
            .entry
            .syntax
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.start <= line && line <= f.end)
            .min_by_key(|(_, f)| f.end.saturating_sub(f.start))
            .map(|(function, _)| Site { file, function })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_entry_and_follow_up_share_only_the_exact_snapshot_index() {
        let s = crate::snapshot::fixture(&[(
            "one.py",
            "def pick(x): return x\ndef main(x): return pick(x)\n",
        )]);
        let a = Graph::new(&s);
        let b = Graph::new(&s);
        let def = a.definitions["pick"].as_ptr();
        assert_eq!(def, b.definitions["pick"].as_ptr());
        assert_eq!(a.callers["pick"].as_ptr(), b.callers["pick"].as_ptr());
        let fresh = s.clone().updated(vec![]);
        assert_eq!(def, Graph::new(&fresh).definitions["pick"].as_ptr());
        let update = s.replacing(
            0,
            "def choose(x): return x\ndef entry(x): return choose(x)\n".into(),
            Default::default(),
        );
        let new = Graph::new(&update);
        assert!(!new.definitions.contains_key("pick"));
        assert!(new.callers.contains_key("choose"));
        assert!(a.callers.contains_key("pick"));
        assert!(!a.definitions.contains_key("choose"));
    }
}
