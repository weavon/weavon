//! The fonts, the fills, the borders and the number formats of `styles.xml`.

use weavon_ast::Text;
use weavon_scene::{
    Baseline, Border, BorderStyle, CellAngle, CellHAlign, CellIcon, CellRotation, CellVAlign,
    Color, ColorRef, DataBar, Direction, Fill, FocusRect, FontFace, FontId, FontSet, Fraction,
    Gradient, GradientPath, GradientStop, GradientStops, Paint, PatternFill, PositiveLength,
    RadialForm, Rotation, RunFormat, SheetBorders, SheetStyle, SheetStyleId, Strike, Underline,
    UnderlineStyle,
};

use super::*;

/// The colours 8 to 63 of the palette of Excel (ECMA-376 18.8.27). The
/// colours 0 to 7 are the same as 8 to 15.
const PALETTE: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000,
    0x008000, 0x000080, 0x808000, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366,
    0xFFFFCC, 0xCCFFFF, 0x660066, 0xFF8080, 0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF, 0xFFFF00,
    0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF, 0xCCFFFF, 0xCCFFCC, 0xFFFF99,
    0x99CCFF, 0xFF99CC, 0xCC99FF, 0xFFCC99, 0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00, 0xFF9900,
    0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366,
    0x333399, 0x333333,
];

/// The theme colours of a new Excel workbook, in the order of `clrScheme`.
const THEME: [u32; 12] = [
    0x000000, 0xFFFFFF, 0x44546A, 0xE7E6E6, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5,
    0x70AD47, 0x0563C1, 0x954F72,
];

/// The styles of a workbook. The list `xfs` is never empty.
pub(super) struct Styles {
    root: Option<PartXml>,
    ns: String,
    /// The place of the `dxfs` element, and the places of its elements.
    dxfs: (usize, Vec<usize>),
    xfs: Vec<Xf>,
    colors: Colors,
    changed: HashMap<ChangeKey, SheetStyleId>,
}

struct Xf {
    style: SheetStyle,
    run: RunFormat,
    id: SheetStyleId,
}

/// The changes of the conditional formats and of the number format of a cell.
#[derive(Default)]
pub(super) struct Change {
    /// The indexes of the formats in `dxfs`, the strongest first.
    pub(super) formats: Vec<usize>,
    /// The colour of a colour scale, after the number of formats that are
    /// stronger.
    pub(super) scale: Option<(usize, Color)>,
    /// The index in the palette of the colour of the number format.
    pub(super) number_color: Option<usize>,
    pub(super) bar: Option<DataBar>,
    pub(super) icon: Option<CellIcon>,
    pub(super) hide_text: bool,
}

type ChangeKey = (usize, Vec<usize>, Option<(usize, Color)>, Option<usize>);

impl Change {
    fn has_style(&self) -> bool {
        !self.formats.is_empty() || self.scale.is_some() || self.number_color.is_some()
    }

    pub(super) fn is_some(&self) -> bool {
        self.has_style() || self.bar.is_some() || self.icon.is_some()
    }
}

struct Colors {
    palette: Vec<Color>,
    theme: Vec<Color>,
}

fn rgb(n: u32) -> Color {
    let [_, r, g, b] = n.to_be_bytes();
    Color::rgb(r, g, b)
}

/// Reads `RRGGBB` or `AARRGGBB`.
fn hex(text: &str) -> Option<Color> {
    let digits = text.get(if text.len() == 8 { 2 } else { 0 }..)?;
    let is_hex = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    u32::from_str_radix(digits, 16)
        .ok()
        .filter(|_| is_hex)
        .map(rgb)
}

