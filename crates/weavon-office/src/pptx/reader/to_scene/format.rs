//! The values of a deck as values of `weavon_scene`.

use std::num::NonZeroU16;

use weavon_ast::Text;
use weavon_pptx_scene::color as c;
use weavon_pptx_scene::geometry as g;
use weavon_pptx_scene::scene as p;
use weavon_pptx_scene::units::Percent;
use weavon_scene::*;

pub(super) fn text(source: &str) -> Text {
    Text::from(source)
}

/// `Emu` has the range of `Length` and `SignedLength`, so no value is lost.
pub(super) fn length(source: g::Emu) -> Length {
    let value = u64::try_from(source.get()).unwrap_or_default();
    Length::emu(value).unwrap_or(Length::ZERO)
}

pub(super) fn signed(source: g::Emu) -> SignedLength {
    SignedLength::emu(source.get()).unwrap_or(SignedLength::ZERO)
}

pub(super) fn point(source: g::Point) -> Offset {
    Offset::new(signed(source.x), signed(source.y))
}

pub(super) fn rotation(source: g::Angle) -> Rotation {
    let mut new = Rotation::default();
    new.angle = source.get();
    new
}

pub(super) fn fraction(source: Percent) -> Fraction {
    let value = source.get().clamp(0, Percent::FULL.get());
    Fraction::new(value as u32).unwrap_or(Fraction::FULL)
}

pub(super) fn rgb(c::Rgb([r, g, b]): c::Rgb) -> Color {
    Color::rgb(r, g, b)
}

#[inline(never)]
pub(super) fn color(source: c::Paint) -> ColorRef {
    match source.color {
        c::ColorRef::Rgb(value) => ColorRef::Rgb { color: rgb(value) },
        c::ColorRef::Theme { color, .. } => ColorRef::Theme {
            theme: theme_color(color),
            tint: u8::MAX,
            shade: u8::MAX,
        },
    }
}

pub(super) fn theme_color(source: c::ThemeColor) -> ThemeColor {
    match source {
        c::ThemeColor::Dark1 => ThemeColor::Dark1,
        c::ThemeColor::Light1 => ThemeColor::Light1,
        c::ThemeColor::Dark2 => ThemeColor::Dark2,
        c::ThemeColor::Light2 => ThemeColor::Light2,
        c::ThemeColor::Accent1 => ThemeColor::Accent1,
        c::ThemeColor::Accent2 => ThemeColor::Accent2,
        c::ThemeColor::Accent3 => ThemeColor::Accent3,
        c::ThemeColor::Accent4 => ThemeColor::Accent4,
        c::ThemeColor::Accent5 => ThemeColor::Accent5,
        c::ThemeColor::Accent6 => ThemeColor::Accent6,
        c::ThemeColor::Hyperlink => ThemeColor::Hyperlink,
        c::ThemeColor::FollowedHyperlink => ThemeColor::FollowedHyperlink,
    }
}

pub(super) fn paint(source: c::Paint) -> Paint {
    let mut new = Paint::new(color(source));
    new.opacity = fraction(source.opacity);
    new
}

#[inline(never)]
pub(super) fn background(source: &p::Background) -> Background {
    match source {
        p::Background::Inherit => Background::Inherit,
        p::Background::None => Background::None,
        p::Background::Fill { fill: source, .. } => Background::Fill { fill: fill(source) },
    }
}

#[inline(never)]
pub(super) fn fill(source: &p::Fill) -> Fill {
    match source {
        p::Fill::Solid(source) => Fill::Solid {
            paint: paint(*source),
        },
        p::Fill::Image(source) => image_fill(source),
        p::Fill::Pattern {
            pattern,
            foreground,
            background,
        } => Fill::Pattern {
            pattern: PatternFill::new(pattern.tile(), paint(*foreground), paint(*background)),
        },
        p::Fill::Gradient {
            stops,
            path,
            upright,
        } => {
            let first = stops.first().map(|(_, source)| paint(*source));
            let stops = stops
                .iter()
                .map(|(at, source)| GradientStop::new(fraction(*at), paint(*source)));
            let Some(stops) = GradientStops::from_source(stops.collect()) else {
                return Fill::Solid {
                    paint: first.unwrap_or_default(),
                };
            };
            let mut gradient = Gradient::new(stops, gradient_path(path));
            gradient.upright = *upright;
            Fill::Gradient { gradient }
        }
    }
}

