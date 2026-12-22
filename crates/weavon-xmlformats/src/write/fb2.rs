use weavon_archive::media::{base64_encode, decode_data_uri, mime_from_extension};
use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Block, ListAttributes, MetaValue, Pandoc, Target};
use weavon_core::{LogMessage, Result, shared::stringify_meta};
use weavon_layout::{Doc, after_break, hcat, literal};

use super::{Write, compact_tag, empty_tag, limit_error, marker, meta_items, tagged};

/// The indent of a definition and of a quotation in a list item.
pub(super) const INDENT: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";

impl Write<'_> {
    pub(super) fn fb2_image(&mut self, target: &Target, alt: &str, block: bool) -> Result<Doc> {
        self.fb2_images += 1;
        let key = weavon_data::prefix_u64("image", self.fb2_images as u64);
        let limit = self.remaining_media;
        let fallback = |writer: &mut Self| {
            // Pandoc replaces a missing image only outside the notes.
            if writer.in_note && writer.compat {
                return Ok(writer.fb2_image_tag(&key, target, alt, block));
            }
            let text = if alt.is_empty() {
                after_break("")
            } else {
                writer.esc(alt)
            };
            Ok(if block { tagged("p", "", text) } else { text })
        };
        let mut missing_name = None;
        let resource = if let Some(item) = self.context.media.get(&target.url) {
            if item.contents.len() > limit {
                return Err(limit_error("FB2 embedded media size", limit));
            }
            Some((item.mime_type.to_string(), item.contents.clone()))
        } else if target.url.starts_with("data:") {
            decode_data_uri(&target.url, limit as u64)
        } else {
            let mode = self.context.compat_mode();
            let classified = weavon_core::local_resource(&target.url, mode);
            let name = match &classified {
                weavon_core::LocalResource::Path(name)
                | weavon_core::LocalResource::FileUri { path: name, .. } => name.as_str(),
                weavon_core::LocalResource::InvalidFileUri => {
                    self.context
                        .report(LogMessage::resource_not_found(&target.url, &target.url));
                    return fallback(self);
                }
                weavon_core::LocalResource::InvalidScheme => {
                    self.context.report(LogMessage::http_error(
                        &target.url,
                        &target.url,
                        &weavon_core::invalid_scheme_message(&target.url),
                    ));
                    return fallback(self);
                }
            };
            let paths = self.context.state.resource_path.clone();
            let candidates: Vec<String> = if name.starts_with('/')
                || std::path::Path::new(name).is_absolute()
                || paths.is_empty()
            {
                vec![name.to_owned()]
            } else {
                paths
                    .into_iter()
                    .map(|base| {
                        if base == "." || base.is_empty() {
                            name.to_owned()
                        } else {
                            weavon_data::concat3(base.trim_end_matches(['/', '\\']), "/", name)
                        }
                    })
                    .collect()
            };
            let bytes = candidates
                .into_iter()
                .filter_map(|path| self.context.read_file_limited(&path, limit).ok())
                .next();
            if let Some(bytes) = bytes {
                let mime_src = classified.mime_source(&target.url, mode);
                let detected = mime_from_extension(mime_src);
                if detected.is_none()
                    && mode.is_compat()
                    && matches!(classified, weavon_core::LocalResource::FileUri { .. })
                {
                    self.context
                        .report(LogMessage::CouldNotDetermineMimeType(target.url.clone()));
                    return fallback(self);
                }
                Some((
                    detected.unwrap_or("application/octet-stream").to_owned(),
                    bytes,
                ))
            } else {
                missing_name = Some(name.to_owned());
                None
            }
        };
        let Some((mime, bytes)) = resource else {
            let reported = missing_name.as_deref().unwrap_or(&target.url);
            self.context
                .report(LogMessage::resource_not_found(&target.url, reported));
            return fallback(self);
        };
        let encoded_size = bytes
            .len()
            .div_ceil(3)
            .checked_mul(4)
            .filter(|size| *size <= self.remaining_encoded_media)
            .ok_or_else(|| limit_error("FB2 encoded media size", self.remaining_encoded_media))?;
        self.remaining_media -= bytes.len();
        self.remaining_encoded_media -= encoded_size;
        let binary_attrs = self.attr("id", &key) + &self.attr("content-type", &mime);
        self.binaries.push(compact_tag(
            "binary",
            &binary_attrs,
            literal(base64_encode(&bytes)),
        ));
        Ok(self.fb2_image_tag(&key, target, alt, block))
    }

    fn fb2_image_tag(&self, key: &str, target: &Target, alt: &str, block: bool) -> Doc {
        let mut attrs = self.attr("l:href", &weavon_data::concat2("#", key))
            + &self.attr(
                "l:type",
                if block {
                    "imageType"
                } else {
                    "inlineImageType"
                },
            );
        if !alt.is_empty() || self.compat {
            attrs.push_str(&self.attr("alt", alt));
        }
        if !target.title.is_empty() {
            attrs.push_str(&self.attr("title", &target.title));
        }
        empty_tag("image", &attrs)
    }

    pub(super) fn fb2(&mut self, doc: &Pandoc, blocks: &[Block]) -> Result<String> {
        let mut info = Vec::new();
        let genre = doc
            .meta
            .get("genre")
            .map(stringify_meta)
            .unwrap_or_else(|| weavon_core::shared::text_from("unrecognised"));
        info.push(compact_tag("genre", "", self.esc(&genre)));
        if let Some(authors) = doc.meta.get("author") {
            for value in meta_items(authors) {
                let text = stringify_meta(value);
                let words: Vec<_> = text.split_whitespace().collect();
                let fields = match words.as_slice() {
                    [] => Doc::default(),
                    [one] => tagged("nickname", "", self.esc(one)),
                    [first, middle @ .., last] => {
                        let middle = if middle.is_empty() {
                            Doc::default()
                        } else {
                            tagged("middle-name", "", self.esc(&middle.join(" ")))
                        };
                        tagged("first-name", "", self.esc(first))
                            + middle
                            + tagged("last-name", "", self.esc(last))
                    }
                };
                info.push(compact_tag("author", "", fields));
            }
        }
        let title = match doc.meta.get("title") {
            Some(MetaValue::MetaInlines(title)) => self.inlines(title)?,
            Some(other) => self.esc(&stringify_meta(other)),
            None => Doc::default(),
        };
        if !title.is_empty() {
            info.push(tagged("book-title", "", title.clone()));
        }
        if let Some(MetaValue::MetaBlocks(abstract_)) = doc.meta.get("abstract") {
            info.push(compact_tag("annotation", "", self.blocks(abstract_, 0)?));
        }
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes no keywords. Native mode writes the items of a
        // list with a comma between them, the usual form in FB2 files.
        if self.opts.native_features
            && let Some(value) = doc.meta.get("keywords")
        {
            let keywords = match value {
                MetaValue::MetaList(items) => items
                    .iter()
                    .map(|item| stringify_meta(item).trim().to_owned())
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
                other => stringify_meta(other).to_string(),
            };
            if !keywords.is_empty() {
                info.push(compact_tag("keywords", "", self.esc(&keywords)));
            }
        }
        for key in ["date", "lang"] {
            if let Some(value) = doc.meta.get(key) {
                info.push(compact_tag(key, "", self.esc(&stringify_meta(value))));
            }
        }
        let description = tagged(
            "description",
            "",
            tagged("title-info", "", hcat(info))
                + literal("<document-info><program-used>pandoc</program-used></document-info>"),
        );
        let split = blocks
            .iter()
            .position(|b| matches!(b, Block::Div(b) if b.0.has_class("section")))
            .unwrap_or(blocks.len());
        let (intro, sections) = blocks.split_at(split);
        let intro = if intro.is_empty() {
            Doc::default()
        } else {
            compact_tag("section", "", self.blocks(intro, 0)?)
        };
        let body = tagged(
            "body",
            "",
            tagged("title", "", compact_tag("p", "", title)) + intro + self.blocks(sections, 0)?,
        );
        let notes = if self.notes.is_empty() {
            Doc::default()
        } else {
            tagged(
                "body",
                " name=\"notes\"",
                hcat(std::mem::take(&mut self.notes)),
            )
        };
        let binaries = hcat(self.binaries.drain(..).rev());
        let root = tagged(
            "FictionBook",
            " xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\" xmlns:l=\"http://www.w3.org/1999/xlink\"",
            description + body + notes + binaries,
        );
        let mut xml = (literal("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n") + root).render(None);
        xml.push('\n');
        Ok(xml)
    }

    fn charge_fb2_layout(&mut self, bytes: usize) -> Result<()> {
        self.fb2_layout_left = self.fb2_layout_left.checked_sub(bytes).ok_or_else(|| {
            limit_error(
                "FB2 list and definition prefix size",
                usize::try_from(self.context.limits.max_input_size).unwrap_or(usize::MAX),
            )
        })?;
        Ok(())
    }

    pub(super) fn fb2_code(&mut self, code: &str, prefix: &str) -> Result<Doc> {
        let mut lines = vec![empty_tag("empty-line", "")];
        for line in code.split_terminator('\n') {
            self.charge_fb2_layout(prefix.len())?;
            let line = self.esc(&weavon_data::concat2(prefix, line));
            lines.push(tagged("p", "", tagged("code", "", line)));
        }
        lines.push(empty_tag("empty-line", ""));
        Ok(hcat(lines))
    }

    /// Writes the blocks of a list item, a definition or a quotation in one of
    /// these. `first` starts the first block and `rest` each other block.
    pub(super) fn fb2_indented(
        &mut self,
        blocks: &[Block],
        first: &str,
        rest: &str,
        quote: bool,
    ) -> Result<Doc> {
        let mut result = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let prefix = if index == 0 { first } else { rest };
            result.push(match block {
                Block::Plain(lines) | Block::Para(lines) => {
                    self.charge_fb2_layout(prefix.len())?;
                    let text = literal(prefix) + self.inlines(lines)?;
                    if quote && matches!(block, Block::Plain(_)) {
                        text
                    } else {
                        tagged("p", "", text)
                    }
                }
                Block::CodeBlock(b) => self.fb2_code(&b.1, prefix)?,
                Block::BlockQuote(blocks) => {
                    let content = self.fb2_indented(blocks, INDENT, INDENT, true)?;
                    compact_tag("cite", "", content)
                }
                _ => self.block(block, 0)?,
            });
            if !quote && matches!(block, Block::Para(_)) {
                result.push(empty_tag("empty-line", ""));
            }
        }
        Ok(hcat(result))
    }

    pub(super) fn fb2_list(
        &mut self,
        attrs: Option<ListAttributes>,
        items: &[Vec<Block>],
    ) -> Result<Doc> {
        let mut result = Vec::with_capacity(items.len());
        for (i, blocks) in items.iter().enumerate() {
            let outer = self.fb2_markers.len();
            let prefix = attrs.map_or_else(
                || "•".into(),
                |a| marker(a.start.saturating_add(i as i64), a),
            );
            self.fb2_markers.push_str(&prefix);
            self.fb2_markers.push('\u{a0}');
            let first = self.fb2_markers.clone();
            let rest = "\u{a0}".repeat(first.chars().count());
            result.push(self.fb2_indented(blocks, &first, &rest, false)?);
            self.fb2_markers.truncate_at(outer);
        }
        Ok(hcat(result))
    }
}
