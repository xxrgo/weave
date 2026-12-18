//! Small deterministic task vocabulary. No synonym expansion or inferred intent.
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct Task {
    pub scope: Option<Scope>,
    pub raw: String,
    pub text: String,
    pub identifiers: BTreeSet<String>,
    pub anchor: Option<String>,
    pub words: BTreeSet<String>,
    pub lookup: bool,
}

pub fn words(s: &str) -> BTreeSet<String> {
    fn keep(word: &str) -> Option<String> {
        let word = word.to_lowercase();
        if word.chars().count() < 2
            || matches!(
                word.as_str(),
                "an" | "and"
                    | "are"
                    | "as"
                    | "at"
                    | "be"
                    | "before"
                    | "by"
                    | "can"
                    | "could"
                    | "did"
                    | "do"
                    | "does"
                    | "for"
                    | "from"
                    | "had"
                    | "has"
                    | "have"
                    | "how"
                    | "if"
                    | "in"
                    | "into"
                    | "is"
                    | "it"
                    | "its"
                    | "me"
                    | "my"
                    | "of"
                    | "on"
                    | "or"
                    | "our"
                    | "so"
                    | "that"
                    | "the"
                    | "then"
                    | "this"
                    | "to"
                    | "us"
                    | "was"
                    | "we"
                    | "when"
                    | "where"
                    | "which"
                    | "why"
                    | "will"
                    | "with"
                    | "would"
                    | "you"
                    | "your"
                    | "please"
                    | "show"
                    | "what"
                    | "find"
                    | "help"
                    | "explain"
                    | "code"
                    | "function"
                    | "method"
                    | "faster"
                    | "slow"
                    | "speed"
                    | "optimize"
                    | "fast"
                    | "improve"
                    | "performance"
                    | "up"
                    | "make"
                    | "fix"
                    | "bug"
                    | "feature"
                    | "support"
                    | "change"
                    | "update"
                    | "add"
                    | "new"
                    | "implement"
                    | "implementation"
                    | "implemented"
                    | "refactor"
                    | "using"
                    | "use"
                    | "check"
                    | "test"
                    | "tests"
                    | "testing"
                    | "review"
                    | "task"
                    | "project"
                    | "repo"
                    | "file"
                    | "src"
                    | "rs"
                    | "ts"
                    | "js"
                    | "py"
                    | "tsx"
                    | "jsx"
                    | "true"
                    | "false"
                    | "null"
                    | "none"
                    | "return"
            )
        {
            return None;
        }
        if word.len() > 6 {
            for suffix in ["ing", "ed", "ion"] {
                if let Some(stem) = word.strip_suffix(suffix)
                    && stem.len() >= 4
                {
                    return Some(stem.to_owned());
                }
            }
        }
        if word.len() > 4 && word.ends_with('s') && !word.ends_with("ss") && !word.ends_with("us") {
            return Some(word[..word.len() - 1].to_owned());
        }
        Some(word)
    }

    let mut out = BTreeSet::new();
    for token in s.split(|c: char| !c.is_alphanumeric()) {
        let mut start = 0;
        let mut previous = None::<char>;
        let mut chars = token.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c.is_uppercase()
                && previous.is_some_and(|ch| {
                    ch.is_lowercase()
                        || (ch.is_uppercase()
                            && chars.peek().is_some_and(|(_, v)| v.is_lowercase()))
                })
            {
                if let Some(w) = keep(&token[start..i]) {
                    out.insert(w);
                }
                start = i;
            }
            previous = Some(c);
        }
        if let Some(w) = keep(&token[start..]) {
            out.insert(w);
        }
    }
    out
}

pub fn identifier_present(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let id = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(name)
        .any(|(i, _)| !text[..i].ends_with(id) && !text[i + name.len()..].starts_with(id))
}

