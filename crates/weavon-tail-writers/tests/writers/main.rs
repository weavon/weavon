//! Each module checks one point of a writer against the output of Pandoc.

use weavon_ast::{Block, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../../weavon-native/tests/shared/table.rs");

mod ansi_code_block_document_end;
mod ansi_code_block_empty_lines;
mod ansi_display_math_inline;
mod ansi_empty_item_marker;
mod ansi_empty_note_number;
mod ansi_header_level_zero;
mod ansi_image_empty_alt;
mod ansi_item_empty_first_para;
mod ansi_item_first_block;
mod ansi_last_note_line_break;
mod ansi_line_blocks;
mod ansi_white_space_end;
mod texinfo_code_blocks;
mod texinfo_deep_header_after_para;
mod texinfo_empty_deep_header;
mod texinfo_examples;
mod texinfo_line_blocks;
mod texinfo_verbatim_end;
mod texinfo_verbatim_start;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn written(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    Ok(String::from_utf8(output.into_bytes())?)
}

/// Writes `blocks` and ends the text with a newline.
fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let mut text = written(format, blocks)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Writes `blocks` and drops the escape sequences of the terminal.
fn write_visible(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let text = written(format, blocks)?;
    let mut visible = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            visible.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if chars.next_if_eq(&']').is_some() {
            while let Some(c) = chars.next() {
                if c == '\u{1b}' {
                    chars.next();
                    break;
                }
            }
        }
    }
    Ok(visible)
}

/// Writes `blocks` without the top node of a Texinfo document.
fn write_body(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let text = write(format, blocks)?;
    let body = text.strip_prefix("@node Top\n@top Top\n\n");
    Ok(body.unwrap_or(&text).to_owned())
}
