use super::SlideReader;
use crate::CrateResult as Result;
use std::collections::HashMap;

use weavon_archive::opc::{Relationship, resolve_target};
use weavon_archive::xml::XmlElement;
use weavon_ast::Text;
use weavon_pptx_scene::color::{ColorMap, ColorScheme, Palette, ThemeColor};
use weavon_pptx_scene::geometry::Emu;
use weavon_pptx_scene::source::*;

mod drawing;
mod text;

use drawing::{color, fill, line, lines, number, size, style_ref};
use text::{fonts, run_format, text_style};

/// The relationships of one part. A target is a path of the package, the name of
/// an image in the media bag, or a URL.
#[derive(Default)]
struct Links {
    all: Vec<(Relationship, String)>,
    by_id: HashMap<Text, usize>,
}

impl Links {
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
            links.by_id.insert(link.id.clone(), links.all.len());
            links.all.push((link, target));
        }
        Ok(links)
    }

    fn find(&self, id: &str) -> Option<&(Relationship, String)> {
        self.all.get(*self.by_id.get(id)?)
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

/// The index of each slide by the path of its part.
type Slides = HashMap<String, usize>;

/// What a part needs to read its elements.
struct Scope<'a> {
    links: Links,
    slides: &'a Slides,
    /// The drawing that PowerPoint saved for each diagram, with the
    /// relationship of the diagram data.
    diagrams: Vec<(String, XmlElement)>,
}

pub(super) fn begin<'a>(
    parts: &mut SlideReader<'_, '_>,
    presentation: &str,
    root: &XmlElement,
    slides: &'a Slides,
) -> Result<Reader<'a>> {
    let links = Links::of(parts, presentation)?;
    let ids = |list: &str, item: &str| -> Vec<String> {
        let list = root.child_local(list);
        let items = list.into_iter().flat_map(|list| list.children_local(item));
        items
            .filter_map(|item| links.path(relation(item, "id")?))
            .map(str::to_owned)
            .collect()
    };
    let mut reader = Reader {
        next: 0,
        slides,
        themes: HashMap::new(),
        layouts: HashMap::new(),
        deck: Deck {
            size: root.child_local("sldSz").map(size),
            first_slide_number: number(root, "firstSlideNum"),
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
    for master in ids("sldMasterIdLst", "sldMasterId") {
        reader.master(parts, &master)?;
    }
    Ok(reader)
}

/// An attribute of the relationships namespace, for example `r:id`.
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
    slides: &'a Slides,
    /// The index of each theme and each layout by the path of its part.
    themes: HashMap<String, usize>,
    layouts: HashMap<String, usize>,
    pub(super) deck: Deck,
}

