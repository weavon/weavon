use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use weavon_archive::xml::{XmlElement, XmlNode, decode_utf8};
use weavon_archive::zip::Archive;
use weavon_core::Context;

use super::style::{Matched, Media, Node, Sheet, Style};
use super::work::{Stop, Work};
use super::{Report, Rule, has_word, quoted};
use crate::reader::archive_error;
use crate::{CrateResult, path};

/// The limit is for one book. The check does not measure the text after it.
const MAX_STEPS: usize = 100_000_000;
/// The limit is for the `style` elements and attributes of one page, and also
/// for all style files of the book. The check skips a page that needs more.
const MAX_CSS: usize = 4 << 20;

const STEPS_OF_ELEMENT: usize = 16;

const LARGE_PIXELS: f64 = 24.0;
const LARGE_PIXELS_OF_BOLD: f64 = 18.66;

pub(super) struct Contrast<'a> {
    files: HashMap<(String, Media), Option<Rc<Sheet>>>,
    size_of_files: usize,
    size_of_page: usize,
    work: Work<'a>,
}

struct Open<'a> {
    children: std::slice::Iter<'a, XmlNode>,
    style: Style,
}

impl<'c> Contrast<'c> {
    pub(super) fn new(context: &'c Context) -> Self {
        Self {
            files: HashMap::new(),
            size_of_files: 0,
            size_of_page: 0,
            work: Work::new(context, MAX_STEPS),
        }
    }

    pub(super) fn check(
        &mut self,
        html: &XmlElement,
        path: &str,
        archive: &mut Archive<'_>,
        report: &mut Report,
    ) -> CrateResult<()> {
        let result = self.measure(html, path, archive, report);
        self.work.end_page(result)
    }

    fn measure(
        &mut self,
        html: &XmlElement,
        path: &str,
        archive: &mut Archive<'_>,
        report: &mut Report,
    ) -> Result<(), Stop> {
        self.size_of_page = 0;
        let Some(sheets) = self.readable_sheets(html, path, archive)? else {
            return Ok(());
        };
        let mut found = HashSet::new();
        let mut nodes = vec![Node::of(html)];
        let reader = Style::OF_READER;
        let style = self.style(html, &nodes, reader, reader.pixels, &sheets)?;
        let root_pixels = style.pixels;
        let mut stack = vec![Open {
            children: html.children.iter(),
            style,
        }];
        while let Some(open) = stack.last_mut() {
            match open.children.next() {
                Some(XmlNode::Text(text)) => {
                    let has_words = || text.chars().any(char::is_alphanumeric);
                    if let Some(low) = LowContrast::of(open.style).filter(|_| has_words())
                        && found.insert(low.key())
                    {
                        report.add(Rule::ColorContrast, path, || low.message(text));
                    }
                }
                Some(XmlNode::Element(child)) if is_not_measured(child) => {}
                Some(XmlNode::Element(child)) => {
                    let parent = open.style;
                    nodes.push(Node::of(child));
                    let style = self.style(child, &nodes, parent, root_pixels, &sheets)?;
                    stack.push(Open {
                        children: child.children.iter(),
                        style,
                    });
                }
                None => {
                    stack.pop();
                    nodes.pop();
                }
            }
        }
        Ok(())
    }

