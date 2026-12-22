use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Inline, MathType};

use super::{
    Element, Node, Read, append, attr, class, id, mathml_to_tex, name, plain_caption, space,
};

pub(super) fn parse_table_width(mut attrs: &str) -> Option<f64> {
    loop {
        let (key, value) = attrs.trim_start_matches(space).split_once('=')?;
        let value = value.trim_start_matches(space);
        let quote = value.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
        let (value, rest) = weavon_core::shared::str_from(value, 1).split_once(quote)?;
        if key.trim_end_matches(space) == "table-width" {
            let end = value
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(value.len());
            return (end > 0)
                .then(|| weavon_core::shared::str_to(value, end).parse::<f64>().ok())
                .flatten()
                .filter(|width| width.is_finite());
        }
        attrs = rest;
    }
}

pub(super) fn element_attr(el: &Element) -> Attr {
    let mut attributes = id(el);
    attributes
        .classes
        .push(weavon_core::shared::text_from(name(el)));
    if let Some(role) = el.attr_local("role") {
        attributes.attributes.push((
            weavon_core::shared::text_from("role"),
            weavon_core::shared::text_from(role),
        ));
    }
    attributes
}

pub(super) fn role_wrapper(role: &str) -> Attr {
    Attr::new(
        "",
        Vec::new(),
        vec![
            (
                weavon_core::shared::text_from("wrapper"),
                weavon_core::shared::text_from("1"),
            ),
            (
                weavon_core::shared::text_from("role"),
                weavon_core::shared::text_from(role),
            ),
        ],
    )
}

pub(super) fn layout_text(out: &mut Vec<Inline>, value: &str) {
    for (index, line) in value.replace("\r\n", "\n").split(['\r', '\n']).enumerate() {
        if index > 0 {
            out.push(Inline::LineBreak);
        }
        append(
            out,
            [Inline::Str(weavon_ast::Text::from(
                line.replace(' ', "\u{a0}")
                    .replace('\t', "\u{a0}\u{a0}\u{a0}\u{a0}"),
            ))],
        );
    }
}

impl<'a> Read<'a, '_> {
    /// The title of an element as a block. The block is empty without a title.
    pub(super) fn title_div(&mut self, el: &'a Element, depth: usize) -> Result<Block> {
        let mut blocks = Vec::new();
        if let Some(title) = el.child_local("title") {
            blocks = plain_caption(self.inlines(&title.children, depth)?);
            if !blocks.is_empty() {
                self.mark(NodeKind::Plain, title);
            }
            self.mark(NodeKind::Div, title);
        } else {
            self.mark_open(NodeKind::Div, el);
        }
        Ok(Block::div(class("title"), blocks))
    }

    pub(super) fn docbook_equation(&self, el: &Element) -> Vec<Inline> {
        el.elements()
            .filter_map(|child| {
                let tex = match name(child) {
                    "mathphrase" => {
                        let mut tex = String::new();
                        for node in &child.children {
                            match node {
                                Node::Text(text) => tex.push_str(text),
                                Node::Element(el) => el.write_to(&mut tex),
                            }
                        }
                        tex
                    }
                    "math" => mathml_to_tex(child, self.depth)?,
                    _ => return None,
                };
                Some(Inline::Math(MathType::DisplayMath, tex.into()))
            })
            .collect()
    }

    pub(super) fn titled_div(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
    ) -> Result<Block> {
        let attributes = element_attr(el);
        let mut children = Vec::new();
        if el.child_local("title").is_some() {
            children.push(self.title_div(el, depth)?);
        }
        children.extend(self.blocks_skipping(&el.children, level, depth, &["title"])?);
        Ok(Block::div(attributes, children))
    }

    pub(super) fn literal_layout(&mut self, el: &'a Element, depth: usize) -> Result<Block> {
        if attr(el, "class") == "monospaced" {
            return Ok(super::code_block(el));
        }
        let previous = std::mem::replace(&mut self.literal_layout, true);
        let inlines = self.inline_content(&el.children, depth);
        self.literal_layout = previous;
        let mut lines = Vec::new();
        let mut line = Vec::new();
        for inline in inlines? {
            if inline == Inline::LineBreak {
                lines.push(std::mem::take(&mut line));
            } else {
                line.push(inline);
            }
        }
        lines.push(line);
        Ok(Block::LineBlock(lines))
    }

    pub(super) fn question_answer(
        &mut self,
        el: &'a Element,
        level: i64,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let mut blocks = self.blocks(&el.children, level, depth)?;
        blocks.retain(|block| !matches!(block, Block::Para(lines) if lines.is_empty()));
        if let Some(Block::Para(first)) = blocks.first_mut() {
            let label = if name(el) == "question" { "Q:" } else { "A:" };
            let mut lines = vec![
                Inline::Strong(vec![Inline::Str(weavon_core::shared::text_from(label))]),
                Inline::Str(weavon_core::shared::text_from(" ")),
            ];
            append(&mut lines, std::mem::take(first));
            self.mark_label(el);
            *first = lines;
        }
        out.extend(blocks);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::parse_table_width;

    #[test]
    fn parses_dbfo_table_width_attribute() {
        assert_eq!(parse_table_width(r#"table-width="40%""#), Some(40.0));
        assert_eq!(
            parse_table_width(r#"keep-together="auto" table-width='50.5%'"#),
            Some(50.5)
        );
        assert_eq!(parse_table_width(r#"table-width="auto""#), None);
        assert_eq!(parse_table_width(""), None);
    }
}