/// Changes the lightness of a colour (ECMA-376 18.8.19). The hue and the
/// saturation in the HSL model stay the same.
#[cold]
#[inline(never)]
fn tinted(color: Color, tint: f64) -> Color {
    let parts = [color.r, color.g, color.b].map(|part| f64::from(part) / 255.0);
    let low = parts.iter().copied().fold(1.0, f64::min);
    let high = parts.iter().copied().fold(0.0, f64::max);
    let from = f64::midpoint(low, high);
    let to = if tint < 0.0 {
        from * (1.0 + tint)
    } else {
        from * (1.0 - tint) + tint
    };
    let room = |light: f64| 1.0 - (2.0 * light - 1.0).abs();
    let ratio = if room(from) > 0.0 {
        room(to) / room(from)
    } else {
        0.0
    };
    let [r, g, b] = parts.map(|part| ((to + (part - from) * ratio) * 255.0).round() as u8);
    Color::rgb(r, g, b)
}

impl Colors {
    #[cold]
    #[inline(never)]
    fn new(root: Option<&XmlElement>, theme: Option<&XmlElement>, ns: &str) -> Self {
        let mut palette: Vec<Color> = PALETTE[..8]
            .iter()
            .chain(&PALETTE)
            .copied()
            .map(rgb)
            .gather();
        let custom = root
            .and_then(|root| root.child(ns, "colors"))
            .and_then(|colors| colors.child(ns, "indexedColors"));
        if let Some(custom) = custom {
            for (slot, color) in palette.iter_mut().zip(custom.children_ns(ns, "rgbColor")) {
                *slot = color.attr_unqualified("rgb").and_then(hex).unwrap_or(*slot);
            }
        }
        let mut colors: Vec<Color> = THEME.into_iter().map(rgb).gather();
        let scheme = theme
            .and_then(|theme| theme.child_local("themeElements"))
            .and_then(|elements| elements.child_local("clrScheme"));
        if let Some(scheme) = scheme {
            for (slot, color) in colors.iter_mut().zip(scheme.elements()) {
                let value = color.elements().next().and_then(|value| {
                    value
                        .attr_unqualified("lastClr")
                        .or_else(|| value.attr_unqualified("val"))
                });
                *slot = value.and_then(hex).unwrap_or(*slot);
            }
        }
        Self {
            palette,
            theme: colors,
        }
    }

    /// A theme colour. The first four indexes of a workbook have the light
    /// colour before the dark colour.
    fn themed(&self, index: usize) -> Option<Color> {
        let place = if index < 4 { index ^ 1 } else { index };
        self.theme.get(place).copied()
    }

    #[cold]
    #[inline(never)]
    fn read(&self, element: &XmlElement) -> ColorRef {
        let color = if let Some(value) = element.attr_unqualified("rgb") {
            hex(value)
        } else if let Some(at) = index(element, "theme") {
            self.themed(at)
        } else {
            match index(element, "indexed") {
                Some(65) => Some(rgb(0xFFFFFF)),
                Some(at) => self.palette.get(at).copied(),
                None => None,
            }
        };
        let tint = attr_f64(element, "tint").unwrap_or(0.0).clamp(-1.0, 1.0);
        color.map_or(ColorRef::Auto, |color| ColorRef::Rgb {
            color: if tint == 0.0 {
                color
            } else {
                tinted(color, tint)
            },
        })
    }
}

/// Sets the font of each script. A workbook has one font name for all.
pub(super) fn all_scripts(fonts: &mut FontSet, font: FontId) {
    fonts.ascii = Some(font);
    fonts.h_ansi = Some(font);
    fonts.east_asia = Some(font);
    fonts.cs = Some(font);
}

pub(super) fn font_size(run: &mut RunFormat, size: Option<f64>) {
    if let Some(size) = size.and_then(|size| PositiveLength::new(points(size))) {
        run.size = size;
        run.size_cs = size;
    }
}

