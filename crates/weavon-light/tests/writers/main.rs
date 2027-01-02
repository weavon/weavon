//! Each module checks one point of a writer against the output of Pandoc.

use weavon_ast::{Block, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../../weavon-native/tests/shared/table.rs");

mod haddock_links;
mod muse_blank_before_blocks;
mod muse_blank_before_headers;
mod muse_code;
mod muse_code_tag_next_to_word;
mod muse_double_colon_verbatim;
mod muse_emphasis_after_underline;
mod muse_empty_block_verbatim;
mod muse_empty_span;
mod muse_header_in_list_item;
mod muse_join_adjacent_code;
mod muse_line_start_escape;
mod muse_math_tag_next_to_word;
mod muse_nested_list_in_item;
mod muse_plain_item_spacing;
mod muse_raw_muse_literal;
mod muse_small_caps;
mod muse_underline;
mod t2t_definition_in_list_item;
mod t2t_definition_opening_list;
mod t2t_escape_markup_pairs;
mod t2t_header_level;
mod t2t_header_title_escape;
mod t2t_nested_list_indent;
mod t2t_note_trim_space;
mod t2t_raw_html_block_nested;
mod t2t_raw_html_inline;
mod t2t_rule_after_plain;
mod t2t_rule_in_list_item;
mod t2t_spacing_after_code;
mod vimdoc_anchor_link_label;
mod vimdoc_code_trailing_newline;
mod vimdoc_header_blank_before;
mod vimdoc_header_level_zero;
mod vimdoc_header_tag;
mod vimdoc_item_after_code;
mod vimdoc_item_after_plain;
mod vimdoc_item_blocks_that_write_nothing;
mod vimdoc_item_empty_first_block;
mod vimdoc_link_label_url;
mod vimdoc_link_marked_up_url_label;
mod vimdoc_nested_list_opens_item;
mod vimdoc_note_ref_space;
mod vimdoc_smallcaps_span;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Writes `blocks` and ends the text with a newline.
fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}
