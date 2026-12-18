//! Pair a selected TS array use with a nearby declared library surface.
//! A settings file is evidence to check, never a compiler invocation.
use super::{Finding, scan};
use crate::{
    facts::ArrayUse,
    snapshot::{Document, Snapshot},
};
use serde_json::Value;

struct Surface<'a> {
    doc: &'a Document,
    lib: Vec<String>,
    line: u32,
}
fn library(year: u16) -> String {
    if year == 2016 {
        "ES2016.Array.Include".into()
    } else {
        format!("ES{year}.Array")
    }
}
impl Surface<'_> {
    fn covers(&self, year: u16) -> bool {
        self.lib.iter().any(|name| {
            name == "esnext"
                || name == &library(year).to_ascii_lowercase()
                || name
                    .strip_prefix("es")
                    .and_then(|s| s.parse::<u16>().ok())
                    .is_some_and(|y| (year..=2099).contains(&y))
        })
    }
}
fn settings<'a>(s: &'a Snapshot, d: &Document) -> Option<Surface<'a>> {
    let mut base = d.path.as_str();
    while let Some((parent, _)) = base
        .rsplit_once('/')
        .or_else(|| (!base.is_empty()).then_some(("", "")))
    {
        base = parent;
        let prefix = if parent.is_empty() {
            String::new()
        } else {
            format!("{parent}/")
        };
        let name = format!("{prefix}tsconfig.json");
        let Ok(i) = s.files.binary_search_by(|f| f.path.cmp(&name)) else {
            continue;
        };
        let doc = &s.files[i];
        if doc.text.len() > 65536 {
            return None;
        }
        let cleaned = jsonc(&doc.text)?;
        let cfg: Value = serde_json::from_str(&cleaned).ok()?;
        let file = d.path.strip_prefix(&prefix)?;
        if cfg.get("extends").is_some() || !included(&cfg, file)? {
            return None;
        }
        let libs = cfg.get("compilerOptions")?.get("lib")?.as_array()?;
        if libs.is_empty() || libs.len() > 64 {
            return None;
        }
        let lib = libs
            .iter()
            .map(|v| v.as_str().map(str::to_ascii_lowercase))
            .collect::<Option<Vec<_>>>()?;
        let mut locations = cleaned.match_indices("\"lib\"");
        let (at, _) = locations.next()?;
        if locations.next().is_some() {
            return None;
        }
        let line = cleaned[..at].bytes().filter(|&c| c == b'\n').count() as u32 + 1;
        return Some(Surface { doc, lib, line });
    }
    None
}
fn one(doc: &Document, usage: &ArrayUse, cfg: &Surface<'_>) -> Finding {
    let feature = library(usage.year);
    let mut proof = vec![
        doc.cite(usage.line, &usage.method, "api_call"),
        cfg.doc
            .cite(cfg.line, "compilerOptions.lib", "library_setting"),
        doc.cite(usage.origin, &usage.method, "array_origin"),
    ];
    for &line in &usage.via {
        if line != usage.origin {
            proof.push(doc.cite(line, &usage.method, "returned_value"));
        }
    }
    let (idea, test) = if usage.negative_index {
        (
            "Compare a narrow library declaration with capturing the array once and indexing from its length. Preserve the empty case and distinct reads.",
            "Type-check the locked project and run the affected test separately. Simulate a missing method, an empty array, extra updates and stale results.",
        )
    } else {
        (
            "Compare a narrow declaration with a compatible operation or an existing runtime implementation.",
            "Type-check using the actual configuration. Exercise the oldest supported runtime, an empty input and failure cases. Check order, mutation and callback effects.",
        )
    };
    scan::question(
        "runtime_surface",
        format!(
            "An array-like result uses {}. The nearby library list does not explicitly cover {feature}.",
            usage.method
        ),
        idea,
        "Confirm the actual type and active configuration. Custom methods, extra declarations or polyfills can change the result. Type declarations alone install no runtime API.",
        test,
        proof,
    )
}
pub(super) fn find(s: &Snapshot, d: &Document, range: Option<(u32, u32)>) -> Option<Finding> {
    if let Some(hit) = serial(d, range) {
        return Some(hit);
    }
    let config = d.path.rsplit('/').next() == Some("tsconfig.json");
    let consider = |source: &Document| {
        let sy = &source.entry.syntax;
        if sy.incomplete || sy.array_uses.is_empty() || source.path.ends_with(".d.ts") {
            return None;
        }
        let cfg = settings(s, source)?;
        if config && cfg.doc.path != d.path {
            return None;
        }
        let usage = sy.array_uses.iter().find(|u| {
            let line = if config { cfg.line } else { u.line };
            range.is_none_or(|(lo, hi)| (lo..=hi).contains(&line)) && !cfg.covers(u.year)
        })?;
        Some(one(source, usage, &cfg))
    };
    if config {
        s.files.iter().find_map(|doc| consider(doc))
    } else {
        consider(d)
    }
}
pub(crate) fn changed(hit: &Finding, after: &Snapshot) -> bool {
    if hit.kind != "runtime_surface" {
        return false;
    }
    let Some(api) = hit.evidence.iter().find(|e| e.role == "api_call") else {
        return false;
    };
    let Some(binding) = hit.evidence.iter().find(|e| e.role == "library_setting") else {
        return false;
    };
    let Ok(i) = after.files.binary_search_by(|f| f.path.cmp(&api.path)) else {
        return false;
    };
    let d = &after.files[i];
    let Some(surface) = settings(after, d) else {
        return false;
    };
    if d.entry.digest != api.digest || surface.doc.path != binding.path {
        return false;
    }
    d.entry
        .syntax
        .array_uses
        .iter()
        .any(|u| u.line == api.line && u.method == api.symbol && surface.covers(u.year))
}

