use weavon_archive::opc::Relationship;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use crate::gather::Gather as _;
use weavon_ast::{Block, Caption, Table};
use weavon_core::shared::{IntoText as _, stringify, stringify_blocks};
use weavon_core::{Diagnostic, LogMessage};
use weavon_vector::SvgLimits;

use super::super::reference::{
    Bounds, Layout, Reference, color_override, namespaces, relationship, relative_target,
};
use super::{DocumentState, Heading, Slide, attr, check_depth};

mod flatten;
mod runs;
mod shapes;
mod table;

use flatten::{Item, Notes, Paragraph, flatten, flatten_from};
use runs::{Style, push_run};

const SVG_RASTER_SCALE: f64 = 2.0;

pub(super) struct SlideOutput {
    pub xml: String,
    pub relationships: Vec<Relationship>,
    pub notes: Option<String>,
}

struct Builder<'a, 'b, 'c> {
    state: &'a mut DocumentState<'b, 'c>,
    reference: &'a mut Reference,
    relationships: Vec<Relationship>,
    slide: usize,
    layout: Layout,
    next_shape: usize,
    animations: Vec<(usize, usize)>,
    suppress_notes: bool,
    used_placeholders: Vec<usize>,
    has_math: bool,
    hidden: bool,
}

pub(super) fn draw_slide<'d>(
    state: &mut DocumentState<'_, 'd>,
    reference: &mut Reference,
    slide: &Slide<'d>,
    index: usize,
    metadata: &[String; 4],
    headings: &[Heading<'d>],
) -> Result<SlideOutput> {
    let mut builder = Builder::new(state, reference, index, slide.layout);
    builder.hidden = slide.attr.is_some_and(|attr| attr.has_class("hidden"));
    let layout = slide.layout;
    let mut shapes = String::new();
    let background = if let Some(url) = slide.attr.and_then(|attr| attr.get("background-image")) {
        let id = builder.image_rel(url)?;
        weavon_data::concat3(
            cold!("<p:bg><p:bgPr><a:blipFill><a:blip r:embed=\""),
            &id,
            cold!(
                "\" /><a:stretch><a:fillRect /></a:stretch></a:blipFill><a:effectLst /></p:bgPr></p:bg>"
            ),
        )
    } else {
        String::new()
    };
    if matches!(layout, Layout::Title) {
        let imported = builder.reference.imported;
        let [title, subtitle, authors, date] = metadata.each_ref().map(String::as_str);
        for (kind, slot, text, authors, size) in [
            ("ctrTitle", 0, title, "", 3200),
            ("subTitle", 1, subtitle, authors, 2000),
            ("dt", 10, date, "", 1600),
        ] {
            let no_authors = if imported {
                authors.is_empty()
            } else {
                authors.split('\n').all(str::is_empty)
            };
            if text.is_empty() && no_authors {
                continue;
            }
            let shape = builder.open_placeholder(&mut shapes, kind, slot, None);
            if imported {
                metadata_paragraph(&mut shapes, text, authors);
            } else {
                for line in std::iter::once(text)
                    .chain(authors.split('\n'))
                    .filter(|line| !line.is_empty())
                {
                    builder.plain_paragraph(&mut shapes, line, "ctr", size, false);
                }
            }
            builder.close_shape(&mut shapes, shape, &[]);
        }
    } else if !slide.title.is_empty() || slide.toc {
        let shape = builder.open_placeholder(&mut shapes, "title", 0, None);
        if slide.toc {
            builder.plain_paragraph(&mut shapes, "Table of Contents", "", 3200, false);
        } else {
            builder.paragraph(&mut shapes, Paragraph::new(slide.title, 1), "", 3200)?;
        }
        builder.close_shape(&mut shapes, shape, &[]);
    }
    if slide.toc {
        let toc_depth = builder.state.options.toc_depth;
        let has_notes = !builder.state.endnotes.is_empty() && toc_depth >= 1;
        if has_notes || headings.iter().any(|(_, level, ..)| *level <= toc_depth) {
            builder.contents(&mut shapes, headings, has_notes)?;
        }
    }
    let mut notes = Vec::new();
    let mut items = flatten(
        slide.body.iter().copied(),
        builder.state.options.incremental,
        builder.state.context.limits.max_nesting_depth,
        &mut notes,
    )?;
    let native = builder.reference.native;
    if (native || matches!(layout, Layout::Columns | Layout::Comparison))
        && let Some(Item::Columns(columns, depth, incremental)) = items.first()
    {
        let columns: Vec<_> = columns
            .iter()
            .filter_map(|block| match block {
                Block::Div(b) if b.0.has_class("column") => Some(&b.1),
                _ => None,
            })
            .gather();
        let count = if native {
            columns.len()
        } else {
            columns.len().min(2)
        };
        let slots = builder.reference.body_slots(layout).to_vec();
        let subdivide = native && (count >= 3 || slots.len() < count);
        let frame = builder.reference.content_frame();
        for (index, body) in columns.into_iter().take(count).enumerate() {
            let nested = flatten_from(
                body.iter(),
                *depth + 1,
                *incremental,
                builder.state.context.limits.max_nesting_depth,
                &mut notes,
            )?;
            let bounds = subdivide.then(|| split_column(frame, index, count));
            let slot = if subdivide {
                100 + index
            } else if native {
                slots.copy_at(index)
            } else {
                index + 1
            };
            builder.items(slot, &nested, &mut shapes, &mut notes, bounds)?;
        }
        items.remove_at(0);
    }
    if matches!(layout, Layout::Caption) && items.len() >= 2 {
        builder.items(2, &items[..1], &mut shapes, &mut notes, None)?;
        builder.items(1, &items[1..], &mut shapes, &mut notes, None)?;
    } else {
        let slot = if native {
            builder
                .reference
                .body_slots(layout)
                .first()
                .copied()
                .unwrap_or(1)
        } else {
            1
        };
        builder.items(slot, &items, &mut shapes, &mut notes, None)?;
    }
    let notes = builder.speaker_notes(&notes)?;
    builder.finish(&shapes, &background, notes)
}

