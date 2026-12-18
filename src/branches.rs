//! Local committed alternatives are a separate evidence layer. A branch name
//! is a hint. Always cite the immutable tip and compare against live content.
mod git;
use crate::{
    facts::Function,
    model::{Coverage, Evidence, Finding, compact},
    snapshot::{self, Document, Inputs, Snapshot},
    terms::{Task, words},
    workspace,
};
use anyhow::{Result, ensure};
use std::{collections::BTreeSet, path::Path};

fn stamp(mut evidence: Evidence, branch: &str, rev: &str) -> Evidence {
    evidence.revision = Some(rev.into());
    evidence.branch = Some(branch.into());
    evidence
}

fn relevance(f: &Function, task: &Task) -> usize {
    if task.exact(&f.name) {
        return 100;
    }
    if f.calls.iter().any(|c| task.exact(&c.name)) {
        return 88;
    }
    if task.anchor.is_some() || !task.identifiers.is_empty() {
        return 0;
    }
    let symbol = words(&f.name);
    let overlap = task.words.intersection(&symbol).count();
    if overlap >= 2 || (overlap == 1 && task.words.len() == 1 && symbol.len() <= 2) {
        24 * overlap.min(3)
    } else {
        0
    }
}

fn active<'a>(s: &'a Snapshot, path: &str) -> Option<&'a Document> {
    s.files
        .binary_search_by_key(&path, |d| d.path.as_str())
        .ok()
        .map(|i| s.files[i].as_ref())
}

fn changed_snippet<'a>(doc: &'a Document, f: &Function) -> &'a str {
    doc.range(f.start, f.end).trim()
}

fn textual_change(
    doc: &Document,
    current: Option<&Document>,
    task: &Task,
    branch: &str,
    tip: &str,
) -> Option<Finding> {
    use crate::query::text::{needle, occurrences};
    let path = crate::query::path_matches(task, &doc.path);
    let key = needle(task)?;
    let (offset, role) = if path {
        (0, "branch_file")
    } else {
        let mut old_lines = BTreeSet::new();
        if let Some(prior) = current {
            for offset in occurrences(&prior.text, key).take(65) {
                let line = prior.cite_text(offset, "occurrence").line;
                old_lines.insert(prior.line(line));
            }
            if old_lines.len() > 64 {
                return None;
            }
        }
        let pos = occurrences(&doc.text, key).take(64).find(|&at| {
            let line = doc.cite_text(at, "occurrence").line;
            !old_lines.contains(doc.line(line))
        })?;
        (pos, "branch_occurrence")
    };
    let mut evidence = vec![stamp(doc.cite_text(offset, role), branch, tip)];
    if let Some(local) = current {
        if path {
            evidence.push(local.cite_text(0, "file"));
        } else if let Some(offset) = occurrences(&local.text, key).next() {
            evidence.push(local.cite_text(offset, "occurrence"));
        }
    }
    Some(Finding {
        kind:"branch".into(),standing:"observed".into(),
        summary:format!("{branch} at {} has different text at the requested anchor.",&tip[..12]),
        alternative:"Compare the cited location before implementing the change here.".into(),
        objection:"A text difference alone does not establish a binding, behavior, compatibility or a passing check.".into(),
        check:"Inspect the two inputs and reproduce the same case against both revisions in isolation.".into(),
        evidence,..Finding::default()
    }.finish())
}