/// Puts the properties of a `font` or an `rPr` element on a format. A
/// property that is not in the element stays.
#[cold]
#[inline(never)]
fn apply_font(
    b: &mut SceneBuilder,
    colors: &Colors,
    element: &XmlElement,
    run: &mut RunFormat,
) -> Result<()> {
    for property in element.elements() {
        let value = property.attr_unqualified("val");
        let on = value.is_none_or(|value| parse_excel_bool(value) == Some(true));
        weavon_ast::match_name! { property.name.local.as_str(),
            "name" | "rFont" => {
                if let Some(name) = value.filter(|name| !name.is_empty()) {
                    all_scripts(&mut run.fonts, b.font(FontFace::new(text_from(name)))?);
                }
            },
            "sz" => font_size(run, attr_f64(property, "val")),
            "b" => run.bold = on,
            "i" => run.italic = on,
            "strike" => run.strike = if on { Strike::Single } else { Strike::None },
            "color" => run.color = colors.read(property),
            "u" => {
                let mut line = Underline::default();
                if value.is_some_and(|value| value.starts_with("double")) {
                    line.style = UnderlineStyle::Double;
                }
                run.underline = (value != Some("none")).then_some(line);
            },
            "vertAlign" => run.baseline = match value {
                Some("superscript") => Baseline::Super,
                Some("subscript") => Baseline::Sub,
                _ => Baseline::Normal,
            },
            _ => {},
        }
    }
    Ok(())
}

/// The first four rows of a pattern. The next four rows are the same.
#[cold]
#[inline(never)]
fn tile(name: &str) -> Option<u32> {
    weavon_ast::match_name! { name,
        "darkGray" => Some(0xEEBB_EEBB),
        "mediumGray" => Some(0xAA55_AA55),
        "lightGray" => Some(0x8822_8822),
        "gray125" => Some(0x8800_2200),
        "gray0625" => Some(0x8000_0800),
        "darkHorizontal" => Some(0xFFFF_0000),
        "darkVertical" => Some(0xCCCC_CCCC),
        "darkDown" => Some(0xCC66_3399),
        "darkUp" => Some(0x3366_CC99),
        "darkGrid" => Some(0xCCCC_3333),
        "darkTrellis" => Some(0xFF66_FF99),
        "lightHorizontal" => Some(0xFF00_0000),
        "lightVertical" => Some(0x8888_8888),
        "lightDown" => Some(0x8844_2211),
        "lightUp" => Some(0x1122_4488),
        "lightGrid" => Some(0xFF88_8888),
        "lightTrellis" => Some(0x8855_2255),
        _ => None,
    }
}

/// Reads a `fill` element. In a conditional format a solid fill has its colour
/// in `bgColor`.
#[cold]
#[inline(never)]
fn fill(colors: &Colors, element: &XmlElement, conditional: bool) -> Option<Fill> {
    let part = element.elements().next()?;
    if part.name.local == "gradientFill" {
        return gradient(colors, part);
    }
    let color = |name| part.child_local(name).map(|color| colors.read(color));
    match part.attr_unqualified("patternType") {
        None | Some("solid") if conditional => color("bgColor")
            .or_else(|| color("fgColor"))
            .map(Fill::solid),
        Some("solid") => color("fgColor").map(Fill::solid),
        name => {
            let [a, b, c, d] = tile(name?)?.to_be_bytes();
            let white = ColorRef::Rgb {
                color: rgb(0xFFFFFF),
            };
            let pattern = PatternFill::new(
                [a, b, c, d, a, b, c, d],
                Paint::new(color("fgColor").unwrap_or_default()),
                Paint::new(color("bgColor").unwrap_or(white)),
            );
            Some(Fill::Pattern { pattern })
        }
    }
}

pub(super) fn part(value: f64) -> Fraction {
    Fraction::new((value.clamp(0.0, 1.0) * 100_000.0).round() as u32).unwrap_or_default()
}

#[cold]
#[inline(never)]
fn gradient(colors: &Colors, element: &XmlElement) -> Option<Fill> {
    let stops = element
        .children_local("stop")
        .filter_map(|stop| {
            let color = colors.read(stop.child_local("color")?);
            Some(GradientStop::new(
                part(attr_f64(stop, "position")?),
                Paint::new(color),
            ))
        })
        .gather();
    let at = |name| attr_f64(element, name).unwrap_or(0.0);
    let path = if element.attr_unqualified("type") == Some("path") {
        GradientPath::Radial {
            form: RadialForm::Rect,
            focus: FocusRect::new(
                part(at("left")),
                part(at("top")),
                part(1.0 - at("right")),
                part(1.0 - at("bottom")),
            )?,
        }
    } else {
        let mut angle = Rotation::default();
        angle.angle = (at("degree") * 60_000.0) as i32;
        GradientPath::Linear {
            angle,
            scaled: false,
        }
    };
    let gradient = Gradient::new(GradientStops::from_source(stops)?, path);
    Some(Fill::Gradient { gradient })
}

