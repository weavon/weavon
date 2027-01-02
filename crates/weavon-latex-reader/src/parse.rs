//! The tree rules. Cold modules compile at `opt-level = "z"` in `dist` builds,
//! while hot tokenization, stream access, argument parsing, and inline parsing
//! live in `weavon-latex-reader-core` (`opt-level = "s"`).

// Keep literal results together so a command needs only its index in the name table.
macro_rules! command_text {
    ($key:expr, $($first:literal $(| $alias:literal)* => $value:literal,)+) => {{
        use weavon_ast::keyword::{Names, pack, size};
        const GROUPS: &[&[&str]] = &[$(&[$first, $($alias),*]),+];
        const NAMES: Names = pack::<{ size(GROUPS) }>(GROUPS).names();
        const TEXT: &str = concat!($($value),+);
        const OFFSETS: &[u16] = &{
            assert!(TEXT.len() <= u16::MAX as usize);
            let mut end = 0;
            [0, $({ end += $value.len() as u16; end }),+]
        };
        $crate::parse::command_value(NAMES.lookup($key), TEXT, OFFSETS)
    }};
}

fn command_value(index: u8, text: &'static str, offsets: &[u16]) -> Option<&'static str> {
    let i = usize::from(index);
    let start = usize::from(*offsets.get(i)?);
    let end = usize::from(*offsets.get(i + 1)?);
    text.get(start..end)
}

mod arguments;
mod attempts;
mod auto_id;
mod block_probe;
mod cell_urls;
mod conditionals;
mod definitions;
mod document_commands;
mod enumerate;
mod environments;
mod eval;
mod expansion;
mod fast_block;
mod fast_env;
mod fast_table;
mod inline_commands;
mod math;
mod meta_commands;
mod options;
mod preamble;
mod quantities;
mod raw_content;
mod references;
mod skipped_prose;
mod tables;
mod theorem;
pub(crate) mod translations;
mod xparse;

pub(crate) use weavon_latex_reader_core::parse::{
    Ahead, BASE_SPECULATIVE_ROUNDS, BYTES_PER_DEADLINE_CHECK, Body, BodyFacts, Branch, ColdHooks,
    CondMark, ConditionalMarks, Conditionals, DEADLINE_STEPS, Delimiter, Delimiters,
    EXPANDED_PER_INPUT_TOKEN, End, EnvironmentMacro, EnvironmentMarks, FOOTNOTE_MARK, FiProfile,
    Float, GroupMode, MAX_EXPANSION_DEPTH, MAX_FAST_SCAN_TOKENS, MAX_OPTION_TOKENS, Macro,
    MacroState, NBSP, NO_LIST, Nesting, NumberMark, Origin, Parameter, ParameterKind, Parser,
    Processor, R, RecordMark, Role, Rounds, SPECULATIVE_ROUNDS_PER_TOKEN, SectionUnit, Sectioning,
    Series, Signature, Stop, TheoremDefinition, TheoremStyle, TokenPattern, URL_ESCAPES, Until,
    add_blocks, after_document, can_be_latex_block_only, is_declaration, is_option_space,
    is_stream_noop, is_tex_conditional, known_words, name_in, name_in_cow, parameter_count,
    plain_cell_inlines, plain_scans, push_extracting_spaces_from, scan_plain_group_inlines,
    skip_option_gap, tokens_text_in, unescape_checked, without_comments,
};
#[cfg(test)]
pub(crate) use weavon_latex_reader_core::parse::{BASE_ROUNDS, PLAIN_SCANS, ROUNDS_PER_TOKEN};
#[cfg(test)]
pub(crate) use weavon_latex_reader_core::parse::{
    arguments::COPIED_LINE_BYTES, inline_content::RETURNED_BLOCKS,
};

pub(crate) use block_probe::text_holds_line_width;
pub(crate) use definitions::is_definition;
use definitions::{dimension, for_each_kv_option, is_def_word, iso_date};
use document_commands::{class_div, push_raw_latex, trim_number};
#[cfg(test)]
pub(crate) use environments::ENVIRONMENTS;
pub(crate) use environments::{EnvironmentKind, environment_class, is_inline_environment};
use expansion::{substitute, token_cost_checked};
use fast_env::RawEnd;
use inline_commands::{
    babel_language, code_inlines_into, dir_attr, is_latex_block_only, is_latex_unknown_command,
    is_meta_command, is_size_or_fill, is_unknown_to_pandoc, language_attr,
};
pub(crate) use inline_commands::{is_block_only, is_unknown_command, letter_symbol};
use raw_content::{code_attributes, is_raw_block_command, is_spacing_block, listing_extension};
use references::{
    Star, citation_mode, citation_star, key_group, multi_citation_mode, section_reference,
};
use tables::read_token_group;
use translations::caption_term;

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use weavon_ast::walk::{VisitorMut, Walkable, walk_blocks_mut, walk_inlines_mut, walk_mut};
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, MetaValue, QuoteType, Row,
    Table, TableBody, TableHead, Target, Text,
};
use weavon_core::{Context, Extension, Extensions, LogMessage, SourcePos};

