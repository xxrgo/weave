//! Named ECMAScript bindings come from syntax nodes. Exporting a name from
//! another module does not introduce that name into the current scope.
use super::{MAX_NAME_CHARS, MAX_SITES_PER_FN, Node, Walker, start_line};
use crate::facts::Import;

fn child<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find(|n| n.kind() == kind)
}

fn type_only(node: Node) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|n| n.kind() == "type")
}

pub(super) fn default_export(node: Node) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|n| n.kind() == "default")
}

impl Walker<'_> {
    fn record_es(&mut self, export: bool, binding: Import) {
        let list = if export {
            &mut self.reexports
        } else {
            &mut self.imports
        };
        if list.len() >= MAX_SITES_PER_FN {
            self.incomplete = true;
        } else {
            list.push(binding);
        }
    }

    pub(super) fn es_bindings(&mut self, node: Node) {
        if node.parent().is_none_or(|n| n.kind() != "program") {
            return;
        }
        let export = node.kind() == "export_statement";
        if export && default_export(node) {
            // Only a named declaration or an identifier carries an identity
            // that can be checked against an actual local definition.
            let name = node
                .child_by_field_name("declaration")
                .filter(|d| d.kind() == "function_declaration")
                .and_then(|d| d.child_by_field_name("name"))
                .or_else(|| node.child_by_field_name("value"));
            if let Some(name) =
                name.filter(|n| n.kind() == "identifier" && n.byte_range().len() <= MAX_NAME_CHARS)
            {
                self.record_es(
                    true,
                    Import {
                        line: start_line(node),
                        namespace: None,
                        local: "default".into(),
                        remote: Some(self.text(name).into()),
                        origin: None,
                        require: false,
                    },
                );
            }
            return;
        }
        let clause = child(
            node,
            if export {
                "export_clause"
            } else {
                "import_clause"
            },
        );
        let Some(mut clause) = clause else { return };
        if node.byte_range().len() > 4096 {
            self.incomplete = true;
            return;
        }
        let source = node.child_by_field_name("source");
        let origin = source.and_then(|s| {
            let raw = self.text(s);
            let quote = raw.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
            let path = raw.strip_prefix(quote)?.strip_suffix(quote)?;
            (!path.is_empty()
                && path.len() <= 192
                && path
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_./:@-".contains(c)))
            .then_some(path)
        });
        let annotation = type_only(node);
        if !export {
            if let Some(local) =
                child(clause, "identifier").filter(|n| n.byte_range().len() <= MAX_NAME_CHARS)
            {
                self.record_es(
                    false,
                    Import {
                        line: start_line(local),
                        namespace: None,
                        local: self.text(local).into(),
                        remote: Some("default".into()),
                        origin: origin.filter(|_| !annotation).map(str::to_owned),
                        require: false,
                    },
                );
            }
            let Some(named) = child(clause, "named_imports") else {
                return;
            };
            clause = named;
        }
        let mut cursor = clause.walk();
        for spec in clause.named_children(&mut cursor).filter(|n| !n.is_extra()) {
            let Some(name) = spec.child_by_field_name("name") else {
                continue;
            };
            let alias = spec.child_by_field_name("alias").unwrap_or(name);
            if [name, alias].iter().any(|n| {
                !matches!(n.kind(), "identifier" | "default")
                    || n.byte_range().len() > MAX_NAME_CHARS
            }) {
                continue;
            }
            let types = annotation || type_only(spec);
            if export && (types || source.is_some() && origin.is_none()) {
                continue;
            }
            let binding = Import {
                line: start_line(spec),
                namespace: None,
                local: self.text(alias).into(),
                remote: (name != alias).then(|| self.text(name).into()),
                origin: origin.filter(|_| !types).map(str::to_owned),
                require: false,
            };
            self.record_es(export, binding);
        }
    }
}
