//! Capture a small, ordered list of call sites in test assertions. The walk
//! visits parents first, so a byte interval distinguishes nested expressions
//! from diagnostics, setup and later statements even on a single line.
use super::{Ctx, MAX_CALLS_PER_FN, MAX_SITES_PER_FN, Walker};
use std::ops::Range;

impl Walker<'_> {
    pub(super) fn assert_input(&mut self, ctx: &Ctx, expression: Range<usize>) {
        self.asserted = ctx
            .func
            .filter(|&i| ctx.exits && self.functions[i].is_test)
            .map(|i| (i, expression));
    }

    pub(super) fn check_call(&mut self, ctx: &Ctx, start: usize, name: &str) {
        let Some((i, range)) = &self.asserted else {
            return;
        };
        if ctx.func != Some(*i) || !ctx.exits || !range.contains(&start) {
            return;
        }
        // A fixture/parameter with the same name can shadow a production binding.
        if let Some(params) = &ctx.test_params
            && (params.len() > 1024
                || self.src[params.clone()]
                    .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'))
                    .any(|n| n == name))
        {
            return;
        }
        let index = self.functions[*i].calls.len();
        if index >= MAX_CALLS_PER_FN || self.test_inputs.len() >= MAX_SITES_PER_FN {
            self.incomplete = true;
            return;
        }
        self.test_inputs.push((*i, index));
    }
}
