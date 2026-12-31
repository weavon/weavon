//! The losses of the DOCX, PPTX and ODT readers.
//!
//! The scan resolves XML elements and attributes by their active namespace
//! URI and local name in a single pass, never by prefix string.

use weavon_core::{Context, ReaderOptions, Result};

use super::LossEvent;

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
pub(super) fn scan(
    bytes: &[u8],
    format: &str,
    reader_options: &ReaderOptions,
    context: &Context,
) -> Result<Vec<LossEvent>> {
    use weavon_core::FormatId;

    let Some((mut archive, names)) = super::inventory::open_zip_sorted(bytes, context) else {
        return Ok(Vec::new());
    };
    let mut part =
        |name: &str| -> Option<String> { super::inventory::read_utf8(&mut archive, name) };
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: super::xml_ns::Check<'_> = &check_fn;
    match FormatId::from_name(format) {
        Some(FormatId::Docx) => rules::docx(&mut part, reader_options, check),
        Some(FormatId::Pptx) => rules::pptx(&mut part, &names, check),
        Some(FormatId::Odt) => rules::odt(&mut part, check),
        _ => Ok(Vec::new()),
    }
}

#[cfg(not(feature = "format-office"))]
pub(super) fn scan(_: &[u8], _: &str, _: &ReaderOptions, _: &Context) -> Result<Vec<LossEvent>> {
    Ok(Vec::new())
}

