//! The pages of presentations.
//!
//! Each slide is one page of a fixed size. The shapes of the slide have their
//! places in the file, so this layout only wraps the text in each shape.

mod flow;
pub(crate) mod outline;
pub(crate) mod paint;
pub(crate) mod stage;
pub(crate) mod text;

use std::collections::HashSet;

use weavon_ast::Pandoc;
use weavon_core::Context;
use weavon_scene::tree::NodeKind;
use weavon_scene::{
    CellText, Content, DrawingContent, DrawingId, DrawingPlacement, Flip, FontSet, HAlign, HPos,
    PlaceholderKind, RunFormatId, RunKind, SceneDoc, SectionId, ShapeFormat, SheetSection,
    SlideSection, StoryId, TextBoxFormat, TextFit, VAlign, VPos, VerticalAlign, WritingMode,
};

use crate::PdfResult as Result;
use crate::display::Canvas;
use crate::font::Fonts;
use crate::graphics::Graphics;
use crate::layout::Rendered;
use crate::sheets;
use crate::tags::{Attributes, Mark};
use outline::{Outline, degrees};
use stage::{Area, Stage, points, signed_points};
use text::{Fit, Tagging};

/// The size of a slide that has no size, in points (4:3).
const DEFAULT_SIZE: (f64, f64) = (720.0, 540.0);
/// The size of the page of a workbook that shows nothing, in points.
const EMPTY_PAGE: (f64, f64) = (612.0, 792.0);
/// The most groups inside each other that the layout draws.
const MAX_GROUP_DEPTH: usize = 32;

/// Returns `true` when `scene` has pages that [`render_scene_sections`] draws.
pub fn has_scene_sections(scene: &SceneDoc) -> bool {
    section_ids(scene).any(|id| is_shown(scene, id))
}

/// Returns `true` when the blocks of `doc` are the blocks that the reader made
/// from `scene`. The comparison stops at `max_bytes` bytes of memory.
pub fn unchanged_scene(scene: &SceneDoc, doc: &Pandoc, max_bytes: u64) -> bool {
    let linked = weavon_align::link(scene, doc, max_bytes);
    let source = scene
        .mirror()
        .iter()
        .filter(|node| node.kind != NodeKind::Meta)
        .map(|node| &node.key);
    let now = linked
        .nodes()
        .iter()
        .filter(|node| node.kind() != NodeKind::Meta)
        .map(|node| &node.key);
    source.eq(now)
}

/// Lays out each sheet and each slide of `scene`, in the order of the file.
/// `doc` is a document for which [`unchanged_scene`] returns `true`.
///
/// The page sizes, the margins, the headers and the scale come from the file.
/// A hidden sheet and a hidden slide have no page. The layout returns an error
/// when the document needs more than `max_pages` pages.
pub fn render_scene_sections(
    scene: &SceneDoc,
    doc: &Pandoc,
    fonts: Fonts,
    canvas: Canvas,
    graphics: &mut dyn Graphics,
    max_pages: usize,
    context: &mut Context,
) -> Result<Rendered> {
    let shown: Vec<SectionId> = section_ids(scene)
        .filter(|id| is_shown(scene, *id))
        .collect();
    let mut stage = Stage::new(scene, fonts, canvas, graphics, max_pages, context);
    let mut links = sheets::cell_links(&mut stage, doc);
    // A plan of all pages comes first, because a footer can show the number of
    // all pages.
    let mut plans = Vec::with_capacity(shown.len());
    let mut total = 0;
    for id in shown {
        let plan = match (scene.sheet(id), scene.slide(id)) {
            (Some(sheet), _) => {
                stage.context.check_deadline()?;
                Plan::Sheet(Box::new(sheets::plan(
                    &mut stage,
                    sheet,
                    links.remove(&id).unwrap_or_default(),
                )?))
            }
            (_, Some(slide)) => Plan::Slide(slide),
            _ => continue,
        };
        total += plan.pages();
        stage.check_pages(total)?;
        plans.push(plan);
    }
    stage.page_count = total as u64;
    if total == 0 {
        // A PDF file needs a page, also for a workbook without a value.
        stage.open_page(EMPTY_PAGE.0, EMPTY_PAGE.1)?;
        stage.close_page()?;
    }
    for plan in &plans {
        match plan {
            Plan::Sheet(plan) => sheets::draw(&mut stage, plan)?,
            Plan::Slide(slide) => draw_slide(&mut stage, slide)?,
        }
    }
    Ok(stage.finish())
}