pub(super) fn serial(doc: &Document, range: Option<(u32, u32)>) -> Option<Finding> {
    let syntax = &doc.entry.syntax;
    if syntax.incomplete {
        return None;
    }
    let step = syntax
        .serial_steps
        .iter()
        .find(|x| range.is_none_or(|(lo, hi)| x.input <= hi && lo <= x.exit))?;
    let symbol = syntax
        .functions
        .iter()
        .filter(|f| f.start <= step.input && f.end >= step.exit)
        .min_by_key(|f| f.end - f.start)
        .map_or("", |f| &f.name);
    let exit = if step.throws { "throws" } else { "returns" };
    Some(scan::question(
        "serial_callback",
        format!(
            "Each iteration awaits the current callback and assigns its result back to its input. The caller {exit} the final value."
        ),
        "Check which steps can be removed or prepared independently before attempting concurrent execution.",
        "Later callbacks can require earlier results. A rejection can prevent subsequent effects entirely.",
        "Use two noncommuting callbacks, then reject the first. Compare invocation order, arguments, the final value or error and effects after failure.",
        vec![
            doc.cite(step.input, symbol, "initial_value"),
            doc.cite(step.loop_line, symbol, "outer_loop"),
            doc.cite(step.invocation, symbol, "callback_invocation"),
            doc.cite(step.exit, symbol, "outcome"),
        ],
    ))
}

/// Strip JSONC comments and trailing commas while keeping line coordinates.
/// The strict JSON decoder still validates every value afterwards.
fn jsonc(input: &str) -> Option<String> {
    let mut bytes = input.trim_start_matches('\u{feff}').as_bytes().to_vec();
    let mut i = 0;
    let mut comma = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1
                    }
                    i += 1;
                }
                if i >= bytes.len() {
                    return None;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                    bytes[i] = b' ';
                    i += 1
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                bytes[i] = b' ';
                bytes[i + 1] = b' ';
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if !matches!(bytes[i], b'\n' | b'\r') {
                        bytes[i] = b' '
                    }
                    i += 1;
                }
                if i + 1 >= bytes.len() {
                    return None;
                }
                bytes[i] = b' ';
                bytes[i + 1] = b' ';
                i += 1;
            }
            b',' => comma = Some(i),
            b']' | b'}' => {
                if let Some(pos) = comma.take() {
                    bytes[pos] = b' '
                }
            }
            b if !b.is_ascii_whitespace() => comma = None,
            _ => (),
        }
        i += 1;
    }
    String::from_utf8(bytes).ok()
}
fn included(cfg: &Value, file: &str) -> Option<bool> {
    let selected = |key: &str| -> Option<bool> {
        let Some(entries) = cfg.get(key) else {
            return Some(false);
        };
        let list = entries.as_array()?;
        if list.len() > 64 {
            return None;
        }
        for item in list {
            let raw = item.as_str()?;
            let p = raw.strip_prefix("./").unwrap_or(raw).trim_end_matches('/');
            if p.is_empty()
                || p.len() > 256
                || p.contains(['\\', '[', ']', '{', '}', ':', '!'])
                || p.split('/').any(|c| matches!(c, "." | ".." | ""))
            {
                return None;
            }
            if p == file {
                return Some(true);
            }
            if key == "files" {
                continue;
            }
            if p.contains(['*', '?']) {
                let pattern = globset::GlobBuilder::new(p)
                    .literal_separator(true)
                    .build()
                    .ok()?;
                if pattern.compile_matcher().is_match(file) {
                    return Some(true);
                }
            } else if file
                .strip_prefix(p)
                .is_some_and(|tail| tail.starts_with('/'))
            {
                return Some(true);
            }
        }
        Some(false)
    };
    if selected("files")? {
        return Some(true);
    }
    if selected("exclude")? {
        return Some(false);
    }
    if cfg.get("include").is_none() && cfg.get("files").is_none() {
        return Some(true);
    }
    selected("include")
}
