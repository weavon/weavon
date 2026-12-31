mod format;

use std::borrow::Cow;

use super::xml::{Arg, Budget, DECL, R, W, Xml};
use super::{Context, Pandoc, Result, archive_timestamp, package, parse_err};
use weavon_core::Diagnostic;
use weavon_scene::{self as src, SceneContext as _};
use weavon_templates::{Context as Variables, Val};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_BASE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const WORD_CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";

pub(super) fn is_enabled(variables: &Variables) -> bool {
    variables.get("docx-reconstruct").is_some_and(val_enabled)
}

fn val_enabled(value: &Val) -> bool {
    match value {
        Val::Bool(flag) => *flag,
        Val::Null => false,
        Val::Simple(doc) => !matches!(
            doc.render(None).trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "off" | "no"
        ),
        Val::List(items) => items.last().is_some_and(val_enabled),
        Val::Map(entries) => !entries.0.is_empty(),
    }
}

#[inline(never)]
pub(super) fn write(doc: &Pandoc, context: &mut Context) -> Result<Vec<u8>> {
    let scene = context
        .scene()
        .filter(|s| s.family() == src::Family::Docx)
        .ok_or_else(|| parse_err("DOCX reconstruction needs the Word source layout."))?;
    if scene
        .mirror()
        .iter()
        .map(|n| n.key)
        .ne(src::tree::nodes(doc).iter().map(|n| n.key))
    {
        return Err(
            parse_err("The edited document no longer matches its Word source layout.").into(),
        );
    }
    let limit = usize::try_from(context.limits.max_archive_size).unwrap_or(usize::MAX);
    let mut emitter = Emitter {
        scene,
        budget: Budget::new(limit),
        parts: Vec::new(),
        headers: Vec::new(),
        fonts: Vec::new(),
        style_loss: false,
        bookmark_ids: Default::default(),
        targets: Vec::new(),
    };
    let entries = emitter.build(context)?;
    if emitter.style_loss {
        context.emit_diagnostic(Diagnostic::warning(
            "docx-reconstructed-style",
            "The reconstructed file uses resolved formatting in place of source styles, borders and shading.",
        ));
    }
    let stamp = archive_timestamp(context);
    package::write_entries(
        entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), Cow::Borrowed(bytes.as_slice()))),
        context,
        stamp,
    )
}

#[cold]
#[inline(never)]
pub(super) fn unsupported() -> weavon_core::Error {
    parse_err(
        "The Word source contains content that cannot be reconstructed. Use the original DOCX package to preserve it.",
    )
}

pub(super) fn twips(value: src::Length) -> u64 {
    (value.half_emu() / 1270).min(u64::from(u32::MAX))
}

pub(super) fn half_points(value: src::Length) -> u64 {
    (value.half_emu() / 12700).min(u64::from(u16::MAX))
}

pub(super) fn eighth_points(value: src::Length) -> u64 {
    (value.half_emu() / 3175).min(u64::from(u16::MAX))
}

pub(super) fn points(value: src::Length) -> u64 {
    (value.half_emu() / 25_400).min(u64::from(u16::MAX))
}

pub(super) fn signed_twips(value: src::SignedLength) -> i64 {
    (value.half_emu() / 1270).clamp(i64::from(i32::MIN), i64::from(i32::MAX))
}

#[inline(never)]
pub(super) fn attr(xml: &mut Xml, name: &str, value: Arg<'_>) {
    xml.fill(" \0=\"\0\"", &[Arg::Raw(name), value]);
}

#[inline(never)]
pub(super) fn empty_val(xml: &mut Xml, tag: &str, value: Arg<'_>) {
    xml.fill("<\0 w:val=\"\0\"/>", &[Arg::Raw(tag), value]);
}

fn rgb_hex(color: src::Color) -> [u8; 6] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    [
        HEX[(color.r >> 4) as usize],
        HEX[(color.r & 0xF) as usize],
        HEX[(color.g >> 4) as usize],
        HEX[(color.g & 0xF) as usize],
        HEX[(color.b >> 4) as usize],
        HEX[(color.b & 0xF) as usize],
    ]
}

