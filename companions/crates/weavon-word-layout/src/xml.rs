use super::*;
use alloc::{borrow::Cow, collections::BTreeMap};
use weavon_opc_kernel::{
    opc::{Relationship, Target},
    xml_ns::{Kind, NodeId, XmlDoc},
};

const WORD: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const RELATIONSHIPS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/",
];
/// The extensions whose `mc:Choice` this crate lays out.
const EXTENSIONS: [&str; 6] = [
    "http://schemas.microsoft.com/office/word/2010/wordprocessingShape",
    "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup",
    "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas",
    "http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing",
    "http://schemas.microsoft.com/office/drawing/2010/main",
    "http://schemas.openxmlformats.org/drawingml/2006/chart",
];
const STORIES: [&str; 9] = [
    "styles",
    "settings",
    "numbering",
    "footnotes",
    "endnotes",
    "fontTable",
    "theme",
    "header",
    "footer",
];
/// The parts that count under their usual names when no relationship names one.
const NAMED: [(&str, &str); 7] = [
    ("styles", "styles.xml"),
    ("settings", "settings.xml"),
    ("numbering", "numbering.xml"),
    ("footnotes", "footnotes.xml"),
    ("endnotes", "endnotes.xml"),
    ("fontTable", "fontTable.xml"),
    ("theme", "theme/theme1.xml"),
];

fn role(link: &Relationship) -> &str {
    RELATIONSHIPS
        .iter()
        .find_map(|base| link.relationship_type.strip_prefix(base))
        .unwrap_or("")
}
fn internal(link: &Relationship) -> Option<&str> {
    match &link.resolved {
        Target::Internal(part) => Some(part.as_str()),
        _ => None,
    }
}

type Bodies<'a> = BTreeMap<&'a str, weavon_opc_kernel::opc::PartBytes<'a>>;

pub(crate) struct Stories<'a> {
    pub package: &'a Package<'a>,
    pub main: &'a str,
    docs: Bodies<'a>,
    shared: BTreeMap<&'a str, &'a str>,
}
impl<'a> Stories<'a> {
    pub fn new(package: &'a Package<'a>, f: &mut Fuel) -> Result<Self> {
        let main = package
            .relationships(None)
            .and_then(|links| {
                let links = links.links().iter();
                links
                    .filter(|link| role(link) == "officeDocument")
                    .find_map(internal)
            })
            .ok_or(WordLayoutError::Invalid("main document part"))?;
        let mut parts = Self {
            package,
            main,
            docs: BTreeMap::new(),
            shared: BTreeMap::new(),
        };
        parts.load(main, f)?;
        for link in package
            .relationships(Some(main))
            .map_or(&[][..], |links| links.links())
        {
            f.step(STORIES.len())?;
            let kind = role(link);
            if STORIES.contains(&kind)
                && let Some(path) = internal(link)
            {
                f.reserve(256)?;
                parts.shared.entry(kind).or_insert(path);
                parts.load(path, f)?;
            }
        }
        let folder = main.rfind('/').map_or("", |end| &main[..=end]);
        for part in package.parts() {
            f.step(NAMED.len())?;
            let name = part.name().strip_prefix(folder);
            if let Some((kind, _)) = NAMED.iter().find(|(_, usual)| name == Some(usual))
                && !parts.shared.contains_key(kind)
            {
                f.reserve(256)?;
                parts.shared.insert(kind, part.name());
                parts.load(part.name(), f)?;
            }
        }
        Ok(parts)
    }
    fn load(&mut self, path: &'a str, f: &mut Fuel) -> Result<()> {
        if self.docs.contains_key(path) {
            return Ok(());
        }
        let Some(part) = self.package.part(path) else {
            return Ok(());
        };
        f.reserve(384)?;
        self.docs
            .insert(path, part.read(&mut weavon_office_io::session(f))?);
        Ok(())
    }
}

pub(crate) struct Parts<'a> {
    pub package: &'a Package<'a>,
    pub main: &'a str,
    docs: BTreeMap<&'a str, XmlDoc<'a>>,
    shared: &'a BTreeMap<&'a str, &'a str>,
}

impl<'a> Parts<'a> {
    pub fn parse(stories: &'a Stories<'a>, f: &mut Fuel) -> Result<Self> {
        let mut docs = BTreeMap::new();
        for (&path, bytes) in &stories.docs {
            let doc = bytes.xml(f)?;
            f.step(
                doc.nodes()
                    .len()
                    .checked_mul(32)
                    .ok_or(BudgetError::Overflow)?,
            )?;
            docs.insert(path, doc);
        }
        Ok(Self {
            package: stories.package,
            main: stories.main,
            docs,
            shared: &stories.shared,
        })
    }

