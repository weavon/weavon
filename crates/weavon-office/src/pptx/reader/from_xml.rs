use std::cell::Cell;

use super::SlideReader;
use crate::CrateResult as Result;

use weavon_archive::opc::{Relationship, resolve_target};
use weavon_archive::xml::XmlElement;
use weavon_pptx_scene::color::{ColorMap, ColorScheme, Palette, ThemeColor};
use weavon_pptx_scene::geometry::Emu;
use weavon_pptx_scene::source::*;

mod drawing;
mod text;

use drawing::{attr_emu, attr_u32, color, fill, line, lines, size, style_ref};
use text::{fonts, run_format, text_style};

/// The relationships of one part. A target is a path of the package, the name of
/// an image in the media bag, or a URL.
#[derive(Default)]
struct Links {
    all: Vec<(Relationship, String)>,
}

impl Links {
    #[inline(never)]
    fn of(parts: &mut SlideReader<'_, '_>, path: &str) -> Result<Self> {
        let mut links = Self::default();
        for link in parts.package.relationships(path)? {
            let target = if link.external {
                link.target.to_string()
            } else {
                let Some(target) = resolve_target(path, &link.target) else {
                    continue;
                };
                if is_kind(&link, "image") {
                    if !parts.package.contains(&target) {
                        continue;
                    };
                    parts.media_part(target)?
                } else {
                    target
                }
            };
            links.all.push((link, target));
        }
        Ok(links)
    }

    fn find(&self, id: &str) -> Option<&(Relationship, String)> {
        self.all.iter().rev().find(|(link, _)| &*link.id == id)
    }

    fn path(&self, id: &str) -> Option<&str> {
        let (link, target) = self.find(id)?;
        (!link.external).then_some(target)
    }

    fn of_kind(&self, kind: &str) -> Option<&str> {
        let found = self
            .all
            .iter()
            .find(|(link, _)| !link.external && is_kind(link, kind));
        found.map(|(_, target)| target.as_str())
    }
}

fn is_kind(link: &Relationship, kind: &str) -> bool {
    link.kind.rsplit('/').next() == Some(kind)
}

/// The path of each slide in presentation order.
type Slides = [String];

fn slide_index(slides: &Slides, target: &str) -> Option<usize> {
    slides.iter().rposition(|path| path == target)
}

/// What a part needs to read its elements.
struct Scope<'a> {
    links: Links,
    slides: &'a Slides,
    /// The drawing that PowerPoint saved for each diagram, with the
    /// relationship of the diagram data.
    diagrams: Vec<(String, XmlElement)>,
    guides_left: &'a Cell<usize>,
}

#[inline(never)]
pub(super) fn begin<'a>(
    parts: &mut SlideReader<'_, '_>,
    presentation: &str,
    root: &XmlElement,
    slides: &'a Slides,
    max_guides: usize,
) -> Result<Reader<'a>> {
    let links = Links::of(parts, presentation)?;
    let mut master_paths = Vec::new();
    if let Some(list) = root.child_local("sldMasterIdLst") {
        for item in list.children_local("sldMasterId") {
            if let Some(id) = relation(item, "id")
                && let Some(path) = links.path(id)
            {
                master_paths.push(path.to_owned());
            }
        }
    }
    let mut reader = Reader {
        next: 0,
        guides_left: Cell::new(max_guides.saturating_add(1)),
        slides,
        themes: Vec::new(),
        layouts: Vec::new(),
        deck: Deck {
            size: root.child_local("sldSz").map(size),
            first_slide_number: attr_u32(root, "firstSlideNum"),
            default_text: root
                .child_local("defaultTextStyle")
                .map(text_style)
                .unwrap_or_default(),
            ..Deck::default()
        },
    };
    if let Some(styles) = links.of_kind("tableStyles") {
        reader.table_styles(parts, styles)?;
    }
    for master in master_paths {
        parts.context.check_deadline()?;
        reader.master(parts, &master)?;
    }
    Ok(reader)
}