fn byte_hex(v: u8) -> [u8; 2] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    [HEX[(v >> 4) as usize], HEX[(v & 0xF) as usize]]
}

#[inline(never)]
fn theme_color_name(theme: src::ThemeColor) -> &'static str {
    match theme {
        src::ThemeColor::Dark1 => "dark1",
        src::ThemeColor::Light1 => "light1",
        src::ThemeColor::Dark2 => "dark2",
        src::ThemeColor::Light2 => "light2",
        src::ThemeColor::Accent1 => "accent1",
        src::ThemeColor::Accent2 => "accent2",
        src::ThemeColor::Accent3 => "accent3",
        src::ThemeColor::Accent4 => "accent4",
        src::ThemeColor::Accent5 => "accent5",
        src::ThemeColor::Accent6 => "accent6",
        src::ThemeColor::Hyperlink => "hyperlink",
        src::ThemeColor::FollowedHyperlink => "followedHyperlink",
        _ => "dark1",
    }
}

#[inline(never)]
pub(super) fn highlight_name(color: src::Color) -> Option<&'static str> {
    const RGB: [[u8; 3]; 16] = [
        [0, 0, 0],
        [0, 0, 255],
        [0, 255, 255],
        [0, 0, 128],
        [0, 128, 128],
        [128, 128, 128],
        [0, 128, 0],
        [128, 0, 128],
        [128, 0, 0],
        [128, 128, 0],
        [0, 255, 0],
        [192, 192, 192],
        [255, 0, 255],
        [255, 0, 0],
        [255, 255, 255],
        [255, 255, 0],
    ];
    const NAMES: &str = "black,blue,cyan,darkBlue,darkCyan,darkGray,darkGreen,darkMagenta,darkRed,darkYellow,green,lightGray,magenta,red,white,yellow";
    let needle = [color.r, color.g, color.b];
    for (rgb, name) in RGB.into_iter().zip(NAMES.split(',')) {
        if rgb == needle {
            return Some(name);
        }
    }
    None
}

#[derive(Default)]
pub(super) struct Rels {
    items: Vec<(&'static str, String, bool)>,
}

impl Rels {
    #[inline(never)]
    pub(super) fn add(&mut self, kind: &'static str, target: String, external: bool) -> String {
        if let Some(pos) = self
            .items
            .iter()
            .position(|(k, t, e)| *k == kind && *t == target && *e == external)
        {
            return format!("rId{}", pos + 1);
        }
        self.items.push((kind, target, external));
        format!("rId{}", self.items.len())
    }

    #[inline(never)]
    fn write(&self, budget: &Budget) -> Result<Vec<u8>> {
        let mut xml = budget.xml();
        xml.fill(
            "\0<Relationships xmlns=\"\0\">",
            &[Arg::Raw(DECL), Arg::Raw(RELS_NS)],
        );
        for (idx, (kind, target, external)) in self.items.iter().enumerate() {
            xml.fill(
                "<Relationship Id=\"rId\0\" Type=\"\0\0\" Target=\"\0\"",
                &[
                    Arg::U64(idx as u64 + 1),
                    Arg::Raw(REL_BASE),
                    Arg::Raw(kind),
                    Arg::Esc(target),
                ],
            );
            if *external {
                xml.raw(" TargetMode=\"External\"");
            }
            xml.raw("/>");
        }
        xml.raw("</Relationships>");
        Ok(xml.into_string()?.into_bytes())
    }
}

struct Part {
    name: String,
    content_type: &'static str,
    bytes: Vec<u8>,
}

struct HeaderCache {
    is_footer: bool,
    bytes: Vec<u8>,
    rels: Vec<(&'static str, String, bool)>,
    file: String,
}

pub(super) struct Emitter<'a> {
    pub(super) scene: &'a src::SceneDoc,
    budget: Budget,
    parts: Vec<Part>,
    headers: Vec<HeaderCache>,
    fonts: Vec<&'a str>,
    pub(super) style_loss: bool,
    bookmark_ids: std::collections::BTreeMap<String, Option<u64>>,
    targets: Vec<String>,
}

struct TableCtx<'a> {
    id: src::TableId,
    grid: &'a [u64],
    depth: usize,
}