#[cold]
#[inline(never)]
fn border(colors: &Colors, side: &XmlElement) -> Option<Border> {
    let (style, width) = weavon_ast::match_name! { side.attr_unqualified("style")?,
        "thin" => (BorderStyle::Single, 6),
        "medium" => (BorderStyle::Single, 12),
        "thick" => (BorderStyle::Thick, 18),
        "double" => (BorderStyle::Double, 18),
        "hair" => (BorderStyle::Dotted, 2),
        "dotted" => (BorderStyle::Dotted, 6),
        "dashed" => (BorderStyle::Dashed, 6),
        "mediumDashed" => (BorderStyle::Dashed, 12),
        "dashDot" => (BorderStyle::DotDash, 6),
        "mediumDashDot" | "slantDashDot" => (BorderStyle::DotDash, 12),
        "dashDotDot" => (BorderStyle::DotDotDash, 6),
        "mediumDashDotDot" => (BorderStyle::DotDotDash, 12),
        _ => return None,
    };
    let mut border = Border::default();
    border.style = style;
    border.width = Length::eighth_points(width);
    border.color = side
        .child_local("color")
        .map(|color| colors.read(color))
        .unwrap_or_default();
    Some(border)
}

#[cold]
#[inline(never)]
fn apply_borders(colors: &Colors, element: &XmlElement, borders: &mut SheetBorders) {
    for side in element.elements() {
        let Some(line) = border(colors, side) else {
            continue;
        };
        match side.name.local.as_str() {
            "left" | "start" => borders.start = Some(line),
            "right" | "end" => borders.end = Some(line),
            "top" => borders.top = Some(line),
            "bottom" => borders.bottom = Some(line),
            "diagonal" => {
                borders.diagonal_down = flag(element, "diagonalDown").then_some(line);
                borders.diagonal_up = flag(element, "diagonalUp").then_some(line);
            }
            _ => {}
        }
    }
}

#[cold]
#[inline(never)]
fn apply_alignment(element: &XmlElement, style: &mut SheetStyle) {
    if let Some(value) = element.attr_unqualified("horizontal") {
        style.h = weavon_ast::match_name! { value,
            "left" => CellHAlign::Left,
            "center" => CellHAlign::Center,
            "right" => CellHAlign::Right,
            "fill" => CellHAlign::Fill,
            "justify" => CellHAlign::Justify,
            "centerContinuous" => CellHAlign::CenterAcross,
            "distributed" => CellHAlign::Distributed,
            _ => CellHAlign::General,
        };
    }
    style.v = match element.attr_unqualified("vertical") {
        Some("top") => CellVAlign::Top,
        Some("center") => CellVAlign::Center,
        Some("justify") => CellVAlign::Justify,
        Some("distributed") => CellVAlign::Distributed,
        _ => CellVAlign::Bottom,
    };
    style.wrap = flag(element, "wrapText");
    style.shrink = flag(element, "shrinkToFit");
    style.indent = attr_u32(element, "indent").unwrap_or(0).min(250) as u8;
    style.rotation = match attr_u32(element, "textRotation") {
        Some(255) => CellRotation::Stacked,
        Some(turn @ 0..=180) => {
            let angle = if turn > 90 {
                90 - turn as i32
            } else {
                turn as i32
            };
            CellRotation::Turned {
                angle: CellAngle::new(angle as i8).unwrap_or_default(),
            }
        }
        _ => CellRotation::default(),
    };
    style.direction = match attr_u32(element, "readingOrder") {
        Some(1) => Some(Direction::Ltr),
        Some(2) => Some(Direction::Rtl),
        _ => None,
    };
}