fn split_column(frame: Bounds, index: usize, count: usize) -> Bounds {
    let count = count as i64;
    let index = index as i64;
    let gutter = (frame.w / count / 8).clamp(1, 260_000);
    let usable = (frame.w - gutter * (count - 1)).max(count);
    let start = usable * index / count;
    let end = usable * (index + 1) / count;
    Bounds {
        x: frame.x + start + gutter * index,
        w: (end - start).max(1),
        ..frame
    }
}

fn metadata_paragraph(xml: &mut String, text: &str, authors: &str) {
    let style = Style {
        compact: true,
        ..Style::default()
    };
    xml.push_str(cold!(
        "<a:p><a:pPr lvl=\"0\" indent=\"0\" marL=\"0\"><a:buNone /></a:pPr>"
    ));
    if !text.is_empty() {
        push_run(xml, text, style);
    }
    if !authors.is_empty() {
        if !text.is_empty() {
            xml.push_str("<a:br /><a:br />");
        }
        for (index, author) in authors.split('\n').enumerate() {
            if index > 0 {
                xml.push_str("<a:br />");
            }
            push_run(xml, author, style);
        }
    }
    xml.push_str("</a:p>");
}

pub(super) fn draw_endnotes(
    state: &mut DocumentState<'_, '_>,
    reference: &mut Reference,
) -> Result<SlideOutput> {
    let notes = std::mem::take(&mut state.endnotes);
    let layout = Layout::Content;
    let index = state.endnote_slide;
    let mut builder = Builder::new(state, reference, index, layout);
    builder.suppress_notes = true;
    let mut shapes = String::new();
    let shape = builder.open_placeholder(&mut shapes, "title", 0, None);
    builder.plain_paragraph(&mut shapes, "Notes", "", 3200, false);
    builder.close_shape(&mut shapes, shape, &[]);
    let bounds = builder.bounds_without_placeholder(1);
    let shape = builder.open_placeholder(&mut shapes, "", 1, bounds);
    let depth = builder.state.context.limits.max_nesting_depth;
    for (index, note) in notes.iter().enumerate() {
        let mut speaker_notes = Vec::new();
        let items = flatten(note.iter(), false, depth, &mut speaker_notes)?;
        let mut paragraphs = items.into_iter().filter_map(|item| match item {
            Item::Paragraph(para) => Some(para),
            _ => None,
        });
        let prefix = weavon_data::concat2(&weavon_data::usize_str(index + 1), ". ");
        if let Some(first) = paragraphs.next() {
            builder.paragraph_with_prefix(&mut shapes, first, "", 2000, &prefix, false)?;
            for para in paragraphs {
                builder.paragraph(&mut shapes, para, "", 2000)?;
            }
        } else {
            builder.plain_paragraph(&mut shapes, prefix.trim_end(), "", 2000, false);
        }
    }
    builder.close_shape(&mut shapes, shape, &[]);
    builder.finish(&shapes, "", None)
}

