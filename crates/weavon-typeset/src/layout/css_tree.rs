//! The element tree of a document for CSS selector matching.
//!
//! Every block that has a CSS element counterpart gets a node with its tag,
//! attributes, its 1-based position among its siblings, and its parent. Rows,
//! cells and table row groups are nodes too, so table selectors like
//! `tbody tr:nth-child(even) td` match. Inline elements use the current block
//! node and a stack of open inline ancestors.

static EMPTY_ATTR: std::sync::LazyLock<Attr> = std::sync::LazyLock::new(Attr::default);

use super::*;
use crate::html::HtmlTables;

/// Unwraps a reader-synthesized single-paragraph wrapper `Div` (`wrapper="1"`).
pub(super) fn unwrap_wrapper_para(block: &Block) -> Option<(&Attr, &Block, &[Inline])> {
    if let Block::Div(b) = block
        && b.0.get("wrapper") == Some("1")
        && let [inner @ Block::Para(inlines)] = b.1.as_slice()
    {
        return Some((&b.0, inner, inlines.as_slice()));
    }
    None
}

#[derive(Clone, Debug)]
struct CssNode<'d> {
    element: ElementData<&'d Attr>,
    parent: Option<u32>,
}

#[derive(Default)]
pub(super) struct CssTree<'d> {
    nodes: Vec<CssNode<'d>>,
    by_block: HashMap<usize, u32>,
    by_attr: HashMap<usize, u32>,
    by_item: HashMap<usize, u32>,
}

impl<'d> CssTree<'d> {
    pub(super) fn build(blocks: &'d [Block], html: &HtmlTables) -> Self {
        let mut tree = Self::default();
        let root = tree.push(
            ElementData::new("html", &*EMPTY_ATTR, 1, 1),
            None,
            None,
            None,
        );
        let body = tree.push(
            ElementData::new("body", &*EMPTY_ATTR, 1, 1),
            Some(root),
            None,
            None,
        );
        tree.add_blocks(blocks, Some(body), html, 0);
        tree
    }

