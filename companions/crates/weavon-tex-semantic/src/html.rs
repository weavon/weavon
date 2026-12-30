use crate::outline::{Form, Group, Node};
use crate::structure::{OriginPlacementMap, Structure, is_blank, structure};
use crate::tap::{Converged, Display, MathNode, Role, check_math};
use crate::{Error, Fuel, Result, charge, scoped};
use std::collections::BTreeMap;
use weavon_accessible_math::{
    alt::AltText,
    speech::{EnglishSpeech, MathSpeechEngine},
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Direction {
    Ltr,
    Rtl,
    Auto,
}

#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    pub language: &'a str,
    pub direction: Direction,
    pub title: &'a str,
}

/// Words that the projector adds, with their language as a BCP 47 tag.
#[derive(Debug, Clone, Copy)]
pub struct Phrase<'a> {
    pub text: &'a str,
    pub language: &'a str,
}

/// The page options, the speech engine and the labels of the added links.
///
/// `Options` converts to settings with English speech and English labels.
#[derive(Clone, Copy)]
pub struct Settings<'a> {
    pub options: Options<'a>,
    pub speech: &'a dyn MathSpeechEngine,
    /// The label of a link from a target to its reference.
    pub backlink: Phrase<'a>,
    /// The label of the second and each later target of one word.
    pub also: Phrase<'a>,
}

impl<'a> From<Options<'a>> for Settings<'a> {
    fn from(options: Options<'a>) -> Self {
        Self {
            options,
            speech: &EnglishSpeech,
            backlink: Phrase {
                text: "Back to reference",
                language: "en",
            },
            also: Phrase {
                text: "Next target of this reference",
                language: "en",
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    pub html: String,
    pub mathml: BTreeMap<u64, String>,
    pub map: OriginPlacementMap,
}

fn escape(out: &mut String, text: &str, f: &mut Fuel) -> Result<()> {
    charge(f, text.len(), 18)?;
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => return Err(Error::InvalidStructure),
            _ => out.push(c),
        }
    }
    Ok(())
}

fn language(tag: &str) -> Result<&str> {
    let subtag =
        |p: &str| !p.is_empty() && p.len() <= 8 && p.bytes().all(|b| b.is_ascii_alphanumeric());
    if tag.len() > 63 || !tag.split('-').all(subtag) {
        return Err(Error::InvalidStructure);
    }
    Ok(tag)
}

/// Speech for one formula. A formula with only white space has none.
pub(crate) fn speech(engine: &dyn MathSpeechEngine, tree: &MathNode) -> Result<Option<AltText>> {
    if is_blank(tree) {
        return Ok(None);
    }
    let alt = AltText::new(engine, tree).map_err(|_| Error::InvalidMath)?;
    if alt.text.trim().is_empty() || alt.text.contains(char::is_control) {
        return Err(Error::InvalidMath);
    }
    language(&alt.language)?;
    Ok(Some(alt))
}

pub(crate) fn is_block(tree: &MathNode) -> bool {
    matches!(
        tree,
        MathNode::Math {
            display: Display::Block,
            ..
        }
    )
}

struct Writer<'a> {
    doc: Structure<'a>,
    settings: Settings<'a>,
    out: String,
    mathml: BTreeMap<u64, String>,
    /// The next token on this line needs a space before it.
    space: bool,
    /// Notes and floats that wait for the end of the text around them.
    lifted: Vec<usize>,
    /// Labelled table rows and row groups. Their backlinks go after the table.
    rows: Vec<u64>,
    /// The section of each open table is its header.
    headers: Vec<bool>,
    /// The number of open cells and captions, where HTML permits no `aside`.
    cells: usize,
}