/// The rules of each package format. They take the text of a part by name
/// and a check of the conversion deadline.
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(super) mod rules {
    use weavon_ast::SortCold as _;
    use weavon_core::{Extension, ReaderOptions, Result, TrackChanges};

    use crate::audit::xml_ns::{
        Check, NsKind, REL_COMMENTS, REL_MAIN, REL_STYLES, XmlEvent, rel_part, resolve_docx_rels,
        walk_xml,
    };
    use crate::audit::{LossCategory, LossEvent, LossOrigin, LossSeverity, Rule};

    #[cold]
    #[inline(never)]
    fn add(events: &mut Vec<LossEvent>, rule: &Rule, part: &str, count: usize, value: &str) {
        if count > 0 {
            let mut buf = String::new();
            crate::util::push_u64(&mut buf, count as u64);
            let event = rule.event(LossOrigin::Reader, &[&buf, value]);
            events.push(
                event
                    .with_subject(part.to_owned())
                    .with_count(u32::try_from(count).unwrap_or(u32::MAX)),
            );
        }
    }

    static TEXT_BOX: Rule = Rule::new(LossSeverity::Flattened, LossCategory::OfficeElement, 19);
    static SMART_ART: Rule = Rule::new(LossSeverity::Dropped, LossCategory::OfficeElement, 20);
    static CHART: Rule = Rule::new(LossSeverity::Dropped, LossCategory::OfficeElement, 21);
    static SHAPE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::OfficeElement, 22);
    static DOCX_CHANGE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::TrackedChange, 23);
    static DOCX_COMMENT: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Comment, 24);
    static DOCX_STYLE: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Style, 25);
    static SLIDE_COMMENT: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Comment, 26);
    static COMMENT: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Comment, 27);
    static CHANGE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::TrackedChange, 28);

    /// The number of start tags of each `(NsKind, local)` element in one part.
    #[derive(Default)]
    pub(crate) struct Counts<'a>(Vec<(NsKind, &'a str, usize)>);

    impl<'a> Counts<'a> {
        #[cold]
        #[inline(never)]
        fn add(&mut self, ns: NsKind, local: &'a str) {
            if let Some((_, _, n)) = self.0.iter_mut().find(|(k, l, _)| *k == ns && *l == local) {
                *n += 1;
            } else {
                self.0.push((ns, local, 1));
            }
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn get_ns(&self, ns: NsKind, local: &str) -> usize {
            self.0
                .iter()
                .find(|&&(k, l, _)| k == ns && l == local)
                .map_or(0, |&(_, _, n)| n)
        }

        /// Convenience lookup by conventional `prefix:local` key (used by tests).
        #[cfg(test)]
        pub(crate) fn get(&self, qname: &str) -> usize {
            let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
            self.get_ns(NsKind::from_undeclared_prefix(prefix), local)
        }
    }

    /// Returns the number of start tags of each `(namespace, local)` element in `xml`.
    #[cold]
    #[inline(never)]
    pub(crate) fn count_elements<'a>(xml: &'a str, check: Check<'_>) -> Result<Counts<'a>> {
        let mut counts = Counts::default();
        walk_xml(xml, check, &mut |event| {
            if let XmlEvent::Start(tag) = event {
                counts.add(tag.ns, tag.local);
            }
        })?;
        Ok(counts)
    }

    #[cold]
    #[inline(never)]
    fn drawings(counts: &Counts<'_>, part: &str, events: &mut Vec<LossEvent>) {
        let text_boxes =
            counts.get_ns(NsKind::Word, "txbxContent") + counts.get_ns(NsKind::OdfDraw, "text-box");
        add(events, &TEXT_BOX, part, text_boxes, part);
        add(
            events,
            &SMART_ART,
            part,
            counts.get_ns(NsKind::Diagram, "relIds"),
            part,
        );
        add(
            events,
            &CHART,
            part,
            counts.get_ns(NsKind::Chart, "chart"),
            part,
        );
        let shapes = counts
            .get_ns(NsKind::WordShape, "wsp")
            .saturating_sub(counts.get_ns(NsKind::WordShape, "txbx"))
            + counts.get_ns(NsKind::Vml, "rect")
            + counts.get_ns(NsKind::Vml, "oval")
            + counts.get_ns(NsKind::Vml, "line")
            + counts.get_ns(NsKind::OdfDraw, "custom-shape")
            + counts.get_ns(NsKind::Presentation, "cxnSp");
        add(events, &SHAPE, part, shapes, part);
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn docx(
        part: &mut dyn FnMut(&str) -> Option<String>,
        options: &ReaderOptions,
        check: Check<'_>,
    ) -> Result<Vec<LossEvent>> {
        let mut events = Vec::new();
        let rels_list = resolve_docx_rels(part, check)?;
        let document_part = rel_part(&rels_list, REL_MAIN, "word/document.xml");
        let Some(document) = part(document_part) else {
            return Ok(events);
        };
        let mut counts = Counts::default();
        let mut used_styles: Vec<&str> = Vec::new();
        walk_xml(&document, check, &mut |event| {
            let XmlEvent::Start(tag) = event else {
                return;
            };
            counts.add(tag.ns, tag.local);
            if tag.ns == NsKind::Word
                && matches!(tag.local, "pStyle" | "rStyle")
                && let Some(id) = tag.attr_or_unqualified(NsKind::Word, "val")
                && !used_styles.contains(&id)
            {
                used_styles.push(id);
            }
        })?;
        drawings(&counts, document_part, &mut events);
        let comments_part = rel_part(&rels_list, REL_COMMENTS, "word/comments.xml");
        let styles_part = rel_part(&rels_list, REL_STYLES, "word/styles.xml");
        if options.track_changes != TrackChanges::AllChanges {
            let changes = counts.get_ns(NsKind::Word, "ins")
                + counts.get_ns(NsKind::Word, "del")
                + counts.get_ns(NsKind::Word, "moveFrom")
                + counts.get_ns(NsKind::Word, "moveTo");
            let kept = if options.track_changes == TrackChanges::RejectChanges {
                "the old text"
            } else {
                "the new text"
            };
            add(&mut events, &DOCX_CHANGE, document_part, changes, kept);
            if let Some(xml) = part(comments_part) {
                let comments = count_elements(&xml, check)?.get_ns(NsKind::Word, "comment");
                add(&mut events, &DOCX_COMMENT, comments_part, comments, "");
            }
        }
        if !options.extensions.contains(Extension::Styles)
            && let Some(styles) = part(styles_part)
        {
            let mut custom: Vec<&str> = Vec::new();
            walk_xml(&styles, check, &mut |event| {
                if let XmlEvent::Start(tag) = event
                    && tag.ns == NsKind::Word
                    && tag.local == "style"
                    && matches!(
                        tag.attr_or_unqualified(NsKind::Word, "customStyle"),
                        Some("1" | "true" | "on")
                    )
                    && let Some(id) = tag.attr_or_unqualified(NsKind::Word, "styleId")
                {
                    custom.push(id);
                }
            })?;
            used_styles.retain(|id| custom.contains(id));
            used_styles.sort_cold();
            add(
                &mut events,
                &DOCX_STYLE,
                styles_part,
                used_styles.len(),
                &used_styles.join(", "),
            );
        }
        Ok(events)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn pptx(
        part: &mut dyn FnMut(&str) -> Option<String>,
        names: &[String],
        check: Check<'_>,
    ) -> Result<Vec<LossEvent>> {
        let mut events = Vec::new();
        let mut comments = 0;
        for name in names {
            let slide = name.starts_with("ppt/slides/slide") && name.ends_with(".xml");
            let comment = name.starts_with("ppt/comments/") && name.ends_with(".xml");
            if !slide && !comment {
                continue;
            }
            let Some(xml) = part(name) else {
                continue;
            };
            let counts = count_elements(&xml, check)?;
            if slide {
                drawings(&counts, name, &mut events);
            } else {
                comments += counts.get_ns(NsKind::Presentation, "cm");
            }
        }
        add(&mut events, &SLIDE_COMMENT, "ppt/comments", comments, "");
        Ok(events)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn odt(
        part: &mut dyn FnMut(&str) -> Option<String>,
        check: Check<'_>,
    ) -> Result<Vec<LossEvent>> {
        let mut events = Vec::new();
        let content_part = "content.xml";
        let Some(content) = part(content_part) else {
            return Ok(events);
        };
        let counts = count_elements(&content, check)?;
        drawings(&counts, content_part, &mut events);
        add(
            &mut events,
            &COMMENT,
            content_part,
            counts.get_ns(NsKind::OdfOffice, "annotation"),
            "",
        );
        add(
            &mut events,
            &CHANGE,
            content_part,
            counts.get_ns(NsKind::OdfText, "changed-region"),
            "",
        );
        Ok(events)
    }
}
