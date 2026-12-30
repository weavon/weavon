use crate::CrateResult as Result;
use weavon_archive::xml::{XmlBudget, XmlElement, XmlNode, XmlOptions, drop_nodes};
use weavon_ast::*;
use weavon_core::{Context, Error, ReaderOptions, Sources};

pub(crate) fn read(sources: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let maximum = context.limits.max_input_size;
    let size = sources.0.iter().try_fold(0u64, |total, source| {
        let length = source.text.len() as u64;
        total.checked_add(length).filter(|&sum| sum <= maximum)
    });
    if size.is_none() {
        return Err(error("The input exceeds the size limit.").into());
    }
    let max_depth = context.limits.max_nesting_depth;
    let mut xml_budget = XmlBudget::for_document(context);
    // XML containers such as list items and table rows add markup levels.
    xml_budget.limits.max_depth = max_depth.saturating_mul(6).saturating_add(3);
    let mut decoder = Decoder {
        max_depth,
        depth: 0,
        wrappers: 0,
        budget: xml_budget.nodes_left(),
        meta: Meta::default(),
    };
    let mut blocks = Vec::new();
    for source in &sources.0 {
        let mut fragment = xml_budget
            .parse_fragment(&source.text, XmlOptions::default())
            .map_err(|cause| {
                cause
                    .native_refusal("Pandoc XML")
                    .unwrap_or_else(|| error(cause.format_pandoc()))
            })?;
        let result = decoder.document(&mut fragment.nodes, &mut blocks);
        drop_nodes(fragment.nodes);
        result?;
    }
    Ok(Pandoc {
        meta: decoder.meta,
        blocks,
    })
}

#[cold]
#[inline(never)]
fn error_str(message: &str) -> Error {
    Error::Xml {
        file: Text::default(),
        message: weavon_core::shared::text_from(message),
    }
}

fn error(message: impl AsRef<str>) -> Error {
    error_str(message.as_ref())
}

fn unexpected(name: &str, place: &str) -> crate::BoxError {
    let mut message = weavon_data::wrap_debug_str("unexpected element ", name, " in ");
    message.push_str(place);
    error(message).into()
}

fn is_wrapper(name: &str) -> bool {
    weavon_ast::is_name!(name, "Pandoc" | "blocks")
}

/// The element in `node`. White space gives `None`, and other text is an error.
fn element(node: &XmlNode) -> Result<Option<&XmlElement>> {
    match node {
        XmlNode::Element(element) => Ok(Some(element)),
        XmlNode::Text(text) if text.trim().is_empty() => Ok(None),
        XmlNode::Text(_) => Err(error("non-space characters out of inline context").into()),
    }
}

/// The children of `parent` after the part `name`, when that part is the
/// first child that is not white space, and all the children when it is not.
fn split_first<'a>(parent: &'a XmlElement, name: &str) -> (Option<&'a XmlElement>, &'a [XmlNode]) {
    let nodes = &parent.children;
    let blank = |node: &&XmlNode| matches!(node, XmlNode::Text(text) if text.trim().is_empty());
    let start = nodes.iter().take_while(blank).count();
    let nodes = nodes.get(start..).unwrap_or_default();
    match nodes.split_first() {
        Some((XmlNode::Element(first), rest)) if first.name.local == name => (Some(first), rest),
        _ => (None, nodes),
    }
}

/// Builds the document from the XML tree.
///
/// Pandoc finds the parts of an element by name and ignores other content
/// there. Only a list of blocks, inlines or metadata values refuses content
/// that it does not know.
struct Decoder {
    max_depth: usize,
    /// The number of open blocks, inlines and metadata values.
    depth: usize,
    /// The number of open `Pandoc` and `blocks` elements.
    wrappers: usize,
    /// The number of nodes that the document can still get.
    budget: usize,
    meta: Meta,
}

impl Decoder {
    fn charge(&mut self, count: usize) -> Result<()> {
        self.budget = self
            .budget
            .checked_sub(count)
            .ok_or_else(|| error("The XML node limit was exceeded."))?;
        Ok(())
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        // A document has two wrappers around its blocks.
        if self.depth > self.max_depth || self.depth + self.wrappers > self.max_depth + 2 {
            return Err(error("the document is nested too deeply").into());
        }
        self.charge(1)
    }

