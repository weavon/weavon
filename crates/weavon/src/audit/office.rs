//! The losses of the DOCX, PPTX and ODT readers.
//!
//! The scan resolves XML elements and attributes by their active namespace
//! URI and local name in a single pass, never by prefix string.

use weavon_core::{Context, ReaderOptions, Result};

use super::LossEvent;

#[cfg(feature = "format-office")]
pub(super) fn scan(
    bytes: &[u8],
    format: &str,
    reader_options: &ReaderOptions,
    context: &Context,
) -> Result<Vec<LossEvent>> {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_core::FormatId;

    let Ok(mut archive) = Archive::open(bytes, ArchiveLimits::from_limits(&context.limits)) else {
        return Ok(Vec::new());
    };
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut part = |name: &str| -> Option<String> {
        let bytes = archive.read(name).ok()??;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let check = || context.check_deadline();
    match FormatId::from_name(format) {
        Some(FormatId::Docx) => rules::docx(&mut part, reader_options, &check),
        Some(FormatId::Pptx) => rules::pptx(&mut part, &names, &check),
        Some(FormatId::Odt) => rules::odt(&mut part, &check),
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
    use std::collections::{HashMap, HashSet};
    use weavon_ast::SortCold as _;

    use weavon_core::{Extension, ReaderOptions, Result, TrackChanges};

    use crate::audit::xml_ns::{Check, NsKind, XmlEvent, walk_xml};
    use crate::audit::{LossCategory, LossEvent, LossOrigin, LossSeverity, Rule};

    fn add(events: &mut Vec<LossEvent>, rule: &Rule, part: &str, count: usize, value: &str) {
        if count > 0 {
            let event = rule.event(LossOrigin::Reader, &[&count.to_string(), value]);
            events.push(
                event
                    .with_subject(part.to_owned())
                    .with_count(u32::try_from(count).unwrap_or(u32::MAX)),
            );
        }
    }

    static TEXT_BOX: Rule = Rule::new(
        LossSeverity::Flattened,
        LossCategory::OfficeElement,
        "office-text-box-flattened\0\0 text box(es) in \0: the text stays, but the box, its position and its frame go",
    );
    static SMART_ART: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::OfficeElement,
        "office-smartart-dropped\0\0 SmartArt diagram(s) in \0 are not in the output",
    );
    static CHART: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::OfficeElement,
        "office-chart-dropped\0\0 chart(s) in \0 are not in the output",
    );
    static SHAPE: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::OfficeElement,
        "office-shape-dropped\0\0 drawing shape(s) in \0 are not in the output",
    );
    static DOCX_CHANGE: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::TrackedChange,
        "office-tracked-change-dropped\0\0 tracked change(s): the output keeps only \0, without the authors and dates (use --track-changes=all to keep them)",
    );
    static DOCX_COMMENT: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::Comment,
        "office-comment-dropped\0\0 comment(s) are not in the output (use --track-changes=all to keep them)",
    );
    static DOCX_STYLE: Rule = Rule::new(
        LossSeverity::Flattened,
        LossCategory::Style,
        "office-custom-style-flattened\0\0 custom style(s) go: \0 (use -f docx+styles to keep them as custom-style attributes)",
    );
    static SLIDE_COMMENT: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::Comment,
        "office-comment-dropped\0\0 slide comment(s) are not in the output",
    );
    static COMMENT: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::Comment,
        "office-comment-dropped\0\0 comment(s) are not in the output",
    );
    static CHANGE: Rule = Rule::new(
        LossSeverity::Dropped,
        LossCategory::TrackedChange,
        "office-tracked-change-dropped\0\0 tracked change(s) are not in the output",
    );

    /// The number of start tags of each `(NsKind, local)` element in one part.
    #[derive(Default)]
    pub(crate) struct Counts<'a>(HashMap<(NsKind, &'a str), usize>);

    impl<'a> Counts<'a> {
        fn add(&mut self, ns: NsKind, local: &'a str) {
            *self.0.entry((ns, local)).or_default() += 1;
        }

        pub(crate) fn get_ns(&self, ns: NsKind, local: &str) -> usize {
            self.0.get(&(ns, local)).copied().unwrap_or(0)
        }

        /// Convenience lookup by conventional `prefix:local` key (used by tests).
        #[cfg(test)]
        pub(crate) fn get(&self, qname: &str) -> usize {
            let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
            let ns = match prefix {
                "w" => NsKind::Word,
                "r" => NsKind::Relationships,
                "m" => NsKind::Math,
                "p" => NsKind::Presentation,
                "a" => NsKind::Drawing,
                "dgm" => NsKind::Diagram,
                "c" => NsKind::Chart,
                "wps" => NsKind::WordShape,
                "v" => NsKind::Vml,
                "mc" => NsKind::MarkupCompat,
                "office" => NsKind::OdfOffice,
                "text" => NsKind::OdfText,
                "draw" => NsKind::OdfDraw,
                "style" => NsKind::OdfStyle,
                "" => NsKind::None,
                _ => NsKind::Other,
            };
            self.get_ns(ns, local)
        }

        fn sum(&self, items: &[(NsKind, &str)]) -> usize {
            items
                .iter()
                .map(|&(ns, local)| self.get_ns(ns, local))
                .sum()
        }
    }

    /// Returns the number of start tags of each `(namespace, local)` element in `xml`.
    pub(crate) fn count_elements<'a>(xml: &'a str, check: Check<'_>) -> Result<Counts<'a>> {
        let mut counts = Counts::default();
        walk_xml(xml, check, &mut |event| {
            if let XmlEvent::Start(tag, _) = event {
                counts.add(tag.ns, tag.local);
            }
        })?;
        Ok(counts)
    }

    fn custom_styles(styles: &str, check: Check<'_>) -> Result<HashSet<String>> {
        let mut ids = HashSet::new();
        walk_xml(styles, check, &mut |event| {
            let XmlEvent::Start(tag, _) = event else {
                return;
            };
            if tag.ns != NsKind::Word || tag.local != "style" {
                return;
            }
            if !matches!(
                tag.attr_or_unqualified(NsKind::Word, "customStyle"),
                Some("1" | "true" | "on")
            ) {
                return;
            }
            if let Some(id) = tag.attr_or_unqualified(NsKind::Word, "styleId") {
                ids.insert(id.to_owned());
            }
        })?;
        Ok(ids)
    }

    fn drawings(counts: &Counts<'_>, part: &str, events: &mut Vec<LossEvent>) {
        let text_boxes =
            counts.sum(&[(NsKind::Word, "txbxContent"), (NsKind::OdfDraw, "text-box")]);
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
            + counts.sum(&[
                (NsKind::Vml, "rect"),
                (NsKind::Vml, "oval"),
                (NsKind::Vml, "line"),
                (NsKind::OdfDraw, "custom-shape"),
                (NsKind::Presentation, "cxnSp"),
            ]);
        add(events, &SHAPE, part, shapes, part);
    }

    fn resolve_docx_rel(
        rels_xml: &str,
        kind_suffix: &str,
        check: Check<'_>,
    ) -> Result<Option<String>> {
        let mut found = None;
        walk_xml(rels_xml, check, &mut |event| {
            let XmlEvent::Start(tag, _) = event else {
                return;
            };
            if found.is_some() || tag.local != "Relationship" {
                return;
            }
            let ty = tag.attr_unqualified("Type").unwrap_or_default();
            let mode = tag.attr_unqualified("TargetMode").unwrap_or_default();
            if mode.eq_ignore_ascii_case("External") || !ty.ends_with(kind_suffix) {
                return;
            }
            if let Some(target) = tag.attr_unqualified("Target") {
                let target = target.trim_start_matches('/');
                found = Some(if target.starts_with("word/") {
                    target.to_owned()
                } else {
                    format!("word/{target}")
                });
            }
        })?;
        Ok(found)
    }

    pub(crate) fn docx(
        part: &mut dyn FnMut(&str) -> Option<String>,
        options: &ReaderOptions,
        check: Check<'_>,
    ) -> Result<Vec<LossEvent>> {
        let mut events = Vec::new();
        let document_part = "word/document.xml";
        let Some(document) = part(document_part) else {
            return Ok(events);
        };
        let mut counts = Counts::default();
        let mut used_styles: Vec<&str> = Vec::new();
        walk_xml(&document, check, &mut |event| {
            let XmlEvent::Start(tag, _) = event else {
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
        let rels_xml = part("word/_rels/document.xml.rels");
        if options.track_changes != TrackChanges::AllChanges {
            let changes = counts.sum(&[
                (NsKind::Word, "ins"),
                (NsKind::Word, "del"),
                (NsKind::Word, "moveFrom"),
                (NsKind::Word, "moveTo"),
            ]);
            let kept = if options.track_changes == TrackChanges::RejectChanges {
                "the old text"
            } else {
                "the new text"
            };
            add(&mut events, &DOCX_CHANGE, document_part, changes, kept);
            let comments_part = match rels_xml.as_deref() {
                Some(rels) => resolve_docx_rel(rels, "/comments", check)?
                    .unwrap_or_else(|| "word/comments.xml".to_owned()),
                None => "word/comments.xml".to_owned(),
            };
            if let Some(xml) = part(&comments_part) {
                let comments = count_elements(&xml, check)?.get_ns(NsKind::Word, "comment");
                add(&mut events, &DOCX_COMMENT, &comments_part, comments, "");
            }
        }
        if !options.extensions.contains(Extension::Styles) {
            let styles_part = match rels_xml.as_deref() {
                Some(rels) => resolve_docx_rel(rels, "/styles", check)?
                    .unwrap_or_else(|| "word/styles.xml".to_owned()),
                None => "word/styles.xml".to_owned(),
            };
            if let Some(styles) = part(&styles_part) {
                let custom = custom_styles(&styles, check)?;
                let mut used: Vec<&str> = used_styles
                    .into_iter()
                    .filter(|id| custom.contains(*id))
                    .collect();
                used.sort_cold();
                let names = used.join(", ");
                add(&mut events, &DOCX_STYLE, &styles_part, used.len(), &names);
            }
        }
        Ok(events)
    }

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
        let comments = counts.get_ns(NsKind::OdfOffice, "annotation");
        add(&mut events, &COMMENT, content_part, comments, "");
        let changes = counts.get_ns(NsKind::OdfText, "changed-region");
        add(&mut events, &CHANGE, content_part, changes, "");
        Ok(events)
    }
}
