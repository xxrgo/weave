//! Keep whole-checkout exclusions separate from evidence available in the
//! selected area. Only report names of already admitted documents.
use crate::{
    model::{Gap, ScopeCoverage},
    snapshot::Snapshot,
    terms::{Scope, Task},
};
const EXAMPLES: usize = 6;

pub(super) fn inspect(s: &Snapshot, task: &Task, scope: &Scope) -> ScopeCoverage {
    let mut detail = ScopeCoverage::default();
    let source = task.source();
    let file = task.anchor.is_some() && s.files.iter().any(|d| d.path == task.raw);
    let mut matched = Vec::new();
    let mut add = |path: &str, line, reason: &str| {
        if detail.gaps.len() < EXAMPLES {
            detail.gaps.push(Gap {
                path: path.to_owned(),
                line,
                reason: reason.into(),
                next: match reason {
                    "local cleanup only"=>"Only an intact local block was analyzed. Check its enclosing declaration and build configuration.",
                    "text only" => "Read the selected source or an exact text occurrence. Verify the binding separately.",
                    "unavailable C++ function" => "Check the build configuration and inspect the function at this line.",
                    _ => "Inspect the recovery point in source and locate an intact caller or trace location.",
                }.into(),
            })
        } else {
            detail.omitted += 1
        }
    };
    for d in &s.files {
        let sy = &d.entry.syntax;
        let fs = if d.text_only {
            d.focused_functions()
        } else {
            &sy.functions
        };
        let selected = if let Some((path, _)) = source {
            d.path.to_lowercase() == path
        } else if file {
            task.raw == d.path
        } else if task.anchor.is_some() {
            !d.text_only
                && (fs.iter().any(|f| f.selected_by(&task.raw))
                    || sy.items.iter().any(|item| item.selected_by(&task.raw)))
        } else {
            scope.includes(&d.path)
        };
        if !selected {
            continue;
        }
        *detail.packs.entry(d.pack).or_default() += 1;
        let local_cleanup = d.text_only
            && fs.is_empty()
            && sy
                .member_file
                .as_ref()
                .is_some_and(|m| !m.rollbacks.is_empty());
        let unparsed = d.text_only && fs.is_empty();
        let cpp = sy.cpp.as_deref();
        let test = cpp.filter(|u| u.test && !u.functions.is_empty());
        if let Some(test) = test {
            detail.test_source_files += 1;
            for f in test
                .functions
                .iter()
                .filter(|f| !f.incomplete || f.variants)
            {
                detail.test_definitions += 1;
                detail.test_call_sites += f.calls.len();
                detail.assertion_sites += f.checks.len();
            }
        }
        if local_cleanup {
            detail.incomplete += 1;
            add(&d.path, None, "local cleanup only");
        } else if sy.incomplete {
            detail.incomplete += 1;
            detail.skipped_functions += fs.len();
            add(&d.path, None, "incomplete syntax");
        } else if !d.text_only {
            detail.intact += 1;
            detail.usable_functions += fs.len();
        } else {
            let mut missing = 0;
            if let Some(unit) = cpp {
                for f in &unit.functions {
                    if f.variants {
                        detail.conditional_functions += 1
                    } else if f.incomplete {
                        missing += 1;
                        add(&d.path, Some(f.decl.start), "unavailable C++ function");
                    } else {
                        detail.usable_functions += 1;
                    }
                }
            }
            detail.skipped_functions += missing;
            if missing > 0 || cpp.is_some_and(|v| v.partial) {
                detail.incomplete += 1;
                if missing == 0 {
                    add(&d.path, None, "incomplete syntax")
                }
            } else if test.is_some() {
                // Already counted as a parsed test source above.
            } else if !unparsed || cpp.is_some_and(|v| !v.functions.is_empty()) {
                detail.local_cpp += 1
            } else if !sy.cpp_items.is_empty()
                || cpp.is_some_and(|u| {
                    !u.types.is_empty()
                        || !u.declarations.is_empty()
                        || matches!(u.category(), "data" | "wrapper" | "directives")
                })
            {
                detail.declaration_files += 1
            } else if crate::text::prose_or_data(&d.path) {
                detail.documents += 1
            } else {
                detail.unparsed += 1;
                add(&d.path, None, "text only")
            }
        }
        if task.anchor.is_some() && !file {
            let name = source.map(|(_, sel)| sel).unwrap_or(&task.raw);
            if let Some((_, lo, hi)) = task.location() {
                if local_cleanup && super::cpp::rollback(d, Some((lo, hi))).is_some() {
                    matched.push("local_cpp");
                    continue;
                }
                if !sy.incomplete
                    && sy
                        .serial_steps
                        .iter()
                        .filter(|x| x.input <= hi && x.exit >= lo)
                        .count()
                        == 1
                {
                    matched.push("syntax");
                    continue;
                }
            }
            if !name.starts_with('@') && !sy.cpp_items.is_empty() {
                let relevant = sy
                    .cpp_items
                    .iter()
                    .filter(|v| {
                        task.location().map_or_else(
                            || v.selected_by(name),
                            |(_, lo, hi)| v.start <= lo && hi <= v.end,
                        )
                    })
                    .count();
                if relevant > 0 {
                    matched.extend(std::iter::repeat_n("cpp_declaration", relevant));
                    continue;
                }
            }
            if name.starts_with('@') || unparsed {
                matched.push("text_only");
                continue;
            }
            if let Some((_, lo, hi)) = task.location()
                && sy.callbacks.iter().any(|cb| {
                    cb.start <= hi
                        && lo <= cb.end
                        && cb.calls.iter().any(|c| (lo..=hi).contains(&c.line))
                })
            {
                matched.push(if sy.incomplete {
                    "incomplete"
                } else {
                    "callback"
                });
            }
            if task.location().is_none() {
                for _ in sy.items.iter().filter(|item| item.selected_by(name)) {
                    matched.push(if sy.incomplete {
                        "incomplete"
                    } else {
                        "syntax"
                    });
                }
            }
            for f in fs {
                if task.location().map_or_else(
                    || f.selected_by(name),
                    |(_, lo, hi)| f.start <= lo && hi <= f.end,
                ) {
                    matched.push(if f.cpp_branches.is_some() {
                        "conditional_cpp"
                    } else if sy.incomplete || d.text_only && f.pipeline.is_none() {
                        "incomplete"
                    } else if d.text_only {
                        "local_cpp"
                    } else {
                        "syntax"
                    });
                }
            }
        }
    }
    if task.anchor.is_some() && !file {
        detail.entry = Some(
            match matched.as_slice() {
                [specific] => *specific,
                [] => "unresolved",
                _ => "ambiguous",
            }
            .into(),
        );
        detail.next = match detail.entry.as_deref() {
            Some("unresolved") if s.coverage.reasons.iter().any(|reason|reason==crate::model::WITHHELD)=>Some(
                "Use an admitted caller or test as the next anchor. Keep private values out of queries."
            ),
            Some("unresolved") => Some(
                "Verify the path and symbol. Supply an admitted source range from the active path.",
            ),
            Some("ambiguous") => {
                Some("Select the file and owner or a range that distinguishes the definitions.")
            }
            Some("text_only") => {
                Some("Read the selected text. Trace the binding before acting on an occurrence.")
            }
            Some("cpp_declaration")=>Some("Navigation only. Inspect the definition and check build selection or run the relevant test separately."),
            Some("conditional_cpp") => Some("Compare the explicit preprocessor views. Check which configuration was built."),
            Some("incomplete") => Some("Read the operation directly and trace an intact caller."),
            _ => None,
        }
        .map(String::from);
    }
    if task.anchor.is_none()
        && scope
            .paths
            .iter()
            .any(|p| !s.files.iter().any(|d| Scope::contains(p, &d.path)))
    {
        detail.next=Some("Check the selected root and relative path. Use an admitted caller or source range if this area is excluded.".into())
    }
    if detail.next.is_none()
        && (s.coverage.excluded.contains_key("file limit")
            || s.coverage.excluded.contains_key("byte limit"))
    {
        detail.next=Some("Prioritize related files with repeated --path or select a narrower root. Check the file and byte limits in weave guide project --json. Remeasure if the snapshot changes.".into());
    }
    detail
}
