use super::*;

/// Appends `src` to `dst` without exceeding `max_bytes` UTF-8 bytes.
pub(super) fn push_bounded(dst: &mut String, src: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(dst.len());
    if remaining == 0 || src.is_empty() {
        return;
    }
    if src.len() <= remaining {
        dst.push_str(src);
        return;
    }
    let mut cut = remaining;
    while cut > 0 && !src.is_char_boundary(cut) {
        cut -= 1;
    }
    dst.push_str(str_to(src, cut));
}

/// Returns the target of a link, or `None` for a link that the PDF must not
/// open, such as `javascript:`.
pub(super) fn link_target(url: &str) -> Option<LinkTarget> {
    let url = url.trim();
    if let Some(id) = url.strip_prefix('#') {
        return (!id.is_empty()).then(|| LinkTarget::Anchor(id.to_owned()));
    }
    let scheme: String = url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|prefix| scheme.starts_with(prefix))
        .then(|| LinkTarget::Uri(url.to_owned()))
}

/// Returns `true` for a link destination that the PDF gives an action.
pub(crate) fn accepts_link(url: &str) -> bool {
    link_target(url).is_some()
}

impl<'d> Layout<'d, '_> {
    /// The printed page number of 0-based `page_index`: the page counter of
    /// the final layout, plus the pages prepended before the body.
    pub(super) fn printed_page(&self, page_index: usize) -> u64 {
        let counters = self.current_counters();
        if page_index <= self.page {
            return self.s.prepend_pages as u64 + counters.get(page_index);
        }
        // A forward reference lands on a page this pass has not laid out yet,
        // so take its counter from the previous pass's names.
        let count = self.known_page_count.max(self.pages.len());
        let known = PageCounter::compute(&self.s.sheet.page, &self.known_page_names, count, &[]);
        self.s.prepend_pages as u64 + known.get(page_index)
    }

    /// The page counters of the pages that this pass has finished.
    pub(super) fn current_counters(&self) -> PageCounter {
        let count = self.known_page_count.max(self.pages.len());
        let blank: Vec<bool> = (0..count)
            .map(|index| index < self.page && self.pages.get(index).is_some_and(PageBuf::is_blank))
            .collect();
        PageCounter::compute(&self.s.sheet.page, &self.page_names, count, &blank)
    }

    /// Appends CSS `::before` / `::after` generated content for a link,
    /// resolving `target-counter(attr(href), page)` from the anchor page map,
    /// and returns the emitted text.
    pub(super) fn emit_link_pseudo(
        &mut self,
        pos: LinkPseudoPos,
        link_attr: &Attr,
        anchor_id: Option<&str>,
        base: &RunStyle,
        out: &mut Vec<Piece>,
        record_use: bool,
    ) -> Result<String> {
        if self.s.sheet.link_pseudo.is_empty() {
            return Ok(String::new());
        }
        let is_internal = anchor_id.is_some();
        let mut matched: Option<usize> = None;
        for (idx, rule) in self.s.sheet.link_pseudo.iter().enumerate() {
            if rule.matches(
                pos,
                link_attr,
                is_internal,
                &self.ancestor_classes,
                &self.ancestor_ids,
            ) {
                matched = Some(idx);
            }
        }
        let Some(rule) = matched
            .and_then(|idx| self.s.sheet.link_pseudo.get(idx))
            .cloned()
        else {
            return Ok(String::new());
        };
        // A `leader()` is not text. Its width comes from the line, so the layout
        // records it and `inline_pieces` turns the following page number into a
        // `Piece::TocPage`. The leader must open the content to take effect.
        if pos == LinkPseudoPos::After
            && matches!(rule.content.first(), Some(ContentItem::Leader(_)))
        {
            self.pending_leader = rule.leader;
        }
        let mut text = String::new();
        for item in &rule.content {
            if text.len() >= MAX_GENERATED_TEXT_BYTES {
                break;
            }
            match item {
                ContentItem::Leader(_) => {}
                ContentItem::Text(s) => push_bounded(&mut text, s, MAX_GENERATED_TEXT_BYTES),
                ContentItem::TargetCounterPage(style) => {
                    if let Some(id) = anchor_id {
                        if record_use {
                            self.used_target_anchors.insert(id.to_owned());
                        }
                        if let Some(&page) = self.anchor_pages.get(id) {
                            push_bounded(
                                &mut text,
                                &style.format(self.printed_page(page)),
                                MAX_GENERATED_TEXT_BYTES,
                            );
                        } else if self.dry_run {
                            text.push_str("00");
                        } else {
                            text.push('0');
                        }
                    }
                }
                ContentItem::CounterPage(style) => {
                    push_bounded(
                        &mut text,
                        &style.format(self.printed_page(self.page_index())),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::CounterPages(style) => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    push_bounded(
                        &mut text,
                        &style.format(total as u64),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::CounterGroupPages(style) => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    let len = self
                        .page_names
                        .group_len(self.page_index(), total)
                        .unwrap_or(total);
                    push_bounded(
                        &mut text,
                        &style.format(len as u64),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::StringRef(name, policy) => {
                    let resolved = self.resolve_string(name, *policy, self.page_index());
                    push_bounded(&mut text, &resolved, MAX_GENERATED_TEXT_BYTES);
                }
                ContentItem::CounterNamed(name, style) => {
                    let value = self
                        .current_counters()
                        .named_value(self.page_index(), name)
                        .unwrap_or(0);
                    push_bounded(
                        &mut text,
                        &style.format_signed(value),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::Attr(name) => {
                    if let Some(value) = attribute_value(link_attr, name) {
                        push_bounded(&mut text, value, MAX_GENERATED_TEXT_BYTES);
                    }
                }
            }
        }
        if text.is_empty() {
            return Ok(String::new());
        }
        let mut style = base.clone();
        if let Some(color) = rule.color {
            style.color = color;
        }
        if let Some(bold) = rule.bold {
            style.bold = bold;
        }
        if let Some(italic) = rule.italic {
            style.italic = italic;
        }
        if let Some(size) = rule.font_size {
            style.size = size.resolve(base.size);
        }
        self.words(out, &text, &style)?;
        Ok(text)
    }

    /// Returns the `/Link` structure element of a link, and makes it on
    /// first use. Artifact content has no structure element.
    pub(super) fn link_elem(&mut self, link: usize) -> Option<usize> {
        if self.tags.is_artifact() {
            return None;
        }
        if let Some(elem) = self.link_elems.get(link).copied().flatten() {
            return Some(elem);
        }
        let elem = self.tags.create("Link", self.tags.top());
        if link >= self.link_elems.len() {
            self.link_elems.resize(link + 1, None);
        }
        if let Some(slot) = self.link_elems.get_mut(link) {
            *slot = Some(elem);
        }
        Some(elem)
    }
}
