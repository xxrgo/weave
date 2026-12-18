//! Per-language grammar selection and node-kind tables.

use tree_sitter::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
}

/// What a named node means to the extractor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// Named definition with a body (`fn`, `def`, `function`, methods).
    Function,
    /// Possibly anonymous function value (closure, lambda, arrow, function expression).
    Closure,
    Call,
    /// Rust `name!(...)`.
    Macro,
    /// Conditional construct; children in these fields run under the condition.
    /// An empty list guards every child.
    Guard(&'static [&'static str]),
    /// Loop; only the `body` field runs per iteration.
    Loop,
    /// `return` (reported only when not the function's final statement).
    Return,
    /// `throw` / `raise`, always reported.
    Throw,
    /// Rust `?`.
    Try,
    /// Python `assert` statement.
    AssertStmt,
    Literal,
    Comment,
    Other,
}

const BRANCHES: &[&str] = &["consequence", "alternative"];

impl Lang {
    pub(super) fn from_path(path: &str) -> Option<Self> {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let (_, ext) = file.rsplit_once('.')?;
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "py" | "pyi" | "pyw" => Some(Self::Python),
            "js" | "mjs" | "cjs" | "jsx" => Some(Self::JavaScript),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            _ => None,
        }
    }

    pub(super) fn language(self) -> Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        }
    }

    pub(super) fn is_js(self) -> bool {
        matches!(self, Self::JavaScript | Self::TypeScript | Self::Tsx)
    }

    pub(super) fn role(self, kind: &str) -> Role {
        if is_comment(kind) {
            return Role::Comment;
        }
        match self {
            Self::Rust => match kind {
                "function_item" => Role::Function,
                "closure_expression" => Role::Closure,
                "call_expression" => Role::Call,
                "macro_invocation" => Role::Macro,
                "if_expression" => Role::Guard(BRANCHES),
                "match_expression" => Role::Guard(&["body"]),
                // Only meaningful with `else`; checked by the walker.
                "let_declaration" => Role::Guard(&["alternative"]),
                "for_expression" | "while_expression" | "loop_expression" => Role::Loop,
                "return_expression" => Role::Return,
                "try_expression" => Role::Try,
                "string_literal" | "raw_string_literal" => Role::Literal,
                _ => Role::Other,
            },
            Self::Python => match kind {
                "function_definition" => Role::Function,
                "lambda" => Role::Closure,
                "call" => Role::Call,
                "if_statement" => Role::Guard(BRANCHES),
                "elif_clause" => Role::Guard(&["consequence"]),
                "conditional_expression" => Role::Guard(&[]),
                "match_statement" => Role::Guard(&["body"]),
                "for_statement" | "while_statement" => Role::Loop,
                "return_statement" => Role::Return,
                "raise_statement" => Role::Throw,
                "assert_statement" => Role::AssertStmt,
                "string" => Role::Literal,
                _ => Role::Other,
            },
            Self::JavaScript | Self::TypeScript | Self::Tsx => match kind {
                "function_declaration" | "generator_function_declaration" | "method_definition" => {
                    Role::Function
                }
                "function_expression" | "function" | "generator_function" | "arrow_function" => {
                    Role::Closure
                }
                "call_expression" | "new_expression" => Role::Call,
                "if_statement" | "ternary_expression" => Role::Guard(BRANCHES),
                "switch_statement" => Role::Guard(&["body"]),
                "for_statement" | "for_in_statement" | "while_statement" | "do_statement" => {
                    Role::Loop
                }
                "return_statement" => Role::Return,
                "throw_statement" => Role::Throw,
                "string" | "template_string" => Role::Literal,
                _ => Role::Other,
            },
        }
    }
}

pub(super) fn is_comment(kind: &str) -> bool {
    matches!(
        kind,
        "comment" | "line_comment" | "block_comment" | "html_comment"
    )
}

/// Lexical assertion conventions across the supported ecosystems.
/// `name` excludes any Rust macro `!`.
pub(super) fn is_assertion(name: &str, receiver: Option<&str>) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("assert")
        || lower.starts_with("debug_assert")
        || lower.starts_with("prop_assert")
    {
        return true;
    }
    match receiver {
        None => name == "expect",
        Some(r) => {
            let root = r.split(['.', ':']).next().unwrap_or(r);
            root == "assert" || (r == "pytest" && matches!(name, "raises" | "fail"))
        }
    }
}

/// Rust macros that leave the function abnormally.
pub(super) fn is_exit_macro(name: &str) -> bool {
    matches!(
        name,
        "panic" | "unreachable" | "todo" | "unimplemented" | "bail" | "ensure"
    )
}

/// `it("..", fn)`, `test("..", fn)`, `it.only(..)` style test registration.
pub(super) fn is_test_registrar(name: &str, receiver: Option<&str>) -> bool {
    match receiver {
        None => matches!(name, "it" | "test" | "specify"),
        Some(r) => matches!(r, "it" | "test") && matches!(name, "only" | "concurrent" | "failing"),
    }
}

/// Rust attribute paths that mark a test function.
pub(super) fn is_test_attribute(path: &str) -> bool {
    let last = path.rsplit("::").next().unwrap_or(path).trim();
    matches!(
        last,
        "test" | "rstest" | "test_case" | "quickcheck" | "wasm_bindgen_test" | "test_log"
    )
}

pub(super) fn is_test_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();
    let file = parts.pop().unwrap_or("");
    if parts.iter().any(|d| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "testing"
        )
    }) {
        return true;
    }
    let stem = file.split('.').next().unwrap_or(file);
    file.contains(".test.")
        || file.contains(".spec.")
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem == "conftest"
}

/// Identifier-like tokens that can start or continue a call path inside a
/// Rust macro token tree.
pub(super) fn is_rust_path_token(kind: &str) -> bool {
    matches!(kind, "identifier" | "self" | "super" | "crate")
}

pub(super) fn is_rust_keyword(text: &str) -> bool {
    matches!(
        text,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "dyn"
            | "else"
            | "enum"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "static"
            | "struct"
            | "trait"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "yield"
    )
}