    /// The children of `parent` with the name `name`.
    fn parts<'a>(&mut self, parent: &'a XmlElement, name: &str) -> Result<Vec<&'a XmlElement>> {
        let mut parts = Vec::new();
        for node in &parent.children {
            if let XmlNode::Element(element) = node
                && element.name.local == name
            {
                parts.push(element);
            }
        }
        self.charge(parts.len())?;
        Ok(parts)
    }

    fn enter_wrapper(&mut self) -> Result<()> {
        self.wrappers += 1;
        self.enter()?;
        self.depth -= 1;
        Ok(())
    }

    /// Reads the top blocks and frees the nodes of each one before the next.
    fn document(&mut self, nodes: &mut [XmlNode], out: &mut Vec<Block>) -> Result<()> {
        for node in nodes {
            match node {
                XmlNode::Element(element) if is_wrapper(&element.name.local) => {
                    self.enter_wrapper()?;
                    self.document(&mut element.children, out)?;
                    self.wrappers -= 1;
                }
                _ => {
                    self.push_blocks(std::slice::from_ref(node), out)?;
                    if let XmlNode::Element(element) = node {
                        drop_nodes(std::mem::take(&mut element.children));
                    }
                }
            }
        }
        Ok(())
    }

    fn blocks(&mut self, nodes: &[XmlNode]) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        self.push_blocks(nodes, &mut out)?;
        out.shrink_to_fit();
        Ok(out)
    }

    fn push_blocks(&mut self, nodes: &[XmlNode], out: &mut Vec<Block>) -> Result<()> {
        for node in nodes {
            let Some(element) = element(node)? else {
                continue;
            };
            let name = element.name.local.as_str();
            if name == "meta" {
                self.entries(element, None)?;
            } else if is_wrapper(name) {
                self.enter_wrapper()?;
                self.push_blocks(&element.children, out)?;
                self.wrappers -= 1;
            } else {
                self.enter()?;
                out.extend(self.block(element)?);
                self.depth -= 1;
            }
        }
        Ok(())
    }

    /// Builds one block. Pandoc drops a table without column specifications.
    fn block(&mut self, element: &XmlElement) -> Result<Option<Block>> {
        let name = element.name.local.as_str();
        let nodes = &element.children;
        Ok(Some(weavon_ast::match_name! { name,
            "Plain" => Block::Plain(self.inlines(nodes)?),
            "Para" => Block::Para(self.inlines(nodes)?),
            "Header" => Block::header(
                number(element, "level", 1),
                attrs(element, &["level"]),
                self.inlines(nodes)?,
            ),
            "CodeBlock" => Block::code_block(attrs(element, &[]), element.all_text()),
            "RawBlock" => Block::raw_block(raw_format(element), element.all_text()),
            "Div" => Block::div(attrs(element, &[]), self.blocks(nodes)?),
            "BlockQuote" => Block::BlockQuote(self.blocks(nodes)?),
            "HorizontalRule" => Block::HorizontalRule,
            "LineBlock" => {
                let mut lines = Vec::new();
                for line in self.parts(element, "line")? {
                    lines.push(self.inlines(&line.children)?);
                }
                Block::LineBlock(lines)
            },
            "BulletList" => Block::BulletList(self.block_lists(element, "item")?),
            "OrderedList" => {
                Block::ordered_list(list_attrs(element), self.block_lists(element, "item")?)
            },
            "DefinitionList" => {
                let mut items = Vec::new();
                for item in self.parts(element, "item")? {
                    items.push((
                        self.inline_parts(item, "term")?,
                        self.block_lists(item, "def")?,
                    ));
                }
                Block::DefinitionList(items)
            },
            "Figure" => {
                let (caption, rest) = split_first(element, "Caption");
                let caption = self.caption(caption)?;
                Block::figure(attrs(element, &[]), caption, self.blocks(rest)?)
            },
            "Table" => return Ok(self.table(element)?.map(|table| Block::Table(Box::new(table)))),
            _ => return Err(unexpected(name, "blocks context")),
        }))
    }

    fn block_lists(&mut self, parent: &XmlElement, name: &str) -> Result<Vec<Vec<Block>>> {
        let mut lists = Vec::new();
        for part in self.parts(parent, name)? {
            lists.push(self.blocks(&part.children)?);
        }
        Ok(lists)
    }

    fn caption(&mut self, element: Option<&XmlElement>) -> Result<Caption> {
        let Some(element) = element else {
            return Ok(Caption::default());
        };
        let (short, rest) = split_first(element, "ShortCaption");
        let short = match short {
            Some(short) => Some(self.inlines(&short.children)?),
            None => None,
        };
        Ok(Caption {
            short,
            long: self.blocks(rest)?,
        })
    }

    fn table(&mut self, element: &XmlElement) -> Result<Option<Table>> {
        let mut table = Table {
            attr: attrs(element, &[]),
            caption: self.caption(split_first(element, "Caption").0)?,
            ..Table::default()
        };
        let Some(&specs) = self.parts(element, "colspecs")?.first() else {
            return Ok(None);
        };
        for spec in self.parts(specs, "ColSpec")? {
            let width = weavon_data::parse_f64(get(spec, "col-width").trim_start());
            table.col_specs.push(ColSpec {
                align: align(spec),
                width: match width {
                    Some(width) if width != 0.0 && width.is_finite() => ColWidth::ColWidth(width),
                    _ => ColWidth::ColWidthDefault,
                },
            });
        }
        if let Some(&head) = self.parts(element, "TableHead")?.first() {
            table.head.attr = attrs(head, &[]);
            self.rows(head, &mut table.head.rows)?;
        }
        for part in self.parts(element, "TableBody")? {
            let mut body = TableBody {
                attr: attrs(part, &["row-head-columns"]),
                row_head_columns: number(part, "row-head-columns", 0),
                ..TableBody::default()
            };
            for head in self.parts(part, "header")? {
                self.rows(head, &mut body.head)?;
            }
            for rows in self.parts(part, "body")? {
                self.rows(rows, &mut body.body)?;
            }
            table.bodies.push(body);
        }
        if let Some(&foot) = self.parts(element, "TableFoot")?.first() {
            table.foot.attr = attrs(foot, &[]);
            self.rows(foot, &mut table.foot.rows)?;
        }
        Ok(Some(table))
    }

    fn rows(&mut self, parent: &XmlElement, rows: &mut Vec<Row>) -> Result<()> {
        for row in self.parts(parent, "Row")? {
            let mut cells = Vec::new();
            for cell in self.parts(row, "Cell")? {
                cells.push(Cell {
                    attr: attrs(cell, &["alignment", "row-span", "col-span"]),
                    align: align(cell),
                    row_span: number(cell, "row-span", 1),
                    col_span: number(cell, "col-span", 1),
                    content: self.blocks(&cell.children)?,
                });
            }
            rows.push(Row {
                attr: attrs(row, &[]),
                cells,
            });
        }
        Ok(())
    }

    /// Adds the entries of a metadata map to `map`, or to the metadata of the
    /// document.
    fn entries(&mut self, parent: &XmlElement, mut map: Option<&mut Meta>) -> Result<()> {
        for entry in self.parts(parent, "entry")? {
            let key = get(entry, "key");
            let value = self.metas(entry)?.into_iter().next();
            if let Some(value) = value.filter(|_| !key.is_empty()) {
                let map = map.as_deref_mut().unwrap_or(&mut self.meta);
                map.insert(key, value);
            }
        }
        Ok(())
    }

    fn metas(&mut self, parent: &XmlElement) -> Result<Vec<MetaValue>> {
        let mut out = Vec::new();
        for node in &parent.children {
            if let Some(element) = element(node)? {
                self.enter()?;
                out.push(self.meta(element)?);
                self.depth -= 1;
            }
        }
        Ok(out)
    }

    fn meta(&mut self, element: &XmlElement) -> Result<MetaValue> {
        let name = element.name.local.as_str();
        let nodes = &element.children;
        Ok(weavon_ast::match_name! { name,
            "MetaMap" => {
                let mut map = Meta::default();
                self.entries(element, Some(&mut map))?;
                MetaValue::MetaMap(map.0)
            },
            "MetaList" => MetaValue::MetaList(self.metas(element)?),
            "MetaString" => MetaValue::MetaString(element.text()),
            "MetaBool" => MetaValue::MetaBool(get(element, "value") == "true"),
            "MetaBlocks" => MetaValue::MetaBlocks(self.blocks(nodes)?),
            "MetaInlines" => MetaValue::MetaInlines(self.inlines(nodes)?),
            _ => return Err(unexpected(name, "metadata")),
        })
    }

    fn inlines(&mut self, nodes: &[XmlNode]) -> Result<Vec<Inline>> {
        let mut out = Vec::new();
        self.push_inlines(nodes, &mut out)?;
        out.shrink_to_fit();
        Ok(out)
    }

    /// The inlines of all the children of `parent` with the name `name`.
    fn inline_parts(&mut self, parent: &XmlElement, name: &str) -> Result<Vec<Inline>> {
        let mut out = Vec::new();
        for part in self.parts(parent, name)? {
            self.push_inlines(&part.children, &mut out)?;
        }
        Ok(out)
    }

    fn push_inlines(&mut self, nodes: &[XmlNode], out: &mut Vec<Inline>) -> Result<()> {
        for node in nodes {
            match node {
                XmlNode::Text(text) => self.tokenize(text, out)?,
                XmlNode::Element(element) => {
                    self.enter()?;
                    self.inline(element, out)?;
                    self.depth -= 1;
                }
            }
        }
        Ok(())
    }

    fn inline(&mut self, element: &XmlElement, out: &mut Vec<Inline>) -> Result<()> {
        let name = element.name.local.as_str();
        let nodes = &element.children;
        let inline = weavon_ast::match_name! { name,
            "Str" => Inline::Str(weavon_core::shared::text_from(get(element, "content"))),
            "Space" => {
                let count = usize::try_from(number(element, "count", 1)).unwrap_or_default();
                self.charge(count)?;
                out.extend(std::iter::repeat_n(Inline::Space, count));
                return Ok(());
            },
            "SoftBreak" => Inline::SoftBreak,
            "LineBreak" => Inline::LineBreak,
            "Emph" => Inline::Emph(self.inlines(nodes)?),
            "Strong" => Inline::Strong(self.inlines(nodes)?),
            "Underline" => Inline::Underline(self.inlines(nodes)?),
            "Strikeout" => Inline::Strikeout(self.inlines(nodes)?),
            "Superscript" => Inline::Superscript(self.inlines(nodes)?),
            "Subscript" => Inline::Subscript(self.inlines(nodes)?),
            "SmallCaps" => Inline::SmallCaps(self.inlines(nodes)?),
            "Quoted" => Inline::Quoted(
                if get(element, "quote-type") == "SingleQuote" {
                    QuoteType::SingleQuote
                } else {
                    QuoteType::DoubleQuote
                },
                self.inlines(nodes)?,
            ),
            "Code" => Inline::code(attrs(element, &[]), element.all_text()),
            "Math" => Inline::Math(
                if get(element, "math-type") == "DisplayMath" {
                    MathType::DisplayMath
                } else {
                    MathType::InlineMath
                },
                element.all_text(),
            ),
            "RawInline" => Inline::raw_inline(raw_format(element), element.all_text()),
            "Link" | "Image" => {
                let key = if name == "Link" { "href" } else { "src" };
                let attr = attrs(element, &[key, "title"]);
                let target = Target::new(get(element, key), get(element, "title"));
                let label = self.inlines(nodes)?;
                if name == "Link" {
                    Inline::link(attr, label, target)
                } else {
                    Inline::image(attr, label, target)
                }
            },
            "Note" => Inline::Note(self.blocks(nodes)?),
            "Span" => Inline::span(attrs(element, &[]), self.inlines(nodes)?),
            "Cite" => {
                let (citations, rest) = split_first(element, "citations");
                let Some(citations) = citations else {
                    return self.push_inlines(rest, out);
                };
                Inline::cite(self.citations(citations)?, self.inlines(rest)?)
            },
            _ => return Err(unexpected(name, "inline context")),
        };
        out.push(inline);
        Ok(())
    }

    fn citations(&mut self, parent: &XmlElement) -> Result<Vec<Citation>> {
        let mut out = Vec::new();
        for element in self.parts(parent, "Citation")? {
            out.push(Citation {
                id: weavon_core::shared::text_from(get(element, "id")),
                mode: match get(element, "mode") {
                    "AuthorInText" => CitationMode::AuthorInText,
                    "SuppressAuthor" => CitationMode::SuppressAuthor,
                    _ => CitationMode::NormalCitation,
                },
                note_num: number(element, "note-num", 0),
                hash: number(element, "hash", 0),
                prefix: self.inline_parts(element, "prefix")?,
                suffix: self.inline_parts(element, "suffix")?,
            });
        }
        Ok(out)
    }

    fn tokenize(&mut self, text: &str, out: &mut Vec<Inline>) -> Result<()> {
        if !text.is_empty() && self.depth >= self.max_depth {
            return Err(error("the document is nested too deeply").into());
        }
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let blank = inline_whitespace(first);
            let end = rest
                .find(|c| inline_whitespace(c) != blank)
                .unwrap_or(rest.len());
            let (run, after) = rest.split_at(end);
            self.charge(1)?;
            out.push(if !blank {
                Inline::Str(weavon_core::shared::text_from(run))
            } else if run.contains(['\r', '\n']) {
                Inline::SoftBreak
            } else {
                Inline::Space
            });
            rest = after;
        }
        Ok(())
    }
}

