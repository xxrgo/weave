//! Choose an entry exactly once, without ranking any task words.
//! Never widen a missing selector to the file that would contain it.
use crate::{
    graph::{Graph, Site},
    model::Finding,
    terms::Task,
};

pub(super) struct Focus {
    pub file: usize,
    pub site: Option<Site>,
    pub name: String,
    pub range: Option<(u32, u32)>,
}
fn exact(g: &Graph<'_>, file: usize, selector: &str, range: Option<(u32, u32)>) -> Option<Focus> {
    let doc = &g.snapshot.files[file];
    let path = doc.path.clone();
    if selector.is_empty() {
        return Some(Focus {
            file,
            site: None,
            name: path,
            range: None,
        });
    }
    if selector.starts_with('@') || doc.entry.syntax.incomplete {
        return None;
    }
    if range.is_some_and(|(lo, hi)| lo == 0 || hi < lo || hi as usize > doc.text.lines().count()) {
        return None;
    }
    if range.is_none() && doc.named_item(selector).ok()?.is_some() {
        return Some(Focus {
            file,
            site: None,
            name: format!("{path}#{selector}"),
            range,
        });
    }
    let functions = if doc.text_only {
        doc.focused_functions()
    } else {
        &doc.entry.syntax.functions
    };
    let mut candidates = functions.iter().enumerate().filter(|(_, f)| {
        range.map_or_else(
            || f.selected_by(selector),
            |(lo, hi)| lo >= f.start && hi <= f.end,
        )
    });
    if let Some((function, f)) = candidates.next() {
        if candidates.next().is_some() || doc.text_only && f.pipeline.is_none() {
            return None;
        }
        let site = (!doc.text_only).then_some(Site { file, function });
        return Some(Focus {
            file,
            site,
            name: crate::query::trail::anchor(doc, f),
            range,
        });
    }
    let (lo, hi) = range?;
    let name = if lo == hi {
        format!("{path}:{lo}")
    } else {
        format!("{path}:{lo}-{hi}")
    };
    Some(Focus {
        file,
        site: None,
        name,
        range,
    })
}

pub(super) fn resolve(g: &Graph<'_>, task: &Task, hits: &[Finding]) -> Option<Focus> {
    let files = &g.snapshot.files;
    if let Some((path, selector)) = task.source() {
        if selector.is_empty() {
            return None;
        }
        let mut matches = files
            .iter()
            .enumerate()
            .filter(|(_, d)| d.path.to_lowercase() == path);
        let (file, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        return exact(g, file, selector, task.location().map(|(_, a, b)| (a, b)));
    }
    if task.anchor.is_some() {
        if let Ok(file) = files.binary_search_by_key(&task.raw.as_str(), |d| d.path.as_str()) {
            return exact(g, file, "", None);
        }
        return exact(g, g.declaration_file(&task.raw).ok()??, &task.raw, None);
    }
    if let Some(scope) = &task.scope {
        if scope.paths.len() == 1 {
            let path = &scope.paths[0];
            if let Ok(file) = files.binary_search_by_key(&path.as_str(), |d| d.path.as_str()) {
                return exact(g, file, "", None);
            }
        }
        if !scope.paths.is_empty() && hits.is_empty() {
            return None;
        }
    }
    let hit = hits.first()?;
    if matches!(hit.kind.as_str(), "record" | "reopen" | "shared") {
        return None;
    }
    let selected = hit.evidence.iter().find(|e| {
        e.revision.is_none()
            && e.basis == "syntax"
            && !e.symbol.is_empty()
            && task.scope.as_ref().is_none_or(|s| s.includes(&e.path))
    })?;
    let file = files
        .binary_search_by_key(&selected.path.as_str(), |d| d.path.as_str())
        .ok()?;
    exact(g, file, &selected.symbol, None)
}