use crate::FieldOptions;
use crate::inlines::Inlines;
use crate::tokens::{
    Kind, KindTag, SpanLimit, TextPool, TextSpan, Tok, listings_language, tokenize_for_include,
};

/// Mutable cold-module view over `weavon_latex_reader_core::parse::Parser`.
pub(crate) struct Cold<'p, 'a, 'c>(pub(crate) &'p mut Parser<'a, 'c>);

impl<'a, 'c> Deref for Cold<'_, 'a, 'c> {
    type Target = Parser<'a, 'c>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl<'a, 'c> DerefMut for Cold<'_, 'a, 'c> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}

/// Shared immutable cold-module view over `Parser` for `&self` hooks.
pub(crate) struct ColdRef<'p, 'a, 'c>(pub(crate) &'p Parser<'a, 'c>);

impl<'a, 'c> Deref for ColdRef<'_, 'a, 'c> {
    type Target = Parser<'a, 'c>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    #[inline(always)]
    pub(super) fn as_ref(&self) -> ColdRef<'_, 'a, 'c> {
        ColdRef(self.0)
    }

    #[inline(always)]
    pub(super) fn group<T>(&mut self, run: impl FnOnce(&mut Cold<'_, 'a, 'c>) -> R<T>) -> R<T> {
        self.0.group(|p| run(&mut Cold(p)))
    }

    #[inline(always)]
    pub(super) fn scope<T>(&mut self, run: impl FnOnce(&mut Cold<'_, 'a, 'c>) -> R<T>) -> R<T> {
        self.0.scope(|p| run(&mut Cold(p)))
    }

    #[inline(always)]
    pub(super) fn before_group<T>(
        &mut self,
        run: impl FnOnce(&mut Cold<'_, 'a, 'c>) -> R<T>,
    ) -> R<T> {
        self.0.before_group(|p| run(&mut Cold(p)))
    }

    #[inline(always)]
    pub(super) fn nested<T>(&mut self, run: impl FnOnce(&mut Cold<'_, 'a, 'c>) -> R<T>) -> R<T> {
        self.0.nested(|p| run(&mut Cold(p)))
    }

    #[inline(always)]
    pub(super) fn with_tokens<T>(
        &mut self,
        tokens: Vec<Tok>,
        run: impl FnOnce(&mut Cold<'_, 'a, 'c>) -> R<T>,
    ) -> R<T> {
        self.0.with_tokens(tokens, |p| run(&mut Cold(p)))
    }

    #[inline]
    pub(super) fn color_holds_block(&self) -> bool {
        self.as_ref().color_holds_block()
    }

    #[inline]
    pub(super) fn condition_value(&self, name: &str, macros: bool) -> Option<bool> {
        self.as_ref().condition_value(name, macros)
    }

    #[inline]
    pub(super) fn expands(&self, tok: &Tok) -> bool {
        self.as_ref().expands(tok)
    }

    #[inline]
    pub(super) fn expands_raw_token(&self, tok: &Tok) -> bool {
        self.as_ref().expands_raw_token(tok)
    }

    #[inline]
    pub(super) fn is_active_definition(&self, name: &str) -> bool {
        self.as_ref().is_active_definition(name)
    }

    pub(crate) fn document(&mut self) -> R<Vec<Block>> {
        self.math_mode = Some(false);
        let mut blocks = self.blocks(End::Input)?;
        if !self.footnote_text.is_empty() {
            fn resolve_footnotes(
                inlines: &mut [Inline],
                footnote_text: &mut [Option<Vec<Block>>],
                depth: usize,
            ) {
                for inline in inlines {
                    if let Inline::RawInline(b) = inline
                        && b.0 == FOOTNOTE_MARK
                    {
                        let content = (depth < 64)
                            .then(|| b.1.parse::<usize>().ok())
                            .flatten()
                            .and_then(|index| footnote_text.get_mut(index))
                            .and_then(Option::take);
                        *inline = content.map_or_else(
                            || Inline::Str(Text::default()),
                            |mut content| {
                                resolve_blocks(&mut content, footnote_text, depth + 1);
                                Inline::Note(content)
                            },
                        );
                    }
                }
            }
            fn resolve_blocks(
                blocks: &mut Vec<Block>,
                footnote_text: &mut [Option<Vec<Block>>],
                depth: usize,
            ) {
                walk_inlines_mut(blocks, |inline| {
                    if let Inline::RawInline(b) = inline
                        && b.0 == FOOTNOTE_MARK
                    {
                        let mut single = [std::mem::replace(inline, Inline::Str(Text::default()))];
                        resolve_footnotes(&mut single, footnote_text, depth);
                        *inline = std::mem::replace(&mut single[0], Inline::Str(Text::default()));
                    }
                });
            }
            let p = &mut *self.0;
            resolve_blocks(&mut blocks, &mut p.footnote_text, 0);
            for value in p.meta.0.values_mut() {
                walk_inlines_mut(value, |inline| {
                    if let Inline::RawInline(b) = inline
                        && b.0 == FOOTNOTE_MARK
                    {
                        let mut single = [std::mem::replace(inline, Inline::Str(Text::default()))];
                        resolve_footnotes(&mut single, &mut p.footnote_text, 0);
                        *inline = std::mem::replace(&mut single[0], Inline::Str(Text::default()));
                    }
                });
            }
        }
        if self.has_section_refs && !self.section_numbers.is_empty() {
            let numbers: HashMap<Text, Text> = self.section_numbers.iter().cloned().collect();
            walk_inlines_mut(&mut blocks, |inline| {
                if let Inline::Link(b) = inline
                    && let Some(number) = section_reference(&b.0, &numbers)
                {
                    b.1 = vec![Inline::Str(number)];
                }
            });
        }
        Ok(blocks)
    }
}

pub(crate) static COLD_HOOKS: ColdHooks = ColdHooks {
    expand_slow: |p| Cold(p).expand_slow(),
    expand_tokens: |p, tokens| Cold(p).expand_tokens(tokens),
    check_argument_slow: |p, name, skip| ColdRef(p).check_argument_slow(name, skip),
    command: |p, name, source, depth, out, until| Cold(p).command(name, source, depth, out, until),
    accent: |p, accent, out| Cold(p).accent(accent, out),
    auto_identifier_large: auto_id::auto_identifier_large,
    definition: |p, name, origin| Cold(p).definition(name, origin),
    is_active_definition: |p, name| ColdRef(p).is_active_definition(name),
    field_definition_name: |p| ColdRef(p).field_definition_name(),
    consume_field_definition: |p, name| Cold(p).consume_field_definition(name),
    group_mode: |p| ColdRef(p).group_mode(),
    inline_cmd_holds_block: |p, name| ColdRef(p).inline_cmd_holds_block(name),
    color_holds_block: |p| ColdRef(p).color_holds_block(),
    raw_inline_suffix: |p| Cold(p).raw_inline_suffix(),
    expands_raw_token: |p, tok| ColdRef(p).expands_raw_token(tok),
    dollar_math: |p, out| Cold(p).dollar_math(out),
    math_until: |p, close, math, start| Cold(p).math_until(close, math, start),
    stray_end: |p, end| Cold(p).stray_end(end),
    match_environments: |p| ColdRef(p).match_environments(),
    evaluated_condition: |p, name| ColdRef(p).evaluated_condition(name),
    after_conditional_word: |p, index| ColdRef(p).after_conditional_word(index),
    read_changed_words: |p| ColdRef(p).read_changed_words(),
    read_conditional: |p| Cold(p).read_conditional(),
    is_inline_environment,
    is_latex_block_only,
    block_command: |p, name, blocks| Cold(p).block_command(name, blocks),
    raw_block_command: |p, blocks| Cold(p).unknown_block_command(blocks),
    begin_environment: |p, env, blocks| Cold(p).begin_environment_entry(env, blocks),
    substantive_skipped_latex: skipped_prose::substantive_skipped_latex,
    emit_substantive_skipped_latex: skipped_prose::emit_substantive_skipped_latex,
};

#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn new_parser<'a, 'c>(
    input: &'a str,
    extensions: Extensions,
    context: &'c mut Context,
) -> R<Parser<'a, 'c>> {
    Parser::new(input, extensions, context, &COLD_HOOKS)
}
