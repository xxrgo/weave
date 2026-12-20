//! The built-in packs are compiled with Weave. One registry drives source
//! admission, grammar selection and the public capability inventory.
use super::Lang;
use crate::facts::Pack;
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct LanguagePack {
    pub id: Pack,
    #[serde(skip)]
    grammar: Option<Lang>,
    pub declaration_suffixes: &'static [&'static str],
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub capabilities: &'static [&'static str],
    pub limits: &'static str,
}

pub(crate) const PACKS: &[LanguagePack] = &[
    LanguagePack {
        id: Pack::Lua,
        grammar: Some(Lang::Lua),
        declaration_suffixes: &[],
        name: "Lua",
        extensions: &["lua"],
        capabilities: &[
            "definitions",
            "calls",
            "tests",
            "modules",
            "receivers",
            "work",
        ],
        limits: "Static local functions, table methods and literal require paths. Check custom loaders, globals and metatables separately.",
    },
    LanguagePack {
        id: Pack::Rust,
        grammar: Some(Lang::Rust),
        declaration_suffixes: &[],
        name: "Rust",
        extensions: &["rs"],
        capabilities: &[
            "definitions",
            "calls",
            "tests",
            "modules",
            "receivers",
            "work",
        ],
        limits: "Local module paths only. Macro expansion and trait dispatch need confirmation.",
    },
    LanguagePack {
        id: Pack::Python,
        grammar: Some(Lang::Python),
        declaration_suffixes: &[".pyi"],
        name: "Python",
        extensions: &["py", "pyi", "pyw"],
        capabilities: &[
            "definitions",
            "calls",
            "tests",
            "modules",
            "receivers",
            "reexports",
            "work",
        ],
        limits: "Static imports and simple receiver bindings. Stubs cannot establish execution.",
    },
    LanguagePack {
        id: Pack::JavaScript,
        grammar: Some(Lang::JavaScript),
        declaration_suffixes: &[".d.ts", ".d.mts", ".d.cts"],
        name: "JavaScript / TypeScript",
        extensions: &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"],
        capabilities: &[
            "definitions",
            "calls",
            "tests",
            "modules",
            "receivers",
            "reexports",
            "callbacks",
            "work",
        ],
        limits: "Relative named imports and explicit exports. No bundler aliases or dynamic resolution.",
    },
    LanguagePack {
        id: Pack::Cpp,
        grammar: None,
        declaration_suffixes: &[],
        name: "C++",
        extensions: &[
            "cc", "cpp", "cxx", "hpp", "hh", "hxx", "h", "inl", "ipp", "tpp", "cppm", "ixx",
        ],
        capabilities: &[
            "definitions",
            "calls",
            "tests",
            "includes",
            "receivers",
            "work",
        ],
        limits: "Separate source index. Check build flags, overloads and runtime dispatch.",
    },
    LanguagePack {
        id: Pack::CSharp,
        grammar: Some(Lang::CSharp),
        declaration_suffixes: &[],
        name: "C#",
        extensions: &["cs"],
        capabilities: &["definitions", "calls", "tests", "receivers", "work"],
        limits: "Simple declared methods only. No project references, overload selection or virtual dispatch.",
    },
];

const TEXT: LanguagePack = LanguagePack {
    id: Pack::Text,
    grammar: None,
    declaration_suffixes: &[],
    name: "Text",
    extensions: &[],
    capabilities: &["paths", "occurrences"],
    limits: "No syntax or inferred bindings.",
};

pub(crate) fn for_path(path: &str) -> &'static LanguagePack {
    let Some((_, ext)) = path
        .rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
    else {
        return &TEXT;
    };
    PACKS
        .iter()
        .find(|p| p.extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
        .unwrap_or(&TEXT)
}

impl LanguagePack {
    pub(crate) fn shared_graph(&self) -> bool {
        self.grammar.is_some()
    }

    pub(crate) fn declarations_only(&self, path: &str) -> bool {
        self.declaration_suffixes.iter().any(|s| {
            path.get(path.len().saturating_sub(s.len())..)
                .is_some_and(|v| v.eq_ignore_ascii_case(s))
        })
    }

    pub(super) fn language(&self, path: &str) -> Option<Lang> {
        match self.grammar? {
            Lang::JavaScript => match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
                "ts" | "mts" | "cts" => Some(Lang::TypeScript),
                "tsx" => Some(Lang::Tsx),
                _ => Some(Lang::JavaScript),
            },
            lang => Some(lang),
        }
    }
}
