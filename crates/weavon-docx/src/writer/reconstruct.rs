use super::{Context, Pandoc, Result, archive_timestamp, package, parse_err};
use weavon_core::Diagnostic;
use weavon_scene::{self as src, SceneContext as _};
use weavon_scene_docx::{
    self as out,
    units::{HalfPoints, SignedTwips, Twips},
};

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
    let mut model = out::SceneDoc::default();
    let settings = scene.settings();
    model.settings.mirror_margins = settings.mirror_margins;
    model.settings.even_and_odd_headers = settings.even_and_odd_headers;
    model.settings.default_tab = twips(settings.default_tab);
    model.settings.layout_rules = match settings.compatibility_mode.unwrap_or(12) {
        0..=12 => out::LayoutRules::Word2007,
        13..=14 => out::LayoutRules::Word2010,
        _ => out::LayoutRules::Word2013,
    };
    let mut adapter = Adapter {
        scene,
        style_loss: false,
    };
    for (index, section) in scene.sections().iter().enumerate() {
        context.check_deadline()?;
        let src::SectionKind::Word { section } = &section.kind else {
            return Err(unsupported().into());
        };
        let id = scene.section_id(index).ok_or_else(unsupported)?;
        let range = scene.section_body(id);
        let items = scene
            .story(scene.body())
            .items()
            .get(range.start as usize..range.end as usize)
            .ok_or_else(unsupported)?;
        let mut target = out::Section::default();
        let props = &mut target.props;
        let size = section.page.size();
        props.page = out::PageSize::new(
            twips(size.width.get()).get(),
            twips(size.height.get()).get(),
        );
        let m = section.page.margins();
        props.margins = out::Margins {
            top: signed(m.top),
            bottom: signed(m.bottom),
            left: twips(m.left),
            right: twips(m.right),
            header: twips(m.header),
            footer: twips(m.footer),
            gutter: twips(m.gutter),
            gutter_at_top: false,
        };
        props.title_page = section.title_page;
        props.page_numbers.start = section.numbering.start;
        props.start = match section.start {
            src::SectionStart::Continuous => out::SectionStart::Continuous,
            src::SectionStart::EvenPage => out::SectionStart::EvenPage,
            src::SectionStart::OddPage => out::SectionStart::OddPage,
            _ => out::SectionStart::NextPage,
        };
        props.grid = section.line_grid.map(|grid| out::LineGrid {
            kind: out::GridKind::Lines,
            line_pitch: twips(grid.line_pitch),
            char_space: 0,
        });
        props.headers = adapter.headers(&section.headers)?;
        props.footers = adapter.headers(&section.footers)?;
        target.blocks = adapter.blocks(items, 0)?;
        model.sections.push(target);
    }
    if adapter.style_loss {
        context.emit_diagnostic(Diagnostic::warning("docx-reconstructed-style","The reconstructed file uses resolved formatting in place of source styles, borders and shading."));
    }
    let model = out::decompile(model, &out::SceneFitTable::default());
    let out::Route::Scene(job) = out::route(out::WriteMode::NativeScene, Some(&model), true) else {
        return Err(unsupported().into());
    };
    let package = job
        .write(&out::EmitOptions {
            max_part_bytes: context.limits.max_archive_size as usize,
            ..Default::default()
        })
        .map_err(|error| parse_err(&error.to_string()))?;
    let stamp = archive_timestamp(context);
    package::write_entries(package.entries(), context, stamp)
}

fn unsupported() -> weavon_core::Error {
    parse_err(
        "The Word source contains content that cannot be reconstructed. Use the original DOCX package to preserve it.",
    )
}
fn twips(value: src::Length) -> Twips {
    Twips::new((value.half_emu() / 1270).min(u64::from(u32::MAX)) as u32)
}
fn signed(value: src::SignedLength) -> SignedTwips {
    SignedTwips::new(
        (value.half_emu() / 1270).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
    )
}
fn space(value: src::Space) -> out::Space {
    match value {
        src::Space::Abs { length } => out::Space::Twips(twips(length)),
        src::Space::Lines { lines } => out::Space::Lines(Twips::new(lines.get())),
        _ => out::Space::Auto,
    }
}