#[inline(never)]
pub(super) fn gradient_path(source: &p::GradientPath) -> GradientPath {
    match source {
        p::GradientPath::Linear { angle, scaled } => GradientPath::Linear {
            angle: rotation(*angle),
            scaled: *scaled,
        },
        p::GradientPath::Radial { form, focus } => {
            let half = Fraction::new(50_000).unwrap_or_default();
            let own = FocusRect::new(
                fraction(focus.left),
                fraction(focus.top),
                fraction(focus.right),
                fraction(focus.bottom),
            );
            let form = match form {
                p::RadialForm::Circle => RadialForm::Circle,
                p::RadialForm::Rect => RadialForm::Rect,
                p::RadialForm::Shape => RadialForm::Shape,
            };
            match own.or_else(|| FocusRect::new(half, half, half, half)) {
                Some(focus) => GradientPath::Radial { form, focus },
                None => GradientPath::Linear {
                    angle: Rotation::default(),
                    scaled: false,
                },
            }
        }
    }
}

pub(super) fn sides(source: &p::Sides<Percent>) -> RelativeRect {
    let side = |part: Percent| PctThousandths::new(part.get());
    let area = RelativeRect::new(
        side(source.left),
        side(source.top),
        side(source.right),
        side(source.bottom),
    );
    area.unwrap_or_default()
}

pub(super) fn scale(source: Percent) -> Scale {
    let value = u32::try_from(source.get()).ok();
    value.and_then(Scale::new).unwrap_or_default()
}

#[inline(never)]
pub(super) fn image_fill(source: &p::Image) -> Fill {
    let mut image = ImageFill::new(text(&source.src));
    image.crop = sides(&source.crop);
    image.opacity = fraction(source.opacity);
    image.fit = match &source.fit {
        p::ImageFit::Stretch { area } => ImageFit::Stretch { area: sides(area) },
        p::ImageFit::Tile {
            offset,
            scale: (x, y),
            mirror,
            place: (h, v),
        } => {
            let mut tile = Tile::default();
            tile.offset = point(*offset);
            tile.scale_x = scale(*x);
            tile.scale_y = scale(*y);
            tile.mirror.horizontal = mirror.horizontal;
            tile.mirror.vertical = mirror.vertical;
            tile.h = match h {
                p::Place::Start => HAlign::Left,
                p::Place::Center => HAlign::Center,
                p::Place::End => HAlign::Right,
            };
            tile.v = match v {
                p::Place::Start => VAlign::Top,
                p::Place::Center => VAlign::Center,
                p::Place::End => VAlign::Bottom,
            };
            ImageFit::Tile { tile }
        }
    };
    Fill::Image { image }
}

#[inline(never)]
pub(super) fn line(source: &p::Line) -> Line {
    let mut new = Line::default();
    new.width = length(source.width);
    new.paint = paint(source.paint);
    let part = |count: u32| Scale::new(count * Scale::FULL.get()).unwrap_or_default();
    let dashes = source.dash.pattern().iter();
    new.dashes = dashes
        .map(|(on, off)| Dash::new(part(*on), part(*off)))
        .collect();
    new.cap = match source.cap {
        p::Cap::Flat => LineCap::Flat,
        p::Cap::Round => LineCap::Round,
        p::Cap::Square => LineCap::Square,
    };
    new.join = match source.join {
        p::Join::Round => LineJoin::Round,
        p::Join::Bevel => LineJoin::Bevel,
        p::Join::Miter { limit } => LineJoin::Miter {
            limit: scale(limit),
        },
    };
    new.head = source.head.and_then(line_end);
    new.tail = source.tail.and_then(line_end);
    new
}

#[inline(never)]
pub(super) fn line_end(source: p::LineEnd) -> Option<LineEnd> {
    use weavon_pptx_scene::source as s;
    let size = |size| match size {
        s::ArrowSize::Small => ArrowSize::Small,
        s::ArrowSize::Medium => ArrowSize::Medium,
        s::ArrowSize::Large => ArrowSize::Large,
    };
    let mut new = LineEnd::default();
    new.form = match source.form {
        s::ArrowForm::None => return None,
        s::ArrowForm::Triangle => ArrowForm::Triangle,
        s::ArrowForm::Stealth => ArrowForm::Stealth,
        s::ArrowForm::Diamond => ArrowForm::Diamond,
        s::ArrowForm::Oval => ArrowForm::Oval,
        s::ArrowForm::Open => ArrowForm::Open,
    };
    new.width = size(source.width);
    new.length = size(source.length);
    Some(new)
}

