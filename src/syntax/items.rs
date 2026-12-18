//! Named Rust items can govern a contract without being a callable entry.
//! Only retain names and coordinates. No constant or static initializer text.
use super::{Lang, MAX_FUNCTIONS, MAX_NAME_CHARS, Node, Walker, line, start_line};
use crate::facts::NamedItem;

fn path(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && name
            .split("::")
            .all(|part| !part.is_empty() && part.chars().all(|c| c == '_' || c.is_alphanumeric()))
}
impl Walker<'_> {
    pub(super) fn rust_parent(&self, node: Node<'_>) -> Option<String> {
        let mut ancestor = node.parent();
        let mut segments = Vec::new();
        for depth in 0..=64 {
            if depth == 64 {
                return None;
            }
            let Some(n) = ancestor else { break };
            let name = match n.kind() {
                "impl_item" => self
                    .text(n.child_by_field_name("type")?)
                    .split('<')
                    .next()?
                    .trim(),
                "trait_item" | "mod_item" => self.text(n.child_by_field_name("name")?),
                "source_file" => break,
                "function_item" | "block" | "const_item" | "static_item" => return None,
                _ => {
                    ancestor = n.parent();
                    continue;
                }
            };
            if !path(name) {
                return None;
            }
            if let Some(absolute) = name.strip_prefix("crate::") {
                segments.push(absolute);
                break;
            }
            if name.starts_with("super::") {
                return None;
            }
            segments.push(name.strip_prefix("self::").unwrap_or(name));
            ancestor = n.parent();
        }
        segments.reverse();
        let label = segments.join("::");
        (label.len() <= 160).then_some(label)
    }
    pub(super) fn named_item(&mut self, node: Node<'_>) {
        if self.lang != Lang::Rust {
            return;
        }
        let kind = match node.kind() {
            "struct_item" => "struct",
            "enum_item" => "enum",
            "type_item" => "type",
            "trait_item" => "trait",
            "const_item" => "const",
            "static_item" => "static",
            "union_item" => "union",
            _ => return,
        };
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node);
        if !path(name) {
            return;
        }
        let Some(parent) = self.rust_parent(node) else {
            return;
        };
        if self.items.len() >= MAX_FUNCTIONS {
            self.incomplete = true;
            return;
        }
        let qualified = if parent.is_empty() {
            name.into()
        } else {
            format!("{parent}::{name}")
        };
        if qualified.len() > 160 {
            return;
        }
        self.items.push(NamedItem {
            name: qualified,
            kind: kind.into(),
            start: start_line(node),
            end: line(node.end_position()),
        });
    }
}
