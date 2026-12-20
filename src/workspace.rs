//! The only live source adapter. Ignore rules are local to the requested tree.
mod batch;
#[cfg(test)]
pub(crate) mod counts;
use crate::{
    model::compact,
    snapshot::{self, Cache, Input, Inputs, Snapshot},
    text,
};
use anyhow::{Context, Result, ensure};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const DEFAULT_FILES: usize = 100_000;
pub const MAX_FILE_BYTES: usize = 4 << 20;
pub const MAX_BYTES: usize = 512 << 20;
const MAX_ENTRIES: usize = 150_000;
const MAX_DEPTH: usize = 64;

pub fn root(dir: &Path) -> Result<PathBuf> {
    let root = dir.canonicalize().context("cannot open the project root")?;
    ensure!(root.is_dir(), "the project root must be a directory");
    Ok(root)
}

pub fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT includes junctions.
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn safe_part(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && compact(name, 240) == name
}

fn excluded_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "target"
            | "dist"
            | "node_modules"
            | "build"
            | "out"
            | "vendor"
            | "vendors"
            | "third_party"
            | "third-party"
            | "generated"
            | "__pycache__"
            | "venv"
            | "coverage"
            | "obj"
            | "bower_components"
            | "site-packages"
            | "backup"
            | "backups"
            | "private"
            | "secrets"
            | "vault"
            | "__snapshots__"
    )
}

pub fn allowed_path(path: &str) -> bool {
    if path.len() > 420 {
        return false;
    }
    let mut parts = path.rsplit('/');
    let Some(file) = parts.next() else {
        return false;
    };
    safe_part(file)
        && text::eligible_name(file)
        && parts.all(|name| safe_part(name) && !excluded_dir(name))
}