    fn style(
        &mut self,
        element: &XmlElement,
        path: &[Node<'_>],
        parent: Style,
        root_pixels: Option<f64>,
        sheets: &[Rc<Sheet>],
    ) -> Result<Style, Stop> {
        self.work.take(STEPS_OF_ELEMENT + element.attrs.len())?;
        let mut matched = Matched::default();
        for (index, sheet) in sheets.iter().enumerate() {
            sheet.apply(index, path, &mut matched, &mut self.work)?;
        }
        if let Some(style) = element.attr_unqualified("style") {
            self.add_to_page(style)?;
            matched.add_attribute(style, &mut self.work)?;
        }
        Ok(matched.style(parent, default_style(element, parent), root_pixels))
    }

    fn add_to_page(&mut self, css: &str) -> Result<(), Stop> {
        self.size_of_page = self.size_of_page.saturating_add(css.len());
        if self.size_of_page > MAX_CSS {
            return Err(Stop::Limit);
        }
        Ok(())
    }

    fn readable_sheets(
        &mut self,
        html: &XmlElement,
        path: &str,
        archive: &mut Archive<'_>,
    ) -> Result<Option<Vec<Rc<Sheet>>>, Stop> {
        let mut sheets = Vec::new();
        for (source, media) in style_sources(html) {
            if media == Media::Never {
                continue;
            }
            let sheet = if source.name.local.as_str() == "style" {
                let css = source.all_text();
                self.add_to_page(&css)?;
                Sheet::parse(&css, media, &mut self.work)?.map(Rc::new)
            } else {
                let href = source.attr_unqualified("href").unwrap_or_default();
                self.file(path, href, media, archive)?
            };
            let Some(sheet) = sheet else {
                return Ok(None);
            };
            sheets.push(sheet);
        }
        Ok(Some(sheets))
    }

    fn file(
        &mut self,
        page: &str,
        href: &str,
        media: Media,
        archive: &mut Archive<'_>,
    ) -> Result<Option<Rc<Sheet>>, Stop> {
        self.work.take(STEPS_OF_ELEMENT + href.len())?;
        let Some(name) = path::resolve(path::parent(page), &path::decode(href)) else {
            return Ok(None);
        };
        let key = (name, media);
        if let Some(sheet) = self.files.get(&key) {
            return Ok(sheet.clone());
        }
        let bytes = archive.read(&key.0).map_err(archive_error)?;
        let css = bytes.as_deref().and_then(|bytes| decode_utf8(bytes).ok());
        let mut sheet = None;
        if let Some(css) = css {
            self.size_of_files = self.size_of_files.saturating_add(css.len());
            if self.size_of_files <= MAX_CSS {
                sheet = Sheet::parse(css, media, &mut self.work)?.map(Rc::new);
            }
        }
        self.files.insert(key, sheet.clone());
        Ok(sheet)
    }
}

/// Returns the styles of a page in the order of the page.
fn style_sources(html: &XmlElement) -> Vec<(&XmlElement, Media)> {
    let mut sources = Vec::new();
    let mut stack = vec![(html, false)];
    while let Some((element, is_optional)) = stack.pop() {
        let name = element.name.local.as_str();
        if name == "template" {
            continue;
        }
        if is_style(element) {
            let media = match element.attr_unqualified("media") {
                // The reader can select one of the styles with a title.
                _ if is_optional || element.attr_unqualified("title").is_some() => Media::Unknown,
                media => Media::parse(media.unwrap_or_default()),
            };
            sources.push((element, media));
        }
        // A reader with scripts ignores the content of a `noscript`.
        let is_optional = is_optional || name == "noscript";
        stack.extend(element.elements().map(|child| (child, is_optional)));
    }
    sources.reverse();
    sources
}

fn is_style(element: &XmlElement) -> bool {
    let is_css = || {
        element.attr_unqualified("type").is_none_or(|kind| {
            let kind = kind.split(';').next().unwrap_or_default().trim();
            kind.is_empty() || kind.eq_ignore_ascii_case("text/css")
        })
    };
    match element.name.local.as_str() {
        "style" => is_css(),
        "link" => {
            let rel = element.attr_unqualified("rel").unwrap_or_default();
            let rel = rel.to_ascii_lowercase();
            has_word(&rel, "stylesheet") && !has_word(&rel, "alternate") && is_css()
        }
        _ => false,
    }
}

fn is_not_measured(element: &XmlElement) -> bool {
    matches!(
        element.name.local.as_str(),
        "audio"
            | "canvas"
            | "datalist"
            | "head"
            | "iframe"
            | "noscript"
            | "object"
            | "script"
            | "style"
            | "svg"
            | "template"
            | "video"
    ) || element.attr_unqualified("hidden").is_some()
        // WCAG 1.4.3 has no limit for the contrast of a disabled control.
        || element.attr_unqualified("disabled").is_some()
}

fn default_style(element: &XmlElement, parent: Style) -> Style {
    let mut style = parent;
    let mut scale = 1.0;
    let has = |name| element.attr_unqualified(name).is_some();
    match element.name.local.as_str() {
        "a" if has("href") => style.ink = None,
        "button" | "input" | "mark" | "option" | "select" | "textarea" => {
            (style.ink, style.ground) = (None, None);
        }
        "h1" => (scale, style.is_bold) = (2.0, true),
        "h2" => (scale, style.is_bold) = (1.5, true),
        "h3" => (scale, style.is_bold) = (1.17, true),
        "h4" => style.is_bold = true,
        "h5" => (scale, style.is_bold) = (0.83, true),
        "h6" => (scale, style.is_bold) = (0.67, true),
        "b" | "strong" | "th" => style.is_bold = true,
        "big" => scale = 1.2,
        "small" | "sub" | "sup" => scale = 1.0 / 1.2,
        "font" if has("size") => style.pixels = None,
        _ => {}
    }
    style.pixels = style.pixels.map(|pixels| pixels * scale);
    if has("bgcolor") || has("background") {
        style.ground = None;
    }
    if has("color") || has("text") {
        style.ink = None;
    }
    style
}

struct LowContrast {
    ink: String,
    ground: String,
    ratio: f64,
    is_large: bool,
}

impl LowContrast {
    fn of(style: Style) -> Option<Self> {
        let is_visible = style.pixels.is_none_or(|pixels| pixels > 0.0);
        let ground = style
            .ground
            .filter(|_| is_visible && !style.is_unmeasurable)?;
        let ink = style.ink?.over_opaque(ground);
        let is_large = style.pixels.is_none_or(|pixels| {
            pixels >= LARGE_PIXELS || (style.is_bold && pixels >= LARGE_PIXELS_OF_BOLD)
        });
        let ratio = ink.contrast(ground);
        (ratio < minimum(is_large)).then(|| Self {
            ink: ink.hex(),
            ground: ground.hex(),
            ratio,
            is_large,
        })
    }

    fn key(&self) -> (String, String, bool) {
        (self.ink.clone(), self.ground.clone(), self.is_large)
    }

    fn message(&self, text: &str) -> String {
        let hundredths = (self.ratio * 100.0) as u32;
        let (whole, rest) = (hundredths / 100, hundredths % 100);
        weavon_data::concat_slices(&[
            "The text ",
            &quoted(text),
            " has the contrast ",
            &whole.to_string(),
            if rest < 10 { ".0" } else { "." },
            &rest.to_string(),
            " to 1 (",
            &self.ink,
            " on ",
            &self.ground,
            "). The minimum is ",
            if self.is_large { "3" } else { "4.5" },
            " to 1.",
        ])
    }
}

fn minimum(is_large: bool) -> f64 {
    if is_large { 3.0 } else { 4.5 }
}
