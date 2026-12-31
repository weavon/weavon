//! PDF/UA-1 from the state of the writer.
//!
//! [`crate::compliance`] parses a finished file and is the authority. For most
//! documents the writer can prove the same result from its typed state, without
//! a second pass over each content stream. [`proves_ua`] returns `true` only
//! for a file that passes each of those checks within their limits. For each
//! other file the caller runs the checks.

use super::*;
use crate::compliance::{MAX_CONTENT_TOKENS, MAX_STRUCT_NODES, is_language};
use weavon_typeset::font::Codes;
use weavon_typeset::tags::{Attributes, DOCUMENT, Elem, Kid};

const MAX_BYTES: usize = 24 << 20;
const XREF_ENTRY_BYTES: usize = 20;
const MAX_FIXED_END_BYTES: usize = 256;
const MAX_KEPT_COST: usize = 1 << 19;
const MAX_COST: usize = 1 << 20;
const MAX_RESOURCES: usize = 1 << 20;
const MAX_PAGES: usize = 10_000;

pub(super) fn proves_ua(
    file: &PdfFile,
    rendered: &Rendered,
    images: &[Image],
    info: &DocInfo,
    lang: &str,
    stamps: &PageStamps,
    kept: &[bool],
) -> bool {
    let tree = Tree {
        elems: &rendered.tree.elems,
        kept,
    };
    let pages = || rendered.pages.iter().chain(&stamps.overlays);
    is_within_check_limits(file, rendered, images)
        && info.title.as_deref().is_some_and(is_visible)
        && is_language(lang)
        && has_font_maps(&rendered.fonts)
        && images.iter().all(|image| image.form.is_none())
        && pages().all(|page| page.marking().is_complete() && page.byte_len() <= MAX_CONTENT_TOKENS)
        && stamps
            .overlays
            .iter()
            .all(|page| page.marking().images().is_empty())
        && images_are_in_figures(rendered, &tree)
        && (rendered.annots.iter())
            .all(|annot| annot.elem.is_some() && is_visible(link_text(annot)))
        && tree.is_regular()
}

fn is_within_check_limits(file: &PdfFile, rendered: &Rendered, images: &[Image]) -> bool {
    let size = file.buf.len();
    let objects = size - file.stream_bytes;
    let cost = file.max_tokens + 4 * file.offsets.len() + objects / 16;
    let exceeds_read_budget = cost > MAX_KEPT_COST && 10 * objects > 4 * size + (1 << 20);
    let resources = rendered.fonts.variants.len() + images.len();
    max_finished_size(file) <= MAX_BYTES
        && file.plain_bytes <= MAX_BYTES
        && cost <= MAX_COST
        && !exceeds_read_budget
        && rendered.pages.len() <= MAX_PAGES
        && resources.saturating_mul(rendered.pages.len()) <= MAX_RESOURCES
}

fn max_finished_size(file: &PdfFile) -> usize {
    file.buf.len() + XREF_ENTRY_BYTES * file.offsets.len() + MAX_FIXED_END_BYTES
}

fn is_visible(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

fn has_font_maps(fonts: &Fonts) -> bool {
    fonts.variants.iter().all(|variant| {
        let face = fonts.faces.get(variant.face);
        !matches!(variant.codes, Codes::Pictures(_))
            && face.is_some_and(|face| {
                face.outlined || face.used.iter().any(|(_, text)| !text.is_empty())
            })
    })
}

fn images_are_in_figures(rendered: &Rendered, tree: &Tree<'_>) -> bool {
    let pages = rendered.pages.iter().zip(&rendered.tree.parents);
    pages
        .flat_map(|(page, owners)| {
            page.marking()
                .images()
                .iter()
                .map(move |mcid| (mcid, owners))
        })
        .all(|(mcid, owners)| {
            let owner = mcid.and_then(|mcid| owners.get(mcid));
            owner.is_some_and(|&owner| tree.is_in_figure(owner))
        })
}

struct Tree<'a> {
    elems: &'a [Elem],
    kept: &'a [bool],
}

impl<'a> Tree<'a> {
    fn children(&self, elem: &'a Elem) -> impl DoubleEndedIterator<Item = &'a Elem> {
        elem.kids.iter().filter_map(|kid| match *kid {
            Kid::Elem(id) if self.kept.get(id) == Some(&true) => self.elems.get(id),
            _ => None,
        })
    }

    fn is_in_figure(&self, mut id: usize) -> bool {
        while id != DOCUMENT
            && let Some(elem) = self.elems.get(id)
        {
            if elem.tag == "Figure" {
                return true;
            }
            id = elem.parent;
        }
        false
    }

    fn is_regular(&self) -> bool {
        let mut nodes = 0usize;
        let mut heading = 0;
        let mut stack: Vec<&Elem> = self.elems.get(DOCUMENT).into_iter().collect();
        while let Some(elem) = stack.pop() {
            nodes += 2 + elem.kids.len();
            if let Some(level) = heading_level(elem.tag) {
                if level > heading + 1 {
                    return false;
                }
                heading = level;
            }
            let regular = weavon_ast::match_name! { elem.tag,
                "Figure" => elem.alt.as_deref().is_some_and(is_visible),
                "Table" => self.is_regular_table(elem),
                "TOC" => self
                    .children(elem)
                    .all(|kid| weavon_ast::is_name!(kid.tag, "TOC" | "TOCI" | "Caption")),
                _ => true,
            };
            if !regular || nodes > MAX_STRUCT_NODES {
                return false;
            }
            stack.put_all(self.children(elem).rev());
        }
        true
    }

    fn is_regular_table(&self, table: &'a Elem) -> bool {
        let mut columns = None;
        let mut is_regular_row = |row: &'a Elem| {
            let mut covered = 0;
            for cell in self.children(row) {
                if !weavon_ast::is_name!(cell.tag, "TH" | "TD") {
                    continue;
                }
                covered += match cell.attributes {
                    Some(Attributes::Cell { rows: 2.., .. }) => return false,
                    Some(Attributes::Cell { columns, .. }) => columns.max(1),
                    _ => 1,
                };
            }
            *columns.get_or_insert(covered) == covered
        };
        self.children(table).all(|part| {
            weavon_ast::match_name! { part.tag,
                "TR" => is_regular_row(part),
                "THead" | "TBody" | "TFoot" => self
                    .children(part)
                    .filter(|row| row.tag == "TR")
                    .all(&mut is_regular_row),
                _ => true,
            }
        })
    }
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag.as_bytes() {
        [b'H', level @ b'1'..=b'6'] => Some(level - b'0'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_finished_size_has_the_table_and_the_trailer() {
        for count in [1, 9, 10, 5_000] {
            let mut file = PdfFile::new(u64::MAX);
            for id in file.alloc_many(count) {
                file.object(id, "null").unwrap();
            }
            let max = max_finished_size(&file);
            let size = file.finish(1, 1, b"seed", 1).unwrap().len();
            assert!(
                (size..size + MAX_FIXED_END_BYTES).contains(&max),
                "{size} {max}"
            );
        }
    }
}
