use std::cell::RefCell;
use weavon_ast::slicing::CellExt as _;

use crate::CrateResult as Result;
use crate::escapes::Escapes;
use weavon_ast::{
    Alignment, Attr, Block, Inline, ListAttributes, ListNumberStyle, Pandoc, QuoteType,
    SortCold as _, Table,
};
use weavon_core::shared::{meta_context::meta_to_context, sections::make_sections};
use weavon_core::{Context, FormatId, LogMessage, WriterOptions};
use weavon_layout::literal;
use weavon_templates::Val;

use super::{Budget, fill, fill_into, filled_len, output_limit, output_limit_error};

mod images;
mod styles;

use styles::{character_style, object_style, paragraph_style};

const NORMAL: &str = "$ID/NormalCharacterStyle";
const BASE: &str = "$ID/NormalParagraphStyle";
const STYLE_NAMES: [&str; 9] = [
    "Bold",
    "Code",
    "Italic",
    "Link",
    "SmallCaps",
    "Strikeout",
    "Subscript",
    "Superscript",
    "Underline",
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style(u16);

impl Style {
    fn with(self, index: usize) -> Self {
        Self(self.0 | (1 << index))
    }

    fn name(self) -> String {
        STYLE_NAMES
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| (self.with(i) == self).then_some(name))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub(super) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let depth = context.limits.max_nesting_depth;
    let sections = make_sections(doc.blocks.clone(), false, None, depth)?;
    let link_budget = Budget::new(output_limit(context));
    let mut state = Renderer {
        context,
        options,
        out: String::new(),
        over_limit: false,
        paragraphs: Vec::new(),
        characters: Vec::new(),
        links: Vec::new(),
        link_budget,
        objects: Vec::new(),
    };
    state.blocks(&sections, "");
    let body = std::mem::take(&mut state.out);
    let body = state.checked(body)?;
    let Some(template) = options.template.as_ref() else {
        return Ok(body);
    };
    let paragraphs = std::mem::take(&mut state.paragraphs);
    let characters = std::mem::take(&mut state.characters);
    let objects = std::mem::take(&mut state.objects);
    let fields = [
        (
            "parStyles",
            Val::text(state.declare(&paragraphs, paragraph_style)),
        ),
        (
            "charStyles",
            Val::text(state.declare(&characters, character_style)),
        ),
        ("hyperlinks", Val::text(state.hyperlinks())),
        (
            "objectStyles",
            Val::text(state.declare(&objects, object_style)),
        ),
    ];
    state.checked(String::new())?;
    let state = RefCell::new(state);
    let mut scope = meta_to_context(
        &doc.meta,
        &options.variables,
        depth,
        &mut |blocks| {
            let mut state = state.write_ref();
            let text = state.separate(|state| state.blocks(blocks, ""));
            state.checked(text).map(literal).map_err(Into::into)
        },
        &mut |inlines| {
            let mut state = state.write_ref();
            let text = state.inline_fragment(inlines);
            state.checked(text).map(literal).map_err(Into::into)
        },
    )?;
    super::set_template_defaults(&mut scope, fields);
    scope.insert("body", Val::Simple(literal(body)));
    let state = state.into_inner();
    (state
        .context
        .render_template_owned(template, scope, super::columns(options)))
    .map_err(Into::into)
}

fn heading_style(level: i64, attr: &Attr) -> String {
    let suffix = if attr.has_class("unnumbered") {
        " (unnumbered)"
    } else {
        ""
    };
    weavon_data::wrap_i64("Header", level, suffix)
}

/// XML 1.0 does not permit the characters with no form here, so the text loses them.
static XML: Escapes = Escapes::new(concat!(
    "&&amp;\n<&lt;\n>&gt;\n\"&quot;",
    "\n\u{0}\n\u{1}\n\u{2}\n\u{3}\n\u{4}\n\u{5}\n\u{6}\n\u{7}\n\u{8}\n\u{b}\n\u{c}",
    "\n\u{e}\n\u{f}\n\u{10}\n\u{11}\n\u{12}\n\u{13}\n\u{14}\n\u{15}\n\u{16}\n\u{17}\n\u{18}",
    "\n\u{19}\n\u{1a}\n\u{1b}\n\u{1c}\n\u{1d}\n\u{1e}\n\u{1f}\n\u{fffe}\n\u{ffff}",
));

fn xml(text: &str) -> String {
    XML.apply(text)
}

fn combine(prefix: &str, style: &str) -> String {
    let separator = if prefix.is_empty() || style.is_empty() {
        ""
    } else {
        " > "
    };
    weavon_data::concat3(prefix, separator, style)
}

struct Renderer<'a> {
    context: &'a mut Context,
    options: &'a WriterOptions,
    out: String,
    over_limit: bool,
    paragraphs: Vec<String>,
    characters: Vec<String>,
    links: Vec<String>,
    link_budget: Budget,
    objects: Vec<String>,
}

