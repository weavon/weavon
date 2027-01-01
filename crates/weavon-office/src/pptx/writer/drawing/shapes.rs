use weavon_archive::xml::{XmlBudget, XmlLimits};

use crate::package::PartXml;
use weavon_ast::{Attr, Inline, Target};
use weavon_core::LogMessage;

use super::super::super::reference::tree;
use super::flatten::Bullet;
use super::runs::{length, number_style};
use super::*;

#[must_use]
pub(super) struct OpenShape {
    start: usize,
    id: usize,
    slot: Option<usize>,
}

fn push_alignment(xml: &mut String, alignment: &str) {
    if !alignment.is_empty() {
        weavon_data::push3(xml, " algn=\"", alignment, "\"");
    }
}

impl<'a, 'b, 'c> Builder<'a, 'b, 'c> {
    fn code_runs(&mut self, xml: &mut String, attr: &Attr, code: &str) -> Result<()> {
        let base = Style {
            code_font: Some(self.code_font()),
            ..Style::default()
        };
        let options = self.state.options;
        if let Some(name) = super::super::highlight::style_name(options)
            && !attr.classes.is_empty()
        {
            if self.state.highlight.is_none() {
                self.state.highlight =
                    Some(super::super::highlight::Highlight::new(options, name)?);
            }
            if let Some(highlight) = &self.state.highlight {
                let depth = self.state.context.limits.max_nesting_depth;
                match highlight
                    .registry
                    .highlight_classes(&attr.classes, code, depth)
                {
                    Some(Ok(code)) => {
                        for (index, line) in code.lines.into_iter().enumerate() {
                            if index != 0 {
                                xml.push_str("<a:br />");
                            }
                            for (kind, text) in line {
                                let theme = &highlight.theme;
                                let mut style = Style {
                                    color: theme.default_color,
                                    ..base
                                };
                                if let Some(token) = theme.token_styles.get(&kind) {
                                    style.color = token.color.or(style.color);
                                    style.bold = token.bold;
                                    style.italic = token.italic;
                                    style.underline = token.underline;
                                }
                                push_run(xml, &text, style);
                            }
                        }
                        return Ok(());
                    }
                    Some(Err(error)) => self
                        .state
                        .context
                        .report(LogMessage::CouldNotHighlight(error.into_text())),
                    None => {}
                }
            }
        }
        push_run(xml, code, base);
        Ok(())
    }

    pub(super) fn paragraph(
        &mut self,
        xml: &mut String,
        para: Paragraph<'c>,
        alignment: &str,
        size: u32,
    ) -> Result<()> {
        self.paragraph_with_prefix(xml, para, alignment, size, "", false)
    }