impl<'a> Emitter<'a> {
    pub(super) fn note_font(&mut self, id: src::FontId) -> &'a str {
        let name = self.scene.font(id).name.as_str();
        if let Err(pos) = self.fonts.binary_search(&name) {
            self.fonts.insert(pos, name);
        }
        name
    }

    #[inline(never)]
    pub(super) fn write_color_attrs(
        &mut self,
        xml: &mut Xml,
        keys: [&str; 4],
        color: src::ColorRef,
    ) {
        let [val_key, theme_key, tint_key, shade_key] = keys;
        let write_theme = |xml: &mut Xml, theme: src::ThemeColor, tint: u8, shade: u8| {
            attr(xml, theme_key, Arg::Raw(theme_color_name(theme)));
            if tint != u8::MAX {
                let buf = byte_hex(tint);
                if let Ok(hex) = std::str::from_utf8(&buf) {
                    attr(xml, tint_key, Arg::Raw(hex));
                }
            }
            if shade != u8::MAX {
                let buf = byte_hex(shade);
                if let Ok(hex) = std::str::from_utf8(&buf) {
                    attr(xml, shade_key, Arg::Raw(hex));
                }
            }
        };
        match color {
            src::ColorRef::Auto => attr(xml, val_key, Arg::Raw("auto")),
            src::ColorRef::Rgb { color } => {
                let buf = rgb_hex(color);
                if let Ok(hex) = std::str::from_utf8(&buf) {
                    attr(xml, val_key, Arg::Raw(hex));
                }
            }
            src::ColorRef::ThemedRgb {
                color,
                theme,
                tint,
                shade,
            } => {
                let buf = rgb_hex(color);
                if let Ok(hex) = std::str::from_utf8(&buf) {
                    attr(xml, val_key, Arg::Raw(hex));
                }
                write_theme(xml, theme, tint, shade);
            }
            src::ColorRef::Theme { theme, tint, shade } => {
                attr(xml, val_key, Arg::Raw("auto"));
                write_theme(xml, theme, tint, shade);
                self.style_loss = true;
            }
            _ => self.style_loss = true,
        }
    }

    #[inline(never)]
    pub(super) fn color_attr(&mut self, xml: &mut Xml, key: &str, color: src::ColorRef) {
        self.write_color_attrs(
            xml,
            [key, "w:themeColor", "w:themeTint", "w:themeShade"],
            color,
        );
    }

    #[inline(never)]
    pub(super) fn color_elem(&mut self, xml: &mut Xml, tag: &str, color: src::ColorRef) {
        xml.fill("<\0", &[Arg::Raw(tag)]);
        self.color_attr(xml, "w:val", color);
        xml.raw("/>");
    }

    pub(super) fn indent(&mut self, value: src::Indent) -> Option<i64> {
        match value {
            src::Indent::Abs { length } => Some(signed_twips(length)),
            _ => {
                self.style_loss = true;
                None
            }
        }
    }

    #[inline(never)]
    fn build(&mut self, context: &Context) -> Result<Vec<(String, Vec<u8>)>> {
        let mut doc_rels = Rels::default();
        let mut body = self.budget.xml();
        body.fill(
            "\0<w:document xmlns:w=\"\0\" xmlns:r=\"\0\" xmlns:xml=\"\0\"><w:body>",
            &[Arg::Raw(DECL), Arg::Raw(W), Arg::Raw(R), Arg::Raw(XML_NS)],
        );
        let section_count = self.scene.sections().len();
        for (index, section) in self.scene.sections().iter().enumerate() {
            context.check_deadline()?;
            let src::SectionKind::Word { section } = &section.kind else {
                return Err(unsupported().into());
            };
            let id = self.scene.section_id(index).ok_or_else(unsupported)?;
            let range = self.scene.section_body(id);
            let items = self
                .scene
                .story(self.scene.body())
                .items()
                .get(range.start as usize..range.end as usize)
                .ok_or_else(unsupported)?;
            let refs = self.section_headers(section, &mut doc_rels)?;
            let mut sect_xml = self.budget.xml();
            self.write_sect_pr(&mut sect_xml, section, &refs);
            let sect_str = sect_xml.into_string()?;
            let is_last = index + 1 == section_count;
            if is_last {
                self.blocks(&mut body, items, 0, None, &mut doc_rels)?;
                body.raw(&sect_str);
            } else if let Some((last, before)) = items.split_last() {
                self.blocks(&mut body, before, 0, None, &mut doc_rels)?;
                match *last {
                    src::Content::Para { para } => {
                        self.paragraph(
                            &mut body,
                            self.scene.para(para),
                            Some(&sect_str),
                            &mut doc_rels,
                        )?;
                    }
                    _ => {
                        self.blocks(
                            &mut body,
                            std::slice::from_ref(last),
                            0,
                            None,
                            &mut doc_rels,
                        )?;
                        body.fill("<w:p><w:pPr>\0</w:pPr></w:p>", &[Arg::Raw(&sect_str)]);
                    }
                }
            } else {
                body.fill("<w:p><w:pPr>\0</w:pPr></w:p>", &[Arg::Raw(&sect_str)]);
            }
        }
        if self.bookmark_ids.values().any(Option::is_some)
            || self
                .targets
                .iter()
                .any(|name| !self.bookmark_ids.contains_key(name))
        {
            return Err(unsupported().into());
        }
        body.raw("</w:body></w:document>");
        let doc_bytes = body.into_string()?.into_bytes();

        for (rel, file, ct, bytes) in [
            ("styles", "styles.xml", "styles+xml", self.styles_xml()?),
            (
                "settings",
                "settings.xml",
                "settings+xml",
                self.settings_xml()?,
            ),
            (
                "fontTable",
                "fontTable.xml",
                "fontTable+xml",
                self.fonts_xml()?,
            ),
        ] {
            doc_rels.add(rel, file.to_owned(), false);
            self.parts.push(Part {
                name: format!("word/{file}"),
                content_type: ct,
                bytes,
            });
        }
        self.parts.push(Part {
            name: "word/document.xml".to_owned(),
            content_type: "document.main+xml",
            bytes: doc_bytes,
        });
        let doc_rels_bytes = doc_rels.write(&self.budget)?;

        let mut root_rels = Rels::default();
        root_rels.add("officeDocument", "word/document.xml".to_owned(), false);
        let root_rels_bytes = root_rels.write(&self.budget)?;

        let ct_bytes = self.content_types_xml()?;
        let mut out = Vec::with_capacity(self.parts.len() + 3);
        out.push(("[Content_Types].xml".to_owned(), ct_bytes));
        out.push(("_rels/.rels".to_owned(), root_rels_bytes));
        out.push(("word/_rels/document.xml.rels".to_owned(), doc_rels_bytes));
        for part in std::mem::take(&mut self.parts) {
            out.push((part.name, part.bytes));
        }
        Ok(out)
    }

    #[inline(never)]
    fn section_headers(
        &mut self,
        section: &src::WordSection,
        doc_rels: &mut Rels,
    ) -> Result<Vec<(bool, &'static str, String)>> {
        let mut refs = Vec::new();
        for (is_footer, set) in [(false, &section.headers), (true, &section.footers)] {
            for (kind, story) in [
                ("first", set.first),
                ("even", set.even),
                ("default", set.default),
            ] {
                let Some(story) = story else { continue };
                let file = self.write_header(is_footer, story)?;
                let rel_kind = if is_footer { "footer" } else { "header" };
                let rid = doc_rels.add(rel_kind, file, false);
                refs.push((is_footer, kind, rid));
            }
        }
        Ok(refs)
    }

    #[inline(never)]
    fn write_header(&mut self, is_footer: bool, story: src::StoryId) -> Result<String> {
        let tag = if is_footer { "w:ftr" } else { "w:hdr" };
        let mut rels = Rels::default();
        let mut xml = self.budget.xml();
        xml.fill(
            "\0<\0 xmlns:w=\"\0\" xmlns:r=\"\0\" xmlns:xml=\"\0\">",
            &[
                Arg::Raw(DECL),
                Arg::Raw(tag),
                Arg::Raw(W),
                Arg::Raw(R),
                Arg::Raw(XML_NS),
            ],
        );
        let items = self.scene.story(story).items();
        self.blocks(&mut xml, items, 0, None, &mut rels)?;
        xml.fill("</\0>", &[Arg::Raw(tag)]);
        let bytes = xml.into_string()?.into_bytes();
        if let Some(existing) = self
            .headers
            .iter()
            .find(|h| h.is_footer == is_footer && h.bytes == bytes && h.rels == rels.items)
        {
            return Ok(existing.file.clone());
        }
        let number = self
            .headers
            .iter()
            .filter(|h| h.is_footer == is_footer)
            .count()
            + 1;
        let prefix = if is_footer { "footer" } else { "header" };
        let file = format!("{prefix}{number}.xml");
        let ct = if is_footer {
            "footer+xml"
        } else {
            "header+xml"
        };
        if !rels.items.is_empty() {
            let rels_bytes = rels.write(&self.budget)?;
            self.parts.push(Part {
                name: format!("word/_rels/{file}.rels"),
                content_type: "",
                bytes: rels_bytes,
            });
        }
        self.parts.push(Part {
            name: format!("word/{file}"),
            content_type: ct,
            bytes: bytes.clone(),
        });
        self.headers.push(HeaderCache {
            is_footer,
            bytes,
            rels: rels.items,
            file: file.clone(),
        });
        Ok(file)
    }

    #[inline(never)]
    fn write_sect_pr(
        &mut self,
        xml: &mut Xml,
        section: &src::WordSection,
        refs: &[(bool, &'static str, String)],
    ) {
        self.style_loss |= section.has_unmodeled;
        xml.raw("<w:sectPr>");
        for (is_footer, kind, rid) in refs {
            let tag = if *is_footer {
                "w:footerReference"
            } else {
                "w:headerReference"
            };
            xml.fill(
                "<\0 w:type=\"\0\" r:id=\"\0\"/>",
                &[Arg::Raw(tag), Arg::Raw(kind), Arg::Raw(rid)],
            );
        }
        let start = match section.start {
            src::SectionStart::Continuous => Some("continuous"),
            src::SectionStart::EvenPage => Some("evenPage"),
            src::SectionStart::OddPage => Some("oddPage"),
            src::SectionStart::NextColumn => Some("nextColumn"),
            _ => None,
        };
        if let Some(start) = start {
            empty_val(xml, "w:type", Arg::Raw(start));
        }
        let size = section.page.size();
        let w = twips(size.width.get()).max(1);
        let h = twips(size.height.get()).max(1);
        let orient = if w > h { "landscape" } else { "portrait" };
        xml.fill(
            "<w:pgSz w:w=\"\0\" w:h=\"\0\" w:orient=\"\0\"/>",
            &[Arg::U64(w), Arg::U64(h), Arg::Raw(orient)],
        );
        let m = section.page.margins();
        xml.fill(
            "<w:pgMar w:top=\"\0\" w:right=\"\0\" w:bottom=\"\0\" w:left=\"\0\" w:header=\"\0\" w:footer=\"\0\" w:gutter=\"\0\"/>",
            &[
                Arg::I64(signed_twips(m.top)),
                Arg::U64(twips(m.right)),
                Arg::I64(signed_twips(m.bottom)),
                Arg::U64(twips(m.left)),
                Arg::U64(twips(m.header)),
                Arg::U64(twips(m.footer)),
                Arg::U64(twips(m.gutter)),
            ],
        );
        if section.numbering.start.is_some() || section.numbering.format.is_some() {
            xml.raw("<w:pgNumType");
            if let Some(fmt) = section.numbering.format.as_deref() {
                attr(xml, "w:fmt", Arg::Esc(fmt));
            }
            if let Some(start) = section.numbering.start {
                attr(xml, "w:start", Arg::U64(u64::from(start)));
            }
            xml.raw("/>");
        }
        match &section.columns.columns {
            src::Columns::Equal { count, gap } => {
                if count.get() > 1 || *gap != src::Length::twips(720) || section.columns.separator {
                    xml.raw("<w:cols");
                    attr(xml, "w:num", Arg::U64(u64::from(count.get())));
                    attr(xml, "w:space", Arg::U64(twips(*gap)));
                    if section.columns.separator {
                        xml.raw(" w:sep=\"1\"");
                    }
                    xml.raw("/>");
                }
            }
            src::Columns::Custom { columns } => {
                xml.raw("<w:cols");
                attr(xml, "w:num", Arg::U64(columns.get().len() as u64));
                if section.columns.separator {
                    xml.raw(" w:sep=\"1\"");
                }
                xml.raw(" w:equalWidth=\"0\">");
                for col in columns.get() {
                    xml.raw("<w:col");
                    attr(xml, "w:w", Arg::U64(twips(col.width.get())));
                    attr(xml, "w:space", Arg::U64(twips(col.gap_after)));
                    xml.raw("/>");
                }
                xml.raw("</w:cols>");
            }
            _ => self.style_loss = true,
        }
        let valign = match section.vertical_align {
            src::VerticalAlign::Center => Some("center"),
            src::VerticalAlign::Both => Some("both"),
            src::VerticalAlign::Bottom => Some("bottom"),
            _ => None,
        };
        if let Some(valign) = valign {
            empty_val(xml, "w:vAlign", Arg::Raw(valign));
        }
        if section.title_page {
            xml.raw("<w:titlePg/>");
        }
        if let Some(grid) = section.line_grid {
            xml.raw("<w:docGrid w:type=\"lines\"");
            attr(xml, "w:linePitch", Arg::U64(twips(grid.line_pitch)));
            xml.raw("/>");
        }
        xml.raw("</w:sectPr>");
    }

    #[inline(never)]
    fn blocks(
        &mut self,
        xml: &mut Xml,
        items: &[src::Content],
        depth: usize,
        sect_pr: Option<&str>,
        rels: &mut Rels,
    ) -> Result<()> {
        if depth >= 64 {
            return Err(unsupported().into());
        }
        for item in items {
            match *item {
                src::Content::Para { para } => {
                    self.paragraph(xml, self.scene.para(para), sect_pr, rels)?;
                }
                src::Content::Table { table } => {
                    self.table(xml, table, depth, rels)?;
                }
                _ => return Err(unsupported().into()),
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn table(
        &mut self,
        xml: &mut Xml,
        table_id: src::TableId,
        depth: usize,
        rels: &mut Rels,
    ) -> Result<()> {
        let source = self.scene.table(table_id);
        self.style_loss = true;
        let grid: Vec<u64> = source.grid().iter().copied().map(twips).collect();
        if grid.len() > 63 {
            return Err(unsupported().into());
        }
        let sum = grid.iter().copied().fold(0_u64, u64::saturating_add);
        xml.fill(
            "<w:tbl><w:tblPr><w:tblW w:w=\"\0\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid>",
            &[Arg::U64(sum)],
        );
        for &w in &grid {
            xml.raw("<w:gridCol");
            attr(xml, "w:w", Arg::U64(w));
            xml.raw("/>");
        }
        xml.raw("</w:tblGrid>");
        let mut by_row: Vec<Vec<(usize, &src::Cell)>> = vec![Vec::new(); source.rows().len()];
        for (idx, cell) in source.cells().iter().enumerate() {
            by_row
                .get_mut(cell.row as usize)
                .ok_or_else(unsupported)?
                .push((idx, cell));
        }
        let ctx = TableCtx {
            id: table_id,
            grid: &grid,
            depth,
        };
        let mut carried: Vec<(u32, u32, u32)> = Vec::new();
        let grid_cols = grid.len() as u32;
        for (row, mut cells) in source.rows().iter().zip(by_row) {
            cells.sort_by_key(|(_, cell)| cell.col);
            let first_col = cells
                .first()
                .map(|(_, c)| c.col)
                .into_iter()
                .chain(carried.first().map(|&(s, _, _)| s))
                .min();
            let last_end = cells
                .last()
                .map(|(_, c)| c.col.saturating_add(c.cols.get()))
                .into_iter()
                .chain(carried.last().map(|&(s, span, _)| s.saturating_add(span)))
                .max();
            let grid_before = first_col.unwrap_or(0);
            let grid_after = last_end.map_or(0, |end| grid_cols.saturating_sub(end));
            xml.raw("<w:tr>");
            let has_tr_pr = grid_before > 0
                || grid_after > 0
                || row.header
                || row.cant_split
                || !matches!(row.height, src::RowHeight::Auto);
            if has_tr_pr {
                xml.raw("<w:trPr>");
                if grid_before > 0 {
                    let w_before: u64 = grid
                        .get(..grid_before as usize)
                        .map_or(0, |s| s.iter().copied().sum());
                    empty_val(xml, "w:gridBefore", Arg::U64(u64::from(grid_before)));
                    xml.raw("<w:wBefore");
                    attr(xml, "w:w", Arg::U64(w_before));
                    xml.raw(" w:type=\"dxa\"/>");
                }
                if grid_after > 0 {
                    let end = grid_cols.saturating_sub(grid_after) as usize;
                    let w_after: u64 = grid.get(end..).map_or(0, |s| s.iter().copied().sum());
                    empty_val(xml, "w:gridAfter", Arg::U64(u64::from(grid_after)));
                    xml.raw("<w:wAfter");
                    attr(xml, "w:w", Arg::U64(w_after));
                    xml.raw(" w:type=\"dxa\"/>");
                }
                if row.cant_split {
                    xml.raw("<w:cantSplit/>");
                }
                match row.height {
                    src::RowHeight::AtLeast { length } => {
                        xml.raw("<w:trHeight");
                        attr(xml, "w:val", Arg::U64(twips(length)));
                        xml.raw(" w:hRule=\"atLeast\"/>");
                    }
                    src::RowHeight::Exact { length } => {
                        xml.raw("<w:trHeight");
                        attr(xml, "w:val", Arg::U64(twips(length)));
                        xml.raw(" w:hRule=\"exact\"/>");
                    }
                    _ => {}
                }
                if row.header {
                    xml.raw("<w:tblHeader/>");
                }
                xml.raw("</w:trPr>");
            }
            if cells.is_empty() && carried.is_empty() {
                xml.raw("<w:tc><w:tcPr><w:tcW");
                attr(xml, "w:w", Arg::U64(sum));
                xml.raw(" w:type=\"dxa\"/>");
                if grid_cols > 1 {
                    empty_val(xml, "w:gridSpan", Arg::U64(u64::from(grid_cols)));
                }
                xml.raw("</w:tcPr><w:p/></w:tc></w:tr>");
                continue;
            }
            let mut row_cells = cells.into_iter().peekable();
            let mut next_carried = Vec::new();
            for &(start, span, left) in &carried {
                while let Some(&(idx, cell)) = row_cells.peek() {
                    if cell.col >= start {
                        break;
                    }
                    row_cells.next();
                    self.write_cell(xml, &ctx, idx, cell, rels, &mut next_carried)?;
                }
                let width: u64 = grid
                    .get(start as usize..(start + span) as usize)
                    .map_or(0, |s| s.iter().copied().sum());
                xml.raw("<w:tc><w:tcPr><w:tcW");
                attr(xml, "w:w", Arg::U64(width));
                xml.raw(" w:type=\"dxa\"/>");
                if span > 1 {
                    empty_val(xml, "w:gridSpan", Arg::U64(u64::from(span)));
                }
                xml.raw("<w:vMerge/></w:tcPr><w:p/></w:tc>");
                if left > 1 {
                    let pos = next_carried.partition_point(|&(s, _, _)| s <= start);
                    next_carried.insert(pos, (start, span, left - 1));
                }
            }
            for (idx, cell) in row_cells {
                self.write_cell(xml, &ctx, idx, cell, rels, &mut next_carried)?;
            }
            carried = next_carried;
            xml.raw("</w:tr>");
        }
        xml.raw("</w:tbl>");
        Ok(())
    }

    #[inline(never)]
    fn write_cell(
        &mut self,
        xml: &mut Xml,
        ctx: &TableCtx<'_>,
        cell_idx: usize,
        cell: &src::Cell,
        rels: &mut Rels,
        next_carried: &mut Vec<(u32, u32, u32)>,
    ) -> Result<()> {
        let story = self
            .scene
            .cell_story(ctx.id, cell_idx as u32)
            .ok_or_else(unsupported)?;
        let cols = cell.cols.get();
        let rows = cell.rows.get();
        let width: u64 = ctx
            .grid
            .get(cell.col as usize..(cell.col + cols) as usize)
            .map_or(0, |s| s.iter().copied().sum());
        xml.raw("<w:tc><w:tcPr><w:tcW");
        attr(xml, "w:w", Arg::U64(width));
        xml.raw(" w:type=\"dxa\"/>");
        if cols > 1 {
            empty_val(xml, "w:gridSpan", Arg::U64(u64::from(cols)));
        }
        if rows > 1 {
            xml.raw("<w:vMerge w:val=\"restart\"/>");
            let pos = next_carried.partition_point(|&(s, _, _)| s <= cell.col);
            next_carried.insert(pos, (cell.col, cols, rows - 1));
        }
        xml.raw("</w:tcPr>");
        let items = self.scene.story(story).items();
        self.blocks(xml, items, ctx.depth + 1, None, rels)?;
        if items.is_empty() || matches!(items.last(), Some(src::Content::Table { .. })) {
            xml.raw("<w:p/>");
        }
        xml.raw("</w:tc>");
        Ok(())
    }

    #[inline(never)]
    fn styles_xml(&self) -> Result<Vec<u8>> {
        let mut xml = self.budget.xml();
        xml.fill(
            "\0<w:styles xmlns:w=\"\0\"><w:docDefaults><w:rPrDefault><w:rPr/></w:rPrDefault><w:pPrDefault><w:pPr/></w:pPrDefault></w:docDefaults></w:styles>",
            &[Arg::Raw(DECL), Arg::Raw(W)],
        );
        Ok(xml.into_string()?.into_bytes())
    }

    #[inline(never)]
    fn settings_xml(&self) -> Result<Vec<u8>> {
        let s = self.scene.settings();
        let compat = match s.compatibility_mode.unwrap_or(12) {
            0..=12 => 12_u64,
            13..=14 => 14,
            _ => 15,
        };
        let mut xml = self.budget.xml();
        xml.fill(
            "\0<w:settings xmlns:w=\"\0\">",
            &[Arg::Raw(DECL), Arg::Raw(W)],
        );
        if s.mirror_margins {
            xml.raw("<w:mirrorMargins/>");
        }
        empty_val(&mut xml, "w:defaultTabStop", Arg::U64(twips(s.default_tab)));
        if s.even_and_odd_headers {
            xml.raw("<w:evenAndOddHeaders/>");
        }
        xml.fill(
            "<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"\0\"/></w:compat></w:settings>",
            &[Arg::U64(compat)],
        );
        Ok(xml.into_string()?.into_bytes())
    }

    #[inline(never)]
    fn fonts_xml(&self) -> Result<Vec<u8>> {
        let mut xml = self.budget.xml();
        xml.fill("\0<w:fonts xmlns:w=\"\0\">", &[Arg::Raw(DECL), Arg::Raw(W)]);
        for &name in &self.fonts {
            xml.raw("<w:font");
            attr(&mut xml, "w:name", Arg::Esc(name));
            xml.raw("/>");
        }
        xml.raw("</w:fonts>");
        Ok(xml.into_string()?.into_bytes())
    }

    #[inline(never)]
    fn content_types_xml(&self) -> Result<Vec<u8>> {
        let mut xml = self.budget.xml();
        xml.fill(
            "\0<Types xmlns=\"\0\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>",
            &[Arg::Raw(DECL), Arg::Raw(CT_NS)],
        );
        for part in &self.parts {
            if part.content_type.is_empty() {
                continue;
            }
            xml.fill(
                "<Override PartName=\"/\0\" ContentType=\"\0\0\"/>",
                &[
                    Arg::Esc(&part.name),
                    Arg::Raw(WORD_CT),
                    Arg::Raw(part.content_type),
                ],
            );
        }
        xml.raw("</Types>");
        Ok(xml.into_string()?.into_bytes())
    }
}