/// Apply the live checkout's exclusion policy before reading a prospective source
/// (for example, a blob that exists only on another branch).
pub fn candidate(root: &Path, relative: &str) -> Result<bool> {
    if !allowed_path(relative) {
        return Ok(false);
    }
    let mut dir = root.to_owned();
    let mut rules = Vec::new();
    let git = root.join(".git");
    if git
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && !link(&m))
        && git
            .join("info")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !link(&m))
    {
        rules.push(ignore_rules(root, &[".git/info/exclude"], None)?);
    }
    let mut parts = relative.split('/').peekable();
    let mut exists = true;
    while let Some(part) = parts.next() {
        if exists {
            rules.push(ignore_rules(
                &dir,
                &[".gitignore", ".ignore", ".weaveignore"],
                None,
            )?);
        }
        dir.push(part);
        let folder = parts.peek().is_some();
        let decision = rules
            .iter()
            .rev()
            .map(|m| m.matched(&dir, folder))
            .find(|m| !m.is_none());
        if decision.is_some_and(|d| d.is_ignore()) {
            return Ok(false);
        }
        match dir.symlink_metadata() {
            Ok(meta) => {
                if link(&meta) || folder != meta.is_dir() {
                    return Ok(false);
                }
                if folder && dir.join(".git").symlink_metadata().is_ok() {
                    return Ok(false);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => exists = false,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

pub fn read_bounded(path: &Path, budget: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    read_into(path, budget, &mut bytes)?;
    Ok(bytes)
}

fn read_into(path: &Path, budget: usize, bytes: &mut Vec<u8>) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        !link(&meta) && meta.is_file(),
        "expected a regular local file"
    );
    ensure!(meta.len() <= budget as u64, "file exceeds read budget");
    bytes.clear();
    bytes.reserve(meta.len() as usize + 1);
    fs::File::open(path)?
        .take((budget + 1) as u64)
        .read_to_end(bytes)?;
    ensure!(bytes.len() <= budget, "file grew beyond read budget");
    Ok(())
}

fn frame(hash: &mut blake3::Hasher, bytes: &[u8]) {
    hash.update(&bytes.len().to_le_bytes());
    hash.update(bytes);
}

/// Read ignore files explicitly so a symlink or invalid rule cannot widen scope.
fn ignore_rules(
    dir: &Path,
    files: &[&str],
    mut scope: Option<&mut blake3::Hasher>,
) -> Result<Gitignore> {
    let mut builder = GitignoreBuilder::new(dir);
    #[cfg(windows)]
    builder.case_insensitive(true)?;
    for name in files {
        let path = dir.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let bytes = read_bounded(&path, 256 * 1024)?;
        // A change can affect a branch-only candidate even when the active
        // file list stays identical. Bind the exact bytes used by this walk.
        if let Some(hash) = scope.as_deref_mut() {
            hash.update(b"rule");
            frame(hash, path.as_os_str().as_encoded_bytes());
            frame(hash, &bytes);
        }
        for line in std::str::from_utf8(&bytes)?
            .trim_start_matches('\u{feff}')
            .lines()
        {
            builder.add_line(None, line)?;
        }
    }
    Ok(builder.build()?)
}

struct Walk {
    priority: Vec<String>,
    selected: Vec<(usize, PathBuf, String, u64)>,
    pending: Vec<batch::Candidate>,
    inputs: Inputs,
    rules: Vec<Gitignore>,
    scope: blake3::Hasher,
    bytes: usize,
    remaining: usize,
    max_files: usize,
    max_bytes: usize,
    stopped: bool,
}

/// Only needed for several selected paths. Finish their prefixes before
/// filling spare capacity with siblings. Preserve the exact ignore stack
/// and directory listing from this walk, including nested exclusions.
struct Siblings {
    dir: PathBuf,
    relative: String,
    depth: usize,
    rules: Vec<Gitignore>,
    names: Vec<String>,
}

impl Walk {
    fn skip(&mut self, reason: &str) {
        self.inputs.coverage.exclude(reason);
        self.inputs.coverage.note(reason);
    }

    fn visit(
        &mut self,
        dir: &Path,
        rel: &str,
        depth: usize,
        mut later: Option<&mut Vec<Siblings>>,
    ) {
        if depth > MAX_DEPTH {
            self.skip("depth limit");
            return;
        }
        // An empty directory can shadow an otherwise eligible branch blob.
        self.scope.update(b"dir");
        frame(&mut self.scope, rel.as_bytes());
        let Ok(rules) = ignore_rules(
            dir,
            &[".gitignore", ".ignore", ".weaveignore"],
            Some(&mut self.scope),
        ) else {
            self.skip("unreadable ignore rules");
            return;
        };
        let Ok(entries) = fs::read_dir(dir) else {
            self.skip("unreadable directory");
            return;
        };
        let mut children = Vec::new();
        for entry in entries {
            if self.remaining == 0 {
                self.skip("directory entry limit");
                self.stopped = true;
                return;
            }
            self.remaining -= 1;
            let Ok(entry) = entry else {
                self.skip("unreadable entry");
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                self.skip("unsupported path");
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if !safe_part(&name) {
                self.skip("unsupported path");
                continue;
            }
            children.push(name);
        }
        children.sort_unstable();
        // Reorder existing directory entries only. No supplied string is
        // joined to the checkout or read outside the ordinary rules.
        let mut selected = 0;
        for target in self.priority.iter().rev() {
            let next = if rel.is_empty() {
                Some(target.as_str())
            } else {
                target.strip_prefix(rel).and_then(|s| s.strip_prefix('/'))
            };
            if let Some(name) = next.and_then(|p| p.split('/').next())
                && let Some(i) = children.iter().position(|c| c == name)
            {
                selected += usize::from(i >= selected);
                children[..=i].rotate_right(1);
            }
        }
        self.rules.push(rules);
        let siblings = if later.is_some() && selected < children.len() {
            Some(children.split_off(selected))
        } else {
            None
        };
        self.children(dir, rel, depth, children, later.as_deref_mut());
        if let (Some(queue), Some(names)) = (later, siblings) {
            queue.push(Siblings {
                dir: dir.to_owned(),
                relative: rel.to_owned(),
                depth,
                rules: self.rules.clone(),
                names,
            });
        }
        self.rules.pop();
    }

    fn children(
        &mut self,
        dir: &Path,
        rel: &str,
        depth: usize,
        children: Vec<String>,
        mut later: Option<&mut Vec<Siblings>>,
    ) {
        for name in children {
            if self.stopped {
                break;
            }
            let path = dir.join(&name);
            let Ok(meta) = path.symlink_metadata() else {
                self.skip("unreadable entry");
                continue;
            };
            if link(&meta) {
                self.inputs.coverage.exclude("link skipped");
                continue;
            }
            let directory = meta.is_dir();
            let decision = self
                .rules
                .iter()
                .rev()
                .map(|m| m.matched(&path, directory))
                .find(|m| !m.is_none());
            if decision.is_some_and(|d| d.is_ignore()) {
                continue;
            }
            let relative = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if relative.len() > 420 {
                self.skip("path length limit");
                continue;
            }
            if directory {
                if excluded_dir(&name) {
                    continue;
                }
                match path.join(".git").symlink_metadata() {
                    Ok(_) => {
                        self.scope.update(b"nested");
                        frame(&mut self.scope, relative.as_bytes());
                        if self.priority.iter().any(|p| {
                            p == &relative
                                || p.strip_prefix(&relative)
                                    .is_some_and(|tail| tail.starts_with('/'))
                        }) {
                            self.skip("selected path enters a nested repository. Inspect it as a separate root");
                        }
                        continue;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {
                        self.skip("unreadable directory");
                        continue;
                    }
                }
                self.visit(&path, &relative, depth + 1, later.as_deref_mut());
            } else if meta.is_file() && text::eligible_name(&name) {
                if later.is_some() {
                    // A directory can contain both the first and last
                    // requested file. Apply budgets in request order across
                    // directories, after ordinary admission at every leaf.
                    let rank = self
                        .priority
                        .iter()
                        .position(|p| p == &relative)
                        .unwrap_or(self.priority.len());
                    self.selected.push((rank, path, relative, meta.len()));
                } else {
                    self.file(&path, &relative, meta.len());
                }
            }
        }
    }

    fn file(&mut self, path: &Path, rel: &str, len: u64) {
        if self.pending.len() >= self.max_files {
            self.skip("file limit");
            self.stopped = true;
            return;
        }
        if len > MAX_FILE_BYTES as u64 {
            self.skip("file size limit");
            return;
        }
        if self.bytes + len as usize > self.max_bytes {
            self.skip("byte limit");
            self.stopped = true;
            return;
        }
        self.bytes += len as usize;
        self.pending.push(batch::Candidate {
            path: path.to_path_buf(),
            relative: rel.to_owned(),
            size: len as usize,
            #[cfg(test)]
            meter: counts::current(),
        });
    }
}

pub fn collect(root: &Path, max_files: usize) -> Inputs {
    read_tree(root, max_files, None)
}

pub fn analyze(root: &Path, max_files: usize, cache: Cache) -> Snapshot {
    let inputs = read_tree(root, max_files, Some(&cache));
    snapshot::build(inputs, cache)
}

pub(crate) fn read_tree(root: &Path, max_files: usize, prior: Option<&Cache>) -> Inputs {
    load(select(root, max_files), prior)
}

fn load(mut walk: Walk, prior: Option<&Cache>) -> Inputs {
    let mut withheld = false;
    for (index, entry) in batch::load(&walk.pending, prior).into_iter().enumerate() {
        match entry {
            Ok(file) => walk.inputs.files.push(file),
            Err(reason) => {
                // Only acknowledge a supplied exact source, never enumerate
                // rejected names, locations, expressions or credential keys.
                if reason == "sensitive input excluded"
                    && walk
                        .priority
                        .iter()
                        .any(|p| *p == walk.pending[index].relative)
                {
                    withheld = true;
                }
                walk.skip(reason)
            }
        }
    }
    if withheld {
        walk.inputs.coverage.note(crate::model::WITHHELD);
    }
    // A change in why a scan was incomplete matters independently of the
    // syntax and language warnings added later by snapshot assembly.
    for reason in &walk.inputs.coverage.reasons {
        walk.scope.update(b"skip");
        frame(&mut walk.scope, reason.as_bytes());
    }
    for (reason, count) in &walk.inputs.coverage.excluded {
        frame(&mut walk.scope, reason.as_bytes());
        walk.scope.update(&(*count as u64).to_le_bytes());
    }
    walk.inputs.scope = Some(walk.scope.finalize());
    walk.inputs
}

fn select(root: &Path, max_files: usize) -> Walk {
    ordered(root, max_files, MAX_BYTES, vec![])
}

/// Put selected entries first in the initial metadata walk. Replay this
/// order at validation, even after resident reuse. Complete inventories are
/// sorted by path during assembly. A capped selection stays query-local.
pub(crate) fn focused(
    root: &Path,
    max_files: usize,
    cache: Cache,
    priority: &[String],
) -> (Snapshot, crate::model::Coverage) {
    budgeted(root, max_files, MAX_BYTES, cache, priority)
}

pub(crate) fn budgeted(
    root: &Path,
    max_files: usize,
    max_bytes: usize,
    cache: Cache,
    priority: &[String],
) -> (Snapshot, crate::model::Coverage) {
    let walk = ordered(root, max_files, max_bytes, priority.to_vec());
    let limited = walk.stopped && !priority.is_empty();
    let order = priority.to_vec();
    let mut inputs = load(walk, Some(&cache));
    if limited {
        inputs
            .coverage
            .note("prioritized selected paths at capacity");
    }
    let scan = inputs.coverage.clone();
    let mut current = snapshot::build(inputs, cache);
    current.priority = order;
    current.limited = limited;
    current.byte_limit = (max_bytes != MAX_BYTES).then_some(max_bytes);
    current.file_limit = Some(max_files);
    (current, scan)
}

fn ordered(root: &Path, max_files: usize, max_bytes: usize, priority: Vec<String>) -> Walk {
    let mut scope = blake3::Hasher::new();
    frame(&mut scope, root.as_os_str().as_encoded_bytes());
    scope.update(&max_files.to_le_bytes());
    scope.update(&max_bytes.to_le_bytes());
    let mut walk = Walk {
        priority,
        selected: vec![],
        pending: vec![],
        inputs: Inputs::default(),
        rules: Vec::new(),
        scope,
        bytes: 0,
        remaining: MAX_ENTRIES,
        max_files,
        max_bytes,
        stopped: false,
    };
    let git = root.join(".git");
    if git
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && !link(&m))
        && git
            .join("info")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !link(&m))
    {
        match ignore_rules(root, &[".git/info/exclude"], Some(&mut walk.scope)) {
            Ok(rules) => walk.rules.push(rules),
            Err(_) => {
                walk.skip("unreadable ignore rules");
                return walk;
            }
        }
    }
    let mut siblings = Vec::new();
    walk.visit(
        root,
        "",
        0,
        (walk.priority.len() > 1).then_some(&mut siblings),
    );
    let mut selected = std::mem::take(&mut walk.selected);
    let listing_stopped = std::mem::take(&mut walk.stopped);
    selected.sort_by_key(|item| item.0);
    for (_, path, relative, len) in selected {
        walk.file(&path, &relative, len);
        if walk.stopped {
            break;
        }
    }
    walk.stopped |= listing_stopped;
    for part in siblings {
        if walk.stopped {
            break;
        }
        walk.rules = part.rules;
        walk.children(&part.dir, &part.relative, part.depth, part.names, None);
    }
    walk
}

fn check_selection(
    root: &Path,
    max_files: usize,
    snapshot: &Snapshot,
    retry: bool,
) -> Option<Vec<(usize, Input)>> {
    let mut walk = ordered(
        root,
        max_files,
        snapshot.byte_limit.unwrap_or(MAX_BYTES),
        snapshot.priority.clone(),
    );
    if Some(walk.scope.finalize()) != snapshot.scope
        || walk.inputs.coverage.skipped != 0
        || walk.pending.len() != snapshot.files.len()
    {
        return None;
    }
    // Apply bounds in traversal order before aligning with snapshot order.
    walk.pending
        .sort_unstable_by(|a, b| a.relative.cmp(&b.relative));
    batch::check(&walk.pending, snapshot, retry)
}

/// For a prepared repeat, keep edited bytes from the check itself. Any
/// uncertainty about membership or admission requires normal reconciliation.
pub fn refresh(root: &Path, max_files: usize, snapshot: Snapshot) -> Option<Snapshot> {
    if snapshot.coverage.skipped != 0 {
        return None;
    }
    let edits = check_selection(root, max_files, &snapshot, true)?;
    Some(snapshot.updated(edits))
}

/// A publication barrier against concurrent edits, removals and newly visible files.
pub fn consistent(root: &Path, max_files: usize, snapshot: &Snapshot) -> bool {
    if snapshot.coverage.skipped == 0 {
        return check_selection(root, max_files, snapshot, false)
            .is_some_and(|edits| edits.is_empty());
    }
    // A skipped candidate could have become eligible (e.g. binary to text).
    // Replay admission, including all failures, before trusting a partial scan.
    let mut now = if snapshot.byte_limit.is_none() && snapshot.priority.is_empty() {
        collect(root, max_files)
    } else {
        load(
            ordered(
                root,
                max_files,
                snapshot.byte_limit.unwrap_or(MAX_BYTES),
                snapshot.priority.clone(),
            ),
            None,
        )
    };
    now.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    now.scope == snapshot.scope
        && now.coverage.skipped == snapshot.coverage.skipped
        && now.files.len() == snapshot.files.len()
        && now
            .files
            .iter()
            .zip(&snapshot.files)
            .all(|(a, b)| a.path == b.path && a.digest == b.entry.digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn replay_the_same_directory_order_after_reuse_and_reject_a_changed_scope() {
        let t = tempdir().unwrap();
        let p = t.path();
        for name in ["early", "late"] {
            fs::create_dir(p.join(name)).unwrap();
            fs::write(p.join(name).join("task.py"), "def task(): return 1").unwrap();
        }
        let priority = ["late/task.py".to_owned()];
        let (initial, _) = focused(p, 4, Cache::new(), &priority);
        assert!(!initial.limited);
        assert_eq!(initial.id, analyze(p, 4, Cache::new()).id);
        assert!(consistent(p, 4, &initial));
        fs::write(p.join("late/task.py"), "def task(): return 2").unwrap();
        let refreshed = refresh(p, 4, initial).unwrap();
        assert!(refreshed.changed);
        assert!(consistent(p, 4, &refreshed));
        let (limited, _) = focused(p, 1, Cache::new(), &priority);
        assert!(limited.limited);
        assert_eq!(limited.files[0].path, priority[0]);
        assert!(consistent(p, 1, &limited));
        fs::write(p.join("late/.weaveignore"), "task.py").unwrap();
        assert!(!consistent(p, 1, &limited));
        assert!(!consistent(p, 4, &refreshed));
    }

    #[test]
    fn traversal_respects_scope_rules_even_without_git() {
        let t = tempdir().unwrap();
        for file in [
            "ok.rs",
            "drop.rs",
            "nested/.gitignore",
            "nested/private.rs",
            "target/tmp.rs",
            "external/.git",
            "external/other.rs",
            ".private/secret.rs",
            "x.min.js",
        ] {
            let p = t.path().join(file);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "").unwrap();
        }
        fs::write(t.path().join("nested/.gitignore"), "*.rs").unwrap();
        fs::write(t.path().join(".gitignore"), "/drop.rs").unwrap();
        let s = collect(t.path(), 10);
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.files[0].path, "ok.rs");
        assert!(s.coverage.reasons.is_empty());
    }

    #[test]
    fn changed_ignore_rules_block_publication() {
        let t = tempdir().unwrap();
        fs::write(t.path().join("entry.rs"), "fn check() {}").unwrap();
        let s = crate::snapshot::build(collect(t.path(), 10), Default::default());
        assert!(consistent(t.path(), 10, &s));
        fs::write(t.path().join(".weaveignore"), "entry.rs").unwrap();
        assert!(!consistent(t.path(), 10, &s));
    }

    #[test]
    fn scope_changes_block_publication_even_for_branch_only_paths() {
        let t = tempdir().unwrap();
        let root = t.path();
        fs::create_dir_all(root.join("pkg")).unwrap();
        fs::create_dir_all(root.join(".git/info")).unwrap();
        fs::write(root.join("pkg/live.py"), "def run(): pass\n").unwrap();
        for file in [
            ".weaveignore",
            "pkg/.gitignore",
            "pkg/.ignore",
            ".git/info/exclude",
        ] {
            let path = root.join(file);
            fs::write(&path, "unused.py\n").unwrap();
            let before = analyze(root, 10, Cache::new());
            assert!(candidate(root, "pkg/branch.py").unwrap());
            assert!(consistent(root, 10, &before));
            fs::write(&path, "branch.py\n").unwrap();
            assert!(!candidate(root, "pkg/branch.py").unwrap());
            assert_eq!(analyze(root, 10, Cache::new()).id, before.id);
            assert!(!consistent(root, 10, &before), "{file}");
            fs::remove_file(path).unwrap();
        }
        fs::create_dir(root.join("empty")).unwrap();
        let before = analyze(root, 10, Cache::new());
        assert!(candidate(root, "branch.py").unwrap());
        fs::create_dir(root.join("branch.py")).unwrap();
        assert!(!candidate(root, "branch.py").unwrap());
        assert!(!consistent(root, 10, &before));
        fs::remove_dir(root.join("branch.py")).unwrap();
        assert!(consistent(root, 10, &before));
        assert!(candidate(root, "empty/other.py").unwrap());
        fs::write(root.join("empty/.git"), "").unwrap();
        assert!(!candidate(root, "empty/other.py").unwrap());
        assert_eq!(analyze(root, 10, Cache::new()).id, before.id);
        assert!(!consistent(root, 10, &before));
    }

    #[test]
    fn publication_checks_unrelated_bytes_membership_and_bounds() {
        let t = tempdir().unwrap();
        let root = t.path();
        let path = root.join("z.py");
        fs::write(root.join("a.py"), "def load(): return 0\n").unwrap();
        let original = "def peer(): return 1\n";
        fs::write(&path, original).unwrap();
        let base = analyze(root, 10, Cache::new());
        let saved = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, original.replace('1', "2")).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(saved)
            .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), saved);
        assert!(!consistent(root, 10, &base));
        fs::write(&path, original).unwrap();
        assert!(consistent(root, 10, &base));
        assert!(!consistent(root, 1, &base));
        fs::write(root.join("untracked.py"), "").unwrap();
        assert!(!consistent(root, 10, &base));
        fs::remove_file(root.join("untracked.py")).unwrap();
        fs::rename(&path, root.join("renamed.py")).unwrap();
        assert!(!consistent(root, 10, &base));
        fs::remove_file(root.join("renamed.py")).unwrap();
        assert!(!consistent(root, 10, &base));
    }

    #[test]
    fn checkout_order_and_partial_admission_match_a_clean_rebuild() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("pkg")).unwrap();
        fs::write(root.join("pkg/helper.py"), "def render(): pass\n").unwrap();
        fs::write(root.join("pkg.py"), "def command(): pass\n").unwrap();
        let base = analyze(root, 2, Cache::new());
        assert_eq!(base.files[0].path, "pkg.py");
        assert!(consistent(root, 2, &base));
        let limited = analyze(root, 1, Cache::new());
        assert_eq!(limited.files[0].path, "pkg/helper.py");
        assert!(consistent(root, 1, &limited));
        assert!(refresh(root, 1, limited).is_none());
        fs::write(root.join("pkg/helper.py"), b"\x00no").unwrap();
        assert!(refresh(root, 2, base).is_none());
        let skipped = analyze(root, 2, Cache::new());
        assert!(consistent(root, 2, &skipped));
        fs::write(root.join("pkg/helper.py"), b"yes").unwrap();
        assert!(!consistent(root, 2, &skipped));
        let next = analyze(root, 2, Cache::new());
        assert_eq!(next.files.len(), 2);
        assert_eq!(next.coverage.skipped, 0);
    }
}
