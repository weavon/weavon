use super::*;

/// Static function-pointer hooks into cold modules compiled at `opt-level = "z"`.
#[allow(
    clippy::type_complexity,
    reason = "each field is the signature of one cold-module entry point; an alias only renames it"
)]
pub struct ColdHooks {
    pub yaml_block: fn(&mut Parser, &[Ln]) -> Result<Option<usize>>,
    pub html_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub html_block_at: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub paragraph_before_tag:
        fn(&mut Parser, &[Ln], &str, usize, &mut Vec<Block>) -> Result<Option<usize>>,
    pub fenced_div: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub line_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Option<usize>,
    pub definition_list: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub literate_code: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Option<usize>,
    pub raw_tex_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub open_tex_end: fn(&mut Parser, &[Ln], Range<usize>) -> Option<usize>,
    pub open_raw_end: fn(&mut Parser, &[Ln], Range<usize>, usize, &mut FenceMemo) -> Option<usize>,
    /// The first block tag at or after the byte offset of the last argument.
    pub inline_block_tag: fn(&Parser, &str, usize) -> Option<usize>,
    pub try_cold_table: fn(
        crate::tables::ColdTableForm,
        &[Ln],
        &crate::tables::TableOptions,
        &mut Parser,
    ) -> Option<(crate::tables::Parts, usize)>,
    pub define_macros: fn(&mut Parser, &str),
    pub expand_math: fn(&mut Parser, &str) -> Text,
    pub expand_raw_inline: fn(&mut Parser, &str) -> Text,
    pub expand_raw_block: fn(&mut Parser, &str) -> Text,
    pub html_attr: fn(&str) -> Attr,
    pub html_tag_len: fn(&str) -> Option<usize>,
    pub is_block_tag: fn(&str) -> bool,
    pub is_mid_line_block_tag: fn(&str) -> bool,
    pub ends_inline_text: fn(&Parser, &str) -> bool,
    pub checks_nesting: fn(&str, &str) -> bool,
    pub tex_text_env_end:
        fn(&mut Option<Box<dyn std::any::Any>>, &str, usize, &str) -> Option<usize>,
    pub anchor_block_refs: fn(&mut Pandoc),
    pub callout_header: fn(&str, bool) -> Option<weavon_ast::callout::Callout>,
    pub inline_embed: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_tag: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_critic: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_caret: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_tilde: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_mark: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_double_quoted: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_single_quote: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>),
    pub inline_dash: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_at_sign: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_suppress_cite: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_bare_uri: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_attrs_at: fn(&mut crate::inline::Inl<'_, '_>, usize) -> Option<(Attr, usize)>,
    pub inline_raw_tex: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_backslash_math: fn(&mut crate::inline::Inl<'_, '_>, usize, &mut Vec<Inline>) -> bool,
    pub inline_entity: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_emoji: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub parse_attributes: fn(&str, &dyn Fn(u8) -> bool) -> Option<(Attr, usize)>,
    pub strip_comments: fn(Vec<Inline>) -> Vec<Inline>,
    pub join_abbreviations:
        fn(Vec<Inline>, &Abbreviations, &crate::inline::AbbreviationEnds) -> Vec<Inline>,
    pub title_block: fn(&mut Parser, &[Ln]) -> usize,
    pub mmd_title_block: fn(&mut Parser, &[Ln]) -> usize,
    pub abbreviation: fn(&mut Parser, &[Ln]) -> Option<usize>,
    pub span_init: fn(&mut Parser, Rc<str>),
    pub span_blocks_done: fn(&mut Parser),
    pub span_before_block: fn(
        &Parser,
        &[Block],
        &Ln,
    )
        -> Option<(usize, weavon_core::spans::RecorderMark, Option<usize>)>,
    pub span_record_block:
        fn(&mut Parser, &[Ln], &[Block], usize, weavon_core::spans::RecorderMark, Option<usize>),
    pub span_expect_slice: fn(&mut Parser, &str),
    pub span_expect_para: fn(&mut Parser, &[Ln]),
    pub span_take_text: fn(&mut Parser, &str) -> Option<Box<dyn std::any::Any>>,
    pub span_add_inlines: fn(&mut Parser, Box<dyn std::any::Any>, InlineSink),
    pub take_span_recorder: fn(&mut Parser) -> Option<weavon_core::SpanRecorder>,
}