#[inline(never)]
pub(super) fn geometry(source: &p::Geometry) -> Geometry {
    let (name, adjust) = match source {
        p::Geometry::Preset(preset) => (preset.name.as_str(), preset.adjust.as_slice()),
        p::Geometry::Custom { paths, text_area } => {
            let paths = NonEmpty::new(paths.iter().filter_map(shape_path).collect());
            if let Some(paths) = paths {
                return Geometry::Custom {
                    paths,
                    text_area: sides(text_area),
                };
            }
            ("rect", [].as_slice())
        }
    };
    let adjust = adjust.iter();
    Geometry::Preset {
        shape: PrstGeom::from_name(name).unwrap_or(PrstGeom::Rect),
        adjust: adjust
            .map(|(name, value)| Adjust::new(text(name), *value))
            .collect(),
    }
}

#[inline(never)]
fn shape_path(source: &p::ShapePath) -> Option<ShapePath> {
    let steps = source.steps.iter().map(|step| match *step {
        p::PathStep::Move { to } => PathStep::Move { to: point(to) },
        p::PathStep::Line { to } => PathStep::Line { to: point(to) },
        p::PathStep::Quad { control, to } => PathStep::Quad {
            control: point(control),
            to: point(to),
        },
        p::PathStep::Cubic {
            control1,
            control2,
            to,
        } => PathStep::Cubic {
            control1: point(control1),
            control2: point(control2),
            to: point(to),
        },
        p::PathStep::Arc {
            rx,
            ry,
            start,
            sweep,
        } => {
            let mut turn = Rotation::default();
            turn.angle = sweep;
            PathStep::Arc {
                rx: length(rx),
                ry: length(ry),
                start: rotation(start),
                sweep: turn,
            }
        }
        p::PathStep::Close => PathStep::Close,
    });
    let space = Extent::new(length(source.space.width()), length(source.space.height()));
    let mut new = ShapePath::new(space, steps.collect())?;
    new.fill = match source.fill {
        p::PathFill::Normal => PathFill::Normal,
        p::PathFill::None => PathFill::None,
        p::PathFill::Lighten => PathFill::Lighten,
        p::PathFill::LightenLess => PathFill::LightenLess,
        p::PathFill::Darken => PathFill::Darken,
        p::PathFill::DarkenLess => PathFill::DarkenLess,
    };
    new.no_line = source.no_line;
    Some(new)
}

#[inline(never)]
pub(super) fn shape_format(source: &p::ShapeFormat) -> ShapeFormat {
    let mut new = ShapeFormat::default();
    new.geometry = geometry(&source.geometry);
    new.fill = source.fill.as_ref().map(fill);
    new.line = source.line.as_ref().map(line);
    new
}

#[inline(never)]
pub(super) fn content(source: &p::Content) -> DrawingContent {
    match source {
        p::Content::TextBox { shape, frame, .. } => DrawingContent::TextBox {
            format: text_box(shape, frame),
        },
        p::Content::Shape { shape } => DrawingContent::Shape {
            format: shape_format(shape),
        },
        p::Content::ImageRef {
            image,
            geometry: outline,
            line: border,
        } => {
            let is_plain = image.crop == p::Sides::default()
                && image.opacity == Percent::FULL
                && matches!(
                    image.fit,
                    p::ImageFit::Stretch { area } if area == p::Sides::default()
                )
                && border.is_none()
                && matches!(
                    outline,
                    p::Geometry::Preset(preset) if preset.name == "rect" && preset.adjust.is_empty()
                );
            if is_plain {
                return DrawingContent::Picture {
                    src: text(&image.src),
                };
            }
            let mut format = ShapeFormat::default();
            format.geometry = geometry(outline);
            format.fill = Some(image_fill(image));
            format.line = border.as_ref().map(line);
            DrawingContent::Shape { format }
        }
        p::Content::Table { .. } => DrawingContent::TextBox {
            format: TextBoxFormat::default(),
        },
        p::Content::Group { .. } => DrawingContent::Group,
    }
}

pub(super) fn insets(source: &p::Sides<g::Emu>) -> Insets {
    let mut new = Insets::default();
    new.start = length(source.left);
    new.top = length(source.top);
    new.end = length(source.right);
    new.bottom = length(source.bottom);
    new
}