fn inline_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn raw_format(element: &XmlElement) -> Format {
    Format::new(get(element, "format"))
}

fn attrs(element: &XmlElement, fields: &[&str]) -> Attr {
    Attr::new(
        get(element, "id"),
        get(element, "class")
            .split_whitespace()
            .map(Text::new)
            .collect(),
        element
            .attrs
            .iter()
            .filter(|(name, _)| {
                !matches!(name.local.as_str(), "id" | "class")
                    && !fields.contains(&name.local.as_str())
            })
            .map(|(name, value)| (unescape_attr_name(&name.local), value.clone()))
            .collect(),
    )
}

fn unescape_attr_name(name: &str) -> Text {
    if !name.contains("_x") {
        return weavon_core::shared::text_from(name);
    }
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(pos) = rest.find("_x") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        if let Some(end) = after.find('_')
            && (4..=6).contains(&end)
            && after[..end].bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(code) = u32::from_str_radix(&after[..end], 16)
            && let Some(ch) = char::from_u32(code)
        {
            out.push(ch);
            rest = &after[end + 1..];
        } else {
            out.push_str("_x");
            rest = after;
        }
    }
    out.push_str(rest);
    weavon_core::shared::text_owned(out)
}

fn get<'a>(element: &'a XmlElement, key: &str) -> &'a str {
    element.attr_unqualified(key).unwrap_or_default()
}

