use std::num::NonZeroU32;

use weavon_ast::Text;
use weavon_pptx_scene::color as c;
use weavon_pptx_scene::scene as p;
use weavon_scene::*;

mod format;

use format::*;

type Result<T> = std::result::Result<T, SceneError>;

pub(super) fn add(b: &mut SceneBuilder, deck: &p::SlideScene) -> Result<()> {
    Adder { b, inherited: true }.deck(deck)
}

struct Adder<'a> {
    b: &'a mut SceneBuilder,
    inherited: bool,
}

impl Adder<'_> {
    #[inline(never)]
    fn deck(mut self, deck: &p::SlideScene) -> Result<()> {
        let mut themes = Vec::new();
        for theme in &deck.themes {
            let colors = c::ThemeColor::ALL.map(|color| rgb(theme.colors.get(color)));
            let mut new = Theme::new(text(&theme.name), ThemeColors::new(colors));
            new.major = self.fonts(&theme.major)?;
            new.minor = self.fonts(&theme.minor)?;
            themes.push(self.b.theme(new)?);
        }
        let mut masters = Vec::new();
        for master in &deck.masters {
            let mut new = SlideMaster::default();
            new.name = text(&master.name);
            new.theme = master.theme.and_then(|theme| themes.get(theme).copied());
            new.background = background(&master.background);
            new.shapes = self.shapes(&master.shapes)?;
            masters.push(self.b.slide_master(new)?);
        }
        let mut layouts = Vec::new();
        for layout in &deck.layouts {
            let master = layout.master.and_then(|master| masters.get(master));
            let Some(master) = master else {
                layouts.push(None);
                continue;
            };
            let mut new = SlideLayout::new(*master);
            new.name = text(&layout.name);
            new.background = background(&layout.background);
            new.shapes = self.shapes(&layout.shapes)?;
            new.hide_master_shapes = layout.hide_master_shapes;
            layouts.push(Some(self.b.slide_layout(new)?));
        }
        let width = PositiveLength::new(length(deck.size.width()));
        let height = PositiveLength::new(length(deck.size.height()));
        let size = width.zip(height).map(|(w, h)| PageSize::new(w, h));
        self.inherited = false;
        for slide in &deck.slides {
            let layout = slide.layout.and_then(|layout| layouts.get(layout));
            let mut new = SlideSection::default();
            new.size = size;
            new.base = layout
                .copied()
                .flatten()
                .map_or(SlideBase::None, |layout| SlideBase::Layout { layout });
            new.background = background(&slide.background);
            new.shapes = self.shapes(&slide.shapes)?;
            new.hide_base_shapes = slide.hide_base_shapes;
            new.hidden = slide.hidden;
            if let Some(notes) = &slide.notes {
                let story = self.b.slide_notes()?;
                self.paragraphs(story, notes)?;
                new.notes = Some(story);
            }
            let section = Section::new(SectionKind::Slide { slide: new });
            self.b.end_section(section)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn shapes(&mut self, shapes: &[p::Drawing]) -> Result<Vec<DrawingId>> {
        let mut ids = Vec::new();
        for shape in shapes {
            let mut floating = Floating::default();
            floating.position.h = HPos::Offset {
                from: HRef::Page,
                by: signed(shape.offset.x),
            };
            floating.position.v = VPos::Offset {
                from: VRef::Page,
                by: signed(shape.offset.y),
            };
            floating.wrap = Wrap::None { behind: false };
            floating.allow_overlap = true;
            ids.push(self.drawing(shape, DrawingPlacement::Floating { floating })?);
        }
        Ok(ids)
    }

    #[inline(never)]
    fn drawing(&mut self, source: &p::Drawing, placement: DrawingPlacement) -> Result<DrawingId> {
        let extent = Extent::new(length(source.size.width()), length(source.size.height()));
        let mut drawing = Drawing::new(placement, extent, content(&source.content));
        drawing.rotation = rotation(source.rotation);
        drawing.flip.horizontal = source.flip.horizontal;
        drawing.flip.vertical = source.flip.vertical;
        drawing.placeholder = source
            .placeholder
            .map(|place| Placeholder::new(placeholder_kind(place.kind), place.index));
        if let p::Content::Group { child_origin, .. } = &source.content {
            drawing.child_origin = point(*child_origin);
        }
        let (id, story) = self.b.drawing(self.b.body(), drawing)?;
        match (&source.content, story) {
            (p::Content::TextBox { paragraphs, .. }, Some(story)) => {
                self.paragraphs(story, paragraphs)?;
            }
            (p::Content::Table { table }, Some(story)) => {
                self.table(story, table)?;
            }
            (p::Content::Group { children, .. }, _) => {
                for child in children {
                    let offset = Extent::new(length(child.offset.x), length(child.offset.y));
                    self.drawing(child, DrawingPlacement::InGroup { group: id, offset })?;
                }
            }
            _ => {}
        }
        Ok(id)
    }

    #[inline(never)]
    fn table(&mut self, story: StoryId, table: &p::Table) -> Result<()> {
        let grid = table.columns.iter().map(|width| length(*width)).collect();
        let rows = table.rows.iter().enumerate().map(|(index, height)| {
            let mut row = Row::default();
            row.height = RowHeight::AtLeast {
                length: length(*height),
            };
            row.header = table.has_header && index == 0;
            row
        });
        let cells = table.cells.iter().map(|cell| {
            let mut new = Cell::new(cell.row, cell.column);
            new.rows = NonZeroU32::new(cell.row_span).unwrap_or(NonZeroU32::MIN);
            new.cols = NonZeroU32::new(cell.column_span).unwrap_or(NonZeroU32::MIN);
            new.format = cell_format(cell);
            new
        });
        let new = Table::new(
            grid,
            rows.collect(),
            cells.collect(),
            TableFormat::default(),
        )?;
        let (_, stories) = self.b.table(story, new)?;
        for (cell, story) in table.cells.iter().zip(stories) {
            self.paragraphs(story, &cell.paragraphs)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn paragraphs(&mut self, story: StoryId, paragraphs: &[p::Paragraph]) -> Result<()> {
        for paragraph in paragraphs {
            let new = self.paragraph(paragraph)?;
            self.b.para(story, new)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn paragraph(&mut self, source: &p::Paragraph) -> Result<Paragraph> {
        let format = self.b.para_format(para_format(source))?;
        let mark = self.run_format(&source.mark, source.rtl)?;
        let mut new = Paragraph::new(format, mark);
        for run in &source.runs {
            let format = self.run_format(&run.format, source.rtl)?;
            let target = run.format.link.as_ref().map(link_target);
            let is_link = target.is_some();
            let mut add = |kind| new.runs.push(Run::new(kind, format));
            if let Some(target) = target {
                add(RunKind::HyperlinkStart { target });
            }
            match &run.kind {
                p::RunKind::Text(text) => add_text(text, &mut add),
                p::RunKind::LineBreak => add(RunKind::Break {
                    kind: BreakKind::Line,
                }),
                p::RunKind::Field { kind, text } => {
                    let is_page = *kind == p::FieldKind::SlideNumber && self.inherited;
                    let (instruction, kind) = if is_page {
                        ("PAGE", FieldKind::Page)
                    } else {
                        ("", FieldKind::Other)
                    };
                    add(RunKind::FieldBegin {
                        instruction: Text::from(instruction),
                        kind,
                    });
                    add(RunKind::FieldSeparate);
                    add_text(text, &mut add);
                    add(RunKind::FieldEnd);
                }
            }
            if is_link {
                add(RunKind::HyperlinkEnd);
            }
        }
        if let Some(label) = &source.label {
            new.list = Some(self.label(source, label, format)?);
        }
        Ok(new)
    }

    /// The text of a label is complete. Its list definition has one format
    /// for all levels, and it holds the look of the label.
    #[inline(never)]
    fn label(
        &mut self,
        source: &p::Paragraph,
        label: &p::Label,
        para: ParaFormatId,
    ) -> Result<ListMark> {
        let first = source.runs.first().map_or(&source.mark, |run| &run.format);
        let look = p::RunFormat {
            size: label.size,
            paint: label.paint,
            fonts: p::Fonts {
                latin: label.font.clone(),
                east_asian: label.font.clone(),
                complex: label.font.clone(),
            },
            underline: p::Underline::None,
            link: None,
            ..first.clone()
        };
        let format = self.run_format(&look, source.rtl)?;
        let mut level = LevelDef::new(text(&label.text), format, para);
        level.number_format = match label.number {
            None => NumberFormat::Bullet,
            Some((style, _)) => NumberFormat::Other {
                name: text(style.name()),
            },
        };
        level.start = label.number.map_or(1, |(_, value)| value);
        let def = self
            .b
            .list_def(ListDef::new(std::array::from_fn(|_| level.clone())))?;
        let list = self.b.list(ListInstance::new(def))?;
        let level = ListLevel::new(source.level).unwrap_or_default();
        Ok(ListMark::new(ListRef::new(list, level), text(&label.text)))
    }

    #[inline(never)]
    fn run_format(&mut self, source: &p::RunFormat, rtl: bool) -> Result<RunFormatId> {
        let mut new = RunFormat::default();
        new.fonts = self.fonts(&source.fonts)?;
        new.size = PositiveLength::new(Length::hundredth_points(source.size.get()))
            .unwrap_or(PositiveLength::MIN);
        new.size_cs = new.size;
        new.color = color(source.paint);
        new.highlight = source.highlight.map(|paint| rgb(paint.color.rgb()));
        new.bold = source.bold;
        new.italic = source.italic;
        new.caps = source.caps == p::Caps::All;
        new.small_caps = source.caps == p::Caps::Small;
        new.strike = match source.strike {
            p::Strike::None => Strike::None,
            p::Strike::Single => Strike::Single,
            p::Strike::Double => Strike::Double,
        };
        new.underline = underline(source.underline);
        new.baseline = match source.baseline.get() {
            0 => Baseline::Normal,
            1.. => Baseline::Super,
            _ => Baseline::Sub,
        };
        new.spacing = signed(source.spacing);
        new.rtl = rtl;
        new.lang.latin = source.language.as_deref().map(text);
        self.b.run_format(new)
    }

    #[inline(never)]
    fn fonts(&mut self, source: &p::Fonts) -> Result<FontSet> {
        let mut font = |name: &Option<String>| {
            let face = name.as_deref().map(|name| FontFace::new(text(name)));
            face.map(|face| self.b.font(face)).transpose()
        };
        let mut new = FontSet::default();
        new.ascii = font(&source.latin)?;
        new.h_ansi = new.ascii;
        new.east_asia = font(&source.east_asian)?;
        new.cs = font(&source.complex)?;
        Ok(new)
    }
}
