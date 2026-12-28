//! Symbol spellings observed in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output.

pub(crate) fn name(text: &str) -> Option<&'static str> {
    crate::symbols::typst_name(text)
}