struct Adapter<'a> {
    scene: &'a src::SceneDoc,
    style_loss: bool,
}
impl Adapter<'_> {
    fn headers(&mut self, set: &src::HeaderSet) -> Result<out::HeaderSet> {
        let mut story = |id| self.blocks(self.scene.story(id).items(), 0);
        Ok(out::HeaderSet {
            first: set.first.map(&mut story).transpose()?,
            even: set.even.map(&mut story).transpose()?,
            default: set.default.map(story).transpose()?,
        })
    }
    fn blocks(&mut self, items: &[src::Content], depth: usize) -> Result<Vec<out::Block>> {
        if depth >= 64 {
            return Err(unsupported().into());
        }
        let mut blocks = Vec::with_capacity(items.len());
        for item in items {
            blocks.push(match *item {
                src::Content::Para { para } => {
                    out::Block::Paragraph(self.paragraph(self.scene.para(para))?)
                }
                src::Content::Table { table } => {
                    let source = self.scene.table(table);
                    self.style_loss = true;
                    let mut target = out::Table {
                        grid: out::Grid::Widths(source.grid().iter().copied().map(twips).collect()),
                        ..Default::default()
                    };
                    for row in source.rows() {
                        target.rows.push(out::Row {
                            header: row.header,
                            keep_whole: row.cant_split,
                            height: match row.height {
                                src::RowHeight::AtLeast { length } => {
                                    out::RowHeight::AtLeast(twips(length))
                                }
                                src::RowHeight::Exact { length } => {
                                    out::RowHeight::Exact(twips(length))
                                }
                                _ => out::RowHeight::Auto,
                            },
                            cells: Vec::new(),
                        });
                    }
                    for (index, cell) in source.cells().iter().enumerate() {
                        let story = self
                            .scene
                            .cell_story(table, index as u32)
                            .ok_or_else(unsupported)?;
                        let mut out = out::Cell::new(
                            self.blocks(self.scene.story(story).items(), depth + 1)?,
                        );
                        out.columns = u16::try_from(cell.cols.get()).map_err(|_| unsupported())?;
                        out.rows = u16::try_from(cell.rows.get()).map_err(|_| unsupported())?;
                        target
                            .rows
                            .get_mut(cell.row as usize)
                            .ok_or_else(unsupported)?
                            .cells
                            .push(out);
                    }
                    out::Block::Table(target)
                }
                _ => return Err(unsupported().into()),
            });
        }
        Ok(blocks)
    }
    fn paragraph(&mut self, para: &src::Paragraph) -> Result<out::Paragraph> {
        let p = self.scene.para_format(para.format);
        let mut target = out::Paragraph::default();
        if para.list.is_some() || para.revision.is_some() {
            return Err(unsupported().into());
        }
        self.style_loss |=
            para.style.is_some() || p.shading.is_some() || p.borders != Default::default();
        let props = &mut target.props;
        props.keep_lines = Some(p.keep_lines);
        props.keep_next = Some(p.keep_next);
        props.page_break_before = Some(p.page_break_before);
        props.widow_control = Some(p.widow_control);
        props.space_before = Some(space(p.space_before));
        props.space_after = Some(space(p.space_after));
        props.contextual_spacing = Some(p.contextual_spacing);
        let indent = |i| {
            if let src::Indent::Abs { length } = i {
                Some(signed(length))
            } else {
                None
            }
        };
        props.indent_start = indent(p.start);
        props.indent_end = indent(p.end);
        props.indent_first = indent(p.first_line);
        props.line = Some(match p.line {
            src::LineSpacing::Auto { lines } => out::LineSpacing::Multiple(Twips::new(lines.get())),
            src::LineSpacing::Exact { length } => out::LineSpacing::Exact(twips(length.get())),
            src::LineSpacing::AtLeast { length } => out::LineSpacing::AtLeast(twips(length)),
            _ => out::LineSpacing::SINGLE,
        });
        props.align = Some(match p.align {
            src::Align::Center => out::Align::Center,
            src::Align::End => out::Align::End,
            src::Align::Both => out::Align::Justify,
            src::Align::Distribute => out::Align::Distribute,
            _ => out::Align::Start,
        });
        let mut link = None;
        let mut field: Option<out::Field> = None;
        for run in &para.runs {
            if run.revision.is_some() {
                return Err(unsupported().into());
            }
            let format = self.scene.run_format(run.format);
            let inline = match &run.kind {
                src::RunKind::Text { text } => {
                    out::Inline::formatted(text.to_string(), self.run(format))
                }
                src::RunKind::Tab => out::Inline::text("\t"),
                src::RunKind::Break { kind } => out::Inline::Break(match kind {
                    src::BreakKind::Page => out::BreakKind::Page,
                    src::BreakKind::Column => out::BreakKind::Column,
                    _ => out::BreakKind::Line,
                }),
                src::RunKind::HyperlinkStart { target: dest } if link.is_none() => {
                    let dest = match dest {
                        src::LinkTarget::External { url } => out::LinkTarget::Url(url.to_string()),
                        src::LinkTarget::Bookmark { name } => {
                            out::LinkTarget::Bookmark(name.to_string())
                        }
                        _ => return Err(unsupported().into()),
                    };
                    link = Some((dest, target.content.len()));
                    continue;
                }
                src::RunKind::HyperlinkEnd => {
                    let (dest, start) = link.take().ok_or_else(unsupported)?;
                    out::Inline::Link {
                        target: dest,
                        content: target.content.split_off(start),
                    }
                }
                src::RunKind::FieldBegin { instruction, .. } if field.is_none() => {
                    field = Some(out::Field {
                        instruction: instruction.to_string(),
                        result: Vec::new(),
                    });
                    continue;
                }
                src::RunKind::FieldSeparate if field.is_some() => continue,
                src::RunKind::FieldEnd => out::Inline::Field(field.take().ok_or_else(unsupported)?),
                _ => return Err(unsupported().into()),
            };
            if let Some(f) = &mut field {
                let out::Inline::Run(run) = inline else {
                    return Err(unsupported().into());
                };
                f.result.push(run);
            } else {
                target.content.push(inline);
            }
        }
        if link.is_some() || field.is_some() {
            return Err(unsupported().into());
        }
        Ok(target)
    }
    fn run(&self, r: &src::RunFormat) -> out::RunProps {
        let name = |font| self.scene.font(font).name.to_string();
        let mut props = out::RunProps::default().with_size(HalfPoints::new(
            (r.size.get().half_emu() / 12700).min(u64::from(u16::MAX)) as u16,
        ));
        props.font = r.fonts.ascii.map(name);
        props.font_high_ansi = r.fonts.h_ansi.map(name);
        props.font_east_asia = r.fonts.east_asia.map(name);
        props.font_complex = r.fonts.cs.map(name);
        props.bold = Some(r.bold);
        props.italic = Some(r.italic);
        props.caps = Some(r.caps);
        props.small_caps = Some(r.small_caps);
        props.hidden = Some(r.hidden);
        props.letter_spacing = Some(signed(r.spacing));
        if let src::ColorRef::Rgb { color } = r.color {
            props.color = Some(out::units::Color::Rgb(out::units::Rgb(
                color.r, color.g, color.b,
            )));
        }
        props
    }
}
