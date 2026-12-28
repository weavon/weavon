mod doku;
mod jira;
mod media;
mod page;
mod tables;

use std::cell::RefCell;
use std::sync::OnceLock;

use weavon_ast::slicing::CellExt as _;
use weavon_ast::{Attr, Block, Pandoc, Text};
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::{Context, LogMessage, WriterOptions};
use weavon_layout::{literal, tape_to_doc};
use weavon_templates::Val;

use crate::CrateResult as Result;
use crate::{Wiki, depth_error};

pub(crate) fn write(
    wiki: Wiki,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Text> {
    let mut writer = Writer {
        options,
        depth_limit: context.limits.max_nesting_depth,
        output_limit: crate::output_limit(context),
        cells_left: context.limits.max_table_cells,
        notes: Vec::new(),
        messages: Vec::new(),
        media_notes: false,
        media_in_link: false,
        media_in_term: false,
        jira_in_panel: false,
        media_html: false,
        media_checked: false,
        media_markers: String::new(),
        media_marker_bytes: 0,
        doku_in_list: false,
        doku_in_cell: false,
        doku_outer_cell: false,
        doku_quote_depth: 0,
        doku_list_depth: 0,
        doku_wraps: Vec::new(),
    };
    let mut fields = if options.template.is_some() {
        let limit = writer.depth_limit;
        let writer = RefCell::new(&mut writer);
        Some(meta_to_context(
            &doc.meta,
            &options.variables,
            limit,
            &mut |blocks| {
                let mut writer = writer.write_ref();
                match wiki {
                    Wiki::Jira => writer.jira(blocks, 0).map(literal),
                    Wiki::Media => {
                        let mut out = page::Page::recorder();
                        (writer.media(&mut out, blocks, 0)).map(|()| tape_to_doc(&out.into_tape()))
                    }
                    Wiki::Doku | Wiki::Creole => {
                        let mut out = String::new();
                        writer.doku(blocks, 0, &mut out).map(|()| literal(out))
                    }
                }
                .map_err(Into::into)
            },
            &mut |inlines| {
                let mut writer = writer.write_ref();
                match wiki {
                    Wiki::Jira => writer.jira_inlines(inlines, 0).map(literal),
                    Wiki::Media => {
                        let mut out = page::Page::recorder();
                        (writer.media_inlines(&mut out, inlines, 0))
                            .map(|()| tape_to_doc(&out.into_tape()))
                    }
                    Wiki::Doku | Wiki::Creole => {
                        let mut out = String::new();
                        (writer.doku_inlines(inlines, 0, &mut out)).map(|()| literal(out))
                    }
                }
                .map_err(Into::into)
            },
        )?)
    } else {
        None
    };
    let body = match wiki {
        Wiki::Jira => {
            let body = writer.jira(&doc.blocks, 0)?;
            writer.with_notes(body)
        }
        Wiki::Media => writer.media_page(&doc.blocks)?,
        Wiki::Doku | Wiki::Creole => {
            let mut body = String::new();
            writer.doku(&doc.blocks, 0, &mut body)?;
            body
        }
    };
    writer.output_size(body.len())?;
    for message in writer.messages.drain(..) {
        context.report(message);
    }
    if let (Some(template), Some(fields)) = (&options.template, fields.as_mut()) {
        fields.insert("body", Val::text(body.trim_end_matches('\n')));
        if options.table_of_contents {
            fields.insert("toc", Val::Bool(true));
        }
        return (context
            .render_template_owned(template, std::mem::take(fields), None)
            .map(Into::into))
        .map_err(Into::into);
    }
    Ok(body.into())
}

struct Writer<'a> {
    options: &'a WriterOptions,
    depth_limit: usize,
    output_limit: u64,
    cells_left: usize,
    notes: Vec<String>,
    messages: Vec<LogMessage>,
    media_notes: bool,
    media_in_link: bool,
    /// The text is a term of a definition list, or is in a note of a term.
    media_in_term: bool,
    jira_in_panel: bool,
    /// Lists are HTML lists here, because one of them needs HTML.
    media_html: bool,
    /// The text is in a list, and not in a note in that list. When the list is
    /// not an HTML list, no list in it needs HTML.
    media_checked: bool,
    /// The markers of the MediaWiki lists around the text.
    media_markers: String,
    media_marker_bytes: usize,
    doku_in_list: bool,
    doku_in_cell: bool,
    /// The text is in a cell of a table that is not in a list.
    doku_outer_cell: bool,
    doku_quote_depth: usize,
    doku_list_depth: usize,
    /// Nested list items that [`Writer::doku_list`] writes later, by address,
    /// and whether each one needs `<WRAP>` tags.
    doku_wraps: Vec<(*const Vec<Block>, bool)>,
}

fn output_error() -> crate::BoxError {
    crate::BoxError::from(crate::parse_err("Wiki output size limit exceeded"))
}

impl Writer<'_> {
    fn depth(&self, depth: usize) -> Result<()> {
        if depth > self.depth_limit {
            Err(crate::BoxError::from(depth_error()))
        } else {
            Ok(())
        }
    }

    fn output_size(&self, bytes: usize) -> Result<()> {
        if bytes as u64 > self.output_limit {
            return Err(output_error());
        }
        Ok(())
    }

    fn with_notes(&self, mut body: String) -> String {
        if self.notes.is_empty() {
            return body;
        }
        body.push('\n');
        for (index, note) in self.notes.iter().enumerate() {
            weavon_data::push_wrap_u64(&mut body, "\n\\[", (index + 1) as u64, "] ");
            weavon_data::push2(&mut body, note, "\n");
        }
        body
    }

    /// Returns the size of an image in pixels, such as `20x30`. `no_width`
    /// stands for the width when only the height has a value.
    fn image_size(&self, attr: &Attr, no_width: &str) -> String {
        let pixels = |key| {
            attr.get(key)
                .and_then(|value| image_pixels(value, self.options.dpi))
        };
        let width = pixels("width");
        match pixels("height") {
            Some(height) => {
                weavon_data::concat3(width.as_deref().unwrap_or(no_width), "x", &height)
            }
            None => width.unwrap_or_default(),
        }
    }
}

fn image_pixels(value: &str, dpi: i64) -> Option<String> {
    let end = value
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(end);
    let (integer, fraction) = number.split_once('.').unwrap_or((number, "0"));
    if integer.is_empty()
        || fraction.is_empty()
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let factor = weavon_ast::match_name! { unit.trim_start(),
        "" | "px" => {
            let integer = integer.trim_start_matches('0');
            return Some(if integer.is_empty() { "0" } else { integer }.into());
        },
        "in" | "inch" => 1.0,
        "cm" => 2.54,
        "mm" => 25.4,
        "pt" => 72.0,
        "pc" => 6.0,
        "em" => 96.0 / 16.5,
        _ => return None,
    };
    let pixels = weavon_data::parse_f64(number)? / factor * dpi as f64;
    pixels.is_finite().then(|| format!("{}", pixels.floor()))
}

/// Checks the language names that the Wiki writers support.
pub(crate) fn is_highlight_language(name: &str) -> bool {
    static NAMES: OnceLock<Vec<&str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let table = weavon_data::cold::get(weavon_data::cold::WIKI_HIGHLIGHT_LANGUAGES);
        let names: Vec<_> = table.lines().collect();
        debug_assert!(names.is_sorted());
        names
    });
    names.binary_search(&name).is_ok()
}
