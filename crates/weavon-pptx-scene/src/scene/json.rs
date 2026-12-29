//! The canonical JSON of a scene has sorted keys, no spaces and
//! integers only.
//!
//! A length is in EMU, an angle in 60,000ths of a degree, a percentage in
//! thousandths of a percent, and a font size in hundredths of a point. An
//! absent value has no key.

use std::fmt::Write as _;

use super::{
    Background, Cell, Content, Drawing, Fill, Geometry, Label, Line, Paragraph, PathStep, Run,
    RunFormat, SceneTheme, ShapeFormat, ShapePath, SlideLayout, SlideMaster, SlideScene,
    SlideSection, Table, TextFrame,
};
use crate::color::{ColorRef, Paint, ThemeColor};
use crate::geometry::{Angle, Emu, Flip, Point, Rect, Size};
use crate::source::{
    Align, Anchor, ArrowForm, ArrowSize, Autofit, Cap, Caps, Dash, FieldKind, Fonts, GradientPath,
    Image, ImageFit, Join, LineEnd, Link, Place, Placeholder, RadialForm, RunKind, Sides, Spacing,
    Strike, Tab, TabAlign, TextDirection, Underline,
};
use crate::units::{FontSize, Percent};

impl SlideScene {
    /// The canonical JSON of the scene. Equal scenes have equal text on each
    /// platform.
    pub fn to_canonical_json(&self) -> String {
        let scene = object([
            ("version", Json::Integer(1)),
            ("size", json(&self.size)),
            ("themes", json(&self.themes)),
            ("masters", json(&self.masters)),
            ("layouts", json(&self.layouts)),
            ("slides", json(&self.slides)),
        ]);
        let mut out = String::new();
        scene.write(&mut out);
        out
    }
}

