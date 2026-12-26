use crate::CrateResult as Result;
use weavon_archive::media::{base64_encode, decode_data_uri, mime_from_extension};
use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Block, Inline, ListAttributes, MathType, MetaValue, Pandoc, Table, Target, Text};
use weavon_core::{LogMessage, shared::stringify_meta};
use weavon_layout::{Sink, Tape};

use super::{Write, containers::number_marker, is_order_independent, limit_error, meta_items};

const INDENT: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";

impl Write<'_> {
    pub(super) fn fb2_image(&mut self, target: &Target, alt: &str, block: bool) -> Result<()> {
        self.fb2_images += 1;
        let key = weavon_data::prefix_u64("image", self.fb2_images as u64);
        let limit = self.remaining_media;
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
                    return self.fb2_missing_image(&key, target, alt, block);
                }
                weavon_core::LocalResource::InvalidScheme => {
                    self.context.report(LogMessage::http_error(
                        &target.url,
                        &target.url,
                        &weavon_core::invalid_scheme_message(&target.url),
                    ));
                    return self.fb2_missing_image(&key, target, alt, block);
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
                    return self.fb2_missing_image(&key, target, alt, block);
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
            return self.fb2_missing_image(&key, target, alt, block);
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
        self.binaries.push(if bytes.is_empty() {
            weavon_data::concat3("<binary", &binary_attrs, " />")
        } else {
            let bytes = base64_encode(&bytes);
            weavon_data::concat5("<binary", &binary_attrs, ">", &bytes, "</binary>")
        });
        self.fb2_image_tag(&key, target, alt, block);
        Ok(())
    }

    fn fb2_missing_image(
        &mut self,
        key: &str,
        target: &Target,
        alt: &str,
        block: bool,
    ) -> Result<()> {
        // Pandoc replaces a missing image only outside the notes.
        if self.in_note && self.compat {
            self.fb2_image_tag(key, target, alt, block);
            return Ok(());
        }
        if block {
            self.open("p", "");
        }
        if alt.is_empty() {
            // This event has no text, but the element around it is not empty.
            self.out.after_break("");
        } else {
            self.esc(alt);
        }
        if block {
            self.close("p");
        }
        Ok(())
    }

    fn fb2_image_tag(&mut self, key: &str, target: &Target, alt: &str, block: bool) {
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
            self.push_attr(&mut attrs, "alt", alt);
        }
        if !target.title.is_empty() {
            self.push_attr(&mut attrs, "title", &target.title);
        }
        self.empty("image", &attrs);
    }

    pub(super) fn fb2(&mut self, doc: &Pandoc, blocks: &[Block]) -> Result<Text> {
        let (limit, stop) = (self.output_limit(), self.context.layout_stop());
        self.out = Sink::with_stop(None, limit, stop);
        self.out.text(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\" xmlns:l=\"http://www.w3.org/1999/xlink\">",
        );
        let title = self.fb2_description(doc)?;
        let split = blocks
            .iter()
            .position(|b| matches!(b, Block::Div(b) if b.0.has_class("section")))
            .unwrap_or(blocks.len());
        let (intro, sections) = blocks.split_at(split);
        self.open("body", "");
        self.open("title", "");
        self.compact_tape("p", "", &title);
        self.close("title");
        if !intro.is_empty() {
            self.compact("section", "", &mut |writer| writer.blocks(intro, 0))?;
        }
        self.blocks(sections, 0)?;
        self.close("body");
        if !self.notes.is_empty() {
            self.open("body", " name=\"notes\"");
            for note in &std::mem::take(&mut self.notes) {
                self.out.append(note);
            }
            self.close("body");
        }
        for binary in self.binaries.drain(..).rev() {
            self.out.text(&binary);
        }
        self.close("FictionBook");
        self.out.cr();
        let text = std::mem::replace(&mut self.out, Sink::recorder()).finish();
        crate::check_deadline(self.context)?;
        self.finish(text.ok_or_else(|| limit_error("XML output size", limit))?)
    }

    fn fb2_description(&mut self, doc: &Pandoc) -> Result<Tape> {
        self.open("description", "");
        self.open("title-info", "");
        match doc.meta.get("genre").map(stringify_meta) {
            Some(genre) if genre.is_empty() => self.empty("genre", ""),
            Some(genre) => self.element("genre", "", &genre),
            None => self.element("genre", "", "unrecognised"),
        }
        if let Some(authors) = doc.meta.get("author") {
            for value in meta_items(authors) {
                let text = stringify_meta(value);
                let words: Vec<_> = text.split_whitespace().collect();
                if words.is_empty() {
                    self.empty("author", "");
                    continue;
                }
                self.open("author", "");
                match words.as_slice() {
                    [first, middle @ .., last] => {
                        self.element("first-name", "", first);
                        if !middle.is_empty() {
                            self.element("middle-name", "", &middle.join(" "));
                        }
                        self.element("last-name", "", last);
                    }
                    names => self.element("nickname", "", &names.concat()),
                }
                self.close("author");
            }
        }
        self.out.begin();
        match doc.meta.get("title") {
            Some(MetaValue::MetaInlines(title)) => self.inlines(title)?,
            Some(other) => self.esc(&stringify_meta(other)),
            None => {}
        }
        let title = self.out.end();
        if !title.is_empty() {
            self.open("book-title", "");
            self.out.append(&title);
            self.close("book-title");
        }
        if let Some(MetaValue::MetaBlocks(abstract_)) = doc.meta.get("abstract") {
            self.compact("annotation", "", &mut |writer| writer.blocks(abstract_, 0))?;
        }
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes no keywords. Native mode writes the items of a
        // list with a comma between them, the usual form in FB2 files.
        if self.opts.native_features
            && let Some(value) = doc.meta.get("keywords")
        {
            let keywords = match value {
                MetaValue::MetaList(items) => {
                    let mut out = String::new();
                    for item in items {
                        let text = stringify_meta(item);
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            if !out.is_empty() {
                                out.push_str(", ");
                            }
                            out.push_str(trimmed);
                        }
                    }
                    out
                }
                other => stringify_meta(other).to_string(),
            };
            if !keywords.is_empty() {
                self.element("keywords", "", &keywords);
            }
        }
        for &key in &["date", "lang"] {
            match doc.meta.get(key).map(stringify_meta) {
                Some(value) if value.is_empty() => self.empty(key, ""),
                Some(value) => self.element(key, "", &value),
                None => {}
            }
        }
        self.close("title-info");
        self.out
            .text("<document-info><program-used>pandoc</program-used></document-info>");
        self.close("description");
        Ok(title)
    }

    pub(super) fn fb2_title(&mut self, title: &[Inline]) -> Result<()> {
        let mut parts: Vec<&[Inline]> = title
            .split(|item| matches!(item, Inline::LineBreak))
            .collect();
        if parts.len() > 1 && parts.last().is_some_and(|part| part.is_empty()) {
            parts.pop();
        }
        self.open("title", "");
        for part in parts {
            if matches!(part, [Inline::Math(MathType::DisplayMath, _)]) {
                self.inlines(part)?;
            } else {
                self.compact_inlines("p", "", part)?;
            }
        }
        self.close("title");
        Ok(())
    }

    pub(super) fn fb2_poem(&mut self, lines: &[Vec<Inline>]) -> Result<()> {
        if lines.is_empty() {
            self.empty("poem", "");
            return Ok(());
        }
        let lines = match lines.split_last() {
            Some((last, lines)) if last.is_empty() => lines,
            _ => lines,
        };
        self.open("poem", "");
        for stanza in lines.split(|line| line.is_empty()) {
            if stanza.is_empty() {
                self.empty("stanza", "");
                continue;
            }
            self.open("stanza", "");
            for line in stanza {
                self.compact_inlines("v", "", line)?;
            }
            self.close("stanza");
        }
        self.close("poem");
        Ok(())
    }

    pub(super) fn fb2_table(&mut self, table: &Table, level: usize) -> Result<()> {
        self.compact("table", "", &mut |writer| writer.table_parts(table, level))?;
        self.open("p", "");
        self.compact("emphasis", "", &mut |writer| {
            writer.caption(&table.caption.long)
        })?;
        self.close("p");
        Ok(())
    }

    pub(super) fn fb2_definitions(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
    ) -> Result<()> {
        for (term, definitions) in items {
            // Pandoc numbers the notes of the term after the notes of the definition.
            let mut content = None;
            if !is_order_independent(term) {
                self.out.begin();
                self.fb2_definition(definitions)?;
                content = Some(self.out.end());
            }
            self.open("p", "");
            self.compact_inlines("strong", "", term)?;
            self.close("p");
            if let Some(content) = content {
                self.out.append(&content);
                self.out.recycle(content);
            } else {
                self.fb2_definition(definitions)?;
            }
        }
        Ok(())
    }

    fn fb2_definition(&mut self, definitions: &[Vec<Block>]) -> Result<()> {
        for blocks in definitions {
            self.fb2_indented(blocks, INDENT, INDENT, false)?;
        }
        Ok(())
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

    pub(super) fn fb2_code(&mut self, code: &str, prefix: &str) -> Result<()> {
        self.empty("empty-line", "");
        for line in code.split_terminator('\n') {
            self.charge_fb2_layout(prefix.len())?;
            self.out.text("<p><code>");
            self.esc(prefix);
            self.esc(line);
            self.out.text("</code></p>");
        }
        self.empty("empty-line", "");
        Ok(())
    }

    fn fb2_indented(
        &mut self,
        blocks: &[Block],
        first: &str,
        rest: &str,
        quote: bool,
    ) -> Result<()> {
        for (index, block) in blocks.iter().enumerate() {
            let prefix = if index == 0 { first } else { rest };
            match block {
                Block::Plain(lines) | Block::Para(lines) => {
                    self.charge_fb2_layout(prefix.len())?;
                    let bare = quote && matches!(block, Block::Plain(_));
                    if !bare {
                        self.open("p", "");
                    }
                    self.out.text(prefix);
                    self.inlines(lines)?;
                    if !bare {
                        self.close("p");
                    }
                }
                Block::CodeBlock(b) => self.fb2_code(&b.1, prefix)?,
                Block::BlockQuote(blocks) => self.compact("cite", "", &mut |writer| {
                    writer.fb2_indented(blocks, INDENT, INDENT, true)
                })?,
                _ => self.block(block, 0)?,
            }
            if !quote && matches!(block, Block::Para(_)) {
                self.empty("empty-line", "");
            }
        }
        Ok(())
    }

    pub(super) fn fb2_list(
        &mut self,
        attrs: Option<ListAttributes>,
        items: &[Vec<Block>],
    ) -> Result<()> {
        for (i, blocks) in items.iter().enumerate() {
            let outer = self.fb2_markers.len();
            let prefix = attrs.map_or_else(
                || "•".into(),
                |a| number_marker(a, a.start.saturating_add(i as i64)),
            );
            self.fb2_markers.push_str(&prefix);
            self.fb2_markers.push('\u{a0}');
            let first = self.fb2_markers.clone();
            let rest = "\u{a0}".repeat(first.chars().count());
            self.fb2_indented(blocks, &first, &rest, false)?;
            self.fb2_markers.truncate_at(outer);
        }
        Ok(())
    }
}
