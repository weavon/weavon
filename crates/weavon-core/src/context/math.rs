use super::{BTreeMap, Context, Text};
/// Semantic equation data retained for a native conversion.
pub trait AccessibleMath {
    /// Preserves equations for accessible native output.
    fn set_accessible_math(&mut self, enabled: bool);
    /// Whether this conversion requests semantic equations.
    fn accessible_math(&self) -> bool;
    /// Keeps the Office structure beside the visual TeX representation.
    fn record_office_math(&mut self, tex: &Text, xml: &str);
    /// The original Word formula. An empty value marks ambiguous structure.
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
        if let Some(math) = &mut self.inner.office_math {
            let stored = math.entry(tex.clone()).or_insert_with(|| xml.into());
            if stored.as_str() != xml {
                stored.clear();
            }
        }
    }

    /// The original Word formula. An empty value marks ambiguous structure.
    fn office_math(&self, tex: &str) -> Option<&str> {
        self.inner.office_math.as_ref()?.get(tex).map(Text::as_str)
    }
}
