//! Exact paths and occurrences are useful before a language adapter exists.
//! Project only coordinates. Never echo matching lines or turn spelling into a call edge.
use super::{Coverage, Finding, Snapshot, Task, path_matches};
use crate::{
    model::{Evidence, MAX_EVIDENCE},
    snapshot::Document,
};

pub fn needle(task: &Task) -> Option<&str> {
    let raw = task.raw.trim();
    if task.anchor.is_some() {
        return Some(raw.trim_matches(['\x60', '"', '\''])).filter(|s| !s.is_empty());
    }
    for quote in ['\x60', '"', '\''] {
        if let Some((_, rest)) = raw.split_once(quote)
            && let Some((quoted, _)) = rest.split_once(quote)
            && (2..=256).contains(&quoted.len())
            && !quoted.contains(['\n', '\r'])
        {
            return Some(quoted);
        }
    }
    let tokens =
        raw.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.' | ':' | '$'));
    if let Some(key) = tokens
        .clone()
        .map(|t| t.trim_matches(['.', '-', ':']))
        .find(|t| {
            (3..=192).contains(&t.len())
                && (t.contains(['_', '$'])
                    || t.contains("::")
                    || (t.contains('-') && t.chars().any(|c| c.is_ascii_digit()))
                    || t.chars().skip(1).any(|c| c.is_uppercase()))
        })
    {
        return Some(key);
    }
    let trimmed = raw.trim_end_matches(['?', '!', '.']);
    for verb in ["find ", "locate ", "where is ", "show me ", "trace "] {
        if task.text.starts_with(verb)
            && let Some(rest) = trimmed.get(verb.len()..)
            && (3..=256).contains(&rest.len())
        {
            return Some(rest);
        }
    }
    ((3..=256).contains(&trimmed.len()) && !trimmed.contains(['\r', '\n'])).then_some(trimmed)
}

fn test_path(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or_default();
    path.split('/')
        .any(|p| matches!(p, "test" | "tests" | "spec" | "specs" | "__tests__"))
        || file.contains("_test.")
        || file.contains(".test.")
        || file.starts_with("test_")
        || file.contains(".spec.")
        || file.contains("_spec.")
}

/// Exact identifier boundaries prevent ERR_A from matching ERR_AUX.
pub fn occurrences<'a>(source: &'a str, key: &'a str) -> impl Iterator<Item = usize> + 'a {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    source.match_indices(key).filter_map(move |(offset, _)| {
        if key.is_empty()
            || (key.starts_with(word) && source[..offset].ends_with(word))
            || (key.ends_with(word) && source[offset + key.len()..].starts_with(word))
        {
            None
        } else {
            Some(offset)
        }
    })
}

fn role(doc: &Document, offset: usize) -> &'static str {
    let before = &doc.text[..offset];
    let tail = before.rsplit('\n').next().unwrap_or_default().trim_end();
    if tail.ends_with("@label") || tail.ends_with("@weave-label") || tail.ends_with("label:") {
        "label"
    } else if test_path(&doc.path) {
        "test_path_occurrence"
    } else {
        "occurrence"
    }
}

/// A scoped spelling in a language without a parser remains a text
/// occurrence, even when the caller supplies it as a symbol reference.
pub(super) fn in_file(doc: &Document, key: &str, coverage: &mut Coverage) -> Option<Finding> {
    if key.is_empty() || key.contains(['\n', '\r']) {
        return None;
    }
    let mut evidence = vec![];
    for at in occurrences(&doc.text, key).take(MAX_EVIDENCE + 1) {
        if evidence.len() == MAX_EVIDENCE {
            coverage.note("text occurrence limit");
            break;
        }
        evidence.push(doc.cite_text(at, role(doc, at)));
    }
    if evidence.is_empty() {
        return None;
    }
    Some(
        Finding {
            kind: "text".into(),
            standing: "observed".into(),
            summary: format!("Exact text in {}.", doc.path),
            objection: "The spelling alone cannot establish a definition or a call.".into(),
            check: "Confirm the active binding in the selected source before relying on it.".into(),
            evidence,
            ..Finding::default()
        }
        .finish(),
    )
}

