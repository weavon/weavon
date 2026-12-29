//! The element tree of a document for CSS selector matching.
//!
//! Every block that has a CSS element counterpart gets a node with its tag,
//! attributes, its 1-based position among its siblings, and its parent. Rows,
//! cells and table row groups are nodes too, so table selectors like
//! `tbody tr:nth-child(even) td` match. Inline elements use the current block
//! node and a stack of open inline ancestors.

use std::borrow::Cow;

use super::*;
use crate::html::HtmlTables;

#[derive(Clone, Debug)]
struct CssNode {
    element: ElementData,
    parent: Option<u32>,
}

#[derive(Default)]
pub(super) struct CssTree {
    nodes: Vec<CssNode>,
    by_block: HashMap<usize, u32>,
    by_attr: HashMap<usize, u32>,
    by_item: HashMap<usize, u32>,
}

impl CssTree {
    pub(super) fn build(blocks: &[Block], html: &HtmlTables) -> Self {
        let mut tree = Self::default();
        tree.add_blocks(blocks, None, html, 0);
        tree
    }

    pub(super) fn element(&self, node: u32) -> &ElementData {
        &self.nodes[node as usize].element
    }

    pub(super) fn parent(&self, node: u32) -> Option<u32> {
        self.nodes.get(node as usize).and_then(|node| node.parent)
    }

    pub(super) fn node_for_block(&self, block: &Block) -> Option<u32> {
        self.by_block
            .get(&std::ptr::from_ref(block).addr())
            .copied()
    }

    pub(super) fn node_for_attr(&self, attr: &Attr) -> Option<u32> {
        self.by_attr.get(&std::ptr::from_ref(attr).addr()).copied()
    }

    pub(super) fn node_for_item(&self, item: &[Block]) -> Option<u32> {
        self.by_item.get(&(item.as_ptr() as usize)).copied()
    }

    fn push(
        &mut self,
        element: ElementData,
        parent: Option<u32>,
        block: Option<&Block>,
        attr: Option<&Attr>,
    ) -> u32 {
        let id = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        self.nodes.push(CssNode { element, parent });
        if let Some(block) = block {
            self.by_block.insert(std::ptr::from_ref(block).addr(), id);
        }
        if let Some(attr) = attr {
            self.by_attr.insert(std::ptr::from_ref(attr).addr(), id);
        }
        id
    }