#[inline(never)]
pub(super) fn text_box(shape: &p::ShapeFormat, frame: &p::TextFrame) -> TextBoxFormat {
    let mut new = TextBoxFormat::default();
    new.shape = shape_format(shape);
    new.insets = insets(&frame.insets);
    new.fit = match frame.autofit {
        p::Autofit::NoAutofit => TextFit::Overflow,
        p::Autofit::ShapeAutofit => TextFit::Grow,
        p::Autofit::NormalAutofit {
            font_scale_pct,
            ln_spc_reduction_pct,
        } => TextFit::Shrink {
            font: Scale::new(fraction(font_scale_pct).get()).unwrap_or_default(),
            line_reduction: fraction(ln_spc_reduction_pct),
        },
    };
    new.vertical_align = match frame.anchor {
        p::Anchor::Top => VerticalAlign::Top,
        p::Anchor::Center => VerticalAlign::Center,
        p::Anchor::Bottom => VerticalAlign::Bottom,
        p::Anchor::Spread => VerticalAlign::Both,
    };
    new.centered = frame.centered;
    new.no_wrap = !frame.wrap;
    new.writing_mode = match frame.direction {
        p::TextDirection::Horizontal => WritingMode::Horizontal,
        p::TextDirection::TurnedRight => WritingMode::TurnedRight,
        p::TextDirection::TurnedLeft => WritingMode::TurnedLeft,
        p::TextDirection::VerticalRl => WritingMode::VerticalRl,
        p::TextDirection::VerticalLr => WritingMode::VerticalLr,
        p::TextDirection::Stacked => WritingMode::Stacked,
        p::TextDirection::StackedRl => WritingMode::StackedRl,
    };
    let columns = u16::try_from(frame.columns).ok().and_then(NonZeroU16::new);
    new.columns = Columns::Equal {
        count: columns.unwrap_or(NonZeroU16::MIN),
        gap: length(frame.column_gap),
    };
    new
}

#[inline(never)]
pub(super) fn cell_format(source: &p::Cell) -> CellFormat {
    let mut new = CellFormat::default();
    new.margins = Some(insets(&source.insets));
    new.vertical_align = match source.anchor {
        p::Anchor::Center => CellAlign::Center,
        p::Anchor::Bottom => CellAlign::Bottom,
        p::Anchor::Top | p::Anchor::Spread => CellAlign::Top,
    };
    let shown = match &source.fill {
        Some(p::Fill::Solid(paint)) => Some(*paint),
        Some(p::Fill::Gradient { stops, .. }) => stops.first().map(|(_, paint)| *paint),
        Some(p::Fill::Pattern { background, .. }) => Some(*background),
        Some(p::Fill::Image(_)) | None => None,
    };
    new.shading = shown.map(|paint| {
        let mut shading = Shading::default();
        shading.fill = color(paint);
        shading
    });
    new.borders.start = source.lines.left.as_ref().map(border);
    new.borders.top = source.lines.top.as_ref().map(border);
    new.borders.end = source.lines.right.as_ref().map(border);
    new.borders.bottom = source.lines.bottom.as_ref().map(border);
    new
}

#[inline(never)]
pub(super) fn border(source: &p::Line) -> Border {
    let mut new = Border::default();
    new.width = length(source.width);
    new.color = color(source.paint);
    new.style = match source.dash {
        p::Dash::Solid => BorderStyle::Single,
        p::Dash::Dot | p::Dash::SystemDot => BorderStyle::Dotted,
        p::Dash::Dash | p::Dash::LongDash | p::Dash::SystemDash => BorderStyle::Dashed,
        p::Dash::DashDot | p::Dash::LongDashDot | p::Dash::SystemDashDot => BorderStyle::DotDash,
        p::Dash::LongDashDotDot | p::Dash::SystemDashDotDot => BorderStyle::DotDotDash,
    };
    new
}

pub(super) fn space(source: p::Spacing) -> Space {
    match source {
        p::Spacing::Percent(part) => Space::Lines {
            lines: LineHundredths::new(part.get().max(0) as u32 / 1000),
        },
        p::Spacing::Points(points) => Space::Abs {
            length: Length::hundredth_points(points),
        },
    }
}