/// An attribute of the relationships namespace, for example `r:id`.
#[inline(never)]
fn relation<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    let mut attrs = element.attrs.iter();
    let found = attrs.find(|(key, _)| {
        &*key.local == name
            && matches!(
                key.ns.as_deref(),
                Some(
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                        | "http://purl.oclc.org/ooxml/officeDocument/relationships"
                )
            )
    });
    found.map(|(_, value)| value.as_str())
}

#[inline(never)]
fn flag(element: &XmlElement, name: &str) -> Option<bool> {
    let value = element.attr_unqualified(name)?;
    match value.trim() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

pub(super) struct Reader<'a> {
    next: u32,
    guides_left: Cell<usize>,
    slides: &'a Slides,
    /// The index of each theme and each layout by the path of its part.
    themes: Vec<(String, usize)>,
    layouts: Vec<(String, usize)>,
    pub(super) deck: Deck,
}

impl<'a> Reader<'a> {
    #[inline(never)]
    fn scope<'s>(&'s self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<Scope<'s>> {
        let links = Links::of(parts, path)?;
        let mut diagrams = Vec::new();
        for (link, target) in &links.all {
            if !link.external && is_kind(link, "diagramData") {
                let data = parts.package.xml(target)?;
                let Some(saved) = saved_drawing(&data.root).and_then(|id| links.path(id)) else {
                    continue;
                };
                let drawing = parts.package.xml(saved)?;
                let tree = drawing.root.child_local("spTree");
                diagrams.extend(tree.map(|tree| (link.id.to_string(), tree.clone())));
            }
        }
        Ok(Scope {
            links,
            slides: self.slides,
            diagrams,
            guides_left: &self.guides_left,
        })
    }

    fn elements(root: &XmlElement, scope: &Scope<'_>, next: &mut u32) -> Vec<Element> {
        let tree = root
            .child_local("cSld")
            .and_then(|slide| slide.child_local("spTree"));
        tree.map(|tree| drawing::elements(tree, scope, next))
            .unwrap_or_default()
    }

    #[inline(never)]
    fn theme(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<usize> {
        if let Some((_, index)) = self.themes.iter().find(|(known, _)| known == path) {
            return Ok(*index);
        }
        let part = parts.package.xml(path)?;
        let built = {
            let scope = self.scope(parts, path)?;
            theme(&part.root, &scope)
        };
        let index = self.deck.themes.len();
        self.themes.push((path.to_owned(), index));
        self.deck.themes.push(built);
        Ok(index)
    }

    #[inline(never)]
    fn master(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<()> {
        let part = parts.package.xml(path)?;
        let root = &part.root;
        let styles = root.child_local("txStyles");
        let style = |name| {
            let own = styles.and_then(|styles| styles.child_local(name));
            own.map(text_style).unwrap_or_default()
        };
        let mut next = self.next;
        let (theme_path, bg, elems, layout_paths) = {
            let scope = self.scope(parts, path)?;
            let theme_path = scope.links.of_kind("theme").map(str::to_owned);
            let bg = background(root, &scope);
            let elems = Self::elements(root, &scope, &mut next);
            let mut layout_paths = Vec::new();
            if let Some(list) = root.child_local("sldLayoutIdLst") {
                for id in list.children_local("sldLayoutId") {
                    if let Some(id) = relation(id, "id")
                        && let Some(path) = scope.links.path(id)
                    {
                        layout_paths.push(path.to_owned());
                    }
                }
            }
            (theme_path, bg, elems, layout_paths)
        };
        self.next = next;
        let index = self.deck.masters.len();
        let master = Master {
            name: slide_name(root),
            theme: theme_path
                .map(|theme| self.theme(parts, &theme))
                .transpose()?,
            color_map: root
                .child_local("clrMap")
                .map(color_map)
                .unwrap_or_default(),
            background: bg,
            elements: elems,
            title_style: style("titleStyle"),
            body_style: style("bodyStyle"),
            other_style: style("otherStyle"),
        };
        self.deck.masters.push(master);
        for path in layout_paths {
            parts.context.check_deadline()?;
            self.layout(parts, &path, index)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn layout(&mut self, parts: &mut SlideReader<'_, '_>, path: &str, master: usize) -> Result<()> {
        let part = parts.package.xml(path)?;
        let root = &part.root;
        let mut next = self.next;
        let (bg, elems) = {
            let scope = self.scope(parts, path)?;
            (
                background(root, &scope),
                Self::elements(root, &scope, &mut next),
            )
        };
        self.next = next;
        let layout = Layout {
            name: slide_name(root),
            master,
            color_map: own_color_map(root),
            background: bg,
            elements: elems,
            hide_master_shapes: flag(root, "showMasterSp") == Some(false),
        };
        let index = self.deck.layouts.len();
        self.layouts.push((path.to_owned(), index));
        self.deck.layouts.push(layout);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn slide(
        &mut self,
        parts: &mut SlideReader<'_, '_>,
        path: &str,
        root: &XmlElement,
    ) -> Result<()> {
        let mut next = self.next;
        let (layout, notes_path, bg, elems) = {
            let scope = self.scope(parts, path)?;
            let layout = scope.links.of_kind("slideLayout").and_then(|path| {
                self.layouts
                    .iter()
                    .rev()
                    .find_map(|(known, index)| (known == path).then_some(*index))
            });
            let notes_path = scope.links.of_kind("notesSlide").map(str::to_owned);
            let bg = background(root, &scope);
            let elems = Self::elements(root, &scope, &mut next);
            (layout, notes_path, bg, elems)
        };
        self.next = next;
        let use_master = root
            .child_local("clrMapOvr")
            .and_then(|map| map.child_local("masterClrMapping"))
            .is_some();
        let color_map = if use_master {
            layout
                .and_then(|id| self.deck.layouts.get(id))
                .and_then(|layout| self.deck.masters.get(layout.master))
                .map(|master| master.color_map)
        } else {
            own_color_map(root)
        };
        let notes = if parts.include_notes {
            notes_path
                .as_deref()
                .map(|path| self.notes(parts, path))
                .transpose()?
                .flatten()
        } else {
            None
        };
        let (notes, notes_style) = match notes {
            Some(body) => (Some(body.paragraphs), body.list_style),
            None => (None, TextStyle::default()),
        };
        let slide = Slide {
            layout,
            color_map,
            background: bg,
            elements: elems,
            hide_base_shapes: flag(root, "showMasterSp") == Some(false),
            hidden: !parts.include_hidden && flag(root, "show") == Some(false),
            notes,
            notes_style,
        };
        self.deck.slides.push(slide);
        Ok(())
    }

    /// The text of the body placeholder of a notes page.
    #[inline(never)]
    fn notes(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<Option<TextBody>> {
        let part = parts.package.xml(path)?;
        let mut next = self.next;
        let elements = {
            let scope = self.scope(parts, path)?;
            Self::elements(&part.root, &scope, &mut next)
        };
        self.next = next;
        Ok(elements.into_iter().find_map(|element| match element {
            Element {
                placeholder:
                    Some(Placeholder {
                        kind: PlaceholderKind::Body,
                        ..
                    }),
                kind: ElementKind::Shape(shape),
                ..
            } => shape.text,
            _ => None,
        }))
    }

    #[inline(never)]
    fn table_styles(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<()> {
        let part = parts.package.xml(path)?;
        let out = {
            let scope = self.scope(parts, path)?;
            let mut out = Vec::new();
            for style in part.root.children_local("tblStyle") {
                out.push(table_style(style, &scope));
            }
            out
        };
        self.deck.table_styles = out;
        Ok(())
    }
}

/// The relationship of the drawing that PowerPoint saved for a diagram
/// (`dsp:dataModelExt/@relId`).
fn saved_drawing(data: &XmlElement) -> Option<&str> {
    let list = data.child_local("extLst")?;
    for item in list.elements() {
        if let Some(extension) = item.child_local("dataModelExt") {
            return extension.attr_unqualified("relId");
        }
    }
    None
}

fn slide_name(root: &XmlElement) -> String {
    let name = root
        .child_local("cSld")
        .and_then(|slide| slide.attr_unqualified("name"));
    name.unwrap_or_default().to_owned()
}

#[inline(never)]
fn color_map(source: &XmlElement) -> ColorMap {
    let mut map = ColorMap::default();
    for (name, value) in &source.attrs {
        if let Some(target) = ThemeColor::from_name(value) {
            map = map.with(&name.local, target);
        }
    }
    map
}

#[inline(never)]
fn own_color_map(root: &XmlElement) -> Option<ColorMap> {
    let own = root
        .child_local("clrMapOvr")?
        .child_local("overrideClrMapping")?;
    Some(color_map(own))
}

#[inline(never)]
fn background(root: &XmlElement, scope: &Scope<'_>) -> Option<BackgroundSource> {
    let source = root.child_local("cSld")?.child_local("bg")?;
    if let Some(reference) = source.child_local("bgRef") {
        return Some(BackgroundSource::Theme(style_ref(reference)));
    }
    fill(source.child_local("bgPr")?, scope).map(BackgroundSource::Fill)
}

#[inline(never)]
fn theme(root: &XmlElement, scope: &Scope<'_>) -> Theme {
    let elements = root.child_local("themeElements");
    let part = |name| elements.and_then(|elements| elements.child_local(name));
    let mut colors = ColorScheme::default();
    if let Some(source) = part("clrScheme") {
        for own in source.elements() {
            let known = ThemeColor::from_name(&own.name.local);
            if let Some((slot, value)) = known.zip(color(own)) {
                let palette = Palette::default();
                colors = colors.with(slot, palette.resolve(&value, None).color.rgb());
            }
        }
    }
    let class = |name| {
        let own = part("fontScheme").and_then(|scheme| scheme.child_local(name));
        own.map(fonts).unwrap_or_default()
    };
    let list = |name| part("fmtScheme").and_then(|scheme| scheme.child_local(name));
    let fills = |name| -> Vec<FillSource> {
        let mut out = Vec::new();
        if let Some(holder) = list(name) {
            for item in holder.elements() {
                out.push(drawing::one_fill(item, scope).unwrap_or(FillSource::None));
            }
        }
        out
    };
    let mut theme_lines = Vec::new();
    if let Some(holder) = list("lnStyleLst") {
        for item in holder.children_local("ln") {
            theme_lines.push(line(item, scope));
        }
    }
    Theme {
        name: root.attr_unqualified("name").unwrap_or_default().to_owned(),
        colors,
        major: class("majorFont"),
        minor: class("minorFont"),
        fills: fills("fillStyleLst"),
        lines: theme_lines,
        background_fills: fills("bgFillStyleLst"),
    }
}

#[inline(never)]
fn read_table_part(source: &XmlElement, name: &str, scope: &Scope<'_>, out: &mut TablePartStyle) {
    let Some(part) = source.child_local(name) else {
        return;
    };
    if let Some(own) = part.child_local("tcTxStyle") {
        let mut text = run_format(own, &Links::default(), &[]);
        text.bold = flag(own, "b");
        text.italic = flag(own, "i");
        text.color = color(own);
        out.text = text;
    }
    let Some(look) = part.child_local("tcStyle") else {
        return;
    };
    out.fill = look.child_local("fill").and_then(|own| fill(own, scope));
    out.fill_ref = look.child_local("fillRef").map(style_ref);
    let Some(borders) = look.child_local("tcBdr") else {
        return;
    };
    for (tag, slot) in [
        ("left", &mut out.lines.left),
        ("top", &mut out.lines.top),
        ("right", &mut out.lines.right),
        ("bottom", &mut out.lines.bottom),
        ("insideH", &mut out.inside_h),
        ("insideV", &mut out.inside_v),
    ] {
        let Some(edge) = borders.child_local(tag) else {
            continue;
        };
        *slot = if let Some(own) = edge.child_local("ln") {
            Some(line(own, scope))
        } else {
            edge.child_local("lnRef").map(|r| LineSource {
                style: Some(style_ref(r)),
                ..LineSource::default()
            })
        };
    }
}

#[inline(never)]
fn table_style(source: &XmlElement, scope: &Scope<'_>) -> TableStyle {
    let mut style = TableStyle {
        id: source
            .attr_unqualified("styleId")
            .unwrap_or_default()
            .to_owned(),
        ..TableStyle::default()
    };
    read_table_part(source, "wholeTbl", scope, &mut style.whole);
    read_table_part(source, "band1V", scope, &mut style.band1_columns);
    read_table_part(source, "band2V", scope, &mut style.band2_columns);
    read_table_part(source, "band1H", scope, &mut style.band1_rows);
    read_table_part(source, "band2H", scope, &mut style.band2_rows);
    read_table_part(source, "firstRow", scope, &mut style.first_row);
    read_table_part(source, "lastRow", scope, &mut style.last_row);
    read_table_part(source, "firstCol", scope, &mut style.first_column);
    read_table_part(source, "lastCol", scope, &mut style.last_column);
    style
}

#[inline(never)]
fn table(source: &XmlElement, scope: &Scope<'_>) -> Table {
    let look = source.child_local("tblPr");
    let has = |name| look.and_then(|look| flag(look, name)).unwrap_or_default();
    let mut columns = Vec::new();
    if let Some(grid) = source.child_local("tblGrid") {
        for column in grid.children_local("gridCol") {
            columns.push(attr_emu(column, "w").unwrap_or_default());
        }
    }
    let mut rows = Vec::new();
    for row in source.children_local("tr") {
        let mut cells = Vec::new();
        for cell in row.children_local("tc") {
            cells.push(table_cell(cell, scope));
        }
        rows.push(TableRow {
            height: attr_emu(row, "h").unwrap_or_default(),
            cells,
        });
    }
    let style = look.and_then(|look| look.child_local("tableStyleId"));
    Table {
        columns,
        rows,
        style: style.map(|style| style.text().trim().to_owned()),
        parts: TableParts {
            first_row: has("firstRow"),
            last_row: has("lastRow"),
            first_column: has("firstCol"),
            last_column: has("lastCol"),
            band_rows: has("bandRow"),
            band_columns: has("bandCol"),
        },
    }
}

#[inline(never)]
fn table_cell(source: &XmlElement, scope: &Scope<'_>) -> TableCell {
    let look = source.child_local("tcPr");
    let inset = |name| -> Option<Emu> { attr_emu(look?, name) };
    TableCell {
        grid_span: attr_u32(source, "gridSpan"),
        row_span: attr_u32(source, "rowSpan"),
        h_merge: flag(source, "hMerge").unwrap_or_default(),
        v_merge: flag(source, "vMerge").unwrap_or_default(),
        text: text::body(source.child_local("txBody"), scope),
        fill: look.and_then(|look| fill(look, scope)),
        lines: look.map(|look| lines(look, scope)).unwrap_or_default(),
        insets: Sides {
            left: inset("marL"),
            top: inset("marT"),
            right: inset("marR"),
            bottom: inset("marB"),
        },
        anchor: look.and_then(|look| text::anchor(look.attr_unqualified("anchor")?)),
        direction: look.and_then(|look| TextDirection::from_name(look.attr_unqualified("vert")?)),
    }
}