    fn add_blocks(
        &mut self,
        blocks: &[Block],
        parent: Option<u32>,
        html: &HtmlTables,
        depth: usize,
    ) {
        if depth > 256 {
            return;
        }
        let siblings = u32::try_from(blocks.len()).unwrap_or(u32::MAX);
        for (offset, block) in blocks.iter().enumerate() {
            let index = u32::try_from(offset + 1).unwrap_or(u32::MAX);
            match block {
                Block::Para(_) | Block::Plain(_) => {
                    self.push(
                        ElementData::new("p", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                }
                Block::Div(b)
                    if b.0.get("wrapper") == Some("1")
                        && matches!(b.1.as_slice(), [Block::Para(_)]) =>
                {
                    self.push(
                        ElementData::from_attr("p", &b.0, index, siblings),
                        parent,
                        b.1.first(),
                        None,
                    );
                }
                Block::Header(b) => {
                    const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
                    let (level, attr, _) = &**b;
                    let heading_index = usize::try_from((*level).clamp(1, 6)).unwrap_or(1) - 1;
                    let tag = HTAGS.get(heading_index).copied().unwrap_or("h1");
                    self.push(
                        ElementData::from_attr(tag, attr, index, siblings),
                        parent,
                        Some(block),
                        Some(attr),
                    );
                }
                Block::Div(b) => {
                    let node = self.push(
                        ElementData::from_attr("div", &b.0, index, siblings),
                        parent,
                        Some(block),
                        Some(&b.0),
                    );
                    self.add_blocks(&b.1, Some(node), html, depth + 1);
                }
                Block::BlockQuote(children) => {
                    let node = self.push(
                        ElementData::new("blockquote", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_blocks(children, Some(node), html, depth + 1);
                }
                Block::BulletList(items) => {
                    let node = self.push(
                        ElementData::new("ul", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_items(items, node, html, depth + 1);
                }
                Block::OrderedList(b) => {
                    let node = self.push(
                        ElementData::new("ol", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_items(&b.1, node, html, depth + 1);
                }
                Block::DefinitionList(items) => {
                    let node = self.push(
                        ElementData::new("dl", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
                    for (i, (_, definitions)) in items.iter().enumerate() {
                        let item_idx = u32::try_from(i + 1).unwrap_or(u32::MAX);
                        let dd = self.push(
                            ElementData::new("dd", Attr::default(), item_idx, total),
                            Some(node),
                            None,
                            None,
                        );
                        for definition in definitions {
                            self.add_blocks(definition, Some(dd), html, depth + 1);
                        }
                    }
                }
                Block::CodeBlock(b) => {
                    let (attr, _) = &**b;
                    self.push(
                        ElementData::from_attr("pre", attr, index, siblings),
                        parent,
                        Some(block),
                        Some(attr),
                    );
                }
                Block::Table(table) => {
                    self.add_table(table, index, siblings, parent, block, html, depth);
                }
                Block::Figure(b) => {
                    let (attr, caption, children) = &**b;
                    let node = self.push(
                        ElementData::from_attr("figure", attr, index, siblings),
                        parent,
                        Some(block),
                        Some(attr),
                    );
                    if !caption.long.is_empty() {
                        let caption_node = self.push(
                            ElementData::new("figcaption", Attr::default(), 1, 1),
                            Some(node),
                            None,
                            None,
                        );
                        self.add_blocks(&caption.long, Some(caption_node), html, depth + 1);
                    }
                    self.add_blocks(children, Some(node), html, depth + 1);
                }
                Block::HorizontalRule => {
                    self.push(
                        ElementData::new("hr", Attr::default(), index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                }
                _ => {}
            }
        }
    }

    fn add_items(&mut self, items: &[Vec<Block>], list: u32, html: &HtmlTables, depth: usize) {
        let siblings = u32::try_from(items.len()).unwrap_or(u32::MAX);
        for (offset, item) in items.iter().enumerate() {
            let index = u32::try_from(offset + 1).unwrap_or(u32::MAX);
            let node = self.push(
                ElementData::new("li", Attr::default(), index, siblings),
                Some(list),
                None,
                None,
            );
            self.by_item.insert(item.as_ptr() as usize, node);
            self.add_blocks(item, Some(node), html, depth);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "table node needs position, parent, source block, converter roles and depth"
    )]
    fn add_table(
        &mut self,
        table: &Table,
        index: u32,
        siblings: u32,
        parent: Option<u32>,
        block: &Block,
        html: &HtmlTables,
        depth: usize,
    ) {
        let node = self.push(
            ElementData::from_attr("table", &table.attr, index, siblings),
            parent,
            Some(block),
            Some(&table.attr),
        );
        if !table.caption.long.is_empty() {
            let caption = self.push(
                ElementData::new("caption", Attr::default(), 1, 1),
                Some(node),
                None,
                None,
            );
            self.add_blocks(&table.caption.long, Some(caption), html, depth + 1);
        }
        if !table.head.rows.is_empty() {
            let group = self.push(
                ElementData::from_attr("thead", &table.head.attr, 1, 1),
                Some(node),
                None,
                Some(&table.head.attr),
            );
            self.add_rows(&table.head.rows, group, html, depth, true);
        }
        for body in &table.bodies {
            let group = self.push(
                ElementData::from_attr("tbody", &body.attr, 1, 1),
                Some(node),
                None,
                Some(&body.attr),
            );
            let total = body.head.len().saturating_add(body.body.len());
            let rows = body.head.iter().chain(body.body.iter());
            for (i, row) in rows.enumerate() {
                let row_idx = u32::try_from(i + 1).unwrap_or(u32::MAX);
                let row_siblings = u32::try_from(total).unwrap_or(u32::MAX);
                self.add_row(
                    row,
                    group,
                    row_idx,
                    row_siblings,
                    html,
                    depth + 1,
                    i < body.head.len(),
                );
            }
        }
        if !table.foot.rows.is_empty() {
            let group = self.push(
                ElementData::from_attr("tfoot", &table.foot.attr, 1, 1),
                Some(node),
                None,
                Some(&table.foot.attr),
            );
            self.add_rows(&table.foot.rows, group, html, depth, false);
        }
    }

    fn add_rows(&mut self, rows: &[Row], group: u32, html: &HtmlTables, depth: usize, head: bool) {
        let siblings = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        for (i, row) in rows.iter().enumerate() {
            let index = u32::try_from(i + 1).unwrap_or(u32::MAX);
            self.add_row(row, group, index, siblings, html, depth + 1, head);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a row node needs position, group, role source and nesting depth"
    )]
    fn add_row(
        &mut self,
        row: &Row,
        group: u32,
        index: u32,
        siblings: u32,
        html: &HtmlTables,
        depth: usize,
        head: bool,
    ) {
        let node = self.push(
            ElementData::from_attr("tr", &row.attr, index, siblings),
            Some(group),
            None,
            Some(&row.attr),
        );
        let cell_siblings = u32::try_from(row.cells.len()).unwrap_or(u32::MAX);
        for (i, cell) in row.cells.iter().enumerate() {
            let cell_index = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let tag = match html.cell_role(cell) {
                Some(CellRole::ColumnHeader | CellRole::RowHeader) => "th",
                Some(CellRole::Data) => "td",
                None if head => "th",
                None => "td",
            };
            let cell_node = self.push(
                ElementData::from_attr(tag, &cell.attr, cell_index, cell_siblings),
                Some(node),
                None,
                Some(&cell.attr),
            );
            self.add_blocks(&cell.content, Some(cell_node), html, depth + 1);
        }
    }
}

impl ElementChain for CssTree {
    type Node = u32;

    fn element(&self, node: u32) -> &ElementData {
        CssTree::element(self, node)
    }

    fn parent(&self, node: u32) -> Option<u32> {
        CssTree::parent(self, node)
    }
}

/// The chain of an inline element: the target, enclosing inline elements from
/// outer to inner, and the block that holds them.
pub(super) struct CssChain<'a> {
    target: ElementData,
    inline: &'a [ElementData],
    block: Option<u32>,
    tree: &'a CssTree,
}

#[derive(Clone, Copy)]
pub(super) enum CssCursor {
    Inline(usize),
    Block(u32),
}

impl<'a> CssChain<'a> {
    pub(super) fn new(
        target: ElementData,
        inline: &'a [ElementData],
        block: Option<u32>,
        tree: &'a CssTree,
    ) -> Self {
        CssChain {
            target,
            inline,
            block,
            tree,
        }
    }

    pub(super) fn target_cursor(&self) -> CssCursor {
        CssCursor::Inline(self.inline.len())
    }
}

impl ElementChain for CssChain<'_> {
    type Node = CssCursor;

    fn element(&self, node: CssCursor) -> &ElementData {
        match node {
            CssCursor::Inline(index) => {
                if index < self.inline.len() {
                    &self.inline[index]
                } else {
                    &self.target
                }
            }
            CssCursor::Block(node) => self.tree.element(node),
        }
    }

    fn parent(&self, node: CssCursor) -> Option<CssCursor> {
        match node {
            CssCursor::Inline(0) => self.block.map(CssCursor::Block),
            CssCursor::Inline(index) => Some(CssCursor::Inline(index - 1)),
            CssCursor::Block(node) => self.tree.parent(node).map(CssCursor::Block),
        }
    }
}

/// Makes the element data of an inline element or a synthetic tag.
pub(super) fn inline_element(tag: &str, attr: &Attr) -> ElementData {
    let tag = match tag {
        "a" => Cow::Borrowed("a"),
        "span" => Cow::Borrowed("span"),
        "code" => Cow::Borrowed("code"),
        "img" => Cow::Borrowed("img"),
        "p" => Cow::Borrowed("p"),
        "div" => Cow::Borrowed("div"),
        "tr" => Cow::Borrowed("tr"),
        "td" => Cow::Borrowed("td"),
        "th" => Cow::Borrowed("th"),
        "pre" => Cow::Borrowed("pre"),
        "h1" => Cow::Borrowed("h1"),
        "h2" => Cow::Borrowed("h2"),
        "h3" => Cow::Borrowed("h3"),
        "h4" => Cow::Borrowed("h4"),
        "h5" => Cow::Borrowed("h5"),
        "h6" => Cow::Borrowed("h6"),
        _ => Cow::Owned(tag.to_ascii_lowercase()),
    };
    ElementData {
        tag,
        attr: attr.clone(),
        index: 0,
        siblings: 0,
    }
}

fn apply_style_attr(rule: &mut BoxRule, attr: &Attr) {
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("style") {
            let decls = css::declarations(value);
            css::parse_box_declarations(&decls, rule);
        }
    }
}

impl<'d> Layout<'d, '_> {
    /// Resolves the stylesheet and inline `style` of an inline element. The
    /// chain is the target, the open inline ancestors and the current block.
    pub(super) fn resolve_inline_box_rule(&self, tag: &str, attr: &Attr) -> BoxRule {
        let target = inline_element(tag, attr);
        let chain = CssChain::new(
            target,
            &self.inline_ancestors,
            self.inline_block,
            &self.css_tree,
        );
        let mut rule = self.s.sheet.resolve_box_in(&chain, chain.target_cursor());
        apply_style_attr(&mut rule, attr);
        rule
    }

    /// Resolves a block element rule from its node in the element tree.
    pub(super) fn resolve_element_box_rule(&self, tag: &str, attr: &Attr) -> BoxRule {
        let mut rule = if let Some(node) = self.css_tree.node_for_attr(attr) {
            let element = self.css_tree.element(node);
            if element.tag.eq_ignore_ascii_case(tag) {
                self.s.sheet.resolve_box_in(&self.css_tree, node)
            } else {
                let target = inline_element(tag, attr);
                let chain = CssChain::new(target, &[], Some(node), &self.css_tree);
                self.s.sheet.resolve_box_in(&chain, chain.target_cursor())
            }
        } else {
            return self.resolve_inline_box_rule(tag, attr);
        };
        apply_style_attr(&mut rule, attr);
        rule
    }

    /// Resolves the rule of a paragraph block (including a paragraph that a
    /// wrapper `Div` carried into the native tree).
    pub(super) fn paragraph_box_rule(&self, block: &Block) -> BoxRule {
        let Some(node) = self.css_tree.node_for_block(block) else {
            return BoxRule::default();
        };
        let mut rule = self.s.sheet.resolve_box_in(&self.css_tree, node);
        let element = self.css_tree.element(node);
        apply_style_attr(&mut rule, &element.attr);
        rule
    }

    /// Applies the text properties of a rule, except `font-size`.
    pub(super) fn apply_box_text(&mut self, rule: &BoxRule, style: &mut RunStyle) {
        if let Some(color) = rule.color {
            style.color = color;
        }
        if let Some(bold) = rule.bold {
            style.bold = bold;
        }
        if let Some(italic) = rule.italic {
            style.italic = italic;
        }
        if let Some(family) = &rule.family {
            style.set_family(self.ts.fonts_mut(), family);
        }
        if let Some(fill) = rule.fill {
            style.bg = fill;
        }
        style.underline |= rule.underline;
        style.strike |= rule.strike;
    }

    /// Applies CSS text properties of a rule to an inline run style.
    pub(super) fn apply_inline_box_style(&mut self, rule: &BoxRule, style: &mut RunStyle) {
        self.apply_box_text(rule, style);
        if let Some(size) = rule.font_size {
            let parent = style.size * style.scale;
            let resolved = size.resolve(parent);
            if style.size > 0.0 {
                style.scale = (resolved / style.size).max(0.01);
            }
        }
    }

    /// Resolves the stylesheet rule of an element node in the tree.
    pub(super) fn resolve_node_rule(&self, node: u32) -> BoxRule {
        self.s.sheet.resolve_box_in(&self.css_tree, node)
    }
}