    pub(super) fn element(&self, node: u32) -> ElementData<&Attr> {
        self.nodes[node as usize].element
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
        element: ElementData<&'d Attr>,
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
        blocks: &'d [Block],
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
            if let Some((attr, inner, _)) = unwrap_wrapper_para(block) {
                self.push(
                    ElementData::new("p", attr, index, siblings),
                    parent,
                    Some(inner),
                    None,
                );
                continue;
            }
            match block {
                Block::Para(_) | Block::Plain(_) => {
                    self.push(
                        ElementData::new("p", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                }
                Block::Header(b) => {
                    const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
                    let (level, attr, _) = &**b;
                    let heading_index = usize::try_from((*level).clamp(1, 6)).unwrap_or(1) - 1;
                    let tag = HTAGS.get(heading_index).copied().unwrap_or("h1");
                    self.push(
                        ElementData::new(tag, attr, index, siblings),
                        parent,
                        Some(block),
                        Some(attr),
                    );
                }
                Block::Div(b) => {
                    let node = self.push(
                        ElementData::new("div", &b.0, index, siblings),
                        parent,
                        Some(block),
                        Some(&b.0),
                    );
                    self.add_blocks(&b.1, Some(node), html, depth + 1);
                }
                Block::BlockQuote(children) => {
                    let node = self.push(
                        ElementData::new("blockquote", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_blocks(children, Some(node), html, depth + 1);
                }
                Block::BulletList(items) => {
                    let node = self.push(
                        ElementData::new("ul", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_items(items, node, html, depth + 1);
                }
                Block::OrderedList(b) => {
                    let node = self.push(
                        ElementData::new("ol", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    self.add_items(&b.1, node, html, depth + 1);
                }
                Block::DefinitionList(items) => {
                    let node = self.push(
                        ElementData::new("dl", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
                    for (i, (_, definitions)) in items.iter().enumerate() {
                        let item_idx = u32::try_from(i + 1).unwrap_or(u32::MAX);
                        let dd = self.push(
                            ElementData::new("dd", &*EMPTY_ATTR, item_idx, total),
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
                        ElementData::new("pre", attr, index, siblings),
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
                        ElementData::new("figure", attr, index, siblings),
                        parent,
                        Some(block),
                        Some(attr),
                    );
                    if !caption.long.is_empty() {
                        let caption_node = self.push(
                            ElementData::new("figcaption", &*EMPTY_ATTR, 1, 1),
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
                        ElementData::new("hr", &*EMPTY_ATTR, index, siblings),
                        parent,
                        Some(block),
                        None,
                    );
                }
                _ => {}
            }
        }
    }

    fn add_items(&mut self, items: &'d [Vec<Block>], list: u32, html: &HtmlTables, depth: usize) {
        let siblings = u32::try_from(items.len()).unwrap_or(u32::MAX);
        for (offset, item) in items.iter().enumerate() {
            let index = u32::try_from(offset + 1).unwrap_or(u32::MAX);
            let node = self.push(
                ElementData::new("li", &*EMPTY_ATTR, index, siblings),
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
        table: &'d Table,
        index: u32,
        siblings: u32,
        parent: Option<u32>,
        block: &Block,
        html: &HtmlTables,
        depth: usize,
    ) {
        let node = self.push(
            ElementData::new("table", &table.attr, index, siblings),
            parent,
            Some(block),
            Some(&table.attr),
        );
        if !table.caption.long.is_empty() {
            let caption = self.push(
                ElementData::new("caption", &*EMPTY_ATTR, 1, 1),
                Some(node),
                None,
                None,
            );
            self.add_blocks(&table.caption.long, Some(caption), html, depth + 1);
        }
        if !table.head.rows.is_empty() {
            let group = self.push(
                ElementData::new("thead", &table.head.attr, 1, 1),
                Some(node),
                None,
                Some(&table.head.attr),
            );
            self.add_section_rows(&table.head.rows, &[], RowHeads::All, group, html, depth);
        }
        for body in &table.bodies {
            let group = self.push(
                ElementData::new("tbody", &body.attr, 1, 1),
                Some(node),
                None,
                Some(&body.attr),
            );
            let body_heads = RowHeads::Leading(usize::try_from(body.row_head_columns).unwrap_or(0));
            self.add_section_rows(&body.head, &body.body, body_heads, group, html, depth);
        }
        if !table.foot.rows.is_empty() {
            let group = self.push(
                ElementData::new("tfoot", &table.foot.attr, 1, 1),
                Some(node),
                None,
                Some(&table.foot.attr),
            );
            self.add_section_rows(
                &[],
                &table.foot.rows,
                RowHeads::Leading(0),
                group,
                html,
                depth,
            );
        }
    }

    fn add_section_rows(
        &mut self,
        head_rows: &'d [Row],
        body_rows: &'d [Row],
        body_heads: RowHeads,
        group: u32,
        html: &HtmlTables,
        depth: usize,
    ) {
        let total = head_rows.len().saturating_add(body_rows.len());
        let siblings = u32::try_from(total).unwrap_or(u32::MAX);
        let mut active_spans: Vec<(usize, usize, usize)> = Vec::new();
        for (row_idx, row) in head_rows.iter().chain(body_rows.iter()).enumerate() {
            let heads = if row_idx < head_rows.len() {
                RowHeads::All
            } else {
                body_heads
            };
            let index = u32::try_from(row_idx + 1).unwrap_or(u32::MAX);
            let remaining = total - row_idx;
            let max_occ = active_spans
                .iter()
                .map(|&(col, span, _)| col + span)
                .max()
                .unwrap_or(0);
            let mut occupied_col = vec![false; max_occ];
            for &(col, span, _) in &active_spans {
                if let Some(slots) = occupied_col.get_mut(col..col + span) {
                    slots.fill(true);
                }
            }
            let node = self.push(
                ElementData::new("tr", &row.attr, index, siblings),
                Some(group),
                None,
                Some(&row.attr),
            );
            let cell_siblings = u32::try_from(row.cells.len()).unwrap_or(u32::MAX);
            let mut col = 0usize;
            let mut new_spans: Vec<(usize, usize, usize)> = Vec::new();
            for (i, cell) in row.cells.iter().enumerate() {
                while occupied_col.get(col).copied().unwrap_or(false) {
                    col += 1;
                }
                let cell_index = u32::try_from(i + 1).unwrap_or(u32::MAX);
                let tag = match html.cell_role(cell) {
                    Some(CellRole::ColumnHeader | CellRole::RowHeader) => "th",
                    Some(CellRole::Data) => "td",
                    None if heads.scope(col).is_some() => "th",
                    None => "td",
                };
                let cell_node = self.push(
                    ElementData::new(tag, &cell.attr, cell_index, cell_siblings),
                    Some(node),
                    None,
                    Some(&cell.attr),
                );
                self.add_blocks(&cell.content, Some(cell_node), html, depth + 1);
                if col < MAX_TABLE_COLUMNS {
                    let requested_span = usize::try_from(cell.col_span.max(1)).unwrap_or(1);
                    let mut col_span = requested_span.min(MAX_TABLE_COLUMNS - col);
                    for offset in 1..col_span {
                        if occupied_col.get(col + offset).copied().unwrap_or(false) {
                            col_span = offset;
                            break;
                        }
                    }
                    let row_span = usize::try_from(cell.row_span.max(1))
                        .unwrap_or(1)
                        .min(remaining);
                    if row_span > 1 {
                        new_spans.push((col, col_span, row_span - 1));
                    }
                    col += col_span;
                }
            }
            active_spans.retain_mut(|(_, _, rows_left)| {
                *rows_left = rows_left.saturating_sub(1);
                *rows_left > 0
            });
            active_spans.extend(new_spans);
        }
    }
}

impl ElementChain for CssTree<'_> {
    type Node = u32;

    fn element(&self, node: u32) -> ElementData<&Attr> {
        CssTree::element(self, node)
    }

    fn parent(&self, node: u32) -> Option<u32> {
        CssTree::parent(self, node)
    }
}

/// The chain of an inline element: the target, enclosing inline elements from
/// outer to inner, and the block that holds them.
pub(super) struct CssChain<'a> {
    target: ElementData<&'a Attr>,
    inline: &'a [ElementData],
    block: Option<u32>,
    tree: &'a CssTree<'a>,
}

#[derive(Clone, Copy)]
pub(super) enum CssCursor {
    Inline(usize),
    Block(u32),
}

impl<'a> CssChain<'a> {
    pub(super) fn new(
        target: ElementData<&'a Attr>,
        inline: &'a [ElementData],
        block: Option<u32>,
        tree: &'a CssTree<'a>,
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

    fn element(&self, node: CssCursor) -> ElementData<&Attr> {
        match node {
            CssCursor::Inline(index) => {
                if index < self.inline.len() {
                    self.inline[index].borrowed()
                } else {
                    self.target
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
pub(super) fn inline_element<'a>(tag: &'static str, attr: &'a Attr) -> ElementData<&'a Attr> {
    ElementData::new(tag, attr, 0, 0)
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
    pub(super) fn resolve_inline_box_rule(&self, tag: &'static str, attr: &Attr) -> BoxRule {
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
    pub(super) fn resolve_element_box_rule(&self, tag: &'static str, attr: &Attr) -> BoxRule {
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
        self.paragraph_box_rule_for(block, None)
    }

    pub(super) fn paragraph_box_rule_for(&self, block: &Block, attr: Option<&Attr>) -> BoxRule {
        if let Some(node) = self.css_tree.node_for_block(block) {
            let mut rule = self.s.sheet.resolve_box_in(&self.css_tree, node);
            let element = self.css_tree.element(node);
            apply_style_attr(&mut rule, element.attr);
            rule
        } else {
            let mut rule = BoxRule::default();
            if let Some(attr) = attr {
                apply_style_attr(&mut rule, attr);
            }
            rule
        }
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
