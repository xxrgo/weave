//! Bounded read-only plumbing. Never invoke a shell, worktree filters, textconv,
//! fetch, project hooks, or commands supplied by a branch.
use crate::{snapshot::Input, workspace};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    env,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const MAX_REFS: usize = 8;
const MAX_BLOBS: usize = 48;
const MAX_BYTES: usize = 4 << 20;

fn run(root: &Path, args: &[&str], input: &[u8], max: usize) -> Result<Vec<u8>> {
    let exe = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(if cfg!(windows) { "git.exe" } else { "git" }))
        .find(|p| p.is_file())
        .context("Git unavailable")?;
    let mut cmd = Command::new(exe);
    for (name, _) in env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(name);
        }
    }
    let mut child = cmd
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "--no-pager",
            "--no-replace-objects",
            "--no-optional-locks",
            "--no-lazy-fetch",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=",
        ])
        .args(args)
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| -> Result<Vec<u8>> {
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(input)?;
        }
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= max, "Git output limit reached");
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let bytes = result?;
    ensure!(status.success(), "local Git read failed");
    Ok(bytes)
}

#[derive(PartialEq, Eq, Debug)]
pub struct Refs {
    pub tips: Vec<(String, String)>,
    pub head: String,
    pub limited: bool,
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn refs(root: &Path) -> Result<Refs> {
    let rows = run(
        root,
        &[
            "for-each-ref",
            "--sort=refname",
            "--count=10",
            "--format=%(HEAD)%09%(refname)%09%(objectname)",
            "refs/heads",
        ],
        &[],
        64 << 10,
    )?;
    let mut head = String::new();
    let mut tips = Vec::new();
    let mut seen = BTreeSet::new();
    let mut limited = false;
    for row in std::str::from_utf8(&rows)?.lines() {
        let mut fields = row.split('\t');
        let star = fields.next() == Some("*");
        let branch = fields
            .next()
            .and_then(|p| p.strip_prefix("refs/heads/"))
            .context("invalid ref")?;
        let tip = fields.next().context("missing tip")?;
        ensure!(oid(tip), "invalid local tip");
        if star {
            head = tip.into();
            continue;
        }
        if !seen.insert(tip) {
            continue;
        }
        if tips.len() >= MAX_REFS
            || branch.len() > 128
            || crate::model::compact(branch, 128) != branch
        {
            limited = true;
        } else {
            tips.push((branch.to_owned(), tip.to_owned()));
        }
    }
    if rows.iter().filter(|&&b| b == b'\n').count() >= 10 {
        limited = true;
    }
    if head.is_empty() && !tips.is_empty() {
        let value = run(root, &["rev-parse", "--verify", "HEAD"], &[], 96)?;
        head = std::str::from_utf8(&value)?.trim().to_owned();
        ensure!(oid(&head), "missing local HEAD");
    }
    tips.retain(|(_, tip)| *tip != head);
    Ok(Refs {
        tips,
        head,
        limited,
    })
}

#[derive(Default)]
pub struct Budget {
    pub files: usize,
    pub bytes: usize,
    pub limited: bool,
}

/// Accept regular blobs with validated IDs only. Names never become Git arguments.
pub fn changed(root: &Path, head: &str, tip: &str, budget: &mut Budget) -> Result<Vec<Input>> {
    let diff = run(
        root,
        &[
            "diff-tree",
            "--no-commit-id",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-abbrev",
            "--raw",
            "-r",
            "-z",
            head,
            tip,
        ],
        &[],
        2 << 20,
    )?;
    let mut parts = diff.split(|&b| b == 0);
    let mut wanted = Vec::new();
    let mut request = String::new();
    while let Some(raw) = parts.next() {
        if raw.is_empty() {
            continue;
        }
        let path = std::str::from_utf8(parts.next().context("missing diff path")?)?;
        let fields: Vec<_> = std::str::from_utf8(raw)?.split_ascii_whitespace().collect();
        ensure!(fields.len() == 5, "unexpected diff shape");
        if !matches!(fields[1], "100644" | "100755") || !matches!(fields[4], "A" | "M" | "T") {
            continue;
        }
        let hash = fields[3];
        ensure!(oid(hash), "invalid blob id");
        if !workspace::allowed_path(path) {
            continue;
        }
        if budget.files >= MAX_BLOBS || budget.bytes >= MAX_BYTES {
            budget.limited = true;
            break;
        }
        budget.files += 1;
        if !workspace::candidate(root, path)? {
            continue;
        }
        request.push_str(hash);
        request.push('\n');
        wanted.push((path, hash));
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let batch = run(
        root,
        &["cat-file", "--batch"],
        request.as_bytes(),
        MAX_BYTES - budget.bytes + MAX_BLOBS * 100,
    )?;
    let mut cursor = batch.as_slice();
    let mut inputs = Vec::new();
    for (path, hash) in wanted {
        let end = cursor
            .iter()
            .position(|&b| b == b'\n')
            .context("missing blob header")?;
        let header = std::str::from_utf8(&cursor[..end])?;
        let len: usize = header
            .strip_prefix(&format!("{hash} blob "))
            .context("unexpected object")?
            .parse()?;
        cursor = &cursor[end + 1..];
        ensure!(
            len < cursor.len() && cursor[len] == b'\n',
            "incomplete blob"
        );
        let bytes = &cursor[..len];
        cursor = &cursor[len + 1..];
        budget.bytes += len;
        if len > workspace::MAX_FILE_BYTES || budget.bytes > MAX_BYTES || bytes.contains(&0) {
            budget.limited = true;
            continue;
        }
        let content = std::str::from_utf8(bytes)?;
        if crate::text::classify(content).is_err() {
            budget.limited = true;
            continue;
        }
        inputs.push(Input::new(path, content.to_owned()));
    }
    Ok(inputs)
}