pub(super) fn span(
    snapshot: &Snapshot,
    scope: (&str, u32, u32),
    coverage: &mut Coverage,
) -> Option<Finding> {
    let (path, lo, hi) = scope;
    let mut matched = snapshot
        .files
        .iter()
        .filter(|d| d.path.to_lowercase() == path);
    let doc = matched.next()?;
    if matched.next().is_some() {
        coverage.note("ambiguous source path");
        return None;
    }
    if lo == 0 || hi < lo || hi as usize > doc.text.lines().count() {
        coverage.note("span outside source");
        return None;
    }
    let mut span = doc.cite_text(0, "span");
    span.line = lo;
    span.end_line = Some(hi);
    let mut evidence = vec![span];
    if let Some(f) = doc
        .entry
        .syntax
        .functions
        .iter()
        .filter(|f| f.start <= lo && hi <= f.end)
        .min_by_key(|f| f.end - f.start)
    {
        evidence.push(doc.cite(f.start, &f.name, "enclosing_function"));
    }
    Some(
        Finding {
            kind: "file".into(),
            standing: "observed".into(),
            summary: format!("Selected {} at lines {lo}–{hi}.", doc.path),
            evidence,
            ..Finding::default()
        }
        .finish(),
    )
}

fn paths(snapshot: &Snapshot, task: &Task) -> Option<Finding> {
    let mut matching = snapshot
        .files
        .iter()
        .filter(|d| path_matches(task, &d.path));
    let first = matching.next()?;
    if !first.text_only && !first.entry.syntax.functions.is_empty() {
        return None;
    }
    let mut evidence = vec![first.cite_text(0, "file")];
    for doc in matching.take(MAX_EVIDENCE - 1) {
        evidence.push(doc.cite_text(0, "file"))
    }
    let ambiguous = evidence.len() > 1;
    if !ambiguous {
        let name = first.path.rsplit('/').next()?;
        for d in &snapshot.files {
            if d.path == first.path {
                continue;
            }
            if let Some(offset) = occurrences(&d.text, name).next() {
                evidence.push(d.cite_text(offset, "filename_occurrence"));
                if evidence.len() == MAX_EVIDENCE {
                    break;
                }
            }
        }
    }
    let related = evidence.len() > 1 && !ambiguous;
    let (alternative, objection, check) = if ambiguous {
        (
            "Narrow the request to one repository-relative path.",
            "Several files match the request.",
            "Confirm the active package before editing.",
        )
    } else if related {
        (
            "Inspect the other file mentioning this filename.",
            "A filename occurrence does not resolve an import or establish a dependency.",
            "Check the include path, manifest or loader against this exact file.",
        )
    } else {
        ("", "", "")
    };
    Some(
        Finding {
            kind: "file".into(),
            standing: "observed".into(),
            summary: format!("Located {}.", first.path),
            alternative: alternative.into(),
            objection: objection.into(),
            check: check.into(),
            evidence,
            ..Finding::default()
        }
        .finish(),
    )
}

