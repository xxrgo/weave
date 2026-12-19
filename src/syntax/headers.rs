//! Keep simple top-level C++ declaration fingerprints separate from
//! the general language graph. No preprocessor or include path simulation.
use super::{
    Node,
    growth::{code, path},
    start_line,
    work::field,
};
use crate::facts::{Prototype, TranslationUnit};

pub(super) fn header(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext, "h" | "hpp" | "hh" | "hxx" | "inl" | "ipp" | "tpp"))
}

pub(super) fn observe(root: Node, src: &str) -> Option<TranslationUnit> {
    if root.named_child_count() > 4096 {
        return None;
    }
    let mut c = root.walk();
    let mut unit = TranslationUnit::default();
    for n in root.named_children(&mut c) {
        match n.kind() {
            "preproc_include" => {
                let file = field(n, "path")?;
                if file.kind() == "system_lib_string" {
                    continue;
                }
                if file.kind() != "string_literal" || file.byte_range().len() > 200 {
                    return None;
                }
                let text = code(file, src).strip_prefix('"')?.strip_suffix('"')?;
                if !text
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || "./-_".contains(ch))
                    || unit.includes.len() >= 64
                {
                    return None;
                }
                unit.includes.push(text.into());
            }
            "preproc_call" if code(n, src).trim() == "#pragma once" => {}
            k if k.starts_with("preproc_") => return None,
            "declaration" | "function_definition" => {
                let Some(decl) = field(n, "declarator") else {
                    continue;
                };
                if decl.kind() != "function_declarator" {
                    continue;
                }
                let name = field(decl, "declarator")?;
                if name.kind() != "identifier" {
                    continue;
                }
                let args = field(decl, "parameters")?;
                let start = n.start_byte();
                let end = decl.end_byte();
                if end - start > 1536 || unit.declarations.len() >= 512 {
                    return None;
                }
                // Include the full declaration, including storage class and
                // parameter names. Differences withhold this optional route.
                let mut a = args.walk();
                let simple = args
                    .named_children(&mut a)
                    .all(|p| p.kind() == "parameter_declaration");
                let digest = if simple && !code(n, src).starts_with("static ") {
                    blake3::hash(&src.as_bytes()[start..end])
                        .to_hex()
                        .to_string()
                } else {
                    String::new()
                };
                unit.declarations.push(Prototype {
                    name: path(name, src)?.into(),
                    arity: args.named_child_count(),
                    line: start_line(n),
                    definition: n.kind() == "function_definition",
                    digest,
                });
            }
            _ => {}
        }
    }
    (!unit.includes.is_empty() || !unit.declarations.is_empty()).then_some(unit)
}