/// The text and the font names of a scene, for the search of its fonts.
#[derive(Debug, Default)]
pub struct SceneText {
    /// All text of the scene.
    pub text: String,
    /// The names of the fonts of the text, each one time.
    pub families: Vec<String>,
}

impl SceneText {
    /// Reads the shown text of `scene`.
    pub fn of(scene: &SceneDoc) -> Self {
        let mut out = Self::default();
        let mut fonts = HashSet::new();
        let mut formats = HashSet::new();
        let mut add = |out: &mut Self, text: &str, format: Option<RunFormatId>| {
            out.text.push_str(text);
            out.text.push(' ');
            let Some(format) = format.filter(|format| formats.insert(*format)) else {
                return;
            };
            let FontSet {
                ascii,
                h_ansi,
                east_asia,
                ..
            } = scene.run_format(format).fonts;
            for font in [ascii, h_ansi, east_asia].into_iter().flatten() {
                if fonts.insert(font) {
                    out.families.push(scene.font(font).name.to_string());
                }
            }
        };
        for item in scene
            .story_ids()
            .flat_map(|story| scene.story(story).items())
        {
            let Content::Para { para } = item else {
                continue;
            };
            let para = scene.para(*para);
            if let Some(label) = &para.list {
                add(&mut out, &label.text, None);
            }
            for run in &para.runs {
                if let RunKind::Text { text } = &run.kind {
                    add(&mut out, text, Some(run.format));
                }
            }
        }
        for sheet in section_ids(scene).filter_map(|id| shown_sheet(scene, id)) {
            for cell in sheet.grid.cells() {
                let style = cell.style.map(|style| scene.sheet_style(style).font);
                match &cell.text {
                    CellText::Plain { text } if !text.is_empty() => add(&mut out, text, style),
                    CellText::Rich { runs } => {
                        for run in runs.get() {
                            add(&mut out, &run.text, Some(run.format));
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

enum Plan<'a> {
    Sheet(Box<sheets::SheetPlan<'a>>),
    Slide(&'a SlideSection),
}

impl Plan<'_> {
    fn pages(&self) -> usize {
        match self {
            Self::Sheet(plan) => plan.pages(),
            Self::Slide(_) => 1,
        }
    }
}

fn section_ids(scene: &SceneDoc) -> impl Iterator<Item = SectionId> + '_ {
    (0..scene.sections().len()).filter_map(|index| scene.section_id(index))
}

fn shown_sheet(scene: &SceneDoc, id: SectionId) -> Option<&SheetSection> {
    scene.sheet(id).filter(|sheet| !sheet.hidden)
}

fn is_shown(scene: &SceneDoc, id: SectionId) -> bool {
    shown_sheet(scene, id).is_some() || scene.slide(id).is_some_and(|slide| !slide.hidden)
}

fn draw_slide(stage: &mut Stage, slide: &SlideSection) -> Result<()> {
    let scene = stage.scene;
    let (width, height) = slide.size.map_or(DEFAULT_SIZE, |size| {
        (points(size.width.get()), points(size.height.get()))
    });
    stage.open_page(width, height)?;
    stage.theme = scene.slide_theme(slide).map(|theme| theme.colors);
    let page = Area::new(0.0, 0.0, width, height);
    if let Some(fill) = scene.slide_background(slide) {
        stage.mark(Mark::Artifact);
        paint::fill_area(stage, page, fill)?;
    }
    let number = stage.page_number;
    let title = slide.shapes.iter().find_map(|id| {
        is_title(scene, *id)
            .then(|| scene.text_box_story(*id))
            .flatten()
            .map(|story| story_text(scene, story))
            .filter(|title| !title.trim().is_empty())
    });
    stage.outline(&title.unwrap_or_else(|| crate::text::cat_u("Slide ", number, "")));
    stage.tags.begin("Sect");
    let own: HashSet<DrawingId> = slide.shapes.iter().copied().collect();
    for id in scene.slide_shapes(slide) {
        let of_base = !own.contains(&id);
        // A placeholder of a master or a layout has only a sample text.
        if of_base && scene.drawing(id).placeholder.is_some() {
            continue;
        }
        if of_base {
            stage.tags.begin_artifact();
        }
        let result = draw_drawing(stage, id, page, 0);
        if of_base {
            stage.tags.end_artifact();
        }
        result?;
    }
    stage.tags.end();
    stage.theme = None;
    stage.page_number += 1;
    stage.close_page()
}

fn is_title(scene: &SceneDoc, id: DrawingId) -> bool {
    let kind = scene.drawing(id).placeholder.map(|place| place.kind);
    matches!(
        kind,
        Some(PlaceholderKind::Title | PlaceholderKind::CenteredTitle)
    )
}

fn story_text(scene: &SceneDoc, story: StoryId) -> String {
    let mut out = String::new();
    for item in scene.story(story).items() {
        let Content::Para { para } = item else {
            continue;
        };
        for run in &scene.para(*para).runs {
            match &run.kind {
                RunKind::Text { text } => out.push_str(text),
                RunKind::Tab | RunKind::Break { .. } => out.push(' '),
                _ => {}
            }
        }
        out.push(' ');
    }
    out
}

/// Draws a shape of a slide. `within` is the slide or the group that holds
/// the shape.
fn draw_drawing(stage: &mut Stage, id: DrawingId, within: Area, depth: usize) -> Result<()> {
    let drawing = stage.scene.drawing(id);
    let size = (points(drawing.extent.width), points(drawing.extent.height));
    let (x, y) = match &drawing.placement {
        DrawingPlacement::Floating { floating } => (
            horizontal(floating.position.h, within, size.0),
            vertical(floating.position.v, within, size.1),
        ),
        _ => (within.x, within.y),
    };
    let area = Area::new(x, y, size.0, size.1);
    draw_at(stage, id, area, drawing.flip, 0.0, depth)
}

/// Draws a shape in `area`. `flip` includes the flips of the groups around
/// the shape, and `turn` corrects the rotation for these flips.
fn draw_at(
    stage: &mut Stage,
    id: DrawingId,
    area: Area,
    flip: Flip,
    turn: f64,
    depth: usize,
) -> Result<()> {
    let drawing = stage.scene.drawing(id);
    let angle = degrees(drawing.rotation.angle) + turn;
    stage.turned(angle, area.center(), |stage| match &drawing.content {
        DrawingContent::Picture { src } => {
            draw_picture(stage, area, src, |stage| stage.image(src, area))
        }
        DrawingContent::Shape { format } => draw_shape(stage, area, format, flip),
        DrawingContent::TextBox { format } => draw_text_box(stage, id, area, format, flip),
        DrawingContent::Group if depth < MAX_GROUP_DEPTH => {
            draw_group(stage, id, area, flip, depth)
        }
        _ => Ok(()),
    })
}

fn draw_group(
    stage: &mut Stage,
    id: DrawingId,
    area: Area,
    flip: Flip,
    depth: usize,
) -> Result<()> {
    let scene = stage.scene;
    let origin = scene.drawing(id).child_origin;
    for &child in scene.group_children(id) {
        let drawing = scene.drawing(child);
        let DrawingPlacement::InGroup { offset, .. } = &drawing.placement else {
            continue;
        };
        let (w, h) = (points(drawing.extent.width), points(drawing.extent.height));
        let mut x = area.x + points(offset.width) + signed_points(origin.x);
        let mut y = area.y + points(offset.height) + signed_points(origin.y);
        let mut own = drawing.flip;
        if flip.horizontal {
            x = area.x + area.right() - x - w;
            own.horizontal ^= true;
        }
        if flip.vertical {
            y = area.y + area.bottom() - y - h;
            own.vertical ^= true;
        }
        // One mirror turns the direction of a rotation around.
        let turn = if flip.horizontal == flip.vertical {
            0.0
        } else {
            -2.0 * degrees(drawing.rotation.angle)
        };
        draw_at(stage, child, Area::new(x, y, w, h), own, turn, depth + 1)?;
    }
    Ok(())
}

fn horizontal(position: HPos, within: Area, width: f64) -> f64 {
    let free = within.w - width;
    within.x
        + match position {
            HPos::Offset { by, .. } => signed_points(by),
            HPos::Align { align, .. } => match align {
                HAlign::Center => free / 2.0,
                HAlign::Right | HAlign::Outside => free,
                _ => 0.0,
            },
            HPos::Pct { pct, .. } => within.w * f64::from(pct.get()) / 100_000.0,
            _ => 0.0,
        }
}

fn vertical(position: VPos, within: Area, height: f64) -> f64 {
    let free = within.h - height;
    within.y
        + match position {
            VPos::Offset { by, .. } => signed_points(by),
            VPos::Align { align, .. } => match align {
                VAlign::Center => free / 2.0,
                VAlign::Bottom | VAlign::Outside => free,
                _ => 0.0,
            },
            VPos::Pct { pct, .. } => within.h * f64::from(pct.get()) / 100_000.0,
            _ => 0.0,
        }
}

/// Draws a picture as a figure, or its name when it does not load.
fn draw_picture(
    stage: &mut Stage,
    area: Area,
    src: &str,
    draw: impl FnOnce(&mut Stage) -> Result<bool>,
) -> Result<()> {
    let name = paint::picture_name(src);
    let elem = stage.tags.begin("Figure");
    stage.tags.set_alt(elem, &name);
    let place = |x: f64, y: f64| {
        let point = stage.point(x, y);
        (point.inline, point.block_from_end)
    };
    let ((left, bottom), (right, top)) =
        (place(area.x, area.bottom()), place(area.right(), area.y));
    let bbox = [left, bottom, right, top];
    stage
        .tags
        .set_attributes(elem, Attributes::Placement { block: true, bbox });
    stage.mark(Mark::Content);
    let drawn = draw(stage)?;
    if !drawn {
        stage.mark(Mark::Content);
        flow::draw_note(stage, area, &name);
    }
    stage.tags.end();
    Ok(())
}

fn draw_shape(stage: &mut Stage, area: Area, format: &ShapeFormat, flip: Flip) -> Result<()> {
    let mut outline = Outline::of(&format.geometry, area.w, area.h);
    outline.flip(flip.horizontal, flip.vertical, area.w, area.h);
    let (fill, line) = (format.fill.as_ref(), format.line.as_ref());
    if let Some(src) = format.image_src() {
        return draw_picture(stage, area, src, |stage| {
            let loads = stage.image_size(src)?.is_some();
            paint::draw(stage, area, &outline, fill, line)?;
            Ok(loads)
        });
    }
    stage.mark(Mark::Artifact);
    // A shape without a paint of its own shows nothing, and a line shape
    // has no inside.
    paint::draw(stage, area, &outline, fill, line)
}

fn draw_text_box(
    stage: &mut Stage,
    id: DrawingId,
    area: Area,
    format: &TextBoxFormat,
    flip: Flip,
) -> Result<()> {
    draw_shape(stage, area, &format.shape, flip)?;
    let Some(story) = stage.scene.text_box_story(id) else {
        return Ok(());
    };
    let [left, top, right, bottom] = Outline::of(&format.shape.geometry, area.w, area.h).text;
    let insets = &format.insets;
    let x = area.x + left + points(insets.start);
    let y = area.y + top + points(insets.top);
    let w = area.right() - right - points(insets.end) - x;
    let h = area.bottom() - bottom - points(insets.bottom) - y;
    let inner = Area::new(x, y, w.max(1.0), h.max(0.0));
    let turn = match format.writing_mode {
        WritingMode::Horizontal => 0.0,
        WritingMode::TurnedLeft => 270.0,
        _ => 90.0,
    };
    // A vertical flip turns the text upside down, and no flip mirrors it.
    let turn = turn + if flip.vertical { 180.0 } else { 0.0 };
    let tag = if is_title(stage.scene, id) { "H1" } else { "P" };
    stage.turned(turn, inner.center(), |stage| {
        let box_area = if turn % 180.0 == 0.0 {
            inner
        } else {
            let (cx, cy) = inner.center();
            Area::new(cx - inner.h / 2.0, cy - inner.w / 2.0, inner.h, inner.w)
        };
        fill_text_box(stage, story, box_area, format, tag)
    })
}

fn fill_text_box(
    stage: &mut Stage,
    story: StoryId,
    area: Area,
    format: &TextBoxFormat,
    tag: &'static str,
) -> Result<()> {
    let fit = match format.fit {
        TextFit::Shrink {
            font,
            line_reduction,
        } => Fit {
            font: f64::from(font.get()) / 100_000.0,
            line: 1.0 - stage::part(line_reduction),
        },
        _ => Fit::NONE,
    };
    let flow = flow::lay_out(stage, story, area.w, fit, !format.no_wrap, 0)?;
    let free = area.h - flow.height;
    let y = area.y
        + match format.vertical_align {
            VerticalAlign::Center => free / 2.0,
            VerticalAlign::Bottom => free,
            _ => 0.0,
        };
    let x = if format.centered {
        area.x + ((area.w - flow.width) / 2.0).max(0.0)
    } else {
        area.x
    };
    let area = Area::new(x, y, area.w, flow.height);
    flow::draw(stage, &flow, area, Tagging::Each(tag))
}