/// Structured inputs from the agent. No prompt participates in a scan.
#[derive(Clone, Debug)]
pub struct Scope {
    pub paths: Vec<String>,
    pub metric: Option<&'static str>,
}
impl Scope {
    pub fn includes(&self, path: &str) -> bool {
        self.paths.is_empty() || self.paths.iter().any(|s| Self::contains(s, path))
    }
    pub fn contains(scope: &str, path: &str) -> bool {
        path == scope
            || path
                .strip_prefix(scope)
                .is_some_and(|tail| tail.starts_with('/'))
    }
}
impl Task {
    pub fn selected(&self, anchor: &str) -> Self {
        match &self.scope {
            Some(scope) => Self::structured(Some(anchor), scope.clone()),
            None => Self::new(&self.text, Some(anchor)),
        }
    }
    pub fn structured(anchor: Option<&str>, scope: Scope) -> Self {
        let raw = anchor.unwrap_or_default().trim().replace('\\', "/");
        let raw = raw.trim_start_matches("./").to_owned();
        Self {
            anchor: anchor.map(|_| raw.to_lowercase()),
            raw,
            scope: Some(scope),
            text: String::new(),
            words: BTreeSet::new(),
            identifiers: BTreeSet::new(),
            lookup: false,
        }
    }
    pub fn new(text: &str, anchor: Option<&str>) -> Self {
        let raw = anchor.unwrap_or(text).trim().to_owned();
        let text = text.trim().replace('\\', "/").to_lowercase();
        let anchor = anchor.map(|a| {
            a.trim()
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_lowercase()
        });
        let words = words(&raw);
        // Preserve strong symbol-shaped tokens rather than turning a missing
        // symbol into a loose search for one of its constituent words.
        let identifiers = raw
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|t| {
                t.len() >= 3
                    && (t.contains('_')
                        || (t.chars().any(|c| c.is_lowercase())
                            && t.chars().skip(1).any(|c| c.is_uppercase())))
            })
            .take(16)
            .map(str::to_lowercase)
            .collect();
        let lookup = [
            "where ",
            "which file",
            "locate ",
            "find the definition",
            "show me where ",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix));
        Self {
            scope: None,
            raw,
            identifiers,
            text,
            anchor,
            words,
            lookup,
        }
    }

    pub fn search(&self) -> &str {
        self.anchor.as_deref().unwrap_or(&self.text)
    }

    /// Explicit references never fall back to matching a filename or to
    /// ranking words in the request. Paths are normalized, symbols keep case.
    pub fn source(&self) -> Option<(&str, &str)> {
        let (path, _) = self.anchor.as_deref()?.split_once([':', '#'])?;
        if path.is_empty() || !(path.contains('.') || path.contains('/')) {
            return None;
        }
        let (_, selector) = self.raw.split_once([':', '#'])?;
        Some((path, selector))
    }

    /// Inclusive, one-based source range. Accept standard diagnostic
    /// file:line:column and repository file#Lstart-Lend forms as well.
    pub fn location(&self) -> Option<(&str, u32, u32)> {
        let (path, range) = self.source()?;
        if let Some((line, column)) = range.split_once(':') {
            if column.parse::<u32>().ok()? == 0 {
                return None;
            }
            let line = line.parse().ok()?;
            return Some((path, line, line));
        }
        let (lo, hi) = range.split_once('-').unwrap_or((range, range));
        let number = |s: &str| s.strip_prefix('L').unwrap_or(s).parse::<u32>().ok();
        Some((path, number(lo)?, number(hi)?))
    }

    pub fn exact(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        if let Some(anchor) = &self.anchor {
            return *anchor == name;
        }
        if self.identifiers.contains(&name) {
            return true;
        }
        if name.len() < 3 && self.text != name {
            return false;
        }
        if self.needs_subject(&name) {
            return false;
        }
        if words(&name).is_empty()
            && !self.text.contains(&format!("{name}("))
            && !self.text.contains(&format!("\x60{name}\x60"))
            && self.text != name
        {
            return false;
        }
        identifier_present(&self.text, &name)
    }

    /// In prose, a common action is often a verb describing some other
    /// subject. It is not an exact symbol request without a code delimiter.
    pub fn needs_subject(&self, word: &str) -> bool {
        self.anchor.is_none()
            && !self.lookup
            && self.words.len() > 1
            && matches!(
                word,
                "open"
                    | "close"
                    | "get"
                    | "set"
                    | "run"
                    | "start"
                    | "stop"
                    | "load"
                    | "save"
                    | "read"
                    | "write"
                    | "build"
                    | "fetch"
                    | "list"
                    | "send"
                    | "render"
                    | "create"
                    | "delete"
                    | "remove"
                    | "export"
                    | "import"
            )
            && !self.text.contains(&format!("{word}("))
            && !self.text.contains(&format!("\x60{word}\x60"))
            && !self.text.contains(&format!("\"{word}\""))
    }

    pub fn asks_tests(&self) -> bool {
        ["test", "tests", "testing", "fixture", "assertion", "spec"]
            .iter()
            .any(|word| identifier_present(&self.text, word))
    }

    pub fn metric(&self) -> Option<&'static str> {
        if let Some(scope) = &self.scope {
            return scope.metric;
        }
        let has = |words: &[&str]| words.iter().any(|w| identifier_present(&self.text, w));
        if self.lookup {
            return None;
        }
        if has(&["memory", "allocations", "ram", "footprint"])
            && has(&[
                "reduce", "high", "optimize", "cut", "usage", "lower", "improve", "less",
            ])
        {
            return Some("peak_bytes");
        }
        if has(&["throughput", "qps"]) {
            return Some("throughput");
        }
        if has(&[
            "optimize",
            "optimise",
            "faster",
            "accelerate",
            "slow",
            "slower",
            "latency",
            "performance",
            "bottleneck",
            "speedup",
        ]) || self.text.contains("speed up")
            || self.text.contains("too long to")
            || self.text.contains("takes too long")
        {
            return Some("elapsed_time");
        }
        None
    }

    pub fn quiet(&self) -> bool {
        if self.scope.is_some() {
            return false;
        }
        self.anchor.is_none()
            && !self.text.contains(['/', '_', '(', '.', '\x60', '"'])
            && (self.words.is_empty()
                || matches!(
                    self.text.trim_end_matches(['.', '!', '?']),
                    "ok" | "okay"
                        | "thanks"
                        | "thank you"
                        | "yes"
                        | "no"
                        | "continue"
                        | "keep going"
                        | "go ahead"
                        | "sure"
                        | "hello"
                        | "hi"
                ))
    }

    pub fn overlap(&self, candidate: &str) -> usize {
        words(candidate).intersection(&self.words).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_acronyms_and_requires_whole_symbols() {
        assert_eq!(words("loadHTTPHeaders"), words("load_http_header"));
        assert!(identifier_present("check open_x()", "open_x"));
        assert!(!identifier_present("reopen_x() open_x_y", "open_x"));
        assert!(Task::new("make it faster", None).quiet());
        assert!(!Task::new("make it faster", Some("run")).quiet());
    }
}