pub fn find(
    snapshot: &Snapshot,
    task: &Task,
    coverage: &mut Coverage,
    allow_parsed: bool,
) -> Option<Finding> {
    if let Some(hit) = paths(snapshot, task) {
        return Some(hit);
    }
    let key = needle(task)?;
    if key.contains(['\r', '\n']) {
        return None;
    }
    let mut matches = Vec::new();
    let mut independent = false;
    let mut limited = false;
    for d in &snapshot.files {
        let mut last = None;
        for (i, offset) in occurrences(&d.text, key).take(33).enumerate() {
            if i >= 32 || matches.len() >= 1024 {
                limited = true;
                break;
            }
            let role = role(d, offset);
            let e = d.cite_text(offset, role);
            if last == Some(e.line) {
                continue;
            }
            last = Some(e.line);
            independent |= d.text_only || role == "label" || d.entry.syntax.incomplete;
            let line = d.line(e.line);
            let shape = [
                "struct ",
                "class ",
                "enum ",
                "interface ",
                "def ",
                "fn ",
                "function ",
            ]
            .iter()
            .any(|s| {
                line.split_once(s)
                    .is_some_and(|(_, suffix)| suffix.starts_with(key))
            });
            let secondary = d
                .path
                .split('/')
                .any(|part| matches!(part, "benches" | "benchmarks" | "examples"));
            let order = (secondary, !shape, crate::text::prose_or_data(&d.path));
            matches.push((order, e));
        }
        if matches.len() >= 1024 {
            limited = true;
            break;
        }
    }
    if matches.is_empty() || (!allow_parsed && !independent) {
        return None;
    }
    if limited {
        coverage.note("text occurrence limit");
    }
    matches.sort_by_key(|(priority, _)| *priority);
    let matches: Vec<_> = matches.into_iter().map(|(_, e)| e).collect();
    let mut evidence: Vec<Evidence> = Vec::new();
    // A test-like path is a contrast, not proof. Reserve room for one even when
    // a noisy production source has already exceeded the presentation budget.
    for key in ["label", "occurrence", "test_path_occurrence"] {
        if let Some(hit) = matches.iter().find(|e| e.role == key) {
            evidence.push(hit.clone())
        }
    }
    for hit in matches {
        if evidence.len() >= MAX_EVIDENCE {
            break;
        }
        if !evidence.contains(&hit) {
            evidence.push(hit)
        }
    }
    let n = evidence.len();
    let label = evidence.iter().any(|e| e.role == "label");
    let paired = evidence.iter().any(|e| e.role == "test_path_occurrence")
        && evidence.iter().any(|e| e.role != "test_path_occurrence");
    let summary = if paired {
        "The same text occurs in a source file and a test-like path.".into()
    } else if label {
        "An explicit label matches the requested anchor.".into()
    } else if n == 1 {
        "One exact text occurrence.".into()
    } else {
        format!("{n} exact text locations shown.")
    };
    Some(Finding{
        kind:"text".into(),standing:"observed".into(),summary,
        alternative:if paired {"Inspect the two occurrences together before adding another reproduction."}else{"Use the cited locations to identify the surrounding operation."}.into(),
        objection:"Matching text alone establishes neither execution, shared meaning nor test coverage.".into(),
        check:if paired {"Trace the actual producer and run the nearby case with one failing and one successful input."}
            else {"Confirm the binding and reproduce the behavior before treating this as a dependency."}.into(),
        evidence,..Finding::default()
    }.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::fixture;

    #[test]
    fn reserves_a_test_witness_and_does_not_truncate_utf8_columns() {
        let noisy = "é 😃 REFUSED_17\n".repeat(48);
        let s = fixture(&[
            ("a.opaque", &noisy),
            ("case_test.opaque", "expect REFUSED_17"),
        ]);
        let mut c = s.coverage.clone();
        let hit = find(&s, &Task::new("Find REFUSED_17", None), &mut c, false).unwrap();
        assert_eq!(hit.evidence[0].column, Some(5));
        assert!(hit.evidence.iter().any(|e| e.path == "case_test.opaque"));
        assert!(hit.evidence.len() <= MAX_EVIDENCE);
        assert!(c.reasons.iter().any(|s| s == "text occurrence limit"));
    }

    #[test]
    fn word_boundaries_and_case_are_exact_for_an_explicit_anchor() {
        let key = "BAD_ROW";
        assert_eq!(
            occurrences("BAD_ROWS bad_row BAD_ROW_2 ;BAD_ROW", key).count(),
            1
        );
        let s = fixture(&[("notes.txt", "no results")]);
        let mut coverage = s.coverage.clone();
        assert!(find(&s, &Task::new("search", Some(key)), &mut coverage, false).is_none());
        assert!(coverage.reasons.is_empty());
    }
}