impl<'a> Reader<'a> {
    fn scope(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<Scope<'a>> {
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
        })
    }

    fn elements(&mut self, root: &XmlElement, scope: &Scope<'_>) -> Vec<Element> {
        let tree = root
            .child_local("cSld")
            .and_then(|slide| slide.child_local("spTree"));
        tree.map(|tree| drawing::elements(tree, scope, &mut self.next))
            .unwrap_or_default()
    }

    fn theme(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<usize> {
        if let Some(index) = self.themes.get(path) {
            return Ok(*index);
        }
        let part = parts.package.xml(path)?;
        let scope = self.scope(parts, path)?;
        let index = self.deck.themes.len();
        self.themes.insert(path.to_owned(), index);
        self.deck.themes.push(theme(&part.root, &scope));
        Ok(index)
    }

    fn master(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<()> {
        let part = parts.package.xml(path)?;
        let (root, scope) = (&part.root, self.scope(parts, path)?);
        let theme = scope.links.of_kind("theme").map(str::to_owned);
        let styles = root.child_local("txStyles");
        let style = |name| {
            let own = styles.and_then(|styles| styles.child_local(name));
            own.map(text_style).unwrap_or_default()
        };
        let index = self.deck.masters.len();
        let master = Master {
            name: slide_name(root),
            theme: theme.map(|theme| self.theme(parts, &theme)).transpose()?,
            color_map: root
                .child_local("clrMap")
                .map(color_map)
                .unwrap_or_default(),
            background: background(root, &scope),
            elements: self.elements(root, &scope),
            title_style: style("titleStyle"),
            body_style: style("bodyStyle"),
            other_style: style("otherStyle"),
        };
        self.deck.masters.push(master);
        let list = root.child_local("sldLayoutIdLst");
        let ids = list
            .into_iter()
            .flat_map(|list| list.children_local("sldLayoutId"));
        for id in ids {
            if let Some(path) = relation(id, "id").and_then(|id| scope.links.path(id)) {
                self.layout(parts, path, index)?;
            }
        }
        Ok(())
    }

    fn layout(&mut self, parts: &mut SlideReader<'_, '_>, path: &str, master: usize) -> Result<()> {
        let part = parts.package.xml(path)?;
        let (root, scope) = (&part.root, self.scope(parts, path)?);
        let layout = Layout {
            name: slide_name(root),
            master,
            color_map: own_color_map(root),
            background: background(root, &scope),
            elements: self.elements(root, &scope),
            hide_master_shapes: flag(root, "showMasterSp") == Some(false),
        };
        let index = self.deck.layouts.len();
        self.layouts.insert(path.to_owned(), index);
        self.deck.layouts.push(layout);
        Ok(())
    }

    pub(super) fn slide(
        &mut self,
        parts: &mut SlideReader<'_, '_>,
        path: &str,
        root: &XmlElement,
    ) -> Result<()> {
        let scope = self.scope(parts, path)?;
        let layout = scope
            .links
            .of_kind("slideLayout")
            .and_then(|path| self.layouts.get(path).copied());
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
        let notes = scope
            .links
            .of_kind("notesSlide")
            .map(|path| self.notes(parts, path))
            .transpose()?
            .flatten();
        let (notes, notes_style) = match notes {
            Some(body) => (Some(body.paragraphs), body.list_style),
            None => (None, TextStyle::default()),
        };
        let slide = Slide {
            layout,
            color_map,
            background: background(root, &scope),
            elements: self.elements(root, &scope),
            hide_base_shapes: flag(root, "showMasterSp") == Some(false),
            hidden: flag(root, "show") == Some(false),
            notes,
            notes_style,
        };
        self.deck.slides.push(slide);
        Ok(())
    }

    /// The text of the body placeholder of a notes page.
    fn notes(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<Option<TextBody>> {
        let part = parts.package.xml(path)?;
        let scope = self.scope(parts, path)?;
        let elements = self.elements(&part.root, &scope);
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

    fn table_styles(&mut self, parts: &mut SlideReader<'_, '_>, path: &str) -> Result<()> {
        let part = parts.package.xml(path)?;
        let scope = self.scope(parts, path)?;
        let styles = part.root.children_local("tblStyle");
        self.deck.table_styles = styles.map(|style| table_style(style, &scope)).collect();
        Ok(())
    }
}

/// The relationship of the drawing that PowerPoint saved for a diagram
/// (`dsp:dataModelExt/@relId`).
fn saved_drawing(data: &XmlElement) -> Option<&str> {
    let list = data.child_local("extLst")?;
    let extension = list
        .elements()
        .find_map(|item| item.child_local("dataModelExt"))?;
    extension.attr_unqualified("relId")
}

fn slide_name(root: &XmlElement) -> String {
    let name = root
        .child_local("cSld")
        .and_then(|slide| slide.attr_unqualified("name"));
    name.unwrap_or_default().to_owned()
}

fn color_map(source: &XmlElement) -> ColorMap {
    let attrs = source.attrs.iter();
    attrs.fold(
        ColorMap::default(),
        |map, (name, value)| match ThemeColor::from_name(value) {
            Some(target) => map.with(&name.local, target),
            None => map,
        },
    )
}

fn own_color_map(root: &XmlElement) -> Option<ColorMap> {
    let own = root
        .child_local("clrMapOvr")?
        .child_local("overrideClrMapping")?;
    Some(color_map(own))
}

fn background(root: &XmlElement, scope: &Scope<'_>) -> Option<BackgroundSource> {
    let source = root.child_local("cSld")?.child_local("bg")?;
    if let Some(reference) = source.child_local("bgRef") {
        return Some(BackgroundSource::Theme(style_ref(reference)));
    }
    fill(source.child_local("bgPr")?, scope).map(BackgroundSource::Fill)
}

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
        let items = list(name).into_iter().flat_map(|list| list.elements());
        items
            .map(|item| drawing::one_fill(item, scope).unwrap_or(FillSource::None))
            .collect()
    };
    Theme {
        name: root.attr_unqualified("name").unwrap_or_default().to_owned(),
        colors,
        major: class("majorFont"),
        minor: class("minorFont"),
        fills: fills("fillStyleLst"),
        lines: list("lnStyleLst")
            .into_iter()
            .flat_map(|list| list.children_local("ln"))
            .map(|item| line(item, scope))
            .collect(),
        background_fills: fills("bgFillStyleLst"),
    }
}

fn table_style(source: &XmlElement, scope: &Scope<'_>) -> TableStyle {
    let part = |name| {
        let Some(part) = source.child_local(name) else {
            return TablePartStyle::default();
        };
        let mut text = RunSource::default();
        if let Some(own) = part.child_local("tcTxStyle") {
            text = run_format(own, &Links::default(), &Slides::new());
            text.bold = flag(own, "b");
            text.italic = flag(own, "i");
            text.color = color(own);
        }
        let look = part.child_local("tcStyle");
        let borders = look.and_then(|look| look.child_local("tcBdr"));
        let edge = |name| {
            let edge = borders?.child_local(name)?;
            if let Some(own) = edge.child_local("ln") {
                return Some(line(own, scope));
            }
            Some(LineSource {
                style: Some(style_ref(edge.child_local("lnRef")?)),
                ..LineSource::default()
            })
        };
        TablePartStyle {
            text,
            fill: look
                .and_then(|look| look.child_local("fill"))
                .and_then(|own| fill(own, scope)),
            fill_ref: look
                .and_then(|look| look.child_local("fillRef"))
                .map(style_ref),
            lines: Sides {
                left: edge("left"),
                top: edge("top"),
                right: edge("right"),
                bottom: edge("bottom"),
            },
            inside_h: edge("insideH"),
            inside_v: edge("insideV"),
        }
    };
    TableStyle {
        id: source
            .attr_unqualified("styleId")
            .unwrap_or_default()
            .to_owned(),
        whole: part("wholeTbl"),
        band1_columns: part("band1V"),
        band2_columns: part("band2V"),
        band1_rows: part("band1H"),
        band2_rows: part("band2H"),
        first_row: part("firstRow"),
        last_row: part("lastRow"),
        first_column: part("firstCol"),
        last_column: part("lastCol"),
    }
}

fn table(source: &XmlElement, scope: &Scope<'_>) -> Table {
    let look = source.child_local("tblPr");
    let has = |name| look.and_then(|look| flag(look, name)).unwrap_or_default();
    let grid = source.child_local("tblGrid");
    let columns = grid
        .into_iter()
        .flat_map(|grid| grid.children_local("gridCol"));
    let style = look.and_then(|look| look.child_local("tableStyleId"));
    Table {
        columns: columns
            .map(|column| number(column, "w").unwrap_or_default())
            .collect(),
        rows: source
            .children_local("tr")
            .map(|row| TableRow {
                height: number(row, "h").unwrap_or_default(),
                cells: row
                    .children_local("tc")
                    .map(|cell| table_cell(cell, scope))
                    .collect(),
            })
            .collect(),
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

fn table_cell(source: &XmlElement, scope: &Scope<'_>) -> TableCell {
    let look = source.child_local("tcPr");
    let inset = |name| -> Option<Emu> { number(look?, name) };
    TableCell {
        grid_span: number(source, "gridSpan"),
        row_span: number(source, "rowSpan"),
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
