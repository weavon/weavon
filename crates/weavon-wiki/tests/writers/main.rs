//! Each module checks one point of a writer against the output of Pandoc.

use weavon_ast::{Block, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../../weavon-native/tests/shared/table.rs");

mod jira_links;
mod jira_math;
mod mediawiki_blank_divs;
mod mediawiki_default_list_style;
mod mediawiki_divs;
mod mediawiki_headings;
mod mediawiki_html_definitions;
mod mediawiki_html_item_div;
mod mediawiki_html_item_line_block;
mod mediawiki_html_item_spacing;
mod mediawiki_html_list_items;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Writes `blocks` and ends the text with a newline.
fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_wiki::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}