fn format_code(id: usize, custom: Option<&str>) -> Option<Text> {
    custom
        .or_else(|| number::builtin(id))
        .filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case("general"))
        .map(text_from)
}

impl Styles {
    #[cold]
    #[inline(never)]
    pub(super) fn new(
        b: &mut SceneBuilder,
        budget: &mut Budget,
        part: Option<PartXml>,
        theme: Option<&XmlElement>,
        ns: &str,
    ) -> Result<Self> {
        let root = part.as_ref().map(|part| &part.root);
        let colors = Colors::new(root, theme, ns);
        let list = |parent, name| items(root, ns, parent, name);
        let mut fonts = Vec::new();
        for element in list("fonts", "font") {
            budget.take(1, size_of::<RunFormat>())?;
            let mut run = RunFormat::default();
            apply_font(b, &colors, element, &mut run)?;
            fonts.push(run);
        }
        let mut fills = Vec::new();
        for element in list("fills", "fill") {
            budget.take(1, size_of::<Option<Fill>>())?;
            fills.push(fill(&colors, element, false));
        }
        let mut borders = Vec::new();
        for element in list("borders", "border") {
            budget.take(1, size_of::<SheetBorders>())?;
            let mut lines = SheetBorders::default();
            apply_borders(&colors, element, &mut lines);
            borders.push(lines);
        }
        let mut codes = HashMap::new();
        for format in list("numFmts", "numFmt") {
            if let Some(id) = index(format, "numFmtId") {
                codes.insert(
                    id,
                    format.attr_unqualified("formatCode").unwrap_or_default(),
                );
            }
        }
        let mut xfs = Vec::new();
        let formats = list("cellXfs", "xf");
        // A workbook with no cell format has one default format.
        for place in 0..formats.len().max(1) {
            let xf = formats.get(place).copied();
            let at = |name| xf.and_then(|xf| index(xf, name)).unwrap_or(0);
            let run: RunFormat = fonts.get(at("fontId")).cloned().unwrap_or_default();
            let mut style = SheetStyle::new(b.run_format(run.clone())?);
            style.fill = fills.get(at("fillId")).cloned().flatten();
            style.borders = borders.get(at("borderId")).copied().unwrap_or_default();
            let format = at("numFmtId");
            style.number_format = format_code(format, codes.get(&format).copied());
            if let Some(alignment) = xf.and_then(|xf| xf.child(ns, "alignment")) {
                apply_alignment(alignment, &mut style);
            }
            budget.take(1, size_of::<Xf>())?;
            let id = b.sheet_style(style.clone())?;
            xfs.push(Xf { style, run, id });
        }
        let mut dxfs = (0, Vec::new());
        for (at, node) in root
            .iter()
            .flat_map(|root| root.children.iter().enumerate())
        {
            if let XmlNode::Element(parent) = node
                && parent.name.local == "dxfs"
            {
                budget.take(parent.children.len(), size_of::<usize>())?;
                let nodes = parent.children.iter().enumerate();
                let places = nodes.filter(|(_, node)| matches!(node, XmlNode::Element(_)));
                dxfs = (at, places.map(|(at, _)| at).collect());
            }
        }
        Ok(Self {
            root: part,
            ns: ns.to_owned(),
            dxfs,
            xfs,
            colors,
            changed: HashMap::new(),
        })
    }

    fn xf(&self, index: usize) -> &Xf {
        self.xfs.get(index).unwrap_or_else(|| self.xfs.at(0))
    }

    pub(super) fn id(&self, index: usize) -> SheetStyleId {
        self.xf(index).id
    }

    pub(super) fn font(&self, index: usize) -> RunFormatId {
        self.xf(index).style.font
    }

    /// The font of the first cell format, which is the default font.
    pub(super) fn base_font(&self) -> &RunFormat {
        &self.xfs.at(0).run
    }

    pub(super) fn run_format(
        &self,
        b: &mut SceneBuilder,
        properties: &XmlElement,
    ) -> Result<RunFormatId> {
        let mut run = RunFormat::default();
        run.fonts = self.base_font().fonts;
        run.size = self.base_font().size;
        run.size_cs = run.size;
        apply_font(b, &self.colors, properties, &mut run)?;
        b.run_format(run)
    }