pub(super) fn line_spacing(source: p::Spacing) -> LineSpacing {
    match source {
        p::Spacing::Percent(part) => LineSpacing::Auto {
            lines: u32::try_from(part.of(LineFraction::SINGLE.get().into()))
                .ok()
                .and_then(LineFraction::new)
                .unwrap_or_default(),
        },
        p::Spacing::Points(points) => PositiveLength::new(Length::hundredth_points(points))
            .map_or_else(LineSpacing::default, |length| LineSpacing::Exact { length }),
    }
}

/// `a:pPr/@algn` names a side of the page, and `Align` names a side of the
/// text. `@marL` is the margin at the start of the text in both directions.
#[inline(never)]
pub(super) fn para_format(source: &p::Paragraph) -> ParaFormat {
    let indent = |by| Indent::Abs { length: signed(by) };
    let mut new = ParaFormat::default();
    new.space_before = space(source.before);
    new.space_after = space(source.after);
    new.line = line_spacing(source.line);
    new.start = indent(source.margin_left);
    new.end = indent(source.margin_right);
    new.first_line = indent(source.indent);
    new.direction = if source.rtl {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let tabs = source.tabs.iter().map(|tab| {
        let align = match (tab.align, source.rtl) {
            (p::TabAlign::Left, false) | (p::TabAlign::Right, true) => TabAlign::Start,
            (p::TabAlign::Right, false) | (p::TabAlign::Left, true) => TabAlign::End,
            (p::TabAlign::Center, _) => TabAlign::Center,
            (p::TabAlign::Decimal, _) => TabAlign::Decimal,
        };
        TabStop::new(signed(tab.at), align)
    });
    new.tabs = TabStops::from_source(tabs.collect());
    new.align = match (source.align, source.rtl) {
        (p::Align::Left, false) | (p::Align::Right, true) => Align::Start,
        (p::Align::Right, false) | (p::Align::Left, true) => Align::End,
        (p::Align::Center, _) => Align::Center,
        (p::Align::Justify, _) => Align::Both,
        (p::Align::Distribute, _) => Align::Distribute,
    };
    new
}

#[inline(never)]
pub(super) fn underline(source: p::Underline) -> Option<Underline> {
    let mut new = Underline::default();
    new.style = match source {
        p::Underline::None => return None,
        p::Underline::Single => UnderlineStyle::Single,
        p::Underline::Words => UnderlineStyle::Words,
        p::Underline::Double => UnderlineStyle::Double,
        p::Underline::Thick => UnderlineStyle::Thick,
        p::Underline::Dotted => UnderlineStyle::Dotted,
        p::Underline::Dash => UnderlineStyle::Dash,
        p::Underline::Wave => UnderlineStyle::Wave,
    };
    Some(new)
}

pub(super) fn link_target(source: &p::Link) -> LinkTarget {
    match source {
        p::Link::Url(url) => LinkTarget::External { url: text(url) },
        p::Link::Slide(index) => LinkTarget::Bookmark {
            name: Text::from(format!("slide-{}", index + 1)),
        },
    }
}

/// Adds a text with its tabs.
pub(super) fn add_text(source: &str, add: &mut impl FnMut(RunKind)) {
    for (index, part) in source.split('\t').enumerate() {
        if index > 0 {
            add(RunKind::Tab);
        }
        if !part.is_empty() {
            add(RunKind::Text { text: text(part) });
        }
    }
}

#[inline(never)]
pub(super) fn placeholder_kind(source: p::PlaceholderKind) -> PlaceholderKind {
    use p::PlaceholderKind as From;
    match source {
        From::Object => PlaceholderKind::Object,
        From::Title => PlaceholderKind::Title,
        From::CenteredTitle => PlaceholderKind::CenteredTitle,
        From::Subtitle => PlaceholderKind::Subtitle,
        From::Body => PlaceholderKind::Body,
        From::Chart => PlaceholderKind::Chart,
        From::Table => PlaceholderKind::Table,
        From::ClipArt => PlaceholderKind::ClipArt,
        From::Diagram => PlaceholderKind::Diagram,
        From::Media => PlaceholderKind::Media,
        From::Picture => PlaceholderKind::Picture,
        From::Date => PlaceholderKind::Date,
        From::Footer => PlaceholderKind::Footer,
        From::Header => PlaceholderKind::Header,
        From::SlideNumber => PlaceholderKind::SlideNumber,
        From::SlideImage => PlaceholderKind::SlideImage,
    }
}
