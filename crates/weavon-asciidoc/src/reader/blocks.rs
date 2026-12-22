use std::path::Path;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Caption, Inline, ListAttributes, MathType, Text};
use weavon_core::{CompatMode, Error, shared};

use super::{State, attrs, include_key};

pub(super) mod lines;
mod lists;

use lines::{
    Fence, admonition, attribute_line, code_fence, fence, heading, horizontal, interrupt,
    is_comment, is_fence, take_fence, title_line,
};
use lists::{ListScope, Marker, callouts, definition, marker, ordered_style};

#[derive(Clone, Copy)]
pub(super) enum Sections<'a> {
    Top,
    Include(&'a str),
    /// The text of a cell is a paragraph when `loose` is true.
    Cell {
        loose: bool,
    },
    Restricted,
    /// A block in a list item, where the next item ends a paragraph. The
    /// marker is of the list that a `+` line continues.
    Item(Option<Marker<'a>>),
}

impl State<'_> {
    pub(super) fn blocks(
        &mut self,
        lines: &[&str],
        path: &Path,
        depth: usize,
        sections: Sections<'_>,
    ) -> Result<Vec<Block>> {
        self.depth(depth)?;
        let mut output = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            if lines[i].trim().is_empty() || lines[i].starts_with("//") && !is_fence(lines[i], '/')
            {
                i += 1;
                continue;
            }
            if self.attribute_entry(lines, &mut i) {
                continue;
            }
            let attributes = pending(lines, &mut i, self.context.compat_mode());
            if let Some(label) = attributes.label {
                self.anchor_label(&attributes.attr.id, label.trim(), depth)?;
            }
            if i >= lines.len() {
                break;
            }
            let start = i;
            self.block(
                lines,
                &mut i,
                path,
                (depth, sections),
                attributes,
                &mut output,
            )?;
            if i == start {
                i += 1;
            }
        }
        Ok(output)
    }

    fn block(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        scope: (usize, Sections<'_>),
        attributes: attrs::Attributes<'_>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let text = lines.get(*i).copied().unwrap_or("").trim_end();
        let first = attributes.first.unwrap_or(text);
        let count = output.len();
        self.block_at(lines, i, path, scope, attributes, output)?;
        if fence(text) != Some(Fence::Pass)
            && output.len() == count + 1
            && let Some(kind @ (NodeKind::Div | NodeKind::Table)) =
                output.last().map(NodeKind::of_block)
            && let Some(last) = lines
                .get(..*i)
                .and_then(|lines| lines.iter().rfind(|line| !line.trim().is_empty()))
            && let Some(trace) = &mut self.trace
        {
            trace.mark(kind, first, last);
        }
        Ok(())
    }

    fn block_at(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        scope: (usize, Sections<'_>),
        attributes: attrs::Attributes<'_>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let text = lines.get(*i).copied().unwrap_or("").trim_end();
        if let Some((target, "")) = attrs::macro_args(text, "include::") {
            *i += 1;
            let Some((path, content)) = self.include(target, path)? else {
                return Ok(());
            };
            let depth = scope.0 + 1;
            self.depth(depth)?;
            let key = include_key(&path);
            self.includes.push(key);
            let result = self.blocks(
                &content.lines().collect::<Vec<_>>(),
                &path,
                depth,
                Sections::Include(&content),
            );
            self.includes.pop();
            output.push(Block::div(
                Attr::new(
                    "",
                    vec![weavon_core::shared::text_from("included")],
                    vec![(
                        weavon_core::shared::text_from("path"),
                        weavon_core::shared::text_from(path.to_string_lossy().as_ref()),
                    )],
                ),
                result?,
            ));
            return Ok(());
        }
        let fence = self.block_fence(lines.get(*i + 1..).unwrap_or_default(), text, &attributes);
        if let Some(fence) = fence {
            let (start, content) = take_fence(lines, i, text);
            let content = (lines.get(start..*i).unwrap_or_default(), content);
            output.extend(self.fenced_block(content, path, scope.0, attributes, fence, text)?);
            return Ok(());
        }
        self.regular_block(lines, i, path, scope, attributes, output)
    }

    /// The fence of a block that starts with `text`.
    ///
    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads a fence
    /// without its end as text, except the fences of literal text.
    fn block_fence(
        &self,
        after: &[&str],
        text: &str,
        attributes: &attrs::Attributes<'_>,
    ) -> Option<Fence> {
        let native = self.context.compat_mode().is_native();
        let fence = fence(text)?;
        let literal = matches!(
            fence,
            Fence::Literal | Fence::Listing | Fence::Pass | Fence::Comment
        );
        if !native && !literal && !after.iter().any(|line| line.trim_end() == text) {
            return None;
        }
        Some(match attributes.style() {
            "quote" | "verse" if fence == Fence::Open => Fence::Quote,
            "source" | "listing" if fence == Fence::Open && native => Fence::Listing,
            "source" | "listing" | "literal" if fence == Fence::Open => return None,
            _ => fence,
        })
    }

    fn fenced_block(
        &mut self,
        (lines, content): (&[&str], &[&str]),
        path: &Path,
        depth: usize,
        attributes: attrs::Attributes<'_>,
        fence: Fence,
        marker: &str,
    ) -> Result<Vec<Block>> {
        let title = attributes.title;
        let quote_attr = (fence == Fence::Quote).then(|| attributes.attr.clone());
        let mut blocks = match fence {
            Fence::Comment => Vec::new(),
            Fence::Literal | Fence::Listing => {
                let content = self.listing_text(content, path, depth)?;
                self.mark_lines(NodeKind::CodeBlock, lines);
                vec![self.code(&attributes, content, fence == Fence::Listing)]
            }
            Fence::Table => vec![self.table(content, marker, &attributes, path, depth + 1)?],
            Fence::Pass => {
                let parts = content;
                let mut content = content.join("\n");
                if !content.is_empty() {
                    content.push('\n');
                }
                if weavon_ast::is_name!(attributes.style(), "latexmath" | "asciimath" | "stem") {
                    self.mark_lines(NodeKind::Math, lines);
                    self.mark_lines(NodeKind::Para, lines);
                    vec![Block::Para(vec![Inline::Math(
                        MathType::DisplayMath,
                        content.into(),
                    )])]
                } else {
                    self.join(&content, parts);
                    let blocks = self.html(&content, depth, false)?;
                    self.unjoin();
                    blocks
                }
            }
            Fence::Quote => {
                let style = attributes.style();
                let verse = style == "verse";
                let mut body = if verse && self.context.compat_mode().is_native() {
                    let text = content.join("\n");
                    self.join(&text, content);
                    let body = self.paragraph(&text, depth + 1, true)?;
                    self.mark(NodeKind::Para, &text);
                    self.unjoin();
                    vec![Block::Para(body)]
                } else {
                    let outer = self.verse;
                    self.verse |= verse;
                    let body = self.blocks(content, path, depth + 1, Sections::Restricted)?;
                    self.verse = outer;
                    body
                };
                self.attribution(&attributes, &mut body, depth)?;
                self.mark_lines(NodeKind::BlockQuote, lines);
                vec![Block::BlockQuote(body)]
            }
            Fence::Example | Fence::Sidebar | Fence::Open => {
                let body = self.blocks(content, path, depth + 1, Sections::Restricted)?;
                let default = match fence {
                    Fence::Example => "example",
                    Fence::Sidebar => "sidebar",
                    _ => "",
                };
                let style = attributes.style().to_owned();
                let named = if self.context.compat_mode().is_native() {
                    !style.is_empty()
                } else {
                    fence == Fence::Example && admonition(&style).is_some()
                };
                let style = if named { &style } else { default };
                vec![self.styled(attributes, style, body, depth)?]
            }
        };
        if matches!(fence, Fence::Literal | Fence::Listing | Fence::Quote)
            && let Some(title) = title
        {
            blocks = vec![Block::div(
                quote_attr.clone().unwrap_or_default(),
                self.add_title(Some(title), blocks, depth)?,
            )];
        }
        if fence == Fence::Quote && title.is_none() {
            blocks = self.with_title(attributes_for_wrapper(quote_attr), blocks, depth)?;
        }
        Ok(blocks)
    }

    fn regular_block(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        (depth, sections): (usize, Sections<'_>),
        mut attributes: attrs::Attributes<'_>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let line = lines.copy_at(*i);
        let text = line.trim_end();
        let sections_allowed = !matches!(sections, Sections::Restricted | Sections::Item(_));
        if sections_allowed && let Some((level, heading)) = heading(text) {
            return self.section_heading(
                lines,
                i,
                (depth, sections),
                attributes,
                (level, heading),
                output,
            );
        }
        if text == "toc::[]" {
            output.push(Block::div(Attr::new("toc", vec![], vec![]), vec![]));
            *i += 1;
            return Ok(());
        }
        if let Some((kind, target, value)) = ["image::", "video::", "audio::"]
            .into_iter()
            .find_map(|kind| Some((kind, attrs::macro_args(text, kind)?)))
            .map(|(kind, (target, value))| (kind, target, value))
        {
            let mode = self.context.compat_mode();
            let compat = mode.is_compat();
            let start = attributes.position.len();
            attributes.label(value, compat, mode);
            let mut position = attributes.position.split_off(start);
            let figure = kind == "image::";
            if !figure && (compat || value.is_empty()) {
                position = vec![target.into()];
            }
            let image = vec![Block::Plain(vec![super::inlines::image(
                target,
                &position,
                Attr::default(),
            )])];
            let title = attributes.title.take_if(|_| figure);
            let caption = self.caption(title, depth)?;
            self.mark(NodeKind::Image, text);
            self.mark(NodeKind::Plain, text);
            let mut blocks = image;
            if figure {
                if let Some(trace) = &mut self.trace {
                    let first = title.and(attributes.first).unwrap_or(text);
                    trace.mark(NodeKind::Figure, first, text);
                }
                blocks = vec![Block::figure(Attr::default(), caption, blocks)];
            }
            output.extend(self.with_title(attributes, blocks, depth)?);
            *i += 1;
            return Ok(());
        }
        if let Some((marker, language)) = code_fence(text)
            && !weavon_ast::is_name!(attributes.style(), "source" | "literal" | "listing")
        {
            let (start, content) = take_fence(lines, i, marker);
            self.mark_lines(
                NodeKind::CodeBlock,
                lines.get(start..*i).unwrap_or_default(),
            );
            let mut attr = Attr::default();
            if !language.is_empty() {
                attr.classes.push(weavon_core::shared::text_from(language));
            }
            output.push(Block::code_block(attr, content.join("\n").into()));
            return Ok(());
        }
        if text == "<<<" {
            attributes
                .attr
                .classes
                .push(weavon_core::shared::text_from("page-break"));
            if !attributes.options.is_empty() {
                attributes.attr.attributes.push((
                    weavon_core::shared::text_from("options"),
                    std::mem::take(&mut attributes.options).join(",").into(),
                ));
            }
            attributes.attr.attributes.push((
                weavon_core::shared::text_from("wrapper"),
                weavon_core::shared::text_from("1"),
            ));
            self.mark(NodeKind::HorizontalRule, text);
            output.push(Block::div(attributes.finish(), vec![Block::HorizontalRule]));
            *i += 1;
            return Ok(());
        }
        if horizontal(text, self.context.compat_mode()) {
            self.mark(NodeKind::HorizontalRule, text);
            output.push(Block::HorizontalRule);
            *i += 1;
            return Ok(());
        }
        if let Some(marker) = marker(text) {
            let block = self.list(
                lines,
                i,
                path,
                &attributes,
                marker,
                depth + 1,
                ListScope::default(),
            )?;
            let style = attributes.style().to_owned();
            attributes.attr.attributes.retain(|(key, _)| key != "start");
            if attributes.title.is_some() {
                let named = self.context.compat_mode().is_native() && !ordered_style(&style);
                let style = if named { &style } else { "" };
                output.push(self.styled(attributes, style, vec![block], depth)?);
            } else {
                output.extend(self.with_title(attributes, vec![block], depth)?);
            }
            return Ok(());
        }
        if let Some((_, count, _)) = definition(text) {
            let start = *i;
            let ordered = attributes.style() == "ordered";
            let trace = self.trace.take_if(|_| ordered);
            let outer = match sections {
                Sections::Item(outer) => outer,
                _ => None,
            };
            let mut block = self.definitions(lines, i, path, count, depth + 1, outer)?;
            if ordered && let Block::DefinitionList(items) = block {
                self.trace = trace;
                self.mark_lines(
                    NodeKind::OrderedList,
                    lines.get(start..*i).unwrap_or_default(),
                );
                let items = items
                    .into_iter()
                    .map(|item| vec![Block::DefinitionList(vec![item])])
                    .collect();
                block = Block::ordered_list(ListAttributes::default(), items);
            }
            attributes.attr.attributes.sort_cold();
            output.extend(self.with_title(attributes, vec![block], depth)?);
            return Ok(());
        }
        if text.starts_with([' ', '\t']) && !text.trim().is_empty()
            || weavon_ast::is_name!(attributes.style(), "source" | "literal" | "listing")
        {
            return self.literal_paragraph(lines, i, path, depth, attributes, output);
        }
        self.paragraph_block(lines, i, sections, depth, attributes, output)
    }

    fn section_heading(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        (depth, sections): (usize, Sections<'_>),
        mut attributes: attrs::Attributes<'_>,
        (level, heading): (usize, &str),
        output: &mut Vec<Block>,
    ) -> Result<()> {
        if level == 0 {
            let (offset, remaining) = if let Sections::Include(content) = sections {
                let start: usize = content.split_inclusive('\n').take(*i).map(str::len).sum();
                (
                    weavon_core::shared::str_to(content, start).chars().count(),
                    weavon_core::shared::str_from(content, start).to_owned(),
                )
            } else {
                let offset = self.header_chars
                    + lines[..*i]
                        .iter()
                        .map(|line| line.chars().count() + 1)
                        .sum::<usize>();
                (
                    offset,
                    weavon_data::concat2(&(lines.get(*i..).unwrap_or_default().join("\n")), "\n\n"),
                )
            };
            return Err(crate::BoxError::from(Error::Parse(
                weavon_core::shared::text_owned(weavon_data::concat_slices(&[
                    "Unexpected ",
                    &shared::show_string(&remaining),
                    " at ",
                    &shared::show_string(self.source_name),
                    " char ",
                    &weavon_data::usize_str(offset),
                ])),
            )));
        }
        let title = self.inlines(heading, depth)?;
        self.mark_lines(NodeKind::Header, lines.get(*i..=*i).unwrap_or_default());
        let discrete = attributes.style() == "discrete";
        let level = if discrete {
            level
        } else {
            while self
                .sections
                .last()
                .is_some_and(|previous| *previous >= level)
            {
                self.sections.pop();
            }
            self.sections.push(level);
            self.sections.len()
        };
        let prefix = self.attributes.get("idprefix").map_or("_", String::as_str);
        let separator = self
            .attributes
            .get("idseparator")
            .map_or("_", String::as_str);
        let generated = attributes.attr.id.is_empty() && !discrete;
        let base = if generated {
            let title = heading_text(&title).to_lowercase();
            weavon_data::concat2(
                prefix,
                &(title
                    .split(|ch: char| ch.is_whitespace() || matches!(ch, '.' | '-'))
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(separator)),
            )
        } else {
            attributes.attr.id.to_string()
        };
        // Record this heading without changing headings from HTML passthrough.
        attributes.attr.id = weavon_core::shared::text_owned(weavon_data::prefix_u64(
            "\0",
            (self.headings.len()) as u64,
        ));
        self.headings
            .push((level, base, generated, separator.into()));
        output.push(Block::header(level as i64, attributes.finish(), title));
        *i += 1;
        Ok(())
    }

    fn literal_paragraph(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        depth: usize,
        attributes: attrs::Attributes<'_>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let indented = lines[*i].trim_end().starts_with([' ', '\t']);
        let start = *i;
        *i += 1;
        while let Some(next) = lines.get(*i).filter(|next| !next.trim().is_empty()) {
            if indented && !next.starts_with([' ', '\t']) {
                break;
            }
            *i += 1;
        }
        let slice = lines.get(start..*i).unwrap_or_default();
        let content = if indented {
            let indent = slice
                .iter()
                .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
                .min()
                .unwrap_or(0);
            slice
                .iter()
                .map(|line| weavon_core::shared::str_from(line, indent))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.listing_text(slice, path, depth)?
        };
        self.mark_lines(NodeKind::CodeBlock, slice);
        let block = self.code(
            &attributes,
            content,
            matches!(attributes.style(), "source" | "listing"),
        );
        output.extend(self.with_title(
            attrs::Attributes {
                title: attributes.title,
                ..attrs::Attributes::default()
            },
            vec![block],
            depth,
        )?);
        Ok(())
    }

    fn paragraph_block(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        sections: Sections<'_>,
        depth: usize,
        attributes: attrs::Attributes<'_>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let line = lines[*i];
        let start = *i;
        *i += 1;
        let conditional = ["ifdef::", "ifndef::", "ifeval::"]
            .iter()
            .any(|prefix| line.starts_with(prefix));
        let mode = self.context.compat_mode();
        let headings = match sections {
            Sections::Item(_) => None,
            Sections::Restricted => Some(false),
            _ => Some(!conditional),
        };
        while lines.get(*i).is_some_and(|line| {
            !interrupt(line, headings, mode) && (headings.is_some() || line.trim() != "+")
        }) {
            *i += 1;
        }
        let parts = lines
            .get(start..*i)
            .unwrap_or_default()
            .iter()
            .filter(|line| !is_comment(line))
            .copied()
            .collect::<Vec<_>>();
        let value = parts.join("\n");
        self.join(&value, &parts);
        let (style, value) = value
            .split_once(": ")
            .filter(|(style, _)| admonition(style).is_some())
            .unwrap_or(("", &value));
        let inline = self.paragraph(
            value,
            depth,
            attributes.option("hardbreaks")
                || self.attributes.contains_key("hardbreaks")
                || attributes.style() == "verse",
        )?;
        let block = if matches!(sections, Sections::Cell { loose: false }) {
            Block::Plain(inline)
        } else {
            Block::Para(inline)
        };
        self.mark(NodeKind::of_block(&block), value);
        self.unjoin();
        let style = if style.is_empty() {
            let named = mode.is_native() || admonition(attributes.style()).is_none();
            if named { attributes.style() } else { "" }.to_owned()
        } else {
            style.into()
        };
        if matches!(style.as_str(), "quote" | "verse") {
            let mut body = vec![block];
            self.attribution(&attributes, &mut body, depth)?;
            self.mark_lines(
                NodeKind::BlockQuote,
                lines.get(start..*i).unwrap_or_default(),
            );
            output.extend(self.with_title(attributes, vec![Block::BlockQuote(body)], depth)?);
        } else if admonition(&style).is_some() {
            output.push(self.styled(attributes, &style, vec![block], depth)?);
        } else if matches!(style.as_str(), "example" | "sidebar") {
            if attributes.title.is_some()
                || !attributes.attr.is_empty()
                || !attributes.options.is_empty()
            {
                output.push(self.styled(attributes, "", vec![block], depth)?);
            } else {
                output.push(block);
            }
        } else if attributes.title.is_some() && attributes.option("collapsible") {
            output.push(self.styled(attributes, "", vec![block], depth)?);
        } else {
            output.extend(self.with_title(attributes, vec![block], depth)?);
        }
        Ok(())
    }

    fn attribution(
        &mut self,
        attrs: &attrs::Attributes<'_>,
        body: &mut Vec<Block>,
        depth: usize,
    ) -> Result<()> {
        let attribution = attrs
            .position
            .iter()
            .skip(1)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if !attribution.is_empty() {
            body.push(Block::Para(
                self.inlines(&weavon_data::concat2("— ", &attribution), depth + 1)?,
            ));
        }
        Ok(())
    }

    fn with_title(
        &mut self,
        attributes: attrs::Attributes<'_>,
        blocks: Vec<Block>,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let title = attributes.title;
        let mut attr = attributes.finish();
        if attr.is_empty() && title.is_none() {
            return Ok(blocks);
        }
        if title.is_none() {
            attr.attributes.insert_at(
                0,
                (
                    weavon_core::shared::text_from("wrapper"),
                    weavon_core::shared::text_from("1"),
                ),
            );
        }
        Ok(vec![Block::div(
            attr,
            self.add_title(title, blocks, depth)?,
        )])
    }

    fn add_title(
        &mut self,
        title: Option<&str>,
        mut blocks: Vec<Block>,
        depth: usize,
    ) -> Result<Vec<Block>> {
        if let Some(title) = title {
            let title = self.title(title, &[NodeKind::Div, NodeKind::Para], depth)?;
            blocks.insert_at(
                0,
                Block::div(
                    Attr::new("", vec![weavon_core::shared::text_from("title")], vec![]),
                    vec![Block::Para(title)],
                ),
            );
        }
        Ok(blocks)
    }

    /// Reads a title that stands before the text of its block.
    fn title(&mut self, title: &str, kinds: &[NodeKind], depth: usize) -> Result<Vec<Inline>> {
        for kind in kinds {
            self.mark_nested(*kind, title);
        }
        let nested = self
            .trace
            .as_mut()
            .map(|trace| std::mem::replace(&mut trace.nested, true));
        let inlines = self.inlines(title, depth + 1);
        if let (Some(trace), Some(nested)) = (&mut self.trace, nested) {
            trace.nested = nested;
        }
        inlines
    }

    pub(super) fn caption(&mut self, title: Option<&str>, depth: usize) -> Result<Caption> {
        Ok(match title {
            Some(title) => Caption {
                short: None,
                long: vec![Block::Plain(self.title(
                    title,
                    &[NodeKind::Plain],
                    depth,
                )?)],
            },
            None => Caption::default(),
        })
    }

    pub(super) fn anchor_label(&mut self, id: &str, label: &str, depth: usize) -> Result<()> {
        let trace = self.trace.take();
        let label = self.inlines(label, depth + 1)?;
        self.trace = trace;
        self.define_label(id, label);
        Ok(())
    }

    fn styled(
        &mut self,
        attributes: attrs::Attributes<'_>,
        style: &str,
        blocks: Vec<Block>,
        depth: usize,
    ) -> Result<Block> {
        let title = attributes.title.or_else(|| admonition(style));
        let mut attr = attributes.finish();
        if !style.is_empty() {
            attr.classes.insert(0, style.to_ascii_lowercase().into());
        }
        Ok(Block::div(attr, self.add_title(title, blocks, depth)?))
    }

    fn listing_text(&mut self, lines: &[&str], parent: &Path, depth: usize) -> Result<String> {
        self.depth(depth)?;
        let mut output = String::new();
        let mut first = true;
        for line in lines {
            let included;
            let text = if let Some((target, _)) = attrs::macro_args(line.trim(), "include::") {
                let Some((path, value)) = self.include(target, parent)? else {
                    continue;
                };
                self.depth(depth + 1)?;
                let key = include_key(&path);
                self.includes.push(key);
                let result =
                    self.listing_text(&value.lines().collect::<Vec<_>>(), &path, depth + 1);
                self.includes.pop();
                included = result?;
                &included
            } else {
                *line
            };
            if !first {
                output.push('\n');
            }
            first = false;
            output.push_str(text);
        }
        Ok(output)
    }

    fn code(
        &self,
        attributes: &attrs::Attributes<'_>,
        mut content: String,
        listing: bool,
    ) -> Block {
        let mut attr = attributes.attr.clone();
        if let Some(style) = attributes.position.first().filter(|value| {
            self.context.compat_mode().is_native()
                && !value.is_empty()
                && !weavon_ast::is_name!(value.as_str(), "source" | "listing" | "literal")
        }) {
            attr.classes
                .insert(0, weavon_core::shared::text_from(style.as_str()));
        }
        if listing {
            if attributes.option("linenums") && attributes.style() != "source" {
                attr.classes.retain(|class| {
                    !attributes
                        .position
                        .iter()
                        .any(|pos| pos.as_str() == class.as_str())
                });
            } else if let Some(language) = attributes
                .position
                .get(1)
                .filter(|language| !language.is_empty())
            {
                attr.classes
                    .insert(0, weavon_core::shared::text_from(language.as_str()));
            }
            if !attributes.options.is_empty() {
                attr.attributes.push((
                    weavon_core::shared::text_from("options"),
                    attributes.options.join(",").into(),
                ));
            }
            attr.attributes.retain(|(key, _)| key != "start");
            content = callouts(&content);
        } else {
            content.push('\n');
        }
        Block::code_block(attr, content.into())
    }
}

/// The text of a heading for its identifier. A note counts, an image and a
/// formula do not.
fn heading_text(title: &[Inline]) -> Text {
    let mut title = title.to_vec();
    weavon_ast::walk::walk_inlines_mut(&mut title, |inline| match inline {
        Inline::Image(_) | Inline::Math(..) => *inline = Inline::Str(Text::default()),
        Inline::Note(blocks) => {
            if let Some(Block::Para(text)) = blocks.first_mut() {
                *inline = Inline::Emph(std::mem::take(text));
            }
        }
        _ => {}
    });
    shared::stringify(&title)
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads an anchor line
/// that ends in a space as text.
fn pending<'a>(lines: &[&'a str], i: &mut usize, mode: CompatMode) -> attrs::Attributes<'a> {
    let mut attributes = attrs::Attributes {
        first: lines.get(*i).copied(),
        ..attrs::Attributes::default()
    };
    while let Some(&line) = lines.get(*i) {
        let text = line.trim_end();
        if let Some(value) = text
            .strip_prefix("[[")
            .and_then(|value| value.strip_suffix("]]"))
            .filter(|_| mode.is_native() || text.len() == line.len())
        {
            let id = match value.split_once(',') {
                Some((id, label)) if mode.is_native() => {
                    attributes.label = Some(label);
                    id
                }
                _ => value,
            };
            attributes.attr.id = weavon_core::shared::text_from(id);
        } else if let Some(value) = attribute_line(text) {
            attributes.parse(value, mode);
        } else if let Some(title) = title_line(text) {
            attributes.title = Some(title);
        } else {
            break;
        }
        *i += 1;
        while lines.get(*i).is_some_and(|line| line.trim().is_empty()) {
            *i += 1;
        }
    }
    attributes
}

fn attributes_for_wrapper(attr: Option<Attr>) -> attrs::Attributes<'static> {
    attrs::Attributes {
        attr: attr.unwrap_or_default(),
        ..attrs::Attributes::default()
    }
}