enum Json {
    Absent,
    Bool(bool),
    Integer(i128),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

fn object<const N: usize>(fields: [(&'static str, Json); N]) -> Json {
    let mut ordered: Vec<(&'static str, Json)> = Vec::with_capacity(N);
    for (name, value) in fields {
        if !matches!(value, Json::Absent) {
            let pos = ordered.partition_point(|(other, _)| *other <= name);
            ordered.insert(pos, (name, value));
        }
    }
    Json::Object(ordered)
}

impl Json {
    fn write(&self, out: &mut String) {
        match self {
            Self::Absent => out.push_str("null"),
            Self::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Self::Integer(value) => out.push_str(&value.to_string()),
            Self::Text(text) => write_text(text, out),
            Self::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (index, (name, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_text(name, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_text(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\0'..='\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

trait ToJson {
    fn to_json(&self) -> Json;
}

fn json(value: &impl ToJson) -> Json {
    value.to_json()
}

fn name(name: &str) -> Json {
    Json::Text(name.to_owned())
}

impl<T: ToJson> ToJson for Option<T> {
    fn to_json(&self) -> Json {
        self.as_ref().map_or(Json::Absent, json)
    }
}

impl<T: ToJson> ToJson for Vec<T> {
    fn to_json(&self) -> Json {
        Json::List(self.iter().map(json).collect())
    }
}

macro_rules! to_json {
    ($($type:ty: $self:ident => $value:expr;)+) => {
        $(impl ToJson for $type {
            fn to_json(&self) -> Json {
                let $self = self;
                $value
            }
        })+
    };
}

to_json! {
    bool: v => Json::Bool(*v);
    u8: v => Json::Integer((*v).into());
    u32: v => Json::Integer((*v).into());
    i32: v => Json::Integer((*v).into());
    usize: v => Json::Integer(*v as i128);
    String: v => Json::Text(v.clone());
    Emu: v => Json::Integer(v.get().into());
    Angle: v => Json::Integer(v.get().into());
    Percent: v => Json::Integer(v.get().into());
    FontSize: v => Json::Integer(v.get().into());
    Point: v => object([("x", json(&v.x)), ("y", json(&v.y))]);
    Size: v => object([("width", json(&v.width())), ("height", json(&v.height()))]);
    Rect: v => object([
        ("x", json(&v.origin.x)),
        ("y", json(&v.origin.y)),
        ("width", json(&v.size.width())),
        ("height", json(&v.size.height())),
    ]);
    Flip: v => object([
        ("horizontal", json(&v.horizontal)),
        ("vertical", json(&v.vertical)),
    ]);
    Placeholder: v => object([("kind", name(v.kind.name())), ("index", json(&v.index))]);
    Paint: v => {
        let theme = match v.color {
            ColorRef::Theme { color, .. } => name(color.name()),
            ColorRef::Rgb(_) => Json::Absent,
        };
        object([
            ("rgb", name(&v.color.rgb().to_string())),
            ("theme", theme),
            ("opacity", json(&v.opacity)),
        ])
    };
    Fonts: v => object([
        ("latin", json(&v.latin)),
        ("eastAsian", json(&v.east_asian)),
        ("complex", json(&v.complex)),
    ]);
    SceneTheme: v => {
        let colors = ThemeColor::ALL.map(|color| {
            (color.name(), name(&v.colors.get(color).to_string()))
        });
        object([
            ("name", json(&v.name)),
            ("colors", object(colors)),
            ("major", json(&v.major)),
            ("minor", json(&v.minor)),
        ])
    };
    SlideMaster: v => object([
        ("name", json(&v.name)),
        ("theme", json(&v.theme)),
        ("background", json(&v.background)),
        ("shapes", json(&v.shapes)),
    ]);
    SlideLayout: v => object([
        ("name", json(&v.name)),
        ("master", json(&v.master)),
        ("background", json(&v.background)),
        ("shapes", json(&v.shapes)),
        ("hideMasterShapes", json(&v.hide_master_shapes)),
    ]);
    SlideSection: v => object([
        ("number", json(&v.number)),
        ("layout", json(&v.layout)),
        ("background", json(&v.background)),
        ("shapes", json(&v.shapes)),
        ("hideBaseShapes", json(&v.hide_base_shapes)),
        ("notes", json(&v.notes)),
        ("hidden", json(&v.hidden)),
    ]);
    Background: v => match v {
        Background::Inherit => object([("kind", name("inherit"))]),
        Background::None => object([("kind", name("none"))]),
        Background::Fill { fill, theme_index } => object([
            ("kind", name(if theme_index.is_some() { "themeRef" } else { "fill" })),
            ("fill", json(fill)),
            ("themeIndex", json(theme_index)),
        ]),
    };
    Fill: v => match v {
        Fill::Solid(paint) => object([("kind", name("solid")), ("paint", json(paint))]),
        Fill::Gradient { stops, path, upright } => object([
            ("kind", name("gradient")),
            ("stops", Json::List(stops.iter().map(|(at, paint)| {
                object([("at", json(at)), ("paint", json(paint))])
            }).collect())),
            ("path", json(path)),
            ("upright", json(upright)),
        ]),
        Fill::Image(image) => object([("kind", name("image")), ("image", json(image))]),
        Fill::Pattern { pattern, foreground, background } => object([
            ("kind", name("pattern")),
            ("pattern", name(pattern.name())),
            ("foreground", json(foreground)),
            ("background", json(background)),
        ]),
    };
    GradientPath: v => match v {
        GradientPath::Linear { angle, scaled } => object([
            ("kind", name("linear")),
            ("angle", json(angle)),
            ("scaled", json(scaled)),
        ]),
        GradientPath::Radial { form, focus } => object([
            ("kind", name(match form {
                RadialForm::Circle => "circle",
                RadialForm::Rect => "rect",
                RadialForm::Shape => "shape",
            })),
            ("focus", json(focus)),
        ]),
    };
    Image: v => object([
        ("src", json(&v.src)),
        ("crop", json(&v.crop)),
        ("opacity", json(&v.opacity)),
        ("fit", json(&v.fit)),
    ]);
    ImageFit: v => match v {
        ImageFit::Stretch { area } => object([
            ("kind", name("stretch")),
            ("area", json(area)),
        ]),
        ImageFit::Tile { offset, scale, mirror, place } => object([
            ("kind", name("tile")),
            ("offset", json(offset)),
            ("scaleX", json(&scale.0)),
            ("scaleY", json(&scale.1)),
            ("mirror", json(mirror)),
            ("horizontal", json(&place.0)),
            ("vertical", json(&place.1)),
        ]),
    };
    Place: v => name(match v {
        Place::Start => "start",
        Place::Center => "center",
        Place::End => "end",
    });
    Geometry: v => match v {
        Geometry::Preset(preset) => object([
            ("preset", json(&preset.name)),
            ("adjust", Json::List(preset.adjust.iter().map(|(guide, value)| {
                object([("name", json(guide)), ("value", Json::Integer((*value).into()))])
            }).collect())),
        ]),
        Geometry::Custom { paths, text_area } => object([
            ("paths", json(paths)),
            ("textArea", json(text_area)),
        ]),
    };
    ShapePath: v => object([
        ("space", json(&v.space)),
        ("steps", json(&v.steps)),
        ("fill", name(v.fill.name())),
        ("line", Json::Bool(!v.no_line)),
    ]);
    PathStep: v => match v {
        PathStep::Move { to } => object([("kind", name("move")), ("to", json(to))]),
        PathStep::Line { to } => object([("kind", name("line")), ("to", json(to))]),
        PathStep::Quad { control, to } => object([
            ("kind", name("quad")),
            ("control", json(control)),
            ("to", json(to)),
        ]),
        PathStep::Cubic { control1, control2, to } => object([
            ("kind", name("cubic")),
            ("control1", json(control1)),
            ("control2", json(control2)),
            ("to", json(to)),
        ]),
        PathStep::Arc { rx, ry, start, sweep } => object([
            ("kind", name("arc")),
            ("rx", json(rx)),
            ("ry", json(ry)),
            ("start", json(start)),
            ("sweep", json(sweep)),
        ]),
        PathStep::Close => object([("kind", name("close"))]),
    };
    ShapeFormat: v => object([
        ("geometry", json(&v.geometry)),
        ("fill", json(&v.fill)),
        ("line", json(&v.line)),
    ]);
    Dash: v => name(v.name());
    Line: v => object([
        ("width", json(&v.width)),
        ("paint", json(&v.paint)),
        ("dash", json(&v.dash)),
        ("cap", name(match v.cap {
            Cap::Flat => "flat",
            Cap::Round => "round",
            Cap::Square => "square",
        })),
        ("join", name(match v.join {
            Join::Round => "round",
            Join::Bevel => "bevel",
            Join::Miter { .. } => "miter",
        })),
        ("miterLimit", match v.join {
            Join::Miter { limit } => json(&limit),
            _ => Json::Absent,
        }),
        ("head", json(&v.head)),
        ("tail", json(&v.tail)),
    ]);
    LineEnd: v => object([
        ("form", name(match v.form {
            ArrowForm::None => "none",
            ArrowForm::Triangle => "triangle",
            ArrowForm::Stealth => "stealth",
            ArrowForm::Diamond => "diamond",
            ArrowForm::Oval => "oval",
            ArrowForm::Open => "arrow",
        })),
        ("width", json(&v.width)),
        ("length", json(&v.length)),
    ]);
    ArrowSize: v => name(match v {
        ArrowSize::Small => "sm",
        ArrowSize::Medium => "med",
        ArrowSize::Large => "lg",
    });
    Drawing: v => object([
        ("source", json(&v.source)),
        ("name", json(&v.name)),
        ("description", json(&v.description)),
        ("placeholder", json(&v.placeholder)),
        ("offset", json(&v.offset)),
        ("size", json(&v.size)),
        ("rotation", json(&v.rotation)),
        ("flip", json(&v.flip)),
        ("visible", json(&v.visible)),
        ("content", json(&v.content)),
    ]);
    Content: v => match v {
        Content::TextBox { shape, frame, paragraphs } => object([
            ("kind", name("textBox")),
            ("shape", json(shape)),
            ("frame", json(frame)),
            ("paragraphs", json(paragraphs)),
        ]),
        Content::Shape { shape } => object([("kind", name("shape")), ("shape", json(shape))]),
        Content::ImageRef { image, geometry, line } => object([
            ("kind", name("imageRef")),
            ("image", json(image)),
            ("geometry", json(geometry)),
            ("line", json(line)),
        ]),
        Content::Table { table } => object([("kind", name("table")), ("table", json(table))]),
        Content::Group { child_origin, children } => object([
            ("kind", name("group")),
            ("childOrigin", json(child_origin)),
            ("children", json(children)),
        ]),
    };
    TextFrame: v => object([
        ("insets", json(&v.insets)),
        ("anchor", json(&v.anchor)),
        ("centered", json(&v.centered)),
        ("wrap", json(&v.wrap)),
        ("direction", json(&v.direction)),
        ("columns", json(&v.columns)),
        ("columnGap", json(&v.column_gap)),
        ("autofit", json(&v.autofit)),
    ]);
    Autofit: v => match v {
        Autofit::NoAutofit => object([("kind", name("none"))]),
        Autofit::NormalAutofit { font_scale_pct, ln_spc_reduction_pct } => object([
            ("kind", name("normal")),
            ("fontScalePct", json(font_scale_pct)),
            ("lnSpcReductionPct", json(ln_spc_reduction_pct)),
        ]),
        Autofit::ShapeAutofit => object([("kind", name("shape"))]),
    };
    Anchor: v => name(match v {
        Anchor::Top => "top",
        Anchor::Center => "center",
        Anchor::Bottom => "bottom",
        Anchor::Spread => "spread",
    });
    TextDirection: v => name(match v {
        TextDirection::Horizontal => "horizontal",
        TextDirection::TurnedRight => "turnedRight",
        TextDirection::TurnedLeft => "turnedLeft",
        TextDirection::VerticalRl => "verticalRl",
        TextDirection::VerticalLr => "verticalLr",
        TextDirection::Stacked => "stacked",
        TextDirection::StackedRl => "stackedRl",
    });
    Paragraph: v => object([
        ("level", json(&v.level)),
        ("marginLeft", json(&v.margin_left)),
        ("marginRight", json(&v.margin_right)),
        ("indent", json(&v.indent)),
        ("align", name(match v.align {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
            Align::Distribute => "distribute",
        })),
        ("rtl", json(&v.rtl)),
        ("line", json(&v.line)),
        ("before", json(&v.before)),
        ("after", json(&v.after)),
        ("tabs", json(&v.tabs)),
        ("label", json(&v.label)),
        ("runs", json(&v.runs)),
        ("mark", json(&v.mark)),
    ]);
    Tab: v => object([
        ("at", json(&v.at)),
        ("align", name(match v.align {
            TabAlign::Left => "left",
            TabAlign::Center => "center",
            TabAlign::Right => "right",
            TabAlign::Decimal => "decimal",
        })),
    ]);
    Spacing: v => match v {
        Spacing::Percent(part) => object([("percent", json(part))]),
        Spacing::Points(points) => object([("points", json(points))]),
    };
    Label: v => object([
        ("text", json(&v.text)),
        ("scheme", v.number.map_or(Json::Absent, |(style, _)| name(style.name()))),
        ("number", json(&v.number.map(|(_, value)| value))),
        ("paint", json(&v.paint)),
        ("size", json(&v.size)),
        ("font", json(&v.font)),
    ]);
    Run: v => {
        let (kind, text) = match &v.kind {
            RunKind::Text(text) => ("text", json(text)),
            RunKind::LineBreak => ("lineBreak", Json::Absent),
            RunKind::Field { kind, text } => {
                let kind = match kind {
                    FieldKind::SlideNumber => "slideNumber",
                    FieldKind::DateTime => "dateTime",
                    FieldKind::Other => "field",
                };
                (kind, json(text))
            }
        };
        object([("kind", name(kind)), ("text", text), ("format", json(&v.format))])
    };
    RunFormat: v => object([
        ("size", json(&v.size)),
        ("bold", json(&v.bold)),
        ("italic", json(&v.italic)),
        ("underline", name(match v.underline {
            Underline::None => "none",
            Underline::Single => "single",
            Underline::Words => "words",
            Underline::Double => "double",
            Underline::Thick => "thick",
            Underline::Dotted => "dotted",
            Underline::Dash => "dash",
            Underline::Wave => "wave",
        })),
        ("strike", name(match v.strike {
            Strike::None => "none",
            Strike::Single => "single",
            Strike::Double => "double",
        })),
        ("caps", name(match v.caps {
            Caps::None => "none",
            Caps::Small => "small",
            Caps::All => "all",
        })),
        ("baseline", json(&v.baseline)),
        ("spacing", json(&v.spacing)),
        ("paint", json(&v.paint)),
        ("highlight", json(&v.highlight)),
        ("fonts", json(&v.fonts)),
        ("link", json(&v.link)),
        ("language", json(&v.language)),
    ]);
    Link: v => match v {
        Link::Url(url) => object([("url", json(url))]),
        Link::Slide(index) => object([("slide", json(index))]),
    };
    Table: v => object([
        ("columns", json(&v.columns)),
        ("rows", json(&v.rows)),
        ("hasHeader", json(&v.has_header)),
        ("cells", json(&v.cells)),
    ]);
    Cell: v => object([
        ("row", json(&v.row)),
        ("column", json(&v.column)),
        ("rowSpan", json(&v.row_span)),
        ("columnSpan", json(&v.column_span)),
        ("insets", json(&v.insets)),
        ("anchor", json(&v.anchor)),
        ("direction", json(&v.direction)),
        ("fill", json(&v.fill)),
        ("lines", json(&v.lines)),
        ("paragraphs", json(&v.paragraphs)),
    ]);
}

impl<T: ToJson> ToJson for Sides<T> {
    fn to_json(&self) -> Json {
        object([
            ("left", json(&self.left)),
            ("top", json(&self.top)),
            ("right", json(&self.right)),
            ("bottom", json(&self.bottom)),
        ])
    }
}
