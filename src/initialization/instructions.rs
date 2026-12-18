//! A small, explicit project route. Preserve existing file bytes and never
//! replace a human-edited block, import unrelated instructions or grant trust.
use crate::{store, workspace};
use anyhow::{Result, ensure};
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const ROUTE: &str = "<!-- weave:task -->\nFor ordinary project tasks, use the weave-task skill during the first investigation. Reuse relevant evidence already delivered. If a lookup is empty, check the actual project and retry with a verified --anchor when useful. Continue the task if Weave is unavailable. Use weave-init for setup.\n<!-- /weave:task -->\n";
const LIMIT: usize = 256 * 1024;

struct WritePlan {
    path: PathBuf,
    original: Option<Vec<u8>>,
    next: Vec<u8>,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(_) => Ok(Some(workspace::read_bounded(path, LIMIT)?)),
    }
}

#[derive(serde::Serialize)]
pub(crate) struct Routing {
    pub codex: &'static str,
    pub claude: &'static str,
}

fn managed(text: &str) -> &'static str {
    if !text.contains("<!-- weave:task") && !text.contains("<!-- /weave:task") {
        "absent"
    } else if text.contains(ROUTE.trim())
        && text.matches("<!-- weave:task").count() == 1
        && text.matches("<!-- /weave:task").count() == 1
    {
        "present"
    } else {
        "edited"
    }
}

fn imports_project(text: &str, local: bool) -> bool {
    text.lines().any(|line| {
        if local {
            line.trim() == "@../AGENTS.md"
        } else {
            matches!(line.trim(), "@AGENTS.md" | "@./AGENTS.md")
        }
    })
}

fn claude_path(root: &Path) -> Result<PathBuf> {
    let top = root.join("CLAUDE.md");
    if read(&top)?.is_some() {
        return Ok(top);
    }
    let dir = root.join(".claude");
    match dir.symlink_metadata() {
        Ok(meta) => ensure!(
            meta.is_dir() && !workspace::link(&meta),
            "unsafe Claude project directory"
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(top),
        Err(e) => return Err(e.into()),
    }
    let nested = dir.join("CLAUDE.md");
    Ok(if read(&nested)?.is_some() {
        nested
    } else {
        top
    })
}

// Report only what was found on disk. Never follow an arbitrary import,
// expose instruction contents, or equate installation with host delivery.
pub(crate) fn status(root: &Path) -> Routing {
    let text = |path: &Path| -> Result<Option<String>> {
        read(path)?
            .map(|bytes| {
                Ok(std::str::from_utf8(&bytes)?
                    .trim_start_matches('\u{feff}')
                    .replace("\r\n", "\n"))
            })
            .transpose()
    };
    let base = match text(&root.join("AGENTS.md")) {
        Ok(body) => managed(body.as_deref().unwrap_or_default()),
        Err(_) => "unavailable",
    };
    let codex = match text(&root.join("AGENTS.override.md")) {
        Ok(Some(body)) => managed(&body),
        Ok(None) => base,
        Err(_) => "unavailable",
    };
    let claude = claude_path(root)
        .and_then(|path| {
            let body = text(&path)?.unwrap_or_default();
            let direct = managed(&body);
            Ok(
                if direct == "absent" && imports_project(&body, path.parent() != Some(root)) {
                    if base == "present" { "imported" } else { base }
                } else {
                    direct
                },
            )
        })
        .unwrap_or("unavailable");
    Routing { codex, claude }
}

fn plan(root: &Path) -> Result<Vec<WritePlan>> {
    let mut paths = vec![(root.join("AGENTS.md"), false)];
    let extra = root.join("AGENTS.override.md");
    if read(&extra)?.is_some() {
        paths.push((extra, false))
    }
    paths.push((claude_path(root)?, true));
    let mut writes = vec![];
    for (path, claude) in paths {
        let prior = read(&path)?;
        let text = std::str::from_utf8(prior.as_deref().unwrap_or_default())?;
        let normalized = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let state = managed(&normalized);
        ensure!(
            state != "edited",
            "an instruction block was edited, original preserved"
        );
        if state == "present" || claude && imports_project(&normalized, path.parent() != Some(root))
        {
            continue;
        }
        let mut next = text.to_owned();
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !text.is_empty() {
            if !text.ends_with('\n') {
                next.push_str(newline);
            }
            next.push_str(newline);
        }
        // Import only when both instruction files are newly created for this project.
        if claude
            && prior.is_none()
            && writes
                .iter()
                .any(|w: &WritePlan| w.original.is_none() && w.path == root.join("AGENTS.md"))
        {
            next.push_str("@AGENTS.md\n");
        } else {
            next.push_str(&ROUTE.replace('\n', newline));
        }
        ensure!(next.len() <= LIMIT, "instruction file is too large");
        writes.push(WritePlan {
            path,
            original: prior,
            next: next.into_bytes(),
        })
    }
    Ok(writes)
}

pub(crate) fn preflight(root: &Path) -> Result<()> {
    plan(root).map(drop)
}

pub fn install(root: &Path) -> Result<usize> {
    let updates = plan(root)?;
    super::skills::install(root)?;
    for item in &updates {
        let dir = item.path.parent().unwrap();
        ensure!(
            read(&item.path)? == item.original,
            "project instructions changed during setup"
        );
        if item.original.is_some() {
            let name = item.path.file_name().unwrap().to_str().unwrap();
            store::atomic(dir, name, &item.next)?;
        } else {
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&item.next)?;
            file.as_file().sync_all()?;
            file.persist_noclobber(&item.path).map_err(|e| e.error)?;
        }
    }
    Ok(updates.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn existing_claude_import_and_local_overrides_are_respected() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::write(root.join("AGENTS.override.md"), "Use local policies\n").unwrap();
        fs::write(root.join("CLAUDE.md"), "Keep custom policies\n@AGENTS.md\n").unwrap();
        install(root).unwrap();
        assert!(
            fs::read_to_string(root.join("AGENTS.override.md"))
                .unwrap()
                .contains("weave-task")
        );
        assert_eq!(
            fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
            "Keep custom policies\n@AGENTS.md\n"
        );
        assert_eq!(install(root).unwrap(), 0);
    }
}