    pub(super) fn paragraph_with_prefix(
        &mut self,
        xml: &mut String,
        para: Paragraph<'c>,
        alignment: &str,
        size: u32,
        prefix: &str,
        notes: bool,
    ) -> Result<()> {
        let imported = self.reference.imported && !notes;
        let style = Style {
            size: if imported {
                if para.quote { 2000 } else { 0 }
            } else {
                size
            },
            bold: imported && para.heading,
            compact: imported,
            ..Style::default()
        };
        let level = para.indent.min(8);
        weavon_data::push_wrap_u64(xml, "<a:p><a:pPr lvl=\"", level as u64, "\"");
        match para.bullet {
            Bullet::None => {
                xml.push_str(" indent=\"0\"");
                if para.code.is_none() {
                    xml.push_str(if imported && para.quote {
                        " marL=\"1270000\""
                    } else {
                        " marL=\"0\""
                    });
                }
                push_alignment(xml, alignment);
                xml.push('>');
                if imported && para.heading && para.code.is_none() {
                    xml.push_str(r#"<a:spcBef><a:spcPts val="3000" /></a:spcBef>"#);
                }
                xml.push_str("<a:buNone /></a:pPr>");
            }
            Bullet::Unordered => {
                push_alignment(xml, alignment);
                xml.push_str(" />");
            }
            Bullet::Ordered(list, start) => {
                let [kind, delimiter] = number_style(list);
                let number = list.start.clamp(1, 32767);
                let start = if (imported || start) && number != 1 {
                    weavon_data::wrap_i64(" startAt=\"", number, "\"")
                } else {
                    String::new()
                };
                if let Some((indent, mar_l)) = self.reference.ordered_list_indent(level) {
                    weavon_data::push_wrap_i64(xml, " indent=\"", indent, "\"");
                    weavon_data::push_wrap_i64(xml, " marL=\"", mar_l, "\"");
                }
                let (before, after) = if imported {
                    (&*start, "")
                } else {
                    ("", &*start)
                };
                push_alignment(xml, alignment);
                weavon_data::push_slices(
                    xml,
                    &[
                        "><a:buAutoNum",
                        before,
                        " type=\"",
                        kind,
                        delimiter,
                        "\"",
                        after,
                        " /></a:pPr>",
                    ],
                );
            }
        }
        if let Some((attr, text)) = para.code {
            if !prefix.is_empty() {
                push_run(xml, prefix, style);
            }
            self.code_runs(xml, attr, text)?;
        } else {
            let prefix = if prefix.is_empty()
                && !matches!(para.bullet, Bullet::None)
                && matches!(para.inlines.first(), Some(Inline::Code(_)))
            {
                "\u{200b}"
            } else {
                prefix
            };
            self.runs(xml, para.inlines, para.depth, style, prefix)?;
        }
        xml.push_str("</a:p>");
        Ok(())
    }

    pub(super) fn plain_paragraph(
        &mut self,
        xml: &mut String,
        text: &str,
        alignment: &str,
        size: u32,
        notes: bool,
    ) {
        let imported = self.reference.imported && !notes;
        xml.push_str("<a:p><a:pPr");
        push_alignment(xml, alignment);
        xml.push_str("><a:buNone /></a:pPr>");
        push_run(
            xml,
            text,
            Style {
                size: if imported { 0 } else { size },
                compact: imported,
                ..Style::default()
            },
        );
        xml.push_str("</a:p>");
    }

    pub(super) fn open_placeholder(
        &mut self,
        xml: &mut String,
        kind: &str,
        slot: usize,
        bounds: Option<Bounds>,
    ) -> OpenShape {
        if let Some(placeholder) = self.reference.placeholder(self.layout, slot)
            && (!self.reference.native || {
                if self.used_placeholders.contains(&slot) {
                    false
                } else {
                    self.used_placeholders.push(slot);
                    true
                }
            })
        {
            let start = xml.len();
            placeholder.open(xml, bounds, kind.is_empty());
            OpenShape {
                start,
                // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reuses the layout ID for each text shape in the slot.
                id: placeholder.id,
                slot: Some(slot),
            }
        } else {
            self.open_text_shape(xml, Some(kind), slot, bounds)
        }
    }

    pub(super) fn open_text_shape(
        &mut self,
        xml: &mut String,
        kind: Option<&str>,
        slot: usize,
        bounds: Option<Bounds>,
    ) -> OpenShape {
        let start = xml.len();
        let id = self.shape_id();
        let number = weavon_data::usize_str(id);
        let box_kind = if kind.is_none() { r#" txBox="1""# } else { "" };
        weavon_data::push_slices(
            xml,
            &[
                "<p:sp><p:nvSpPr><p:cNvPr id=\"",
                &number,
                "\" name=\"Text ",
                &number,
                "\" /><p:cNvSpPr",
                box_kind,
                " /><p:nvPr>",
            ],
        );
        if let Some(kind) = kind {
            xml.push_str("<p:ph");
            if slot == 0 || !kind.is_empty() {
                weavon_data::push3(xml, " type=\"", kind, "\"");
            }
            if slot != 0 {
                weavon_data::push_wrap_u64(xml, " idx=\"", slot as u64, "\"");
            }
            xml.push_str(" />");
        }
        xml.push_str("</p:nvPr></p:nvSpPr><p:spPr>");
        if let Some(bounds) = bounds {
            xml.push_str(&bounds.transform("a"));
        }
        if kind.is_none() {
            xml.push_str(xml!(
                r#"<a:prstGeom prst="rect"><a:avLst /></a:prstGeom><a:noFill />"#
            ));
        }
        xml.push_str(cold!("</p:spPr><p:txBody><a:bodyPr /><a:lstStyle />"));
        OpenShape {
            start,
            id,
            slot: None,
        }
    }

    pub(super) fn close_shape(&mut self, xml: &mut String, shape: OpenShape, animate: &[usize]) {
        xml.push_str("</p:txBody>");
        xml.push_str(
            shape
                .slot
                .and_then(|slot| self.reference.placeholder(self.layout, slot))
                .map_or("</p:sp>", |placeholder| &placeholder.after_body),
        );
        self.animations
            .extend(animate.iter().map(|paragraph| (shape.id, *paragraph)));
        self.wrap_math(xml, shape.start);
    }

    pub(super) fn wrap_math(&mut self, xml: &mut String, start: usize) {
        if std::mem::take(&mut self.has_math) {
            xml.insert_str(
                start,
                cold!("<mc:AlternateContent><mc:Choice Requires=\"a14\">"),
            );
            xml.push_str("</mc:Choice></mc:AlternateContent>");
        }
    }

    pub(super) fn picture(
        &mut self,
        xml: &mut String,
        attributes: &Attr,
        target: &Target,
        caption: &str,
        mut area: Bounds,
        slot: usize,
    ) -> Result<()> {
        let media = self.resolve_media(&target.url)?;
        let path = relative_target(self.state.slide_paths.at(self.slide), &media.path);
        let rel = self.add_rel("image", path, false);
        let id = self.shape_id();
        let name = if target.title.is_empty() {
            weavon_data::prefix_u64("Picture ", (id) as u64)
        } else {
            attr(&target.title)
        };
        let caption = attr(caption);
        let ratio = f64::from(media.size.0.max(1)) / f64::from(media.size.1.max(1));
        let max_width =
            length(attributes.get("width"), area.w, self.state.options.dpi).unwrap_or(area.w);
        let max_height =
            length(attributes.get("height"), area.h, self.state.options.dpi).unwrap_or(area.h);
        let w = max_width.min((max_height as f64 * ratio) as i64).max(1);
        let h = max_height.min((w as f64 / ratio) as i64).max(1);
        area.x += (area.w - w) / 2;
        area.y += (area.h - h) / 2;
        area.w = w;
        area.h = h;
        let position = area.transform("a");
        let placeholder = if self.reference.native {
            weavon_data::wrap_u64("<p:nvPr><p:ph idx=\"", (slot) as u64, "\" /></p:nvPr>")
        } else {
            "<p:nvPr />".to_owned()
        };
        weavon_data::push_slices(
            xml,
            &[
                "<p:pic><p:nvPicPr><p:cNvPr id=\"",
                &weavon_data::usize_str(id),
                "\" name=\"",
                &name,
                "\" descr=\"",
                &caption,
                cold!("\" /><p:cNvPicPr><a:picLocks noChangeAspect=\"1\" /></p:cNvPicPr>"),
                &placeholder,
                cold!("</p:nvPicPr><p:blipFill><a:blip r:embed=\"rId"),
                &weavon_data::usize_str(rel),
                cold!("\" /><a:stretch><a:fillRect /></a:stretch></p:blipFill><p:spPr>"),
                &position,
                cold!("<a:prstGeom prst=\"rect\"><a:avLst /></a:prstGeom></p:spPr></p:pic>"),
            ],
        );
        Ok(())
    }

    pub(super) fn speaker_notes(&mut self, notes: &Notes<'c>) -> Result<Option<String>> {
        if notes.is_empty() {
            return Ok(None);
        }
        self.suppress_notes = true;
        let mut xml =
            weavon_data::concat4("<p:notes ", namespaces(), "><p:cSld><p:spTree>", tree());
        let body = self.open_text_shape(&mut xml, Some("body"), 1, None);
        let mut pending: Vec<_> = notes.iter().rev().copied().gather();
        let max_depth = self.state.context.limits.max_nesting_depth;
        let relationship_count = self.relationships.len();
        while let Some((blocks, depth)) = pending.pop() {
            let mut children = Vec::new();
            let items = flatten_from(blocks.iter(), depth, false, max_depth, &mut children)?;
            for item in items {
                if let Item::Paragraph(para) = item {
                    self.paragraph_with_prefix(&mut xml, para, "", 1200, "", true)?;
                }
            }
            pending.extend(children.into_iter().rev());
        }
        self.relationships.truncate(relationship_count);
        self.close_shape(&mut xml, body, &[]);
        let number = self.open_text_shape(&mut xml, Some("sldNum"), 2, None);
        self.plain_paragraph(&mut xml, &(self.slide + 1).to_string(), "", 1200, true);
        self.close_shape(&mut xml, number, &[]);
        weavon_data::push3(
            &mut xml,
            "</p:spTree></p:cSld>",
            color_override(),
            "</p:notes>",
        );
        Ok(Some(xml))
    }

    pub(super) fn raw(&self, raw: &str) -> Result<()> {
        let budget = XmlBudget::new(XmlLimits::from_conversion_limits(
            &self.state.context.conversion_limits(),
        ));
        if raw.len() as u64 > super::super::output_limit(self.state.context) {
            return Err(crate::BoxError::from(crate::app_err(cold!(
                "PPTX exceeds the output limit"
            ))));
        }
        let input = weavon_data::concat5("<root ", namespaces(), ">", raw, "</root>");
        (PartXml::parse(&input, &budget)
            .map(|_| ())
            .map_err(|error| {
                crate::app_err_fmt(format_args!("Invalid Open XML: {}", error.format_pandoc()))
            }))
        .map_err(Into::into)
    }
}
