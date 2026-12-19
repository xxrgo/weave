//! Materialize an immutable graph input from exact file bytes. No disk fallback.
use crate::{
    facts::Syntax,
    model::{Coverage, Evidence, compact},
    syntax,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

pub const EXTRACTOR: u32 = 49;

#[derive(Clone, Debug)]
pub struct Input {
    pub path: String,
    pub text: String,
    pub digest: String,
    prepared: Option<Syntax>,
}

impl Input {
    pub fn prepare(&mut self, prior: &Cache) {
        if syntax::packs::for_path(&self.path).id != crate::facts::Pack::Text
            && prior
                .get(&self.path)
                .is_none_or(|e| e.digest != self.digest)
        {
            self.prepared = Some(syntax::extract(&self.path, &self.text));
        }
    }
    pub fn new(path: &str, text: String) -> Self {
        let digest = blake3::hash(text.as_bytes()).to_hex().to_string();
        Self {
            path: path.to_owned(),
            text,
            digest,
            prepared: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Inputs {
    pub files: Vec<Input>,
    pub coverage: Coverage,
    /// Live selection policy, never persisted as part of the source identity.
    pub scope: Option<blake3::Hash>,
}

impl From<Inputs> for Coverage {
    fn from(inputs: Inputs) -> Self {
        inputs.coverage
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub digest: String,
    pub syntax: Syntax,
}

pub type Cache = BTreeMap<String, Entry>;

#[derive(Debug)]
pub struct Document {
    pub path: String,
    pub pack: crate::facts::Pack,
    pub declarations_only: bool,
    pub text: String,
    pub entry: Entry,
    pub text_only: bool,
    starts: OnceLock<Vec<usize>>,
}

impl Document {
    pub(crate) fn language_name(&self) -> &'static str {
        syntax::packs::for_path(&self.path).name
    }

    /// An unqualified declaration cannot shadow a second item or a
    /// callable with the same spelling. Preserve ambiguity for the caller.
    pub(crate) fn named_item(
        &self,
        selector: &str,
    ) -> Result<Option<&crate::facts::NamedItem>, ()> {
        let syntax = &self.entry.syntax;
        let mut items = syntax.items.iter().filter(|d| d.selected_by(selector));
        let Some(item) = items.next() else {
            return Ok(None);
        };
        if items.next().is_some() || syntax.functions.iter().any(|f| f.selected_by(selector)) {
            return Err(());
        }
        Ok(Some(item))
    }
    /// The index includes overloads that have no work observations.
    pub fn focused_functions(&self) -> &[crate::facts::Function] {
        &self.entry.syntax.cpp_work
    }

    fn from_input(input: Input, prior: Option<Entry>) -> Self {
        let Input {
            path,
            text,
            digest,
            prepared,
        } = input;
        let handler = syntax::packs::for_path(&path);
        let pack = handler.id;
        let text_only = !handler.shared_graph();
        let declarations_only = handler.declarations_only(&path);
        let entry = prior.unwrap_or_else(|| {
            let syntax = if pack == crate::facts::Pack::Text {
                Syntax::default()
            } else {
                prepared.unwrap_or_else(|| syntax::extract(&path, &text))
            };
            Entry { digest, syntax }
        });
        Self {
            path,
            pack,
            declarations_only,
            text,
            text_only,
            entry,
            starts: OnceLock::new(),
        }
    }

    fn starts(&self) -> &[usize] {
        self.starts.get_or_init(|| {
            std::iter::once(0)
                .chain(self.text.match_indices('\n').map(|(i, _)| i + 1))
                .collect()
        })
    }

    pub fn line(&self, line: u32) -> &str {
        let starts = self.starts();
        let Some(&start) = starts.get(line.wrapping_sub(1) as usize) else {
            return "";
        };
        let end = starts
            .get(line as usize)
            .copied()
            .unwrap_or(self.text.len());
        self.text[start..end].trim()
    }

    pub fn range(&self, first: u32, last: u32) -> &str {
        let starts = self.starts();
        let start = starts
            .get(first.wrapping_sub(1) as usize)
            .copied()
            .unwrap_or(self.text.len());
        let end = starts
            .get(last as usize)
            .copied()
            .unwrap_or(self.text.len());
        self.text.get(start..end).unwrap_or("")
    }

    pub fn cite_text(&self, offset: usize, role: &str) -> Evidence {
        let starts = self.starts();
        let line = starts.partition_point(|&n| n <= offset);
        let mut e = self.cite(line as u32, "", role);
        e.column = Some(self.text[starts[line - 1]..offset].chars().count() as u32 + 1);
        e.basis = "text".into();
        e
    }

    pub fn cite(&self, line: u32, symbol: &str, role: &str) -> Evidence {
        Evidence {
            path: self.path.clone(),
            line,
            column: None,
            end_line: None,
            basis: "syntax".into(),
            role: role.to_owned(),
            symbol: compact(symbol, 72),
            digest: self.entry.digest.clone(),
            branch: None,
            revision: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Selection policy for validation, never persisted.
    pub(crate) limited: bool,
    pub(crate) priority: Vec<String>,
    pub(crate) byte_limit: Option<usize>,
    pub(crate) file_limit: Option<usize>,
    /// Derived only on demand from these exact immutable documents.
    pub(crate) names: Arc<OnceLock<crate::facts::NameIndex>>,
    pub files: Vec<Arc<Document>>,
    pub coverage: Coverage,
    pub scope: Option<blake3::Hash>,
    pub id: String,
    pub reused: usize,
    pub changed: bool,
}

pub fn build(mut inputs: Inputs, mut cache: Cache) -> Snapshot {
    inputs.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let mut files = Vec::with_capacity(inputs.files.len());
    let mut reused = 0;
    for input in inputs.files {
        let prior = cache
            .remove(&input.path)
            .filter(|e| e.digest == input.digest);
        reused += usize::from(prior.is_some());
        files.push(Arc::new(Document::from_input(input, prior)));
    }
    let changed = !cache.is_empty() || reused != files.len();
    Snapshot::assemble(files, inputs.coverage, inputs.scope, reused, changed)
}

impl Snapshot {
    #[cfg(test)]
    pub fn indexed_lines(&self) -> (usize, usize) {
        self.files
            .iter()
            .filter(|d| d.starts.get().is_some())
            .fold((0, 0), |(n, bytes), doc| (n + 1, bytes + doc.text.len()))
    }

    /// Only the adapter can establish that membership and policy still match.
    pub fn updated(mut self, edits: Vec<(usize, Input)>) -> Self {
        let reused = self.files.len() - edits.len();
        if edits.is_empty() {
            self.reused = reused;
            self.changed = false;
            return self;
        }
        for (i, input) in edits {
            debug_assert_eq!(self.files[i].path, input.path);
            self.files[i] = Arc::new(Document::from_input(input, None));
        }
        debug_assert_eq!(self.coverage.skipped, 0);
        let mut next = Self::assemble(self.files, Coverage::default(), self.scope, reused, true);
        next.priority = self.priority;
        next.limited = self.limited;
        next.byte_limit = self.byte_limit;
        next.file_limit = self.file_limit;
        next
    }

    /// Reuse immutable observations, including any computed line offsets. Derive
    /// coverage from the original scan so a repair can clear a syntax warning.
    pub fn replacing(&self, index: usize, text: String, scan: Coverage) -> Self {
        self.replacing_many(vec![(index, text)], scan)
    }

    /// Build just the final composition. No intermediate state has to
    /// compile, fit the byte limit, or be a useful program by itself.
    pub(crate) fn replacing_many(&self, changes: Vec<(usize, String)>, scan: Coverage) -> Self {
        let mut files = self.files.clone();
        let reused = files.len() - changes.len();
        for (index, text) in changes {
            let input = Input::new(&files[index].path, text);
            files[index] = Arc::new(Document::from_input(input, None));
        }
        Self::assemble(files, scan, None, reused, true)
    }

    fn assemble(
        files: Vec<Arc<Document>>,
        mut coverage: Coverage,
        scope: Option<blake3::Hash>,
        reused: usize,
        changed: bool,
    ) -> Self {
        let mut id = blake3::Hasher::new();
        id.update(&EXTRACTOR.to_le_bytes());
        coverage.packs.clear();
        for doc in &files {
            *coverage.packs.entry(doc.pack).or_default() += 1;
            id.update(doc.path.as_bytes());
            id.update(&[0]);
            id.update(doc.entry.digest.as_bytes());
            if doc.text_only {
                let native = doc.entry.syntax.cpp.as_deref();
                if let Some(unit) = native {
                    if unit.truncated {
                        coverage.note("C++ data limit");
                    }
                    let totals = coverage.cpp.get_or_insert_with(Default::default);
                    totals.files += 1;
                    totals.data_limited_files += usize::from(unit.truncated);
                    *totals.file_kinds.entry(unit.category().into()).or_default() += 1;
                    totals.test_files += usize::from(unit.test);
                    totals.unsupported_declarators += unit.unavailable;
                    totals.partial_files += usize::from(unit.partial);
                    totals.declarations += unit.declarations.len() + unit.types.len();
                    if unit.functions.iter().any(|v| !v.incomplete || v.variants)
                        || !unit.types.is_empty()
                        || !unit.declarations.is_empty()
                        || matches!(unit.category(), "data" | "wrapper" | "directives")
                    {
                        totals.syntax_files += 1;
                        coverage.syntax_files += 1;
                    } else {
                        totals.text_files += 1;
                        coverage.text_files += 1;
                    }
                    for fun in &unit.functions {
                        if fun.incomplete && !fun.variants {
                            totals.unavailable += 1;
                            continue;
                        }
                        totals.definitions += 1;
                        totals.guarded_definitions += usize::from(fun.decl.guarded);
                        totals.variant_functions += usize::from(fun.variants);
                        totals.call_sites += fun.calls.len();
                        if unit.test {
                            totals.test_definitions += 1;
                            totals.test_call_sites += fun.calls.len();
                        }
                        totals.assertion_sites += fun.checks.len();
                        for c in &fun.calls {
                            totals.deferred_calls += usize::from(c.deferred);
                            totals.guarded_calls += usize::from(c.guarded);
                            totals.build_dependent_calls +=
                                usize::from(c.build || fun.decl.guarded);
                        }
                    }
                    if unit.unavailable > 0 {
                        coverage.note("unsupported C++ declarators")
                    }
                    if unit.partial {
                        coverage.note("C++ syntax incomplete");
                    }
                } else {
                    coverage.text_files += 1
                }
                if native.is_some_and(|v| v.test && v.functions.iter().any(|f| !f.incomplete)) {
                    coverage.note("C++ test references do not establish execution");
                } else if !doc.entry.syntax.cpp_work.is_empty() {
                    coverage.note("limited C++ analysis");
                } else if !doc.entry.syntax.cpp_items.is_empty() {
                    coverage.note("C++ definitions for navigation only");
                } else if native
                    .is_some_and(|v| matches!(v.category(), "data" | "wrapper" | "directives"))
                {
                    coverage.note("C++ data and directives for navigation only");
                } else if !crate::text::prose_or_data(&doc.path) {
                    coverage.note("text only for unparsed sources");
                }
            } else {
                coverage.syntax_files += 1;
            }
            if doc.entry.syntax.cpp_partial {
                let cpp = &doc.entry.syntax.cpp_work;
                if cpp.iter().any(|f| f.cpp_branches.is_some()) {
                    coverage.note("conditional C++ paths analyzed separately");
                }
                if cpp
                    .iter()
                    .any(|f| f.pipeline.is_none() && f.cpp_branches.is_none())
                {
                    coverage.note("some C++ functions could not be analyzed");
                }
            }
            if doc.entry.syntax.incomplete {
                coverage.note("syntax incomplete");
            }
            if doc.entry.syntax.result_branch_limit {
                coverage.note("result branch comparison limit");
            }
            coverage.bytes += doc.text.len();
        }
        coverage.files = files.len();
        Self {
            priority: vec![],
            limited: false,
            byte_limit: None,
            file_limit: None,
            names: Arc::default(),
            files,
            coverage,
            scope,
            id: id.finalize().to_hex().to_string(),
            reused,
            changed,
        }
    }
}

#[cfg(test)]
pub fn fixture(files: &[(&str, &str)]) -> Snapshot {
    build(
        Inputs {
            files: files
                .iter()
                .map(|(p, t)| Input::new(p, (*t).to_owned()))
                .collect(),
            ..Inputs::default()
        },
        Cache::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_length_change_and_rename_do_not_reuse_stale_facts() {
        let old = fixture(&[
            ("a.py", "def left(): pass"),
            ("b.py", "def keep(): pass"),
            ("c.py", "def last(): pass"),
        ]);
        let cache = old
            .files
            .iter()
            .map(|d| (d.path.clone(), d.entry.clone()))
            .collect();
        let new = build(
            Inputs {
                files: vec![
                    Input::new("a.py", "def gone(): pass".into()),
                    Input::new("b.py", "def keep(): pass".into()),
                    Input::new("d.py", "def last(): pass".into()),
                ],
                ..Inputs::default()
            },
            cache,
        );
        assert_eq!(new.reused, 1);
        assert_eq!(new.files[0].entry.syntax.functions[0].name, "gone");
        assert_ne!(old.id, new.id);
    }

    #[test]
    fn source_references_use_one_based_lines_and_exact_bytes() {
        let snap = fixture(&[("x.py", "# é\r\ndef total():\r\n    pass")]);
        let doc = &snap.files[0];
        assert_eq!(doc.line(0), "");
        assert_eq!(doc.line(1), "# é");
        assert_eq!(doc.line(2), "def total():");
        assert_eq!(doc.range(2, 3), "def total():\r\n    pass");
        assert_eq!(doc.line(4), "");
    }

    #[test]
    fn replacement_shares_unmodified_documents_and_only_indexes_consulted_lines() {
        let original = "def quote(order):\n    return order\n";
        let proposal = "def quote(order):\n    return cost(order)\n";
        let peer = "def cost(order):\n    return order\n";
        let base = fixture(&[
            ("peer.py", peer),
            ("entry.py", original),
            ("readme.txt", "notes"),
        ]);
        assert!(base.files.iter().all(|doc| doc.starts.get().is_none()));
        assert_eq!(base.files[1].line(1), "def cost(order):");
        let proposed = base.replacing(0, proposal.to_owned(), Coverage::default());
        assert_eq!(proposed.reused, 2);
        for i in [1, 2] {
            assert!(Arc::ptr_eq(&base.files[i], &proposed.files[i]));
        }
        assert!(proposed.files[1].starts.get().is_some());
        assert!(proposed.files[2].starts.get().is_none());
        assert!(!Arc::ptr_eq(&base.files[0], &proposed.files[0]));
        assert_eq!(base.files[0].text, original);
        assert_eq!(proposed.files[0].line(2), "return cost(order)");
        assert!(base.files[0].starts.get().is_none());
        let clean = fixture(&[
            ("peer.py", peer),
            ("entry.py", proposal),
            ("readme.txt", "notes"),
        ]);
        assert_eq!(clean.id, proposed.id);
        assert_eq!(clean.coverage, proposed.coverage);
        assert_eq!(clean.files[0].entry.syntax, proposed.files[0].entry.syntax);
    }

    #[test]
    fn replacing_a_broken_source_recomputes_coverage_without_erasing_scan_limits() {
        let mut inputs = Inputs::default();
        inputs.coverage.note("file limit");
        inputs.coverage.skipped = 1;
        inputs
            .files
            .push(Input::new("one.py", "def broken(\n".into()));
        inputs
            .files
            .push(Input::new("two.py", "def broken(\n".into()));
        let scan = inputs.coverage.clone();
        let both = build(inputs, Cache::new());
        let one = both.replacing(1, "def ok(): pass\n".into(), scan.clone());
        let none = one.replacing(0, "def fixed(): pass\n".into(), scan.clone());
        assert!(
            both.coverage
                .reasons
                .iter()
                .any(|s| s == "syntax incomplete")
        );
        assert_eq!(both.coverage.reasons, one.coverage.reasons);
        assert_eq!(none.coverage.reasons, ["file limit"]);
        assert_eq!(none.coverage.skipped, 1);
        assert_eq!(
            none.replacing(1, "def (\n".into(), scan).coverage.reasons,
            both.coverage.reasons
        );
    }
}