    pub fn get(&self, path: &str) -> El<'_> {
        self.docs.get(path).map_or(El::default(), El::root)
    }
    /// The part that the main document names by the type of its relationship.
    pub fn shared(&self, kind: &str) -> El<'_> {
        self.shared.get(kind).map_or(El::default(), |p| self.get(p))
    }
    pub fn path(&self, kind: &str) -> &'a str {
        self.shared.get(kind).copied().unwrap_or("")
    }
    pub fn target(&self, source: &str, id: &str) -> Option<&'a str> {
        internal(self.package.relationships(Some(source))?.get(id)?)
    }
}
#[derive(Clone, Copy, Default)]
pub(crate) struct El<'a>(Option<(&'a XmlDoc<'a>, NodeId)>);
impl<'a> El<'a> {
    pub fn root(doc: &'a XmlDoc<'a>) -> Self {
        Self(Some((doc, doc.root())))
    }
    pub fn present(self) -> bool {
        self.0.is_some()
    }
    pub fn raw(self) -> &'a str {
        self.0.and_then(|(d, id)| d.raw(id)).unwrap_or("")
    }
    pub fn name(self) -> &'a str {
        self.0
            .and_then(|(d, id)| d.node(id)?.element().map(|e| e.expanded.local))
            .unwrap_or("")
    }
    fn ns(self) -> &'a str {
        self.0
            .and_then(|(d, id)| d.node(id)?.element().map(|e| e.expanded.namespace.as_ref()))
            .unwrap_or("")
    }
    pub fn is_word(self) -> bool {
        WORD.contains(&self.ns())
    }
    pub fn is_math(self) -> bool {
        self.ns().ends_with("/math")
    }
    pub fn attr(self, key: &str) -> Option<&'a str> {
        let (doc, id) = self.0?;
        doc.node(id)?
            .element()?
            .attributes
            .iter()
            .find(|a| a.expanded.local == key)
            .map(|a| a.value.as_ref())
    }
    pub fn has_attributes(self) -> bool {
        let node = self.0.and_then(|(doc, id)| doc.node(id)?.element());
        node.is_some_and(|e| !e.attributes.is_empty())
    }
    pub fn val(self) -> Option<&'a str> {
        self.attr("val")
    }
    pub fn num(self, key: &str, default: i64) -> i64 {
        self.attr(key)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .map(i64::from)
            .unwrap_or(default)
    }
    /// A length in twips, or with a unit such as `12pt`, in units of `1/per` twip.
    fn length(self, key: &str, per: f64) -> Option<i64> {
        let text = self.attr(key)?.trim();
        let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let twips = match &text[digits.len()..] {
            "" => 1. / per,
            "pt" => 20.,
            "in" => 1440.,
            "cm" => 1440. / 2.54,
            "mm" => 1440. / 25.4,
            "pc" | "pi" => 240.,
            _ => return None,
        };
        let value = digits.parse::<f64>().ok()? * twips * per;
        (value.abs() <= f64::from(i32::MAX)).then(|| value.round() as i64)
    }
    pub fn twips(self, key: &str) -> Option<i64> {
        self.length(key, 1.)
    }
    pub fn half_points(self, key: &str) -> Option<i64> {
        self.length(key, 0.1)
    }
    pub fn on(self) -> bool {
        self.present() && self.flag("val", true)
    }
    pub fn flag(self, key: &str, default: bool) -> bool {
        self.attr(key)
            .map_or(default, |v| !matches!(v, "0" | "false" | "off"))
    }
    pub fn children(self) -> impl Iterator<Item = Self> + 'a {
        self.0.into_iter().flat_map(|(doc, id)| {
            doc.children(id)
                .filter_map(move |node| node.element().map(|_| Self(Some((doc, node.id)))))
        })
    }
    pub fn subtree(self) -> impl Iterator<Item = Self> + 'a {
        self.0.into_iter().flat_map(|(doc, id)| {
            doc.subtree(id)
                .iter()
                .filter_map(move |node| node.element().map(|_| Self(Some((doc, node.id)))))
        })
    }
    pub fn child(self, name: &str) -> Self {
        self.children()
            .find(|e| e.name() == name)
            .unwrap_or_default()
    }
    pub fn find(self, name: &str) -> Self {
        self.subtree()
            .find(|e| e.name() == name)
            .unwrap_or_default()
    }
    /// The text directly inside the element, also when comments split it.
    pub fn text(self) -> Cow<'a, str> {
        let Some((doc, id)) = self.0 else {
            return Cow::Borrowed("");
        };
        let mut parts = doc.children(id).filter_map(|n| match &n.kind {
            Kind::Text(t) | Kind::Cdata(t) => Some(t.as_ref()),
            _ => None,
        });
        let first = parts.next().unwrap_or("");
        parts.fold(Cow::Borrowed(first), |text, more| text + more)
    }
    pub fn content(self, f: &mut Fuel) -> Result<String> {
        let mut s = String::new();
        for t in self.subtree() {
            f.step(1)?;
            if t.name() == "t" {
                let part = t.text();
                reserve(f, part.len(), 2)?;
                s.push_str(&part);
            }
        }
        Ok(s)
    }
    fn namespace(self, prefix: &str, f: &mut Fuel) -> Result<Option<&'a str>> {
        let Some((doc, id)) = self.0 else {
            return Ok(None);
        };
        let mut node = doc.node(id);
        while let Some(here) = node {
            let attributes = here.element().map_or(&[][..], |e| &e.attributes);
            f.step(attributes.len() + 1)?;
            let found = attributes
                .iter()
                .find(|a| a.name.prefix == Some("xmlns") && a.name.local == prefix);
            if let Some(found) = found {
                return Ok(Some(found.value.as_ref()));
            }
            node = here.parent.and_then(|id| doc.node(id));
        }
        Ok(None)
    }
    fn understood(self, f: &mut Fuel) -> Result<bool> {
        let Some(prefixes) = self.attr("Requires") else {
            return Ok(false);
        };
        for prefix in prefixes.split_whitespace() {
            let known = self.namespace(prefix, f)?.is_some_and(|ns| {
                WORD.contains(&ns)
                    || EXTENSIONS.contains(&ns)
                    || ns.starts_with("http://schemas.microsoft.com/office/word/")
                        && ns.contains("/wordml")
            });
            if !known {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// The branch of `mc:AlternateContent` that this crate lays out.
    pub fn alternate(self, f: &mut Fuel) -> Result<Self> {
        for choice in self.children().filter(|e| e.name() == "Choice") {
            if choice.understood(f)? {
                return Ok(choice);
            }
        }
        Ok(self.child("Fallback"))
    }
}