fn compare(
    live: &Snapshot,
    other: &Snapshot,
    task: &Task,
    branch: &str,
    tip: &str,
) -> Option<(usize, Finding)> {
    let mut best = None;
    for d in &other.files {
        if task
            .source()
            .is_some_and(|(path, _)| d.path.to_lowercase() != path)
        {
            continue;
        }
        let current = active(live, &d.path);
        if current.is_some_and(|c| c.entry.digest == d.entry.digest) {
            continue;
        }
        if d.text_only || d.entry.syntax.incomplete {
            if task.source().is_some() {
                continue;
            }
            if let Some(hit) = textual_change(d, current, task, branch, tip)
                && best.as_ref().is_none_or(|(s, _)| *s < 90)
            {
                best = Some((90, hit))
            }
            continue;
        }
        for f in &d.entry.syntax.functions {
            let rank = if let Some((_, selector)) = task.source() {
                if !f.selected_by(selector) {
                    continue;
                }
                100
            } else {
                relevance(f, task)
            };
            if rank == 0 {
                continue;
            }
            let counterpart = current.and_then(|doc| {
                doc.entry
                    .syntax
                    .functions
                    .iter()
                    .find(|a| a.name == f.name && a.owner == f.owner)
                    .map(|a| (doc, a))
            });
            if counterpart.is_some_and(|(doc, a)| changed_snippet(doc, a) == changed_snippet(d, f))
            {
                continue;
            }
            let test = f.is_test && !f.assertions.is_empty();
            let score = rank + usize::from(test) * 5 + usize::from(counterpart.is_some()) * 4;
            if best.as_ref().is_some_and(|(old, _)| *old >= score) {
                continue;
            }
            let name = compact(&f.name, 64);
            let (action, role) = if test {
                ("has a different test", "branch_test")
            } else if counterpart.is_some() {
                ("has a different body for", "branch_variant")
            } else {
                ("contains a candidate", "branch_definition")
            };
            let mut evidence = vec![stamp(d.cite(f.start, &f.name, role), branch, tip)];
            if let Some((doc, a)) = counterpart {
                evidence.push(doc.cite(a.start, &a.name, "current_definition"));
            }
            if let Some(&line) = f.assertions.first() {
                evidence.push(stamp(
                    d.cite(line, &f.name, "branch_assertion"),
                    branch,
                    tip,
                ));
            }
            let check = if test {
                format!(
                    "Review and replay {name} against both revisions in isolation. Compare failures and missing dependencies."
                )
            } else {
                format!(
                    "Exercise {name} with the same boundary input here and at {}. Compare output, errors and required dependencies before transferring work.",
                    &tip[..12]
                )
            };
            let result=Finding{
                kind:"branch".into(),standing:"hypothesis".into(),
                summary:format!("{branch} at {} {action} {name}.",&tip[..12]),
                alternative:"Inspect the committed change before building another implementation here.".into(),
                objection:"This is evidence from a different revision. Compatibility, dependencies and any uncommitted work there remain unknown.".into(),
                check,evidence,..Finding::default()
            }.finish();
            best = Some((score, result));
        }
    }
    best
}

/// Return at most one material alternative per query. Ref continuity is checked
/// around all object reads, so rebases and deletions cannot relabel old evidence.
pub fn investigate(
    root: &Path,
    live: &Snapshot,
    task: &Task,
    coverage: &mut Coverage,
) -> Result<Option<Finding>> {
    let git = root.join(".git");
    let meta = git.symlink_metadata()?;
    ensure!(!workspace::link(&meta), "linked Git marker");
    if meta.is_file() {
        let bytes = workspace::read_bounded(&git, 4096)?;
        let pointer = std::str::from_utf8(&bytes)?
            .trim()
            .strip_prefix("gitdir: ")
            .ok_or_else(|| anyhow::anyhow!("invalid Git worktree marker"))?;
        let target = root.join(pointer);
        let back = workspace::read_bounded(&target.join("gitdir"), 4096)?;
        ensure!(
            target
                .join(std::str::from_utf8(&back)?.trim())
                .canonicalize()?
                == git.canonicalize()?,
            "foreign Git directory"
        );
    }
    let refs = git::refs(root)?;
    if refs.limited {
        coverage.note("branch tip limit");
    }
    let mut best = None;
    let mut budget = git::Budget::default();
    let mut seen = BTreeSet::new();
    for (branch, tip) in &refs.tips {
        if budget.limited {
            break;
        }
        let files = git::changed(root, &refs.head, tip, &mut budget)?;
        let other = snapshot::build(
            Inputs {
                files,
                ..Default::default()
            },
            Default::default(),
        );
        if !other.coverage.reasons.is_empty() {
            coverage.note("branch syntax incomplete");
        }
        if let Some((score, hit)) = compare(live, &other, task, branch, tip)
            && seen.insert(hit.evidence[0].digest.clone())
            && best.as_ref().is_none_or(|(s, _)| score > *s)
        {
            best = Some((score, hit));
        }
    }
    if budget.limited {
        coverage.note("branch source limit");
    }
    if !refs.tips.is_empty() && git::refs(root)? != refs {
        coverage.note("branch tips changed");
        return Ok(None);
    }
    Ok(best.map(|(_, hit)| hit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::fixture;

    #[test]
    fn an_unrelated_hunk_in_a_relevant_file_does_not_create_a_branch_lead() {
        let here = fixture(&[("x.py", "def preview(): return 4")]);
        let there = fixture(&[("x.py", "def preview(): return 4\n\ndef counter(): return 9")]);
        let tip = "0".repeat(40);
        assert!(
            compare(
                &here,
                &there,
                &Task::new("improve preview", None),
                "demo",
                &tip
            )
            .is_none()
        );
        let (_, finding) = compare(
            &here,
            &there,
            &Task::new("improve counter", None),
            "demo",
            &tip,
        )
        .unwrap();
        assert_eq!(finding.evidence[0].line, 3);
        assert_eq!(finding.evidence[0].revision.as_deref(), Some(tip.as_str()));
    }
}
