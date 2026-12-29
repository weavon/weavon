use super::super::display::{Artifact, Saved};
use super::margins::MarginFamily;
use super::*;
use crate::source::has_stories;

impl<'d> Layout<'d, '_> {
    /// Draws the end section with the notes from index `first` on.
    pub(super) fn endnotes(&mut self, first: usize) -> Result<()> {
        if self.notes.len() <= first {
            return Ok(());
        }
        let size = self.s.font_size;
        let lh = self.body_lh();
        self.gap(size * 1.2);
        self.flush_gap();
        self.ensure(3.0 * lh)?;
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        let y = self.y;
        line_to(self.fg(Mark::Artifact), RULE, 0.6, x, y, x + w * 0.3);
        self.y -= size * 0.6;
        let mut style = self.style(size);
        style.bold = true;
        let mut pieces = Vec::new();
        let heading = self.s.notes_title.as_deref().unwrap_or("Notes");
        self.words(&mut pieces, heading, &style)?;
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, x, w, size, lh, Align::Left, size * 0.4)
        })?;
        let gutter = 22.0;
        let mut index = first;
        while index < self.notes.len() {
            let blocks = self.notes[index];
            self.flush_gap();
            let (_, cur_w) = self.content_box();
            let pre_stacked = cur_w - gutter < MIN_LIST_BODY_WIDTH;
            self.ensure(if pre_stacked { 2.0 * lh } else { lh })?;
            let (x, w) = self.content_box();
            self.x_ref_left = x;
            self.w_ref = w;
            let stacked_marker = w - gutter < MIN_LIST_BODY_WIDTH;
            let (cx, cw) = if stacked_marker {
                (x, w)
            } else {
                (x + gutter, w - gutter)
            };
            if self.note_anchors.len() <= index {
                self.note_anchors.resize(index + 1, None);
            }
            let pos = (self.page_index(), x + self.col_dx, self.y);
            if let Some(slot) = self.note_anchors.get_mut(index) {
                *slot = Some(pos);
            }
            let note = self.tags.begin("Note");
            let style = self.style(size);
            let lbl_elem = self.tags.create("Lbl", note);
            let note_dir = self.effective_dir().unwrap_or(Direction::Ltr);
            if stacked_marker {
                self.marker = Some(Marker {
                    kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                    style: self.ts.intern(&style)?,
                    pos: MarkerPos::LeftAligned { x, max_w: w },
                    elem: lbl_elem,
                    dir: note_dir,
                });
                self.place_marker()?;
                self.y -= lh;
            } else {
                self.marker = Some(Marker {
                    kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                    style: self.ts.intern(&style)?,
                    pos: MarkerPos::RightAligned {
                        right: cx - 6.0,
                        min_x: x,
                    },
                    elem: lbl_elem,
                    dir: note_dir,
                });
            }
            self.blocks(blocks, cx, cw, 1)?;
            if self.marker.is_some() {
                self.place_marker()?;
                self.y -= lh;
            }
            self.tags.end();
            self.gap(size * 0.3);
            index += 1;
        }
        Ok(())
    }

    pub(super) fn defer(&mut self, diagnostic: Diagnostic) {
        self.pending_diagnostics.push((diagnostic, None));
    }

    /// Gives the deferred pass diagnostics and raw HTML warnings.
    /// Font missing-glyph and complex-script diagnostics are reported by the
    /// caller after watermark/Bates stamps have also shaped their text.
    pub(super) fn report(&mut self) {
        for (diagnostic, node) in std::mem::take(&mut self.pending_diagnostics) {
            match node {
                Some(node) => self.ctx.emit_node_diagnostic(diagnostic, node),
                None => self.ctx.emit_diagnostic(diagnostic),
            }
        }
        if let Some((original, replacement)) = self.math_alphabet_fallback {
            let install = if super::super::pack_coverage::covers("math", original) {
                "Run `weavon setup --fonts math`, or set"
            } else {
                "Set"
            };
            self.ctx.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_MATH_ALPHABET_FALLBACK",
                    message(
                        cold_tables::MATH_ALPHABET_FALLBACK,
                        &[&replacement.to_string(), &original.to_string()],
                    ),
                )
                .with_help(cat2(
                    install,
                    " `pdf-font` to a local font file that has the mathematical glyphs.",
                )),
            );
        }
        if !self.html_ignored.is_empty() {
            self.html_ignored.sort_cold();
            self.html_ignored.dedup();
            let shown: Vec<String> = self
                .html_ignored
                .iter()
                .take(MAX_SHOWN_TAGS)
                .map(|name| cat3("<", name, ">"))
                .collect();
            let more = if self.html_ignored.len() > MAX_SHOWN_TAGS {
                ", ..."
            } else {
                ""
            };
            self.ctx.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_RAW_HTML_IGNORED",
                    message(cold_tables::RAW_HTML_IGNORED, &[&shown.join(", "), more]),
                )
                .with_help(cold_tables::text(cold_tables::RAW_HTML_HELP)),
            );
        }
    }

    pub(super) fn finish(mut self) -> Result<Rendered> {
        let last = self.page_index();
        if let Some(p) = self.pages.get_mut(last) {
            self.tags.set_offset(&mut p.fg, 0.0);
        }
        self.check_size()?;
        let count = self.pages.len();
        let blanks: Vec<bool> = self.pages.iter().map(PageBuf::is_blank).collect();
        let counters = PageCounter::compute(&self.s.sheet.page, &self.page_names, count, &blanks);
        // The margin boxes resolve each `font-family` list once, before the
        // pages borrow the layout.
        let rules = &self.s.sheet.page;
        let mut families: Vec<FontFamily> = rules
            .named
            .iter()
            .flat_map(|(_, named)| {
                std::iter::once(&named.base)
                    .chain([&named.first, &named.left, &named.right, &named.blank])
                    .chain(named.nth.iter().map(|(_, rule)| rule))
            })
            .chain(rules.nth.iter().map(|(_, _, rule)| rule))
            .chain([
                &rules.default,
                &rules.first,
                &rules.left,
                &rules.right,
                &rules.blank,
            ])
            .flat_map(|rule| rule.boxes.iter().flatten())
            .filter_map(|mbox| mbox.family.clone())
            .collect();
        families.sort_cold();
        families.dedup();
        let mut family_faces: Vec<MarginFamily> = Vec::with_capacity(families.len());
        for family in families {
            let fonts = self.ts.fonts_mut();
            let css = fonts.resolve_family(&family.names);
            let mono = css.map_or(family.mono, |id| fonts.family_mono(id));
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                fonts.prepare_stack(Font::pick(bold, italic, mono).with_family(css))?;
            }
            family_faces.push((family, css, mono));
        }
        let mut layers = Vec::new();
        for (index, &blank) in blanks.iter().enumerate().take(count) {
            let group = self.page_names.group_with_blank(index, blank);
            let rule = self.s.sheet.page.resolve(index, group);
            layers.push(if has_stories(&rule.boxes) {
                self.story_layer(index, count)?
            } else {
                DisplayList::new(self.canvas)
            });
        }
        let mut pages = Vec::with_capacity(count);
        let mut total_bytes = 0usize;
        let bodies = std::mem::take(&mut self.pages);
        for (index, ((mut page, mut layer), blank)) in bodies
            .into_iter()
            .zip(layers)
            .zip(blanks.iter().copied())
            .enumerate()
        {
            self.ctx.check_deadline()?;
            page.bg.sort_cold_by_key(|(z, _, _)| *z);
            let mut content = DisplayList::new(self.canvas);
            for (_, dx, ops) in page.bg {
                if ops.is_empty() {
                    continue;
                }
                if content.is_empty() {
                    content.push(DrawOp::BeginArtifact(Artifact::Layout));
                }
                if dx != 0.0 {
                    content.push(DrawOp::Save(Saved::Shift(dx)));
                    content.append(ops);
                    content.push(DrawOp::Restore);
                } else {
                    content.append(ops);
                }
            }
            if !content.is_empty() {
                content.push(DrawOp::End);
            }
            layer.append(content);
            let group = self.page_names.group_with_blank(index, blank);
            let page_rule = self.s.sheet.page.resolve(index, group);
            let geom = self.page_geom_with_blank(index, blank);
            let mut content = self.page_box_layer(&page_rule, geom);
            content.append(layer);
            content.append(page.fg);
            content.append(self.decorations(index, count, &counters, &family_faces, blank));
            total_bytes = total_bytes.saturating_add(content.byte_len());
            if total_bytes > self.output_limit {
                return Err(pdf_err(cat_u(
                    "The PDF output exceeds ",
                    self.output_limit as u64,
                    " bytes.",
                )));
            }
            pages.push(content);
        }
        let page_sizes: Vec<(f64, f64)> = (0..count)
            .map(|i| {
                let g = self.page_geom(i);
                (g.width, g.height)
            })
            .collect();
        let mut annots = Vec::new();
        for (page, rect, link, elem) in self.link_areas {
            let Some(link_info) = self.links.get(link) else {
                continue;
            };
            let dest = |(page, x, y): (usize, f64, f64)| Action::Dest { page, x, y };
            let action = match &link_info.target {
                LinkTarget::Uri(uri) => Some(Action::Uri(uri.clone())),
                LinkTarget::Anchor(id) => self
                    .anchors
                    .binary_search_by(|(k, _)| k.as_str().cmp(id.as_str()))
                    .ok()
                    .and_then(|i| self.anchors.get(i))
                    .map(|a| dest(a.1)),
                LinkTarget::Note(index) => {
                    self.note_anchors.get(*index).copied().flatten().map(dest)
                }
            };
            let Some(action) = action else {
                // The target is not in the document, so the PDF has no
                // annotation. A `/Link` element needs one, so the element
                // becomes a `/Span`.
                if let Some(elem) = elem {
                    self.tags.retag(elem, "Span");
                }
                continue;
            };
            if let Some(elem) = elem {
                self.tags.add_annot(elem, annots.len());
            }
            annots.push(Annot {
                page,
                rect,
                action,
                contents: link_info.text.clone(),
                elem,
            });
        }
        let (width, height) = page_sizes
            .first()
            .copied()
            .unwrap_or((self.s.width, self.s.height));
        let mut named_dests: Vec<(String, usize, f64, f64)> = self
            .anchors
            .into_iter()
            .filter(|(id, _)| !id.is_empty() && !id.starts_with("__weavon_"))
            .map(|(id, (page, x, y))| (id, page, x, y))
            .collect();
        named_dests.sort_cold_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let tree = self.tags.finish(&mut pages);
        Ok(Rendered {
            width,
            height,
            page_sizes,
            pages,
            annots,
            outlines: self.outlines,
            named_dests,
            tree,
            fonts: self.ts.fonts,
        })
    }
}