pub fn project<'a>(
    run: &Converged,
    settings: impl Into<Settings<'a>>,
    f: &mut Fuel,
) -> Result<Projection> {
    let settings = settings.into();
    scoped(f, |f| {
        let options = settings.options;
        let doc = structure(run, f)?;
        charge(f, doc.outline.nodes.len(), 1536)?;
        charge(f, 1, 1024)?;
        f.step(options.title.len())?;
        let lang = language(options.language)?;
        if options.title.trim().is_empty() {
            return Err(Error::InvalidStructure);
        }
        let dir = match options.direction {
            Direction::Ltr => "ltr",
            Direction::Rtl => "rtl",
            Direction::Auto => "auto",
        };
        let mut out = format!(
            "<!doctype html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\"/><title>"
        );
        escape(&mut out, options.title, f)?;
        out.push_str("</title></head><body>");
        let mut writer = Writer {
            doc,
            settings,
            out,
            mathml: BTreeMap::new(),
            space: false,
            lifted: Vec::new(),
            rows: Vec::new(),
            headers: Vec::new(),
            cells: 0,
        };
        writer.node(0, f)?;
        writer.out.push_str("</body></html>");
        Ok(Projection {
            html: writer.out,
            mathml: writer.mathml,
            map: writer.doc.map,
        })
    })
}

