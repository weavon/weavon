use super::super::xml::{Arg, Xml};
use super::{
    Emitter, Rels, Result, attr, eighth_points, empty_val, half_points, highlight_name, points,
    signed_twips, twips, unsupported,
};
use weavon_scene as src;

#[inline(never)]
fn opt_attrs(xml: &mut Xml, tag: &str, pairs: &[(&str, Option<&str>)]) {
    if pairs.iter().all(|(_, v)| v.is_none()) {
        return;
    }
    xml.fill("<\0", &[Arg::Raw(tag)]);
    for &(name, value) in pairs {
        if let Some(value) = value {
            attr(xml, name, Arg::Esc(value));
        }
    }
    xml.raw("/>");
}

#[inline(never)]
fn raw_flags(xml: &mut Xml, items: &[(bool, &str)]) {
    for &(on, raw) in items {
        if on {
            xml.raw(raw);
        }
    }
}

impl Emitter<'_> {
    #[inline(never)]
    pub(super) fn paragraph(
        &mut self,
        xml: &mut Xml,
        para: &src::Paragraph,
        sect_pr: Option<&str>,
        rels: &mut Rels,
    ) -> Result<()> {
        if para.list.is_some() || para.revision.is_some() {
            return Err(unsupported().into());
        }
        xml.raw("<w:p>");
        self.write_para_pr(xml, para, sect_pr);
        self.write_runs(xml, &para.runs, rels)?;
        xml.raw("</w:p>");
        Ok(())
    }

    #[inline(never)]
    fn write_para_pr(&mut self, xml: &mut Xml, para: &src::Paragraph, sect_pr: Option<&str>) {
        let p = self.scene.para_format(para.format);
        self.style_loss |= para.style.is_some()
            || p.shading.is_some()
            || p.borders != Default::default()
            || p.ignore_grid
            || p.has_unmodeled;
        let indent_start = self.indent(p.start);
        let indent_end = self.indent(p.end);
        let indent_first = self.indent(p.first_line);

        xml.raw("<w:pPr>");
        raw_flags(
            xml,
            &[
                (p.keep_next, "<w:keepNext/>"),
                (p.keep_lines, "<w:keepLines/>"),
                (p.page_break_before, "<w:pageBreakBefore/>"),
            ],
        );
        empty_val(xml, "w:widowControl", Arg::U64(u64::from(p.widow_control)));
        if !p.tabs.get().is_empty() {
            xml.raw("<w:tabs>");
            for stop in p.tabs.get() {
                let kind = match stop.align {
                    src::TabAlign::Start => "left",
                    src::TabAlign::Center => "center",
                    src::TabAlign::End => "right",
                    src::TabAlign::Decimal => "decimal",
                    src::TabAlign::Bar => "bar",
                    src::TabAlign::Clear => "clear",
                    _ => {
                        self.style_loss = true;
                        "left"
                    }
                };
                let leader = match stop.leader {
                    src::TabLeader::None => None,
                    src::TabLeader::Dot => Some("dot"),
                    src::TabLeader::Hyphen => Some("hyphen"),
                    src::TabLeader::Underscore => Some("underscore"),
                    src::TabLeader::MiddleDot => Some("middleDot"),
                    _ => {
                        self.style_loss = true;
                        Some("underscore")
                    }
                };
                xml.raw("<w:tab");
                attr(xml, "w:val", Arg::Raw(kind));
                if let Some(leader) = leader {
                    attr(xml, "w:leader", Arg::Raw(leader));
                }
                attr(xml, "w:pos", Arg::I64(signed_twips(stop.pos)));
                xml.raw("/>");
            }
            xml.raw("</w:tabs>");
        }
        if p.direction == src::Direction::Rtl {
            xml.raw("<w:bidi/>");
        }
        xml.raw("<w:spacing");
        match p.space_before {
            src::Space::Abs { length } => attr(xml, "w:before", Arg::U64(twips(length))),
            src::Space::Lines { lines } => {
                attr(xml, "w:beforeLines", Arg::U64(u64::from(lines.get())));
            }
            _ => xml.raw(" w:beforeAutospacing=\"1\""),
        }
        match p.space_after {
            src::Space::Abs { length } => attr(xml, "w:after", Arg::U64(twips(length))),
            src::Space::Lines { lines } => {
                attr(xml, "w:afterLines", Arg::U64(u64::from(lines.get())));
            }
            _ => xml.raw(" w:afterAutospacing=\"1\""),
        }
        match p.line {
            src::LineSpacing::Auto { lines } => {
                attr(xml, "w:line", Arg::U64(u64::from(lines.get())));
                attr(xml, "w:lineRule", Arg::Raw("auto"));
            }
            src::LineSpacing::Exact { length } => {
                attr(xml, "w:line", Arg::U64(twips(length.get())));
                attr(xml, "w:lineRule", Arg::Raw("exact"));
            }
            src::LineSpacing::AtLeast { length } => {
                attr(xml, "w:line", Arg::U64(twips(length)));
                attr(xml, "w:lineRule", Arg::Raw("atLeast"));
            }
            _ => xml.raw(" w:line=\"240\" w:lineRule=\"auto\""),
        }
        xml.raw("/>");
        if indent_start.is_some() || indent_end.is_some() || indent_first.is_some() {
            xml.raw("<w:ind");
            if let Some(v) = indent_start {
                attr(xml, "w:left", Arg::I64(v));
            }
            if let Some(v) = indent_end {
                attr(xml, "w:right", Arg::I64(v));
            }
            if let Some(v) = indent_first {
                if v < 0 {
                    attr(xml, "w:hanging", Arg::U64(v.unsigned_abs()));
                } else {
                    attr(xml, "w:firstLine", Arg::I64(v));
                }
            }
            xml.raw("/>");
        }
        if p.contextual_spacing {
            xml.raw("<w:contextualSpacing/>");
        }
        let jc = match p.align {
            src::Align::Center => "center",
            src::Align::End => "right",
            src::Align::Both => "both",
            src::Align::Distribute => "distribute",
            _ => "left",
        };
        empty_val(xml, "w:jc", Arg::Raw(jc));
        if let Some(level) = p.outline_level {
            empty_val(xml, "w:outlineLvl", Arg::U64(u64::from(level.get().min(9))));
        }
        if para.runs.is_empty() || para.explicit_mark_size {
            self.write_rpr(xml, self.scene.run_format(para.mark));
        }
        if let Some(sect_pr) = sect_pr {
            xml.raw(sect_pr);
        }
        xml.raw("</w:pPr>");
    }

    #[inline(never)]
    fn write_runs(&mut self, xml: &mut Xml, runs: &[src::Run], rels: &mut Rels) -> Result<()> {
        let mut in_link = false;
        let mut in_field = false;
        let mut field_separated = false;
        for run in runs {
            if run.revision.is_some() {
                return Err(unsupported().into());
            }
            let fmt = self.scene.run_format(run.format);
            match &run.kind {
                src::RunKind::Text { text } => {
                    if in_field && !field_separated {
                        return Err(unsupported().into());
                    }
                    self.write_text_run(xml, text, fmt);
                }
                src::RunKind::Tab => {
                    if in_field {
                        return Err(unsupported().into());
                    }
                    xml.raw("<w:r>");
                    self.write_rpr(xml, fmt);
                    xml.raw("<w:tab/></w:r>");
                }
                src::RunKind::Break { kind } => {
                    if in_field {
                        return Err(unsupported().into());
                    }
                    match kind {
                        src::BreakKind::Page => xml.raw("<w:r><w:br w:type=\"page\"/></w:r>"),
                        src::BreakKind::Column => xml.raw("<w:r><w:br w:type=\"column\"/></w:r>"),
                        _ => xml.raw("<w:r><w:br/></w:r>"),
                    }
                }
                src::RunKind::BookmarkStart { name } => {
                    let id = self.bookmark_ids.len() as u64 + 1;
                    if self
                        .bookmark_ids
                        .insert(name.to_string(), Some(id))
                        .is_some()
                    {
                        return Err(unsupported().into());
                    }
                    xml.fill(
                        "<w:bookmarkStart w:id=\"\0\" w:name=\"\0\" />",
                        &[Arg::U64(id), Arg::Esc(name)],
                    );
                }
                src::RunKind::BookmarkEnd { name } => {
                    let id = self
                        .bookmark_ids
                        .get_mut(name.as_str())
                        .and_then(Option::take)
                        .ok_or_else(unsupported)?;
                    super::super::xml::bookmark_end(xml, Some(id));
                }
                src::RunKind::HyperlinkStart { target } if !in_link && !in_field => {
                    match target {
                        src::LinkTarget::External { url } => {
                            let rid = rels.add("hyperlink", url.to_string(), true);
                            xml.raw("<w:hyperlink");
                            attr(xml, "r:id", Arg::Raw(&rid));
                            xml.raw(" w:history=\"1\">");
                        }
                        src::LinkTarget::Bookmark { name } => {
                            self.targets.push(name.to_string());
                            xml.raw("<w:hyperlink");
                            attr(xml, "w:anchor", Arg::Esc(name));
                            xml.raw(" w:history=\"1\">");
                        }
                        _ => return Err(unsupported().into()),
                    }
                    in_link = true;
                }
                src::RunKind::HyperlinkEnd if in_link && !in_field => {
                    xml.raw("</w:hyperlink>");
                    in_link = false;
                }
                src::RunKind::FieldBegin { instruction, .. } if !in_field => {
                    xml.fill(
                        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\">\0</w:instrText></w:r>",
                        &[Arg::Esc(instruction)],
                    );
                    in_field = true;
                    field_separated = false;
                }
                src::RunKind::FieldSeparate if in_field && !field_separated => {
                    xml.raw("<w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>");
                    field_separated = true;
                }
                src::RunKind::FieldEnd if in_field => {
                    xml.raw("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
                    in_field = false;
                    field_separated = false;
                }
                _ => return Err(unsupported().into()),
            }
        }
        if in_link || in_field {
            return Err(unsupported().into());
        }
        Ok(())
    }

    #[inline(never)]
    fn write_rpr(&mut self, xml: &mut Xml, r: &src::RunFormat) {
        xml.raw("<w:rPr>");
        let fonts = [
            ("w:ascii", r.fonts.ascii.map(|f| self.note_font(f))),
            ("w:hAnsi", r.fonts.h_ansi.map(|f| self.note_font(f))),
            ("w:eastAsia", r.fonts.east_asia.map(|f| self.note_font(f))),
            ("w:cs", r.fonts.cs.map(|f| self.note_font(f))),
        ];
        opt_attrs(xml, "w:rFonts", &fonts);
        raw_flags(
            xml,
            &[
                (r.bold, "<w:b/><w:bCs/>"),
                (r.italic, "<w:i/><w:iCs/>"),
                (r.caps, "<w:caps/>"),
                (r.small_caps, "<w:smallCaps/>"),
            ],
        );
        match r.strike {
            src::Strike::None => {}
            src::Strike::Single => xml.raw("<w:strike/>"),
            src::Strike::Double => xml.raw("<w:dstrike/>"),
            _ => self.style_loss = true,
        }
        if r.emboss {
            xml.raw("<w:emboss/>");
        }
        if r.hidden {
            xml.raw("<w:vanish/>");
        }
        if r.color != src::ColorRef::Auto {
            self.color_elem(xml, "w:color", r.color);
        }
        let spacing = signed_twips(r.spacing);
        if spacing != 0 {
            empty_val(xml, "w:spacing", Arg::I64(spacing));
        }
        if let Some(scale) = r.scale {
            empty_val(xml, "w:w", Arg::U64(u64::from(scale)));
        }
        if let Some(kern) = r.kerning {
            empty_val(xml, "w:kern", Arg::U64(half_points(kern)));
        }
        empty_val(xml, "w:sz", Arg::U64(half_points(r.size.get())));
        empty_val(xml, "w:szCs", Arg::U64(half_points(r.size_cs.get())));
        if let Some(color) = r.highlight {
            match highlight_name(color) {
                Some(name) => empty_val(xml, "w:highlight", Arg::Raw(name)),
                None => self.style_loss = true,
            }
        }
        if let Some(u) = r.underline {
            let kind = match u.style {
                src::UnderlineStyle::Single => "single",
                src::UnderlineStyle::Words => "words",
                src::UnderlineStyle::Double => "double",
                src::UnderlineStyle::Thick => "thick",
                src::UnderlineStyle::Dotted => "dotted",
                src::UnderlineStyle::Dash => "dash",
                src::UnderlineStyle::Wave => "wave",
                _ => {
                    self.style_loss = true;
                    "single"
                }
            };
            xml.raw("<w:u");
            attr(xml, "w:val", Arg::Raw(kind));
            if u.color != src::ColorRef::Auto {
                self.color_attr(xml, "w:color", u.color);
            }
            xml.raw("/>");
        }
        if let Some(b) = r.border {
            let kind = match b.style {
                src::BorderStyle::Double => "double",
                src::BorderStyle::Dotted => "dotted",
                src::BorderStyle::Dashed => "dashed",
                src::BorderStyle::Thick => "thick",
                src::BorderStyle::Triple => "triple",
                src::BorderStyle::Wave => "wave",
                src::BorderStyle::DotDash => "dotDash",
                src::BorderStyle::DotDotDash => "dotDotDash",
                src::BorderStyle::Inset => "inset",
                src::BorderStyle::Outset => "outset",
                _ => "single",
            };
            xml.raw("<w:bdr");
            attr(xml, "w:val", Arg::Raw(kind));
            attr(xml, "w:sz", Arg::U64(eighth_points(b.width)));
            attr(xml, "w:space", Arg::U64(points(b.space)));
            self.color_attr(xml, "w:color", b.color);
            xml.raw("/>");
        }
        if let Some(s) = r.shading {
            xml.raw("<w:shd w:val=\"clear\" w:color=\"auto\"");
            self.write_color_attrs(
                xml,
                [
                    "w:fill",
                    "w:themeFill",
                    "w:themeFillTint",
                    "w:themeFillShade",
                ],
                s.fill,
            );
            xml.raw("/>");
        }
        match r.baseline {
            src::Baseline::Normal => {}
            src::Baseline::Super => xml.raw("<w:vertAlign w:val=\"superscript\"/>"),
            src::Baseline::Sub => xml.raw("<w:vertAlign w:val=\"subscript\"/>"),
            _ => self.style_loss = true,
        }
        if r.rtl {
            xml.raw("<w:rtl/>");
        }
        opt_attrs(
            xml,
            "w:lang",
            &[
                ("w:val", r.lang.latin.as_deref()),
                ("w:eastAsia", r.lang.east_asia.as_deref()),
                ("w:bidi", r.lang.bidi.as_deref()),
            ],
        );
        if r.style.is_some() || r.position != src::SignedLength::ZERO || r.has_unmodeled {
            self.style_loss = true;
        }
        xml.raw("</w:rPr>");
    }

    #[inline(never)]
    fn write_text_run(&mut self, xml: &mut Xml, text: &str, r: &src::RunFormat) {
        xml.raw("<w:r>");
        self.write_rpr(xml, r);
        let preserve = text.starts_with(|c: char| c.is_whitespace())
            || text.ends_with(|c: char| c.is_whitespace());
        if preserve {
            xml.fill("<w:t xml:space=\"preserve\">\0</w:t>", &[Arg::Esc(text)]);
        } else {
            xml.fill("<w:t>\0</w:t>", &[Arg::Esc(text)]);
        }
        xml.raw("</w:r>");
    }
}
