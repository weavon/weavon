use super::{BTreeMap, Context, Text};
use std::collections::btree_map::Entry;

/// Semantic equation data retained for a native conversion.
pub trait AccessibleMath {
    /// Preserves equations for accessible native output.
    fn set_accessible_math(&mut self, enabled: bool);
    /// Whether this conversion requests semantic equations.
    fn accessible_math(&self) -> bool;
    /// Keeps the Office structure beside the visual TeX representation.
    fn record_office_math(&mut self, tex: &Text, xml: &str);
    /// The original Word formula, or `None` when absent or ambiguous.
    fn office_math(&self, tex: &str) -> Option<&str>;
}

impl AccessibleMath for Context {
    /// Preserves equations for accessible native output.
    fn set_accessible_math(&mut self, enabled: bool) {
        self.inner.office_math = (enabled && self.compat_mode().is_native()).then(BTreeMap::new);
    }

    /// Whether this conversion requests semantic equations.
    fn accessible_math(&self) -> bool {
        self.inner.office_math.is_some()
    }

    /// Keeps the Office structure beside the visual TeX representation.
    fn record_office_math(&mut self, tex: &Text, xml: &str) {
        let Some(math) = &mut self.inner.office_math else {
            return;
        };
        if xml.trim().is_empty() {
            math.insert(tex.clone(), None);
            return;
        }
        match math.entry(tex.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(Some(xml.into()));
            }
            Entry::Occupied(mut slot) => {
                if slot.get().as_deref() != Some(xml) {
                    *slot.get_mut() = None;
                }
            }
        }
    }

    /// The original Word formula, or `None` when absent or ambiguous.
    fn office_math(&self, tex: &str) -> Option<&str> {
        self.inner.office_math.as_ref()?.get(tex)?.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CompatMode;

    #[test]
    fn ambiguous_or_empty_office_math_returns_none() {
        let mut ctx = Context::pure();
        ctx.set_compat_mode(CompatMode::Native);
        ctx.set_accessible_math(true);

        let x = Text::from("x");
        ctx.record_office_math(&x, "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>");
        assert_eq!(
            ctx.office_math("x"),
            Some("<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>")
        );

        ctx.record_office_math(
            &x,
            "<m:oMath><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>x</m:t></m:r></m:oMath>",
        );
        assert_eq!(ctx.office_math("x"), None);

        let y = Text::from("y");
        ctx.record_office_math(&y, "");
        assert_eq!(ctx.office_math("y"), None);
    }
}