impl Writer<'_> {
    fn node(&mut self, at: usize, f: &mut Fuel) -> Result<()> {
        f.step(128)?;
        match self.doc.outline.nodes[at] {
            Node::Word(id, s) => self.word(id, s, f),
            Node::Formula(id, tree) => self.formula(id, tree, f),
            Node::Group(ref g) if g.lifted() => {
                self.lifted.push(at);
                Ok(())
            }
            Node::Group(_) => self.group(at, f),
        }
    }

    fn gap(&mut self, id: u64) {
        if self.space && !self.doc.joined.contains(&id) {
            self.out.push(' ');
        }
        self.space = true;
    }

    fn added_link(&mut self, node: &str, back: bool, f: &mut Fuel) -> Result<()> {
        charge(f, 1, 512)?;
        let (kind, phrase, sign) = if back {
            ("role=\"doc-backlink\"", self.settings.backlink, '↩')
        } else {
            ("class=\"also\"", self.settings.also, '↪')
        };
        if phrase.text.trim().is_empty() {
            return Err(Error::InvalidStructure);
        }
        let lang = language(phrase.language)?;
        self.out.push_str(&format!(
            "<a {kind} href=\"#{node}\" lang=\"{lang}\" aria-label=\""
        ));
        escape(&mut self.out, phrase.text, f)?;
        self.out.push_str(&format!("\">{sign}</a>"));
        Ok(())
    }

    fn backlinks(&mut self, id: u64, f: &mut Fuel) -> Result<()> {
        for link in self.doc.backs.remove(&id).unwrap_or_default() {
            self.added_link(&format!("t{link}"), true, f)?;
        }
        Ok(())
    }

    fn word(&mut self, id: u64, s: &str, f: &mut Fuel) -> Result<()> {
        self.gap(id);
        let targets = self.doc.links.remove(&id).unwrap_or_default();
        let (first, rest) = match &targets[..] {
            [first, rest @ ..] => (Some(first), rest),
            [] => (None, &[][..]),
        };
        if let Some(target) = first {
            self.out.push_str(&format!("<a href=\"#g{target}\">"));
        }
        self.out.push_str(&format!("<span id=\"t{id}\">"));
        escape(&mut self.out, s, f)?;
        self.out.push_str("</span>");
        if first.is_some() {
            self.out.push_str("</a>");
        }
        for target in rest {
            self.added_link(&format!("g{target}"), false, f)?;
        }
        Ok(())
    }

    fn formula(&mut self, id: u64, tree: &MathNode, f: &mut Fuel) -> Result<()> {
        check_math(tree, f)?;
        let block = is_block(tree);
        let display = if block { "" } else { " display=\"inline\"" };
        let (mut native, attributes) = match speech(self.settings.speech, tree)? {
            Some(alt) => (
                alt.label(tree),
                format!(" id=\"t{id}\"{display} lang=\"{}\"", alt.language),
            ),
            None => (
                tree.to_mathml(),
                format!(" id=\"t{id}\"{display} aria-hidden=\"true\""),
            ),
        };
        native.insert_str("<math".len(), &attributes);
        charge(f, native.len(), 4)?;
        if block {
            self.space = false;
        } else {
            self.gap(id);
        }
        self.out.push_str(&native);
        self.mathml.insert(id, native);
        Ok(())
    }

    fn image(&mut self, id: u64, form: Form, f: &mut Fuel) -> Result<()> {
        let &(alt, image) = self.doc.figures.get(&id).ok_or(Error::MissingImage(id))?;
        charge(f, image.path.len(), 8)?;
        if form == Form::Inline {
            self.gap(id);
        }
        self.out
            .push_str(&format!("<img id=\"t{id}\" src=\"{}\" alt=\"", image.url()));
        escape(&mut self.out, alt, f)?;
        self.out.push_str("\"/>");
        Ok(())
    }

    /// Writes the notes and floats that wait since `mark`.
    fn settle(&mut self, mark: usize, f: &mut Fuel) -> Result<()> {
        if self.cells == 0 {
            for at in self.lifted.split_off(mark) {
                self.group(at, f)?;
                self.settle(mark, f)?;
            }
        }
        Ok(())
    }

    /// The caption of a table that follows the rows. HTML has a `caption` only
    /// before the rows, so this table needs a `figure` around it.
    fn caption_below(&self, table: &Group) -> Option<usize> {
        let caption = table.figcaption.filter(|_| table.role == Role::Table);
        caption.filter(|c| table.children.first() != Some(c))
    }

    /// The rows are the first in their table. HTML permits one `thead`, before
    /// each `tbody`.
    fn opens_table(&self, at: usize) -> bool {
        let outline = &self.doc.outline;
        let is_rows = |c: usize| outline.group(c).is_some_and(|g| g.role != Role::Caption);
        let table = outline.group(outline.parents[at]);
        table.and_then(|g| g.children.iter().copied().find(|&c| is_rows(c))) == Some(at)
    }

    fn tag(&self, at: usize, g: &Group) -> &'static str {
        use Role::*;
        match g.role {
            Box | Figure if g.form == Form::Inline => "span",
            Float | Box if g.captions > 0 => "figure",
            Paragraph | Author if g.form == Form::Split => "div",
            Document => "article",
            Section(_) | Bibliography | Abstract => "section",
            Paragraph | Author => "p",
            List => "ul",
            OrderedList => "ol",
            ListItem => "li",
            Table if self.caption_below(g).is_some() => "figure",
            Table => "table",
            TableHeader if self.opens_table(at) => "thead",
            TableHeader | TableBody => "tbody",
            TableRow => "tr",
            TableCell if self.headers.last() == Some(&true) => "th",
            TableCell => "td",
            Caption => {
                let owner = self.doc.outline.group(self.doc.outline.parents[at]);
                match owner {
                    Some(owner) if owner.role == Table && self.caption_below(owner).is_none() => {
                        "caption"
                    }
                    Some(owner) if owner.figcaption == Some(at) => "figcaption",
                    _ => "div",
                }
            }
            Figure => "figure",
            Footnote | Float => "aside",
            BibItem | Equation | Box | Columns(_) => "div",
            Title => "h1",
        }
    }

    fn group(&mut self, at: usize, f: &mut Fuel) -> Result<()> {
        f.enter()?;
        f.step(128)?;
        let outline = &self.doc.outline;
        let g = outline.group(at).ok_or(Error::InvalidStructure)?;
        let (id, role, form, heading) = (g.id, g.role, g.form, g.heading);
        let children = g.children.clone();
        charge(f, children.len(), 16)?;
        let name = self.tag(at, g);
        let caption_below = self.caption_below(g);
        let mark = self.lifted.len();
        let rows = self.rows.len();
        let block = form != Form::Inline;
        match role {
            Role::Table => self.headers.push(false),
            Role::TableHeader => self.set_header(true)?,
            Role::TableCell | Role::Caption => self.cells += 1,
            _ => {}
        }
        self.out.push_str(&format!("<{name} id=\"g{id}\""));
        match role {
            Role::TableCell if name == "th" => self.out.push_str(" scope=\"col\""),
            Role::Bibliography => self.out.push_str(" role=\"doc-bibliography\""),
            Role::Footnote => self.out.push_str(" role=\"doc-footnote\""),
            Role::Abstract => self.out.push_str(" role=\"doc-abstract\""),
            Role::Columns(n) => {
                self.out.push_str(&format!(" style=\"column-count:{n}\""));
            }
            Role::Author => self.out.push_str(" class=\"author\""),
            Role::Caption if name == "div" => self.out.push_str(" class=\"caption\""),
            _ => {}
        }
        self.out.push('>');
        if block {
            self.space = false;
        }
        if role == Role::Figure {
            self.image(id, form, f)?;
        }
        let mut children = &children[..];
        if let Role::Section(n) = role {
            let (title, rest) = children.split_at(heading);
            self.out.push_str(&format!("<h{n}>"));
            for &c in title {
                self.node(c, f)?;
            }
            self.out.push_str(&format!("</h{n}>"));
            self.space = false;
            self.backlinks(id, f)?;
            self.settle(mark, f)?;
            children = rest;
        }
        if form == Form::Split {
            self.fragments(children, f)?;
        } else {
            let vertical = matches!(
                role,
                Role::Document | Role::Section(_) | Role::Columns(_) | Role::Abstract
            );
            if caption_below.is_some() {
                self.out.push_str("<table>");
            }
            for &c in children {
                if caption_below == Some(c) {
                    self.out.push_str("</table>");
                }
                self.node(c, f)?;
                if vertical {
                    self.settle(mark, f)?;
                }
            }
        }
        let after = name == "figure"
            || matches!(
                role,
                Role::Title | Role::List | Role::OrderedList | Role::Table | Role::Float
            );
        match role {
            Role::TableHeader | Role::TableBody | Role::TableRow => self.rows.push(id),
            _ if !after => self.backlinks(id, f)?,
            _ => {}
        }
        if matches!(role, Role::ListItem | Role::BibItem | Role::Footnote) {
            self.settle(mark, f)?;
        }
        self.out.push_str(&format!("</{name}>"));
        if block {
            self.space = false;
        }
        if after {
            self.backlinks(id, f)?;
        }
        match role {
            Role::Table => {
                self.headers.pop();
                for row in self.rows.split_off(rows) {
                    self.backlinks(row, f)?;
                }
            }
            Role::TableHeader => self.set_header(false)?,
            Role::TableCell | Role::Caption => self.cells = self.cells.saturating_sub(1),
            _ => {}
        }
        f.leave()?;
        Ok(())
    }

    /// Writes paragraph text around its blocks, because a `p` element holds
    /// only text.
    fn fragments(&mut self, children: &[usize], f: &mut Fuel) -> Result<()> {
        let mut open = false;
        for &c in children {
            let block = |g: &Group| !g.lifted() && g.form != Form::Inline;
            if self.doc.outline.group(c).is_some_and(block) {
                if open {
                    self.out.push_str("</p>");
                }
                open = false;
            } else if !open && !self.doc.outline.group(c).is_some_and(Group::lifted) {
                self.out.push_str("<p>");
                self.space = false;
                open = true;
            }
            self.node(c, f)?;
        }
        if open {
            self.out.push_str("</p>");
            self.space = false;
        }
        Ok(())
    }

    fn set_header(&mut self, header: bool) -> Result<()> {
        *self.headers.last_mut().ok_or(Error::InvalidStructure)? = header;
        Ok(())
    }
}

impl Projection {
    pub fn catalog_bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        let mut out = weavon_base::BoundedBuf::new();
        for (id, markup) in &self.mathml {
            out.extend_from_slice(&id.to_be_bytes(), f)?;
            crate::structure::blob(&mut out, markup.as_bytes(), f)?;
        }
        Ok(out.into_vec())
    }
}