fn number(element: &XmlElement, key: &str, default: i64) -> i64 {
    get(element, key).trim().parse().unwrap_or(default)
}

fn align(element: &XmlElement) -> Alignment {
    weavon_ast::match_name! { get(element, "alignment"),
        "AlignLeft" => Alignment::AlignLeft,
        "AlignRight" => Alignment::AlignRight,
        "AlignCenter" => Alignment::AlignCenter,
        _ => Alignment::AlignDefault,
    }
}

fn list_attrs(element: &XmlElement) -> ListAttributes {
    ListAttributes {
        start: number(element, "start", 1),
        style: weavon_ast::match_name! { get(element, "number-style"),
            "Example" => ListNumberStyle::Example,
            "Decimal" => ListNumberStyle::Decimal,
            "LowerRoman" => ListNumberStyle::LowerRoman,
            "UpperRoman" => ListNumberStyle::UpperRoman,
            "LowerAlpha" => ListNumberStyle::LowerAlpha,
            "UpperAlpha" => ListNumberStyle::UpperAlpha,
            _ => ListNumberStyle::DefaultStyle,
        },
        delim: weavon_ast::match_name! { get(element, "number-delim"),
            "Period" => ListNumberDelim::Period,
            "OneParen" => ListNumberDelim::OneParen,
            "TwoParens" => ListNumberDelim::TwoParens,
            _ => ListNumberDelim::DefaultDelim,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_many_paragraphs() {
        let mut xml = String::from("<Pandoc><blocks>");
        for _ in 0..10_000 {
            xml.push_str("<Para><Str content=\"x\"/></Para>");
        }
        xml.push_str("</blocks></Pandoc>");
        let mut context = Context::pure();
        let sources = Sources::from_text(xml);
        let doc = read(&sources, &ReaderOptions::default(), &mut context).unwrap();
        assert_eq!(doc.blocks.len(), 10_000);
    }

    #[test]
    fn unescapes_four_to_six_hex_digits_and_prefixed_attribute_local_names() {
        let cases = [
            ("_x41_", "_x41_"),
            ("_x041_", "_x041_"),
            ("_x0041_", "A"),
            ("_x00041_", "A"),
            ("_x000041_", "A"),
            ("_x0000041_", "_x0000041_"),
            ("_x004a_", "J"),
            ("_x00004a_", "J"),
            ("_x000004a_", "_x000004a_"),
            ("_X0041_", "_X0041_"),
            ("_x10FFFF_", "\u{10FFFF}"),
            ("_x110000_", "_x110000_"),
            ("_xD800_", "_xD800_"),
            ("xml:lang", "lang"),
            ("xml:_x0041_", "A"),
            ("xml:_x0000041_", "_x0000041_"),
        ];
        let mut context = Context::pure();
        for (raw_key, expected_key) in cases {
            let xml = format!(
                r#"<Pandoc api-version="1,24"><meta/><blocks><Para><Span {raw_key}="v">x</Span></Para></blocks></Pandoc>"#
            );
            let doc = read(
                &Sources::from_text(xml),
                &ReaderOptions::default(),
                &mut context,
            )
            .unwrap_or_else(|err| panic!("failed to read {raw_key}: {err}"));
            let [Block::Para(inlines)] = doc.blocks.as_slice() else {
                panic!("expected one paragraph for {raw_key}");
            };
            let [Inline::Span(span)] = inlines.as_slice() else {
                panic!("expected one span for {raw_key}");
            };
            assert_eq!(
                span.0.attributes.as_slice(),
                [(Text::from(expected_key), Text::from("v"))],
                "key {raw_key}"
            );
        }
    }
}
