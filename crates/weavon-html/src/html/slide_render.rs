use super::*;

#[derive(Clone, Copy)]
pub(super) struct GroupEnds {
    position: weavon_layout::Mark,
    count: usize,
}

/// Writes the items of a range of a list, at a depth.
type RenderPart<'f, 'h> =
    dyn FnMut(&mut Html<'h>, std::ops::Range<usize>, usize) -> Result<()> + 'f;

impl<'h> Html<'h> {
    pub(crate) fn revealjs(&self) -> bool {
        self.slides
            .is_some_and(|slides| slides.format == SlideFormat::RevealJs)
    }

    pub(super) fn push_incremental(&mut self, flag: bool) {
        self.incremental_flags
            .push(std::mem::replace(&mut self.incremental, flag));
    }

    pub(super) fn pop_incremental(&mut self) {
        if let Some(flag) = self.incremental_flags.pop() {
            self.incremental = flag;
        }
    }

    pub(super) fn revealjs_code_block(&mut self, attr: &Attr, code: &str, extra: &Attrs) {
        let mut attr = attr.clone();
        if let Some(language) = attr.classes.first_mut() {
            *language = weavon_ast::join_text!("language-", language).into();
        }
        if extra.is_empty() {
            self.out.text("<pre>");
        } else {
            // Attributes from an explicit wrapper can wrap.
            self.open("pre", extra);
        }
        self.out.text("<code");
        for (key, value) in self.attrs(&attr) {
            let value = escape_attribute(&value, false);
            self.out
                .text(&weavon_ast::join_text!(" ", key, "=\"", value, "\""));
        }
        self.out.text(">");
        self.out.open_flush();
        self.out.text(&escape_attribute(code, false));
        self.out.close();
        self.out.text("</code></pre>");
    }

    pub(super) fn list_item_class(&self) -> Attrs {
        if self.incremental && self.revealjs() {
            vec![("class".into(), "fragment".into())]
        } else {
            Attrs::new()
        }
    }

    #[inline(never)]
    pub(super) fn slide_section(
        &mut self,
        slides: Slides,
        section: &LooseSection<'_>,
        attrs: &Attrs,
        number: Option<&SectionNumber>,
        depth: usize,
    ) -> Result<()> {
        let title = section.level < slides.level;
        let split = if title {
            section
                .rest
                .iter()
                .position(|placed| self.section_level(placed.block).is_some())
                .unwrap_or(section.rest.len())
        } else {
            section.rest.len()
        };
        let (blocks, descendants) = section.rest.split_at(split);
        let name = if self.html5() { "section" } else { "div" };
        let untitled = slides::untitled(section.inlines);
        let wrap =
            title && self.revealjs() && self.slide_group_depth == 0 && !descendants.is_empty();
        if wrap {
            self.out.text("<section>\n");
        }
        self.open(name, attrs);
        self.out.newline();
        if !untitled {
            let level = if slides.format == SlideFormat::Slidy {
                1
            } else {
                section.level
            };
            self.header(
                level,
                section.heading,
                Attrs::new(),
                number,
                section.inlines,
                depth,
            )?;
        }
        self.flush_after_block(false, &[])?;
        if untitled {
            let children = self.record(|w| w.section_content(blocks, depth, "\n", &[]))?;
            if title || !children.is_empty() || self.has_section_blocks(&mut unplaced(blocks)) {
                self.out.newline();
            }
            self.emit(children);
        } else {
            let deferred = self.out.defer_cr();
            let result = self.section_content(blocks, depth, "\n", &[]);
            let wrote = self.out.end_deferred_cr(deferred);
            result?;
            if !wrote && (title || self.has_section_blocks(&mut unplaced(blocks))) {
                self.out.newline();
            }
        }
        self.flush_leaf_section_notes(section.rest, &[])?;
        self.out.newline();
        self.close(name);
        self.group_ends = self.group_ends_here(0);
        if title {
            self.slide_group_depth += 1;
            let result = self.stream_then_lines(|w| w.section_units(descendants, depth, "\n", &[]));
            self.slide_group_depth -= 1;
            result?;
            if wrap {
                self.out.text("</section>");
            } else {
                let count = self.last_group_ends();
                self.out.newline();
                self.group_ends = count.and_then(|count| self.group_ends_here(count + 1));
            }
        }
        self.toc_open.pop();
        Ok(())
    }

    fn group_ends_here(&self, count: usize) -> Option<GroupEnds> {
        (!self.out.is_recording()).then(|| GroupEnds {
            position: self.out.mark(),
            count,
        })
    }

    pub(super) fn last_group_ends(&self) -> Option<usize> {
        self.group_ends
            .filter(|ends| !self.out.wrote_since(ends.position))
            .map(|ends| ends.count)
    }

    pub(super) fn section_content(
        &mut self,
        blocks: Blocks<'_>,
        depth: usize,
        separator: &str,
        extra: &[(String, String)],
    ) -> Result<()> {
        let Some(slides) = self.slides else {
            return self.section_units(blocks, depth, separator, extra);
        };
        // A heading owns its following blocks. Its section handles any pauses
        // there, even when there is no section element around those blocks.
        let mut index = 0;
        let mut pauses = std::iter::from_fn(|| {
            while let Some(placed) = blocks.get(index) {
                let start = index;
                index += placed.unit_len();
                if slides::is_pause(placed.block) {
                    return Some(start);
                }
            }
            None
        });
        let Some(first) = pauses.next() else {
            return self.section_units(blocks, depth, separator, extra);
        };
        self.pause_groups(
            blocks.len(),
            (first, &mut pauses),
            depth,
            (separator, slides.format.fragment_class()),
            &mut |writer, group, depth| {
                writer.section_units(blocks.at(group), depth, separator, extra)
            },
        )
    }

    pub(super) fn block_content(
        &mut self,
        blocks: &[Block],
        depth: usize,
        separator: &str,
        extra: &[(String, String)],
    ) -> Result<()> {
        let mut pauses = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| slides::is_pause(block).then_some(index));
        let Some(slides) = self.slides else {
            return self.lines(blocks, depth, separator, extra);
        };
        let Some(first) = pauses.next() else {
            return self.lines(blocks, depth, separator, extra);
        };
        self.pause_groups(
            blocks.len(),
            (first, &mut pauses),
            depth,
            (separator, slides.format.fragment_class()),
            &mut |writer, group, depth| writer.lines(blocks.at(group), depth, separator, extra),
        )
    }

    fn pause_groups(
        &mut self,
        count: usize,
        (first, pauses): (usize, &mut dyn Iterator<Item = usize>),
        depth: usize,
        (separator, class): (&str, &str),
        render: &mut RenderPart<'_, 'h>,
    ) -> Result<()> {
        let mark = self.out.mark();
        render(self, 0..first, depth)?;
        let attrs = [("class".into(), class.into())];
        let mut start = first + 1;
        for end in pauses.chain(std::iter::once(count)) {
            if start < end {
                let inner = self.enter(depth)?;
                let body = self.record(|w| render(w, start..end, inner))?;
                if self.out.wrote_since(mark) {
                    self.out.text(separator);
                }
                if separator.is_empty() {
                    self.open("div", &attrs);
                    self.emit(body);
                    self.close("div");
                } else if body.is_empty() {
                    self.out.recycle(body);
                    self.open("div", &attrs);
                    self.out.newline();
                    self.close("div");
                } else {
                    self.block_element_of("div", &attrs, body);
                }
            }
            start = end + 1;
        }
        Ok(())
    }
}
