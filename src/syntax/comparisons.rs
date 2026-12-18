//! Record pairs of calls whose results are explicitly compared. This is
//! counterevidence for reuse, never proof that the observations differ.
use super::{Ctx, MAX_CALLS_PER_FN, MAX_NAME_CHARS, MAX_SITES_PER_FN, Node, Walker};

fn operands<'t>(node: Node<'t>, source: &str) -> Option<(Node<'t>, Node<'t>)> {
    if !matches!(node.kind(), "binary_expression" | "comparison_operator")
        || node.named_child_count() != 2
    {
        return None;
    }
    let left = node.named_child(0)?;
    let right = node.named_child(1)?;
    let op = source.get(left.end_byte()..right.start_byte())?.trim();
    matches!(op, "==" | "!=" | "===" | "!==").then_some((left, right))
}

impl<'s> Walker<'s> {
    fn compared_results(&mut self, index: usize, left: usize, right: usize) {
        if left == right {
            return;
        }
        let pairs = &mut self.functions[index].compared_calls;
        if pairs.len() >= MAX_SITES_PER_FN {
            self.incomplete = true;
            return;
        }
        pairs.push((left.min(right), left.max(right)));
    }

    fn previous(&self, index: usize, operand: Node<'_>) -> Option<usize> {
        if operand.kind() != "identifier" || operand.byte_range().len() > MAX_NAME_CHARS {
            return None;
        }
        self.call_bindings
            .get(&(index, self.text(operand)))
            .copied()
    }
    pub(super) fn comparison(&mut self, node: Node<'_>, ctx: &Ctx) {
        let Some(index) = ctx.func else { return };
        if ctx.exits
            && let Some((left, right)) = operands(node, self.src)
            && let (Some(a), Some(b)) = (self.previous(index, left), self.previous(index, right))
        {
            self.compared_results(index, a, b);
        }
    }

    pub(super) fn result_use(&mut self, mut node: Node<'_>, ctx: &Ctx) {
        let Some(index) = ctx.func else { return };
        let ordinal = self.functions[index].calls.len();
        if !ctx.exits || ordinal >= MAX_CALLS_PER_FN {
            return;
        }
        for _ in 0..4 {
            let Some(parent) = node.parent() else { return };
            match parent.kind() {
                "try_expression" | "parenthesized_expression" | "await_expression" | "await"
                    if parent.named_child_count() == 1 =>
                {
                    node = parent;
                    continue;
                }
                "let_declaration"
                | "assignment"
                | "variable_declarator"
                | "assignment_expression" => {
                    let (target, value) = match parent.kind() {
                        "let_declaration" => ("pattern", "value"),
                        "variable_declarator" => ("name", "value"),
                        _ => ("left", "right"),
                    };
                    if parent.child_by_field_name(value) == Some(node)
                        && let Some(id) = parent.child_by_field_name(target)
                        && id.kind() == "identifier"
                        && id.byte_range().len() <= MAX_NAME_CHARS
                    {
                        self.call_bindings.insert((index, self.text(id)), ordinal);
                    }
                }
                _ => {
                    if let Some((left, right)) = operands(parent, self.src) {
                        let other = if left == node {
                            right
                        } else if right == node {
                            left
                        } else {
                            return;
                        };
                        if let Some(prev) = self.previous(index, other) {
                            self.compared_results(index, prev, ordinal);
                        } else if node == left {
                            self.pending_comparison = Some((index, right.id(), ordinal));
                        } else if let Some((owner, id, prior)) = self.pending_comparison.take()
                            && owner == index
                            && id == node.id()
                        {
                            self.compared_results(index, prior, ordinal);
                        }
                    }
                }
            }
            break;
        }
    }
}