    pub(super) fn color(&self, element: &XmlElement) -> ColorRef {
        self.colors.read(element)
    }

    /// The colour of a header code, `RRGGBB` or a theme colour with its tint
    /// such as `04-025`.
    pub(super) fn header_color(&self, code: &str) -> Option<ColorRef> {
        let color = match hex(code) {
            Some(color) => color,
            None => {
                let theme = self
                    .colors
                    .themed(weavon_data::parse_usize(code.get(..2)?)?)?;
                let tint = weavon_data::parse_f64(code.get(2..)?)? / 100.0;
                tinted(theme, tint.clamp(-1.0, 1.0))
            }
        };
        Some(ColorRef::Rgb { color })
    }

    fn dxf(&self, index: usize) -> Option<&XmlElement> {
        let (parent, places) = &self.dxfs;
        let XmlNode::Element(dxfs) = self.root.as_ref()?.root.children.get(*parent)? else {
            return None;
        };
        match dxfs.children.get(*places.get(index)?)? {
            XmlNode::Element(element) => Some(element),
            XmlNode::Text(_) => None,
        }
    }

    pub(super) fn code(&self, xf: usize, formats: &[usize]) -> Option<Text> {
        let format = formats
            .iter()
            .find_map(|format| self.dxf(*format)?.child(&self.ns, "numFmt"));
        match format {
            Some(format) => format_code(
                index(format, "numFmtId").unwrap_or(0),
                format.attr_unqualified("formatCode"),
            ),
            None => self.xf(xf).style.number_format.clone(),
        }
    }

    #[cold]
    #[inline(never)]
    fn apply_dxf(
        &self,
        b: &mut SceneBuilder,
        dxf: &XmlElement,
        style: &mut SheetStyle,
        run: &mut RunFormat,
    ) -> Result<()> {
        if let Some(font) = dxf.child(&self.ns, "font") {
            apply_font(b, &self.colors, font, run)?;
        }
        if let Some(element) = dxf.child(&self.ns, "fill") {
            style.fill = fill(&self.colors, element, true);
        }
        if let Some(element) = dxf.child(&self.ns, "border") {
            apply_borders(&self.colors, element, &mut style.borders);
        }
        Ok(())
    }

    /// The style of a cell after the changes. `None` when the style stays.
    #[cold]
    #[inline(never)]
    pub(super) fn changed(
        &mut self,
        b: &mut SceneBuilder,
        budget: &mut Budget,
        xf: usize,
        change: &Change,
    ) -> Result<Option<SheetStyleId>> {
        if !change.has_style() {
            return Ok(None);
        }
        let key = (
            xf.min(self.xfs.len()),
            change.formats.clone(),
            change.scale,
            change.number_color,
        );
        if let Some(id) = self.changed.get(&key) {
            return Ok(Some(*id));
        }
        let from = self.xf(xf);
        let mut style = from.style.clone();
        let mut run = from.run.clone();
        for place in (0..=change.formats.len()).rev() {
            let dxf = change.formats.get(place).and_then(|at| self.dxf(*at));
            if let Some(dxf) = dxf {
                self.apply_dxf(b, dxf, &mut style, &mut run)?;
            }
            if let Some((stronger, color)) = change.scale
                && stronger == place
            {
                style.fill = Some(Fill::solid(ColorRef::Rgb { color }));
            }
        }
        style.number_format = self.code(xf, &change.formats);
        if let Some(color) = change
            .number_color
            .and_then(|at| self.colors.palette.get(at))
        {
            run.color = ColorRef::Rgb { color: *color };
        }
        style.font = b.run_format(run)?;
        budget.take(
            1,
            size_of::<ChangeKey>() + size_of_val(change.formats.as_slice()),
        )?;
        let id = b.sheet_style(style)?;
        self.changed.insert(key, id);
        Ok(Some(id))
    }
}