impl Renderer<'_> {
    fn limit(&self) -> u64 {
        output_limit(self.context)
    }

    fn checked(&self, text: String) -> Result<String> {
        if self.over_limit {
            return Err(output_limit_error().into());
        }
        Ok(text)
    }

    fn fits(&mut self, bytes: usize) -> bool {
        self.over_limit |= bytes as u64 > self.limit();
        !self.over_limit
    }

    fn append(&mut self, output: &mut String, parts: &[&str]) {
        let bytes = parts
            .iter()
            .fold(output.len(), |bytes, part| bytes.saturating_add(part.len()));
        if self.fits(bytes) {
            weavon_data::push_slices(output, parts);
        }
    }

    fn append_filled(&mut self, output: &mut String, pattern: &str, args: &[&str]) {
        if self.fits(output.len().saturating_add(filled_len(pattern, args))) {
            fill_into(output, pattern, args);
        }
    }

    fn emit(&mut self, pattern: &str, args: &[&str]) {
        if filled_len(pattern, args) == 0 {
            return;
        }
        let mut out = std::mem::take(&mut self.out);
        if !out.is_empty() {
            self.append(&mut out, &["\n<Br />\n"]);
        }
        self.append_filled(&mut out, pattern, args);
        self.out = out;
    }

    fn separate(&mut self, write: impl FnOnce(&mut Self)) -> String {
        let out = std::mem::take(&mut self.out);
        write(self);
        std::mem::replace(&mut self.out, out)
    }

    fn declare(&mut self, names: &[String], declaration: fn(&str) -> String) -> String {
        let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
        names.sort_cold();
        names.dedup();
        let mut output = String::new();
        for name in names {
            if self.over_limit {
                break;
            }
            if !output.is_empty() {
                self.append(&mut output, &["\n"]);
            }
            self.append(&mut output, &[&declaration(name)]);
        }
        output
    }

    fn indent(&mut self, text: &str, level: usize) -> String {
        let lines = text.bytes().filter(|&b| b == b'\n').count() + 1;
        let mut output = String::new();
        if self.fits(text.len().saturating_add(lines.saturating_mul(level * 2))) {
            let prefix = "  ".repeat(level);
            for (index, line) in text.split('\n').enumerate() {
                if index != 0 {
                    output.push('\n');
                }
                output.push_str(&prefix);
                output.push_str(line);
            }
        }
        output
    }

    fn blocks(&mut self, blocks: &[Block], prefix: &str) {
        for block in blocks {
            if self.over_limit {
                return;
            }
            self.block(block, prefix);
        }
    }

    fn block(&mut self, block: &Block, prefix: &str) {
        if self.over_limit {
            return;
        }
        match block {
            Block::Plain(items) => self.styled(prefix, "", items),
            Block::Para(items) => self.styled(prefix, "Paragraph", items),
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                self.heading(prefix, *level, attr, items);
            }
            Block::CodeBlock(b) => {
                if !self.fits(b.1.len()) {
                    return;
                }
                let end = if b.1.ends_with('\n') { "    " } else { "" };
                let code = weavon_data::concat2(&b.1, end);
                self.paragraph(&combine(prefix, "CodeBlock"), "", &[], &code, None);
            }
            Block::LineBlock(lines) => {
                let mut items = Vec::new();
                for line in lines {
                    if !items.is_empty() {
                        items.push(Inline::LineBreak);
                    }
                    items.extend_from_slice(line);
                }
                self.styled(prefix, "Paragraph", &items);
            }
            Block::BlockQuote(blocks) => self.blocks(blocks, &combine(prefix, "Blockquote")),
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                let mut blocks = blocks.as_slice();
                if attr.classes.first().is_some_and(|class| class == "section")
                    && let Some((Block::Header(b), rest)) = blocks.split_first()
                {
                    self.heading(prefix, b.0, attr, &b.2);
                    blocks = rest;
                }
                self.blocks(blocks, prefix);
            }
            Block::BulletList(items) => self.list(&combine(prefix, "BulList"), None, items),
            Block::OrderedList(b) => {
                self.list(&combine(prefix, "NumList"), Some(&b.0), &b.1);
            }
            Block::DefinitionList(items) => {
                let definition = combine(prefix, "DefListDef");
                for (term, defs) in items {
                    if self.over_limit {
                        return;
                    }
                    self.styled(prefix, "DefListTerm", term);
                    for def in defs {
                        self.blocks(def, &definition);
                    }
                }
            }
            Block::Figure(b) => {
                let (_, caption, blocks) = &**b;
                self.blocks_as(blocks, &combine(prefix, "Figure"));
                self.blocks_as(&caption.long, &combine(prefix, "Caption"));
            }
            Block::Table(table) => self.table(table, prefix),
            Block::RawBlock(b) if b.0 == FormatId::Icml => self.emit("{}", &[&b.1]),
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }

    fn blocks_as(&mut self, blocks: &[Block], style: &str) {
        for block in blocks {
            if self.over_limit {
                return;
            }
            match block {
                Block::Plain(items) | Block::Para(items) => self.styled(style, "", items),
                _ => self.block(block, style),
            }
        }
    }

    fn list(&mut self, base: &str, attrs: Option<&ListAttributes>, items: &[Vec<Block>]) {
        let start = attrs.map_or(1, |attr| attr.start);
        let number_style = match attrs.map(|attr| attr.style) {
            Some(ListNumberStyle::LowerRoman) => "lowerRoman",
            Some(ListNumberStyle::UpperRoman) => "upperRoman",
            Some(ListNumberStyle::LowerAlpha) => "lowerAlpha",
            Some(ListNumberStyle::UpperAlpha) => "upperAlpha",
            _ => "",
        };
        let sub = combine(base, "subParagraph");
        for (index, blocks) in items.iter().enumerate() {
            if self.over_limit {
                return;
            }
            let mut label = combine(base, if index == 0 { "first" } else { "" });
            if start != 1 {
                label = combine(&label, &weavon_data::prefix_i64("beginsWith-", start));
            }
            label = combine(&label, number_style);
            let mut first = true;
            for block in blocks {
                if self.over_limit {
                    return;
                }
                match block {
                    Block::Plain(items) | Block::Para(items) if first => {
                        first = false;
                        let name = if matches!(block, Block::Para(_)) {
                            "Paragraph"
                        } else {
                            ""
                        };
                        let start = (index == 0).then_some(start);
                        self.paragraph(&combine(&label, name), "", items, "", start);
                    }
                    Block::Plain(_) | Block::Para(_) => self.block(block, &sub),
                    _ => self.block(block, base),
                }
            }
        }
    }

    fn heading(&mut self, prefix: &str, level: i64, attr: &Attr, items: &[Inline]) {
        let style = combine(prefix, &heading_style(level, attr));
        self.paragraph(&style, &attr.id, items, "", None);
    }

    fn styled(&mut self, prefix: &str, name: &str, items: &[Inline]) {
        self.paragraph(&combine(prefix, name), "", items, "", None);
    }

    fn paragraph(
        &mut self,
        style: &str,
        id: &str,
        items: &[Inline],
        literal_text: &str,
        start: Option<i64>,
    ) {
        if self.over_limit || !self.fits(style.len().saturating_add(id.len())) {
            return;
        }
        if !self.paragraphs.iter().any(|p| p == style) {
            self.paragraphs.push(style.into());
        }
        let mut runs = Runs::new(self.limit(), id);
        if (style.contains("subParagraph")
            || style.contains("Footnote") && style.ends_with("Paragraph"))
            && !items.is_empty()
        {
            runs.push(Run::Text(Style::default(), "\t".into()));
        }
        if !literal_text.is_empty() && self.fits(literal_text.len()) {
            runs.push(Run::Text(Style::default(), xml(literal_text)));
        }
        self.collect(items, Style::default(), &mut runs);
        let body = self.runs(runs);
        if self.over_limit {
            return;
        }
        let number = start
            .filter(|&start| start != 1)
            .map_or_else(String::new, |start| {
                weavon_data::wrap_i64("NumberingStartAt=\"", start, "\" ")
            });
        self.emit(
            "<ParagraphStyleRange {}AppliedParagraphStyle=\"{}{}\"{}>\n{}{}</ParagraphStyleRange>",
            &[
                &number,
                if style.is_empty() {
                    ""
                } else {
                    "ParagraphStyle/"
                },
                &xml(style),
                if start.is_some() {
                    " NumberingContinue=\"false\""
                } else {
                    ""
                },
                &body,
                if body.is_empty() { "" } else { "\n" },
            ],
        );
    }

    fn collect(&mut self, items: &[Inline], style: Style, runs: &mut Runs) {
        for item in items {
            if self.over_limit || runs.budget.over_limit {
                return;
            }
            let (items, style) = match item {
                Inline::Str(text) => {
                    if runs.budget.fits(text.len()) {
                        runs.text(style, &xml(text));
                    }
                    continue;
                }
                Inline::Space | Inline::SoftBreak => {
                    runs.text(style, " ");
                    continue;
                }
                Inline::LineBreak => {
                    runs.push(Run::Text(style, "&#x2028;".into()));
                    continue;
                }
                Inline::Code(b) => {
                    if runs.budget.fits(b.1.len()) {
                        runs.text(style.with(1), &xml(&b.1));
                    }
                    continue;
                }
                Inline::Strong(items) => (items, style.with(0)),
                Inline::Emph(items) => (items, style.with(2)),
                Inline::SmallCaps(items) => (items, style.with(4)),
                Inline::Strikeout(items) => (items, style.with(5)),
                Inline::Subscript(items) => (items, style.with(6)),
                Inline::Superscript(items) => (items, style.with(7)),
                Inline::Underline(items) => (items, style.with(8)),
                Inline::Cite(b) => (&b.1, style),
                Inline::Span(b) if b.0.id.is_empty() => (&b.1, style),
                Inline::Span(b) => {
                    let (attr, items) = &**b;
                    if !runs.budget.fits(attr.id.len()) {
                        return;
                    }
                    runs.push(Run::Destination(attr.id.to_string()));
                    if let Some(image) = span_image(items) {
                        runs.push(Run::Text(style, " ".into()));
                        self.collect(std::slice::from_ref(image), style, runs);
                        runs.push(Run::Destination(attr.id.to_string()));
                        runs.push(Run::Text(style, " ".into()));
                    } else {
                        self.collect(items, style, runs);
                    }
                    runs.push(Run::Boundary);
                    continue;
                }
                Inline::Quoted(kind, items) => {
                    let (left, right) = if *kind == QuoteType::SingleQuote {
                        ("‘", "’")
                    } else {
                        ("“", "”")
                    };
                    runs.push(Run::Boundary);
                    runs.text(style, left);
                    self.collect(items, style, runs);
                    runs.text(style, right);
                    runs.push(Run::Boundary);
                    continue;
                }
                Inline::Math(kind, tex) => {
                    self.collect_math(*kind, tex, style, runs);
                    continue;
                }
                Inline::Link(b) => {
                    self.collect_link(&b.1, &b.2, style, runs);
                    continue;
                }
                Inline::Note(blocks) => {
                    let note = self.separate(|state| state.blocks(blocks, "Footnote"));
                    if self.over_limit {
                        return;
                    }
                    let note = self.indent(&note, 3);
                    runs.push(Run::Markup(fill("  <CharacterStyleRange AppliedCharacterStyle=\"{}\" Position=\"Superscript\">\n    <Footnote>\n      <ParagraphStyleRange>\n        <CharacterStyleRange>\n          <Content><?ACE 4?></Content>\n        </CharacterStyleRange>\n      </ParagraphStyleRange>\n{}\n    </Footnote>\n  </CharacterStyleRange>", &[NORMAL, &note])));
                    continue;
                }
                Inline::Image(b) => {
                    let (attr, _, target) = &**b;
                    let bytes = target
                        .url
                        .len()
                        .max(attr.get("object-style").map_or(0, str::len));
                    if runs.budget.fits(bytes) {
                        runs.push(Run::Markup(self.image(attr, &target.url)));
                    }
                    continue;
                }
                Inline::RawInline(b) => {
                    if b.0 == FormatId::Icml && runs.budget.fits(b.1.len()) {
                        runs.push(Run::Markup(b.1.to_string()));
                    }
                    continue;
                }
            };
            self.collect(items, style, runs);
        }
    }

    fn collect_math(
        &mut self,
        kind: weavon_ast::MathType,
        tex: &str,
        style: Style,
        runs: &mut Runs,
    ) {
        if !self.fits(tex.len()) {
            return;
        }
        match weavon_math::to_inlines(kind, tex, self.context.limits.max_nesting_depth) {
            Ok(items) => {
                let mut math = Runs::new(runs.budget.left, runs.anchor);
                for item in &items {
                    if let Inline::Str(text) = item {
                        math.push(Run::Text(style, xml(text)));
                    } else {
                        self.collect(std::slice::from_ref(item), style, &mut math);
                    }
                    math.push(Run::Boundary);
                }
                let combined = self
                    .runs(math)
                    .replace("\n  <CharacterStyleRange", "<CharacterStyleRange");
                runs.push(Run::Markup(combined));
            }
            Err(error) => {
                self.context.report(LogMessage::CouldNotConvertTexMath(
                    weavon_core::shared::text_from(tex),
                    error.detail(tex).into(),
                ));
                let delimiter = if kind == weavon_ast::MathType::DisplayMath {
                    "$$"
                } else {
                    "$"
                };
                runs.push(Run::Text(
                    style,
                    xml(&weavon_data::concat3(delimiter, tex, delimiter)),
                ));
                runs.push(Run::Boundary);
            }
        }
    }

    fn collect_link(
        &mut self,
        label: &[Inline],
        target: &weavon_ast::Target,
        style: Style,
        runs: &mut Runs,
    ) {
        if !self.fits(target.title.len()) {
            return;
        }
        let mut url = String::new();
        if self.options.template.is_some() {
            if !self.link_budget.charge(target.url.len().saturating_add(1)) {
                self.over_limit = true;
                return;
            }
            url.push_str(&target.url);
        }
        self.links.push(url);
        let index = weavon_data::usize_str(self.links.len());
        let mut linked = Runs::new(runs.budget.left, runs.anchor);
        self.collect(label, style.with(3), &mut linked);
        let linked = self.runs(linked);
        let linked = self.indent(&linked, 1);
        if self.over_limit {
            return;
        }
        runs.push(Run::Markup(fill(
            "  <HyperlinkTextSource Self=\"htss-{}\" Name=\"{}\" Hidden=\"false\">\n{}\n  </HyperlinkTextSource>",
            &[&index, &xml(&target.title), &linked],
        )));
    }

    fn inline_fragment(&mut self, items: &[Inline]) -> String {
        let mut runs = Runs::new(self.limit(), "");
        self.collect(items, Style::default(), &mut runs);
        let fragment = self.runs(runs);
        fragment
            .lines()
            .map(|line| line.strip_prefix("  ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn runs(&mut self, runs: Runs) -> String {
        self.over_limit |= runs.budget.over_limit;
        let anchor = destination(runs.anchor);
        let mut output = String::new();
        let mut separator = "";
        let mut waiting = String::new();
        for run in runs.items {
            if self.over_limit {
                return String::new();
            }
            match run {
                Run::Boundary => continue,
                Run::Destination(id) => {
                    self.append(&mut waiting, &[&destination(&id)]);
                    continue;
                }
                Run::Markup(text) => {
                    self.append(&mut output, &[separator, &text]);
                }
                Run::Text(style, text) => {
                    let plain = style == Style::default();
                    let name = if plain { String::new() } else { style.name() };
                    let (folder, applied) = if plain {
                        ("", NORMAL)
                    } else {
                        ("CharacterStyle/", name.as_str())
                    };
                    self.append(
                        &mut output,
                        &[
                            separator,
                            "  <CharacterStyleRange AppliedCharacterStyle=\"",
                            folder,
                            applied,
                            "\">\n",
                            &anchor,
                            &waiting,
                            "    <Content>",
                            &text,
                            "</Content>\n  </CharacterStyleRange>",
                        ],
                    );
                    if !plain && !self.characters.contains(&name) {
                        self.characters.push(name);
                    }
                    waiting.clear();
                }
            }
            separator = "\n";
        }
        if !waiting.is_empty() {
            self.append_filled(
                &mut output,
                "{}  <CharacterStyleRange AppliedCharacterStyle=\"{}\">\n{}  </CharacterStyleRange>",
                &[separator, NORMAL, &waiting],
            );
        }
        output
    }

    fn hyperlinks(&mut self) -> String {
        let mut output = String::new();
        let mut separator = "";
        let links = std::mem::take(&mut self.links);
        for (index, url) in links.iter().enumerate().rev() {
            if self.over_limit {
                break;
            }
            let index = weavon_data::usize_str(index + 1);
            let name = xml(url);
            let (declaration, target) = if url.starts_with('#') {
                (
                    String::new(),
                    weavon_data::concat2("HyperlinkTextDestination/", &name),
                )
            } else {
                let target =
                    weavon_data::concat2("HyperlinkURLDestination/", &name.replace(':', "%3a"));
                (
                    fill(
                        "<HyperlinkURLDestination Self=\"{}\" Name=\"link\" DestinationURL=\"{}\" DestinationUniqueKey=\"1\" />\n",
                        &[&target, &name],
                    ),
                    target,
                )
            };
            self.append_filled(
                &mut output,
                "{}{}<Hyperlink Self=\"uf-{}\" Name=\"{}\" Source=\"htss-{}\" Visible=\"false\" DestinationUniqueKey=\"1\">\n  <Properties>\n    <BorderColor type=\"enumeration\">Black</BorderColor>\n    <Destination type=\"object\">{}</Destination>\n  </Properties>\n</Hyperlink>",
                &[separator, &declaration, &index, &name, &index, &target],
            );
            separator = "\n";
        }
        self.links = links;
        output
    }

    fn table(&mut self, table: &Table, prefix: &str) {
        let style = table.attr.get("custom-style").unwrap_or("Table");
        if !self.fits(style.len()) {
            return;
        }
        let head = table.head.rows.len();
        let rows = super::rows(table);
        let mut output = fill(
            "<Table AppliedTableStyle=\"TableStyle/{}\" HeaderRowCount=\"{}\" BodyRowCount=\"{}\" ColumnCount=\"{}\">",
            &[
                &xml(style),
                &weavon_data::usize_str(head),
                &weavon_data::usize_str(rows.len().saturating_sub(head)),
                &weavon_data::usize_str(table.col_specs.len()),
            ],
        );
        for (i, column) in table.col_specs.iter().enumerate() {
            if self.over_limit {
                return;
            }
            let (open, width, close) = match column.width {
                weavon_ast::ColWidth::ColWidth(fraction) => (
                    " SingleColumnWidth=\"",
                    weavon_ast::json::show_double(fraction * 500.0),
                    "\"",
                ),
                weavon_ast::ColWidth::ColWidthDefault => ("", String::new(), ""),
            };
            self.append_filled(
                &mut output,
                "\n  <Column Name=\"{}\"{}{}{} />",
                &[&weavon_data::usize_str(i), open, &width, close],
            );
        }
        for (index, (head, row)) in rows.into_iter().enumerate() {
            if self.over_limit {
                return;
            }
            let style = combine(prefix, "TablePar");
            let style = combine(&style, if head { "TableHeader" } else { "" });
            let mut column = 0i64;
            for cell in &row.cells {
                if self.over_limit {
                    return;
                }
                let align = if cell.align == Alignment::AlignDefault {
                    usize::try_from(column)
                        .ok()
                        .and_then(|col| table.col_specs.get(col))
                        .map_or(Alignment::AlignDefault, |s| s.align)
                } else {
                    cell.align
                };
                let style = combine(
                    &style,
                    match align {
                        Alignment::AlignRight => "RightAlign",
                        Alignment::AlignLeft => "LeftAlign",
                        Alignment::AlignCenter => "CenterAlign",
                        Alignment::AlignDefault => "",
                    },
                );
                let text = self.separate(|state| state.blocks(&cell.content, &style));
                let text = self.indent(&text, 2);
                self.append_filled(
                    &mut output,
                    "\n  <Cell Name=\"{}:{}\" AppliedCellStyle=\"CellStyle/Cell\">\n{}\n  </Cell>",
                    &[
                        &weavon_data::i64_str(column),
                        &weavon_data::usize_str(index),
                        &text,
                    ],
                );
                column = column.saturating_add(cell.col_span.max(1));
            }
        }
        let caption = self.separate(|state| {
            let style = combine(prefix, "TableCaption");
            state.blocks_as(&table.caption.long, &style);
            if state.out.is_empty() {
                state.styled(&style, "", &[]);
            }
        });
        self.append_filled(&mut output, "\n</Table>\n{}", &[&caption]);
        self.emit("{}", &[&output]);
    }
}

enum Run {
    Text(Style, String),
    Destination(String),
    Markup(String),
    Boundary,
}

fn destination(id: &str) -> String {
    if id.is_empty() {
        return String::new();
    }
    fill(
        "    <HyperlinkTextDestination Self=\"HyperlinkTextDestination/#{}\" Name=\"Destination\" DestinationUniqueKey=\"1\" />\n",
        &[&xml(id)],
    )
}

fn span_image(items: &[Inline]) -> Option<&Inline> {
    let mut content = items
        .iter()
        .filter(|item| !matches!(item, Inline::Space | Inline::SoftBreak));
    match (content.next(), content.next()) {
        (Some(image @ Inline::Image(..)), None) => Some(image),
        _ => None,
    }
}

struct Runs<'a> {
    items: Vec<Run>,
    budget: Budget,
    anchor: &'a str,
}

impl<'a> Runs<'a> {
    fn new(limit: u64, anchor: &'a str) -> Self {
        Self {
            items: Vec::new(),
            budget: Budget::new(limit),
            anchor,
        }
    }

    fn push(&mut self, run: Run) {
        let bytes = match &run {
            Run::Text(_, text) => {
                let tags = "  <CharacterStyleRange AppliedCharacterStyle=\"\">\n    <Content></Content>\n  </CharacterStyleRange>";
                tags.len().saturating_add(text.len())
            }
            Run::Destination(id) | Run::Markup(id) => id.len(),
            Run::Boundary if matches!(self.items.last(), None | Some(Run::Boundary)) => return,
            Run::Boundary => 0,
        };
        if self.budget.charge(bytes) {
            self.items.push(run);
        }
    }

    fn text(&mut self, style: Style, text: &str) {
        if let Some(Run::Text(previous, value)) = self.items.last_mut()
            && *previous == style
            && value != "&#x2028;"
        {
            if self.budget.charge(text.len()) {
                value.push_str(text);
            }
        } else if !text.is_empty() {
            self.push(Run::Text(style, text.into()));
        }
    }
}
