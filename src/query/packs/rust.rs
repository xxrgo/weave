//! Rust declarations are only visible through admitted module roots.
use super::document;
use crate::{
    graph::Graph,
    snapshot::{Document, Snapshot},
};
use std::collections::BTreeSet;

// Only a simple local Cargo package name, never a dependency with a
// matching last segment. Nonstandard lib roots and renamed libs abstain.
fn local_crate(manifest: &Document, name: &str) -> bool {
    if manifest.text.len() > 65536
        || manifest.text.contains("\"\"\"")
        || manifest.text.contains("'''")
    {
        return false;
    }
    let mut package = false;
    let mut matched = false;
    for line in manifest.text.lines().map(str::trim) {
        if line.starts_with('[') {
            if line == "[lib]" {
                return false;
            }
            package = line == "[package]";
        } else if package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            if matched {
                return false;
            }
            let v = value.trim().replace('-', "_");
            if v != format!("\"{name}\"") && v != format!("'{name}'") {
                return false;
            }
            matched = true;
        }
    }
    matched
}

pub(in crate::query) fn rust_module(
    g: &Graph<'_>,
    from: &Document,
    to: &Document,
    origin: &str,
) -> bool {
    let (dir, file) = from.path.rsplit_once('/').unwrap_or(("", &from.path));
    let (prefix, src) = if dir == "src" || dir.starts_with("src/") {
        ("", "src/".to_owned())
    } else if let Some((parent, _)) = from.path.rsplit_once("/src/") {
        (parent, format!("{parent}/src/"))
    } else {
        ("", "".to_owned())
    };
    let (base, mut module, public) = if let Some(path) = origin.strip_prefix("crate::") {
        let doc = if matches!(file, "lib.rs" | "main.rs") {
            from
        } else {
            match (
                document(g, &format!("{src}lib.rs")),
                document(g, &format!("{src}main.rs")),
            ) {
                (Some(d), None) | (None, Some(d)) => d,
                _ => return false,
            }
        };
        (doc, path, false)
    } else if from
        .entry
        .syntax
        .modules
        .iter()
        .any(|(name, _)| origin.split("::").next() == Some(name.as_str()))
    {
        (from, origin, false)
    } else if let Some((name, path)) = origin
        .split_once("::")
        .filter(|(n, _)| *n != "self" && *n != "super")
    {
        let manifest = if prefix.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{prefix}/Cargo.toml")
        };
        let Some(lib) = document(g, &format!("{src}lib.rs")) else {
            return false;
        };
        if src.is_empty()
            || !(from.path == format!("{src}main.rs")
                || from.path.starts_with(&format!("{src}bin/")))
            || !document(g, &manifest).is_some_and(|d| local_crate(d, name))
        {
            return false;
        }
        (lib, path, true)
    } else {
        (from, origin.strip_prefix("self::").unwrap_or(origin), false)
    };
    let mut here = base;
    for _ in 0..6 {
        let (head, tail) = module.split_once("::").unwrap_or((module, ""));
        let sy = &here.entry.syntax;
        if sy.incomplete
            || !sy
                .modules
                .iter()
                .any(|(n, exposed)| n == head && (!public || *exposed))
        {
            return false;
        }
        let (folder, stem) = here.path.rsplit_once('/').unwrap_or(("", &here.path));
        let mut path = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        if !matches!(stem, "main.rs" | "mod.rs" | "lib.rs") {
            path.push_str(stem.trim_end_matches(".rs"));
            path.push('/');
        }
        path.push_str(head);
        let next = match (
            document(g, &format!("{path}.rs")),
            document(g, &format!("{path}/mod.rs")),
        ) {
            (Some(d), None) | (None, Some(d)) => d,
            _ => return false,
        };
        if tail.is_empty() {
            return next.path == to.path;
        }
        here = next;
        module = tail;
    }
    false
}

// A direct super::sibling::function call in a file-level function. Require
// one conventional parent and confirm BOTH module declarations against
// their files. A matching directory or a same-named export is insufficient.
pub(in crate::query) fn rust_sibling(
    g: &Graph<'_>,
    from: &Document,
    to: &Document,
    name: &str,
) -> bool {
    if name.is_empty() || name.contains("::") {
        return false;
    }
    let Some(path) = from
        .path
        .strip_suffix("/mod.rs")
        .or_else(|| from.path.strip_suffix(".rs"))
    else {
        return false;
    };
    let (folder, child) = path.rsplit_once('/').unwrap_or(("", path));
    if matches!(child, "lib" | "main" | "mod") || child == name {
        return false;
    }
    let (flat, nested) = if folder.is_empty() {
        ("lib.rs".to_owned(), "main.rs".to_owned())
    } else if folder == "src" || folder.ends_with("/src") {
        (format!("{folder}/lib.rs"), format!("{folder}/main.rs"))
    } else {
        (format!("{folder}.rs"), format!("{folder}/mod.rs"))
    };
    let parent = match (document(g, &flat), document(g, &nested)) {
        (Some(p), None) | (None, Some(p)) => p,
        _ => return false,
    };
    let modules = &parent.entry.syntax.modules;
    let unique = |part: &str| modules.iter().filter(|(m, _)| m == part).take(2).count() == 1;
    unique(child)
        && unique(name)
        && rust_module(g, parent, from, child)
        && rust_module(g, parent, to, name)
}

/// Follow ordinary external Rust modules explicitly gated on tests. A helper need
/// not be a test entry point. Keep same-named modules in other packages separate.
pub(crate) fn rust_fixture_files(snapshot: &Snapshot) -> BTreeSet<usize> {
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
