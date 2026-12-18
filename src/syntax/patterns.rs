//! Binding positions in an assignment or pattern. An identifier naming a
//! constructor, property, guard or default value does not introduce a local.
use super::{Ctx, Node, Walker, work::field};
use crate::facts::Function;
use std::{collections::HashMap, ops::Range};

/// Rust locals enter scope after initialization. Calls can be on the same
/// line as a pattern, or in a sibling arm with a local of the same name.
/// Use offsets only within this parse. Unknown writes keep the veto.
fn visible(n: Node) -> Option<Range<usize>> {
    match n.kind() {
        "let_declaration" if n.parent()?.kind() == "block" => {
            Some(n.end_byte()..n.parent()?.end_byte())
        }
        "for_expression" => Some(field(n, "body")?.byte_range()),
        "match_arm" => Some(n.byte_range()),
        "let_condition" => {
            let mut parent = n.parent()?;
            if parent.kind() == "let_chain" {
                parent = parent.parent()?;
            }
            let body = match parent.kind() {
                "if_expression" => field(parent, "consequence")?,
                "while_expression" => field(parent, "body")?,
                _ => return None,
            };
            Some(n.end_byte()..body.end_byte())
        }
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Scopes<'s> {
    declarations: HashMap<(usize, &'s str), Vec<Range<usize>>>,
    calls: Vec<(usize, usize, usize)>,
}
impl<'s> Scopes<'s> {
    pub(super) fn binding(&mut self, id: usize, name: &'s str, n: Node) {
        self.declarations
            .entry((id, name))
            .or_default()
            .push(visible(n).unwrap_or(0..usize::MAX));
    }
    pub(super) fn call(&mut self, id: usize, index: usize, pos: usize) {
        self.calls.push((id, index, pos));
    }
    pub(super) fn finish(self, fs: &mut [Function]) -> bool {
        let mut budget = super::MAX_NODES;
        for (id, index, pos) in self.calls {
            let Some(call) = fs[id].calls.get_mut(index) else {
                continue;
            };
            let Some(ranges) = self.declarations.get(&(id, call.name.as_str())) else {
                continue;
            };
            let Some(left) = budget.checked_sub(ranges.len()) else {
                return false;
            };
            budget = left;
            call.outside_binding = !ranges.iter().any(|r| r.contains(&pos));
        }
        true
    }
}

fn group(n: Node) -> bool {
    matches!(
        n.kind(),
        "pattern_list"
            | "tuple_pattern"
            | "list_pattern"
            | "as_pattern_target"
            | "list_splat_pattern"
            | "expression_list"
            | "tuple"
            | "list"
            | "object_pattern"
            | "array_pattern"
            | "rest_pattern"
            | "struct_pattern"
            | "tuple_struct_pattern"
            | "slice_pattern"
            | "mut_pattern"
            | "ref_pattern"
            | "reference_pattern"
            | "captured_pattern"
            | "or_pattern"
            | "match_pattern"
    )
}

impl Walker<'_> {
    pub(super) fn write_pattern(&mut self, node: Node, target: Node, ctx: &Ctx) {
        if !group(target) {
            self.note_receiver_write(target, ctx);
            self.write_target(node, target, ctx);
            return;
        }
        // Syntax depth is not the number of new locals. Rust alternatives
        // frequently introduce one common name through many nested shapes.
        // Charge actual traversal to the file budget, and bound simultaneous
        // work and binding sites separately.
        const LIMIT: usize = 128;
        let mut left = LIMIT;
        let mut alternatives = false;
        let mut names = std::collections::BTreeSet::new();
        let mut pending = vec![target];
        while let Some(n) = pending.pop() {
            self.nodes += 1;
            if self.nodes > super::MAX_NODES {
                self.incomplete = true;
                return;
            }
            if matches!(
                n.kind(),
                "identifier"
                    | "shorthand_field_identifier"
                    | "shorthand_property_identifier_pattern"
                    | "attribute"
                    | "subscript"
            ) {
                if alternatives && !names.insert(self.text(n)) {
                    continue;
                }
                let Some(next) = left.checked_sub(1) else {
                    self.incomplete = true;
                    return;
                };
                left = next;
            }
            match n.kind() {
                "identifier"
                | "shorthand_field_identifier"
                | "shorthand_property_identifier_pattern" => self.write_target(node, n, ctx),
                "attribute" | "subscript" => self.note_receiver_write(n, ctx),
                "field_pattern" => pending.extend(field(n, "pattern").or_else(|| field(n, "name"))),
                "pair_pattern" => pending.extend(field(n, "value")),
                "assignment_pattern" | "object_assignment_pattern" => {
                    pending.extend(field(n, "left"))
                }
                _ if group(n) => {
                    if n.named_child_count() + pending.len() > LIMIT {
                        self.incomplete = true;
                        return;
                    }
                    alternatives |= n.kind() == "or_pattern";
                    let ty = field(n, "type");
                    let guard = field(n, "condition");
                    let mut c = n.walk();
                    pending.extend(
                        n.named_children(&mut c)
                            .filter(|v| !v.is_extra() && Some(*v) != ty && Some(*v) != guard),
                    );
                }
                _ => {}
            }
        }
    }
}
