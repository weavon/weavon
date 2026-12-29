use crate::CrateResult as Result;
use weavon_archive::media::{base64_decode_lenient, media_key};
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Inline, MetaValue, Target};
use weavon_core::{LogMessage, MediaItem};

use super::blocks::Skip;
use super::metadata::name_parts;
use super::{
    Dialect, Element, Node, Read, attr, class, id, limit_error, name, push_inline, str, text, words,
};

impl<'a> Read<'a, '_> {
    pub(super) fn fb2_block(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let tag = name(el);
        let block = weavon_ast::match_name! { tag,
            "FictionBook" | "body" | "poem" | "annotation" => {
                if tag != "body" || attr(el, "name") != "notes" {
                    out.extend(self.blocks(&el.children, level, depth)?);
                }
                return Ok(());
            },
            "description" => {
                if let Some(info) = el.child_local("title-info") {
                    let trace = self.trace.take();
                    self.fb2_meta(info, depth)?;
                    self.trace = trace;
                }
                return Ok(());
            },
            "title" => Block::header(
                level,
                id(el),
                self.join_inlines(&el.children, Some("p"), depth)?,
            ),
            "subtitle" => Block::header(
                level,
                class("unnumbered"),
                self.inlines(&el.children, depth)?,
            ),
            "p" | "text-author" | "date" => Block::Para(self.inlines(&el.children, depth)?),
            "cite" => {
                let skip = if self.context.compat_mode().is_compat() {
                    Skip::Fb2Cite
                } else {
                    Skip::None
                };
                Block::BlockQuote(self.blocks_skipping(&el.children, level, depth, skip)?)
            },
            "epigraph" => Block::div(class("epigraph"), self.blocks(&el.children, level, depth)?),
            "stanza" => {
                out.extend(self.blocks_skipping(&el.children, level, depth, Skip::Fb2Verse)?);
                let mut lines = Vec::new();
                for v in el.children_local("v") {
                    lines.push(self.inlines(&v.children, depth)?);
                }
                Block::LineBlock(lines)
            },
            "empty-line" => Block::HorizontalRule,
            "image" => {
                self.mark(NodeKind::Image, el);
                Block::Para(vec![image(el, true)])
            },
            "table" => {
                if self.context.compat_mode().is_native() {
                    crate::table::read_fb2(self, el, level, depth)?
                } else {
                    return Ok(());
                }
            },
            "binary" => return Ok(()),
            _ => {
                self.context
                    .report(LogMessage::IgnoredElement(weavon_core::shared::text_from(
                        tag,
                    )));
                return Ok(());
            },
        };
        self.mark(NodeKind::of_block(&block), el);
        out.push(block);
        Ok(())
    }

    /// Pandoc passes over an element that is not in this list, and over a link
    /// that is a direct child of a link.
    pub(super) fn skips_fb2_inline(&mut self, el: &Element, in_link: bool) -> bool {
        let tag = name(el);
        let skips = self.dialect == Dialect::Fb2
            && self.context.compat_mode().is_compat()
            && (in_link && tag == "a"
                || !weavon_ast::is_name!(
                    tag,
                    "strong"
                        | "emphasis"
                        | "strikethrough"
                        | "sub"
                        | "sup"
                        | "code"
                        | "image"
                        | "a"
                        | "style"
                ));
        if skips {
            self.context.report(LogMessage::IgnoredElement(tag.into()));
        }
        skips
    }

    /// Reads the fields in the order of the document, and the authors last.
    fn fb2_meta(&mut self, info: &'a Element, depth: usize) -> Result<()> {
        let compat = self.context.compat_mode().is_compat();
        let mut authors = Vec::new();
        for child in info.elements() {
            let (key, value) = weavon_ast::match_name! { name(child),
                "author" => {
                    authors.push(MetaValue::MetaInlines(if compat {
                        author(child)
                    } else {
                        words(&name_parts(
                            child,
                            "first-name middle-name last-name nickname",
                        ))
                    }));
                    continue;
                },
                "book-title" => (
                    "title",
                    MetaValue::MetaInlines(self.inlines(&child.children, depth)?),
                ),
                "date" => (
                    "date",
                    MetaValue::MetaInlines(self.inlines(&child.children, depth)?),
                ),
                "annotation" => (
                    "abstract",
                    MetaValue::MetaBlocks(self.blocks(&child.children, 1, depth)?),
                ),
                "keywords" => (
                    "keywords",
                    MetaValue::MetaList(
                        child
                            .all_text()
                            .split(',')
                            .map(|word| {
                                MetaValue::MetaString(weavon_core::shared::text_from(word.trim()))
                            })
                            .collect(),
                    ),
                ),
                "coverpage" => {
                    let Some(image) = child.child_local("image") else {
                        continue;
                    };
                    (
                        "cover-image",
                        MetaValue::MetaString(weavon_core::shared::text_from(
                            attr(image, "href").trim_start_matches('#'),
                        )),
                    )
                },
                _ => continue,
            };
            self.meta.insert(key, value);
        }
        if !authors.is_empty() {
            self.meta.insert("author", MetaValue::MetaList(authors));
        }
        Ok(())
    }

    pub(super) fn media(&mut self, nodes: &[Node]) -> Result<()> {
        let mut staged = Vec::new();
        let limit = usize::try_from(self.context.limits.max_resource_size).unwrap_or(usize::MAX);
        let mut remaining = limit;
        for root in nodes {
            let Node::Element(root) = root else { continue };
            for binary in root.children_local("binary") {
                let (Some(id), Some(mime)) =
                    (binary.attr_local("id"), binary.attr_local("content-type"))
                else {
                    continue;
                };
                let bytes = base64_decode_lenient(&binary.text(), remaining)
                    .ok_or_else(|| limit_error("FB2 decoded media size", limit))?;
                remaining -= bytes.len();
                staged.push((
                    media_key(id, Some(mime), &bytes),
                    MediaItem {
                        mime_type: weavon_core::shared::text_from(mime),
                        contents: bytes,
                    },
                ));
            }
        }
        for (key, item) in staged {
            self.context.media.insert(key, item);
        }
        Ok(())
    }
}

/// Pandoc joins the text of each part in the order of the file, and keeps the
/// line breaks and the spaces at both ends.
fn author(el: &Element) -> Vec<Inline> {
    let mut result = Vec::new();
    for (index, part) in el
        .elements()
        .filter(|part| {
            weavon_ast::is_name!(
                name(part),
                "first-name" | "middle-name" | "last-name" | "nickname" | "email" | "home-page"
            )
        })
        .enumerate()
    {
        if index > 0 {
            push_inline(&mut result, Inline::Space);
        }
        text(&mut result, &part.text());
    }
    result
}

pub(super) fn image(el: &Element, block: bool) -> Inline {
    let href = attr(el, "href");
    let alt = el.attr_local("alt").map(str);
    let (attributes, title) = if block {
        (id(el), attr(el, "title"))
    } else {
        (Attr::default(), "")
    };
    Inline::image(
        attributes,
        alt.into_iter().collect(),
        Target::new(href.strip_prefix('#').unwrap_or(href), title),
    )
}
