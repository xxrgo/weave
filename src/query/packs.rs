//! Language-specific interpretation of immutable source facts. A new
//! grammar doesn't inherit binding or built-in semantics by falling through.
mod csharp;
mod javascript;
mod lua;
pub(super) mod python;
pub(super) mod rust;
use crate::{
    facts::{Call, Pack},
    graph::Graph,
    snapshot::Document,
};
pub(crate) use rust::rust_fixture_files;

fn document<'a>(g: &Graph<'a>, path: &str) -> Option<&'a Document> {
    let files = &g.snapshot.files;
    let i = files.binary_search_by(|d| d.path.as_str().cmp(path)).ok()?;
    Some(&files[i])
}

impl Pack {
    /// An explicit import must identify the relative module. The final segment alone
    /// cannot distinguish ./payments from ./unrelated/payments.
    pub(crate) fn local_module(self, from: &str, to: &str, module: &str) -> bool {
        let dest = to.rsplit_once('.').map_or(to, |(path, _)| path);
        let parent = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        let package = if matches!(parent, "test" | "tests" | "__tests__") {
            ""
        } else {
            parent
                .strip_suffix("/tests")
                .or_else(|| parent.strip_suffix("/test"))
                .or_else(|| parent.strip_suffix("/__tests__"))
                .unwrap_or(parent)
        };
        let relative = |path: &str| {
            let mut parts: Vec<_> = parent.split('/').filter(|p| !p.is_empty()).collect();
            for p in path.split('/') {
                match p {
                    "." => (),
                    "" => return None,
                    ".." => {
                        parts.pop()?;
                    }
                    name => parts.push(name),
                }
            }
            Some(parts.join("/"))
        };
        let target = match self {
            Pack::Rust => {
                let Some(path) = module.strip_prefix("crate::") else {
                    return false;
                };
                let path = path.replace("::", "/");
                let path = format!("src/{path}");
                let prefix = parent
                    .split_once("/src/")
                    .map(|(s, _)| s)
                    .unwrap_or(package);
                if prefix == "src" || prefix.is_empty() {
                    path
                } else {
                    format!("{prefix}/{path}")
                }
            }
            Pack::Python => {
                if module.starts_with("..") {
                    return false;
                }
                if let Some(name) = module.strip_prefix('.') {
                    let Some(path) = relative(&name.replace('.', "/")) else {
                        return false;
                    };
                    path
                } else {
                    let path = module.replace('.', "/");
                    if dest == path || dest == format!("src/{path}") {
                        return true;
                    }
                    if package.is_empty() {
                        return false;
                    }
                    let qualified = format!("{package}/{path}");
                    if dest == qualified {
                        return true;
                    }
                    format!("{package}/src/{path}")
                }
            }
            _ => return false,
        };
        dest == target
    }

    pub(crate) fn receiver(self) -> &'static str {
        match self {
            Self::Rust | Self::Python | Self::Lua => "self",
            Self::JavaScript | Self::CSharp | Self::Cpp => "this",
            Self::Text => "",
        }
    }
    pub(super) fn boolean(self, value: &str) -> Option<bool> {
        match (self, value) {
            (Self::Python, "True") => Some(true),
            (Self::Python, "False") => Some(false),
            (Self::Python | Self::Text, _) => None,
            (_, "true") => Some(true),
            (_, "false") => Some(false),
            _ => None,
        }
    }
    pub(super) fn materializes(self, call: &Call) -> bool {
        let name = call.name.as_str();
        match self {
            Self::Rust => matches!(
                name,
                "collect" | "read_to_end" | "read_to_string" | "read_dir" | "to_vec"
            ),
            Self::Python => matches!(
                name,
                "list"
                    | "sorted"
                    | "tuple"
                    | "read_text"
                    | "read_bytes"
                    | "listdir"
                    | "readlines"
                    | "fetchall"
            ),
            Self::JavaScript => {
                matches!(
                    name,
                    "readFile" | "readFileSync" | "readdirSync" | "toArray"
                ) || (name == "from" && call.receiver.as_deref() == Some("Array"))
            }
            Self::CSharp => matches!(name, "ToArray" | "ToList" | "ReadAllLines" | "ReadAllText"),
            Self::Lua | Self::Cpp | Self::Text => false,
        }
    }
}