impl<'a, 'b, 'c> Builder<'a, 'b, 'c> {
    fn new(
        state: &'a mut DocumentState<'b, 'c>,
        reference: &'a mut Reference,
        slide: usize,
        layout: Layout,
    ) -> Self {
        let link = relative_target(state.slide_paths.at(slide), reference.layout_path(layout));
        Self {
            state,
            reference,
            slide,
            layout,
            relationships: vec![relationship(1, "slideLayout", link, false)],
            next_shape: 2,
            animations: Vec::new(),
            suppress_notes: false,
            used_placeholders: Vec::new(),
            has_math: false,
            hidden: false,
        }
    }

    fn bounds_without_placeholder(&self, slot: usize) -> Option<Bounds> {
        self.reference
            .placeholder(self.layout, slot)
            .is_none()
            .then(|| self.reference.bounds(self.layout, slot))
    }

    fn contents(
        &mut self,
        shapes: &mut String,
        headings: &[Heading<'c>],
        has_notes: bool,
    ) -> Result<()> {
        let bounds = self.bounds_without_placeholder(1);
        let shape = self.open_placeholder(shapes, "", 1, bounds);
        let start = shapes.len();
        self.suppress_notes = true;
        for (_, level, text, number) in headings
            .iter()
            .filter(|(_, level, ..)| *level <= self.state.options.toc_depth)
        {
            let style = Style {
                link: Some(self.slide_link(*number)),
                ..Style::default()
            };
            let level = level.saturating_sub(1).clamp(0, 8);
            weavon_data::push_wrap_i64(shapes, "<a:p><a:pPr lvl=\"", level, "\" />");
            self.runs(shapes, text, 1, style, "")?;
            shapes.push_str("</a:p>");
            if (shapes.len() - start) as u64 > super::output_limit(self.state.context) {
                return Err(crate::BoxError::from(crate::app_err(cold!(
                    "PPTX exceeds the output limit"
                ))));
            }
        }
        if has_notes {
            let style = Style {
                link: Some(self.slide_link(self.state.endnote_slide)),
                ..Style::default()
            };
            shapes.push_str("<a:p><a:pPr lvl=\"0\" />");
            push_run(shapes, "Notes", style);
            shapes.push_str("</a:p>");
        }
        self.suppress_notes = false;
        self.close_shape(shapes, shape, &[]);
        Ok(())
    }

    fn add_rel(&mut self, kind: &str, target: String, external: bool) -> usize {
        let id = self.relationships.len() + 1;
        self.relationships
            .push(relationship(id, kind, target, external));
        id
    }

    fn slide_link(&mut self, target: usize) -> (usize, bool) {
        let path = relative_target(
            self.state.slide_paths.at(self.slide),
            self.state.slide_paths.at(target),
        );
        (self.add_rel("slide", path, false), true)
    }

    fn resolve_media(&mut self, source: &str) -> Result<super::Media> {
        let at = self.state.media(self.reference, source)?;
        let media = self.state.media.at(at).clone();
        if !self.state.context.compat_mode().is_native()
            || self.state.svg_without_png.contains(&media.path)
        {
            return Ok(media);
        }
        if self
            .reference
            .overrides
            .get(&media.path)
            .is_some_and(|mime| mime == "image/png")
        {
            return Ok(media);
        }
        let is_svg_mime = self
            .reference
            .overrides
            .get(&media.path)
            .and_then(|mime| mime.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("image/svg+xml"));
        let is_svg_ext = media.path.to_ascii_lowercase().ends_with(".svg")
            || source
                .split(['?', '#'])
                .next()
                .is_some_and(|path| path.to_ascii_lowercase().ends_with(".svg"));
        let is_svg_bytes = self.reference.parts.get(&media.path).is_some_and(|bytes| {
            let prefix = &bytes[..bytes.len().min(1024)];
            std::str::from_utf8(prefix).is_ok_and(|head| head.contains("<svg"))
        });
        if !is_svg_mime && !is_svg_ext && !is_svg_bytes {
            return Ok(media);
        }
        let Some(svg_bytes) = self.reference.parts.get(&media.path).cloned() else {
            return Ok(media);
        };
        let (png_bytes, width, height, unsupported) =
            match weavon_vector::svg_to_png(&svg_bytes, SVG_RASTER_SCALE, &SvgLimits::default()) {
                Ok(png) => png,
                Err(error) => {
                    self.state.context.report(LogMessage::CouldNotConvertImage(
                        source.into_text(),
                        error.to_string().into_text(),
                    ));
                    self.state.svg_without_png.push(media.path.clone());
                    return Ok(media);
                }
            };
        if !unsupported.is_empty() {
            let mut features = Vec::new();
            for feat in &unsupported {
                if !features.contains(&feat.feature.as_str()) {
                    features.push(feat.feature.as_str());
                }
            }
            self.state.context.emit_diagnostic(Diagnostic::warning(
                "W_SVG_FEATURE_UNSUPPORTED",
                weavon_data::concat4(
                    "SVG '",
                    source,
                    cold!("' uses unsupported feature(s) skipped during rasterization: "),
                    &(features.join(", ")),
                ),
            ));
        }
        if png_bytes.len() > svg_bytes.len() {
            self.state.charge(png_bytes.len() - svg_bytes.len())?;
        }
        self.reference.parts.remove(&media.path);
        self.reference.overrides.remove(&media.path);
        let png_path = self.reference.unused_path("ppt/media/image", "png");
        self.reference
            .overrides
            .insert(png_path.clone(), "image/png".into());
        self.reference.parts.insert(png_path.clone(), png_bytes);
        let png_media = super::Media {
            path: png_path,
            size: (width.max(1), height.max(1)),
        };
        *self.state.media.at_mut(at) = png_media.clone();
        Ok(png_media)
    }

    fn image_rel(&mut self, source: &str) -> Result<String> {
        let media = self.resolve_media(source)?;
        let path = relative_target(self.state.slide_paths.at(self.slide), &media.path);
        Ok(weavon_data::prefix_u64(
            "rId",
            (self.add_rel("image", path, false)) as u64,
        ))
    }

    fn shape_id(&mut self) -> usize {
        while self
            .reference
            .layout_has_shape_id(self.layout, self.next_shape)
        {
            self.next_shape += 1;
        }
        let id = self.next_shape;
        self.next_shape += 1;
        id
    }

    fn finish(self, shapes: &str, background: &str, notes: Option<String>) -> Result<SlideOutput> {
        let timing = timing(&self.animations);
        let group = self.reference.slide_group(self.layout);
        let (namespaces, color) = if self.reference.imported {
            (self.reference.slide_namespaces(self.layout, shapes), "")
        } else {
            (namespaces().to_owned(), color_override())
        };
        let open = if self.hidden {
            "<p:sld show=\"0\" "
        } else {
            "<p:sld "
        };
        let xml = weavon_data::concat_slices(&[
            open,
            &namespaces,
            "><p:cSld>",
            background,
            "<p:spTree>",
            group,
            shapes,
            "</p:spTree></p:cSld>",
            color,
            &timing,
            "</p:sld>",
        ]);
        self.state
            .charge(xml.len() + notes.as_ref().map_or(0, String::len))?;
        Ok(SlideOutput {
            xml,
            relationships: self.relationships,
            notes,
        })
    }

    fn items(
        &mut self,
        slot: usize,
        items: &[Item<'c>],
        shapes: &mut String,
        notes: &mut Notes<'c>,
        area: Option<Bounds>,
    ) -> Result<()> {
        let count = items
            .iter()
            .enumerate()
            .filter(|(index, item)| {
                !matches!(item, Item::Paragraph(_))
                    || *index == 0
                    || !matches!(items[index - 1], Item::Paragraph(_))
            })
            .count()
            .max(1);
        let layout = self.layout;
        let area = area.unwrap_or_else(|| self.reference.bounds(layout, slot));
        let mut index = 0;
        let mut shape = 0;
        let mut parts = 0usize;
        while index < items.len() {
            let mut bounds = area;
            bounds.y += area.h * shape as i64 / count as i64;
            bounds.h = (area.h / count as i64).max(1);
            let initial = shapes.len();
            match &items[index] {
                Item::Paragraph(_) => {
                    let free = count != 1 || self.reference.placeholder(layout, slot).is_none();
                    let open = self.open_placeholder(shapes, "", slot, free.then_some(bounds));
                    let mut animation = Vec::new();
                    let mut paragraph = 0;
                    while let Some(Item::Paragraph(para)) = items.get(index) {
                        if para.animate {
                            animation.push(paragraph);
                        }
                        self.paragraph(shapes, *para, "", 2000)?;
                        index += 1;
                        paragraph += 1;
                    }
                    self.close_shape(shapes, open, &animation);
                }
                Item::Table(table, depth) => {
                    self.table(shapes, table, *depth, bounds, slot)?;
                    index += 1;
                }
                Item::Picture(attr, alt, target, caption, depth) => {
                    let alt_text = stringify(alt);
                    let caption_text = caption
                        .map(|caption| {
                            if !caption.long.is_empty() {
                                stringify_blocks(&caption.long)
                            } else if let Some(short) = &caption.short {
                                stringify(short)
                            } else {
                                Default::default()
                            }
                        })
                        .filter(|text| !text.is_empty())
                        .unwrap_or_else(|| alt_text.clone());
                    let descr = if !alt_text.is_empty() {
                        alt_text.as_str()
                    } else {
                        caption_text.as_str()
                    };
                    check_depth(*depth, self.state.context.limits.max_nesting_depth)?;
                    if !caption_text.is_empty() {
                        bounds.h = (bounds.h * 4 / 5).max(1);
                    }
                    self.picture(shapes, attr, target, descr, bounds, slot)?;
                    if !caption_text.is_empty() {
                        bounds.y += bounds.h;
                        bounds.h = (bounds.h / 4).max(1);
                        let open = self.open_text_shape(shapes, None, 0, Some(bounds));
                        self.plain_paragraph(shapes, &caption_text, "ctr", 1400, false);
                        self.close_shape(shapes, open, &[]);
                    }
                    index += 1;
                }
                Item::Columns(blocks, depth, incremental) => {
                    let nested = flatten_from(
                        blocks.iter(),
                        *depth + 1,
                        *incremental,
                        self.state.context.limits.max_nesting_depth,
                        notes,
                    )?;
                    self.items(slot, &nested, shapes, notes, Some(bounds))?;
                    index += 1;
                }
                Item::Raw(raw) => {
                    self.raw(raw)?;
                    shapes.push_str(raw);
                    index += 1;
                }
            }
            parts = parts.saturating_add(shapes.len() - initial);
            if parts as u64 > super::output_limit(self.state.context) {
                return Err(crate::BoxError::from(crate::app_err(cold!(
                    "PPTX exceeds the output limit"
                ))));
            }
            shape += 1;
        }
        Ok(())
    }
}

fn timing(animations: &[(usize, usize)]) -> String {
    if animations.is_empty() {
        return String::new();
    }
    let mut xml = String::from(xml!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>"#
    ));
    let tpl = weavon_data::cold::get(weavon_data::cold::PPTX_TIMING);
    for (index, (shape, paragraph)) in animations.iter().copied().enumerate() {
        let event = (3 + index * 4) as u64;
        let vals = [
            event,
            event + 1,
            event + 2,
            event + 3,
            shape as u64,
            paragraph as u64,
        ];
        let mut rest = tpl;
        while let Some(pos) = rest.find('{') {
            xml.push_str(weavon_core::shared::str_to(rest, pos));
            let after = weavon_core::shared::str_from(rest, pos + 1);
            if let Some((digits, tail)) = after.split_once('}')
                && let Some(idx) = weavon_data::parse_usize(digits)
                && let Some(&val) = vals.get(idx)
            {
                weavon_data::push_u64(&mut xml, val);
                rest = tail;
            } else {
                xml.push('{');
                rest = after;
            }
        }
        xml.push_str(rest);
    }
    xml.push_str("</p:childTnLst></p:cTn>");
    for (condition, event) in [("prevCondLst", "onPrev"), ("nextCondLst", "onNext")] {
        weavon_data::push_slices(
            &mut xml,
            &[
                "<p:",
                condition,
                "><p:cond evt=\"",
                event,
                cold!("\" delay=\"0\"><p:tgtEl><p:sldTgt /></p:tgtEl></p:cond></p:"),
                condition,
                ">",
            ],
        );
    }
    xml.push_str(cold!(
        "</p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst>"
    ));
    let mut previous = None;
    for (shape, _) in animations {
        if previous != Some(*shape) {
            weavon_data::push_wrap_u64(
                &mut xml,
                "<p:bldP spid=\"",
                (*shape) as u64,
                cold!("\" grpId=\"0\" uiExpand=\"1\" build=\"p\" />"),
            );
            previous = Some(*shape);
        }
    }
    xml.push_str("</p:bldLst></p:timing>");
    xml
}
