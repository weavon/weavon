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

pub(super) fn heading_tag(level: i64) -> (usize, &'static str) {
    const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
    let index = usize::try_from(level.clamp(1, 6)).unwrap_or(1) - 1;
    (index, HTAGS[index])
}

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

fn sat_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[inline(never)]
fn lookup_node(map: &[(usize, u32)], key: usize) -> Option<u32> {
    map.binary_search_by_key(&key, |&(k, _)| k)
        .ok()
        .map(|idx| map[idx].1)
}

#[derive(Clone, Debug)]
struct CssNode<'d> {
    element: ElementData<&'d Attr>,
    parent: Option<u32>,
}

/// The counter values of one node before and after its descendants.
#[derive(Clone, Debug, Default)]
pub(super) struct CounterSnap {
    pub(super) before: Vec<(String, i64)>,
    pub(super) after: Vec<(String, i64)>,
}

#[derive(Default)]
pub(super) struct CssTree<'d> {
    nodes: Vec<CssNode<'d>>,
    children: Vec<Vec<u32>>,
    by_block: Vec<(usize, u32)>,
    by_attr: Vec<(usize, u32)>,
    by_item: Vec<(usize, u32)>,
    /// The resolved custom properties of each node.
    vars: Vec<VarMap>,
    /// The document tree counter values of each node, when the sheet uses
    /// counters.
    counters: Vec<CounterSnap>,
}

impl<'d> CssTree<'d> {
    pub(super) fn build(blocks: &'d [Block], html: &HtmlTables) -> Self {
        let mut tree = Self::default();
        let root = tree.push_plain("html", 1, 1, None, None);
        let body = tree.push_plain("body", 1, 1, Some(root), None);
        tree.add_blocks(blocks, Some(body), html, 0);
        for index in [&mut tree.by_block, &mut tree.by_attr, &mut tree.by_item] {
            index.sort_cold_by_key(|&(k, _)| k);
        }
        tree
    }

    pub(super) fn element(&self, node: u32) -> ElementData<&Attr> {
        self.nodes[node as usize].element
    }

    pub(super) fn parent(&self, node: u32) -> Option<u32> {
        self.nodes.get(node as usize).and_then(|node| node.parent)
    }

    pub(super) fn node_for_block(&self, block: &Block) -> Option<u32> {
        lookup_node(&self.by_block, std::ptr::from_ref(block).addr())
    }

    pub(super) fn node_for_attr(&self, attr: &Attr) -> Option<u32> {
        lookup_node(&self.by_attr, std::ptr::from_ref(attr).addr())
    }

    pub(super) fn node_for_item(&self, item: &[Block]) -> Option<u32> {
        lookup_node(&self.by_item, item.as_ptr() as usize)
    }

    /// Resolves the custom properties and counter values of every node.
    pub(super) fn prepare(&mut self, sheet: &Sheet) {
        let root = sheet.root_vars();
        self.vars.clear();
        self.vars.reserve(self.nodes.len());
        for id in 0..self.nodes.len() {
            let parent = self.nodes[id].parent;
            let env = {
                let parent_env: &[(String, Option<String>)] = match parent {
                    Some(parent) => self
                        .vars
                        .get(parent as usize)
                        .map(Vec::as_slice)
                        .unwrap_or(&root),
                    None => &root,
                };
                let mut env = sheet.resolve_custom_in(self, id, parent_env);
                apply_attr_custom_props(&mut env, self.nodes[id].element.attr);
                env
            };
            self.vars.push(env);
        }
        self.prepare_counters(sheet);
    }

    fn prepare_counters(&mut self, sheet: &Sheet) {
        self.counters.clear();
        if !sheet.has_counters() || self.nodes.is_empty() {
            return;
        }
        let mut snapshots = vec![CounterSnap::default(); self.nodes.len()];
        let mut stack: Vec<(String, i64)> = Vec::new();
        if let Some(resets) = &sheet.body.counter_reset {
            for (name, value) in resets {
                stack.push((name.clone(), *value));
            }
        }
        if let Some(increments) = &sheet.body.counter_increment {
            for (name, amount) in increments {
                if let Some(entry) = stack.iter_mut().rev().find(|(key, _)| key == name) {
                    entry.1 = entry.1.saturating_add(*amount);
                } else {
                    stack.push((name.clone(), *amount));
                }
            }
        }
        let roots: Vec<u32> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(id, node)| node.parent.is_none().then_some(id as u32))
            .collect();
        walk_counter_siblings(self, sheet, &roots, &mut stack, &mut snapshots);
        self.counters = snapshots;
    }

    pub(super) fn node_vars(&self, node: u32) -> &[(String, Option<String>)] {
        self.vars
            .get(node as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(super) fn counters(&self, node: u32, pos: LinkPseudoPos) -> &[(String, i64)] {
        let Some(snap) = self.counters.get(node as usize) else {
            return &[];
        };
        match pos {
            LinkPseudoPos::Before => &snap.before,
            LinkPseudoPos::After => &snap.after,
        }
    }

    pub(super) fn element_attr(&self, node: u32) -> &Attr {
        self.nodes[node as usize].element.attr
    }

    #[inline(never)]
    fn push(
        &mut self,
        element: ElementData<&'d Attr>,
        parent: Option<u32>,
        block: Option<&Block>,
        attr: Option<&Attr>,
    ) -> u32 {
        let id = sat_u32(self.nodes.len());
        self.nodes.push(CssNode { element, parent });
        self.children.push(Vec::new());
        if let Some(parent) = parent
            && let Some(list) = self.children.get_mut(parent as usize)
        {
            list.push(id);
        }
        if let Some(block) = block {
            self.by_block.push((std::ptr::from_ref(block).addr(), id));
        }
        if let Some(attr) = attr {
            self.by_attr.push((std::ptr::from_ref(attr).addr(), id));
        }
        id
    }

    #[inline(never)]
    fn push_attr(
        &mut self,
        tag: &'static str,
        attr: &'d Attr,
        index: u32,
        siblings: u32,
        parent: Option<u32>,
        block: Option<&Block>,
    ) -> u32 {
        self.push(
            ElementData::new(tag, attr, index, siblings),
            parent,
            block,
            Some(attr),
        )
    }

    #[inline(never)]
    fn push_plain(
        &mut self,
        tag: &'static str,
        index: u32,
        siblings: u32,
        parent: Option<u32>,
        block: Option<&Block>,
    ) -> u32 {
        self.push(
            ElementData::new(tag, &*EMPTY_ATTR, index, siblings),
            parent,
            block,
            None,
        )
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
                self.push_attr("p", attr, index, siblings, parent, Some(inner));
                continue;
            }
            match block {
                Block::Para(_) | Block::Plain(_) => {
                    // Tight list item text is not a paragraph element in HTML,
                    // so a `p` rule does not match it.
                    if matches!(block, Block::Plain(_))
                        && parent.is_some_and(|parent| {
                            self.nodes
                                .get(parent as usize)
                                .is_some_and(|node| node.element.tag == "li")
                        })
                    {
                        continue;
                    }
                    self.push_plain("p", index, siblings, parent, Some(block));
                }
                Block::Header(b) => {
                    let (level, attr, _) = &**b;
                    let (_, tag) = heading_tag(*level);
                    self.push_attr(tag, attr, index, siblings, parent, Some(block));
                }
                Block::Div(b) => {
                    let node = self.push_attr("div", &b.0, index, siblings, parent, Some(block));
                    self.add_blocks(&b.1, Some(node), html, depth + 1);
                }
                Block::BlockQuote(children) => {
                    let node = self.push_plain("blockquote", index, siblings, parent, Some(block));
                    self.add_blocks(children, Some(node), html, depth + 1);
                }
                Block::BulletList(items) => {
                    let node = self.push_plain("ul", index, siblings, parent, Some(block));
                    self.add_items(items, node, html, depth + 1);
                }
                Block::OrderedList(b) => {
                    let node = self.push_plain("ol", index, siblings, parent, Some(block));
                    self.add_items(&b.1, node, html, depth + 1);
                }
                Block::DefinitionList(items) => {
                    let node = self.push_plain("dl", index, siblings, parent, Some(block));
                    let total = sat_u32(items.len());
                    for (i, (_, definitions)) in items.iter().enumerate() {
                        let dd = self.push_plain("dd", sat_u32(i + 1), total, Some(node), None);
                        for definition in definitions {
                            self.add_blocks(definition, Some(dd), html, depth + 1);
                        }
                    }
                }
                Block::CodeBlock(b) => {
                    self.push_attr("pre", &b.0, index, siblings, parent, Some(block));
                }
                Block::Table(table) => {
                    self.add_table(table, index, siblings, parent, block, html, depth);
                }
                Block::Figure(b) => {
                    let (attr, caption, children) = &**b;
                    let node = self.push_attr("figure", attr, index, siblings, parent, Some(block));
                    if !caption.long.is_empty() {
                        let caption_node = self.push_plain("figcaption", 1, 1, Some(node), None);
                        self.add_blocks(&caption.long, Some(caption_node), html, depth + 1);
                    }
                    self.add_blocks(children, Some(node), html, depth + 1);
                }
                Block::HorizontalRule => {
                    self.push_plain("hr", index, siblings, parent, Some(block));
                }
                _ => {}
            }
        }
    }

    fn add_items(&mut self, items: &'d [Vec<Block>], list: u32, html: &HtmlTables, depth: usize) {
        let siblings = sat_u32(items.len());
        for (offset, item) in items.iter().enumerate() {
            let node = self.push_plain("li", sat_u32(offset + 1), siblings, Some(list), None);
            self.by_item.push((item.as_ptr() as usize, node));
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
        let node = self.push_attr("table", &table.attr, index, siblings, parent, Some(block));
        if !table.caption.long.is_empty() {
            let caption = self.push_plain("caption", 1, 1, Some(node), None);
            self.add_blocks(&table.caption.long, Some(caption), html, depth + 1);
        }
        if !table.head.rows.is_empty() {
            let group = self.push_attr("thead", &table.head.attr, 1, 1, Some(node), None);
            self.add_section_rows(&table.head.rows, &[], RowHeads::All, group, html, depth);
        }
        for body in &table.bodies {
            let group = self.push_attr("tbody", &body.attr, 1, 1, Some(node), None);
            let body_heads = RowHeads::Leading(usize::try_from(body.row_head_columns).unwrap_or(0));
            self.add_section_rows(&body.head, &body.body, body_heads, group, html, depth);
        }
        if !table.foot.rows.is_empty() {
            let group = self.push_attr("tfoot", &table.foot.attr, 1, 1, Some(node), None);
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
        let siblings = sat_u32(total);
        let mut occupied: Vec<usize> = Vec::new();
        for (row_idx, row) in head_rows.iter().chain(body_rows.iter()).enumerate() {
            let heads = if row_idx < head_rows.len() {
                RowHeads::All
            } else {
                body_heads
            };
            let remaining = total - row_idx;
            let node = self.push_attr(
                "tr",
                &row.attr,
                sat_u32(row_idx + 1),
                siblings,
                Some(group),
                None,
            );
            let cell_siblings = sat_u32(row.cells.len());
            let mut col = 0usize;
            for (i, cell) in row.cells.iter().enumerate() {
                while occupied.get(col).copied().unwrap_or(0) > 0 {
                    col += 1;
                }
                let tag = match html.cell_role(cell) {
                    Some(CellRole::ColumnHeader | CellRole::RowHeader) => "th",
                    Some(CellRole::Data) => "td",
                    None if heads.scope(col).is_some() => "th",
                    None => "td",
                };
                let cell_node = self.push_attr(
                    tag,
                    &cell.attr,
                    sat_u32(i + 1),
                    cell_siblings,
                    Some(node),
                    None,
                );
                self.add_blocks(&cell.content, Some(cell_node), html, depth + 1);
                if col < MAX_TABLE_COLUMNS {
                    let requested = usize::try_from(cell.col_span.max(1)).unwrap_or(1);
                    let mut col_span = requested.min(MAX_TABLE_COLUMNS - col);
                    for offset in 1..col_span {
                        if occupied.get(col + offset).copied().unwrap_or(0) > 0 {
                            col_span = offset;
                            break;
                        }
                    }
                    let row_span = usize::try_from(cell.row_span.max(1))
                        .unwrap_or(1)
                        .min(remaining);
                    if row_span > 1 {
                        let end = col + col_span;
                        if occupied.len() < end {
                            occupied.resize(end, 0);
                        }
                        occupied[col..end].fill(row_span);
                    }
                    col += col_span;
                }
            }
            for left in &mut occupied {
                *left = left.saturating_sub(1);
            }
        }
    }
}

impl ElementChain for CssTree<'_> {
    fn element(&self, node: usize) -> ElementData<&Attr> {
        CssTree::element(self, node as u32)
    }

    fn parent(&self, node: usize) -> Option<usize> {
        CssTree::parent(self, node as u32).map(|p| p as usize)
    }
}

fn walk_counter_siblings(
    tree: &CssTree,
    sheet: &Sheet,
    nodes: &[u32],
    stack: &mut Vec<(String, i64)>,
    snapshots: &mut [CounterSnap],
) {
    let mark = stack.len();
    for &node in nodes {
        walk_counter_node(tree, sheet, node, stack, snapshots);
    }
    stack.truncate(mark);
}

fn walk_counter_node(
    tree: &CssTree,
    sheet: &Sheet,
    node: u32,
    stack: &mut Vec<(String, i64)>,
    snapshots: &mut [CounterSnap],
) {
    let rule = match tree.vars.get(node as usize) {
        Some(env) => sheet.resolve_box_in_env(tree, node as usize, env),
        None => sheet.resolve_box_in(tree, node as usize),
    };
    if let Some(resets) = &rule.counter_reset {
        for (name, value) in resets {
            stack.push((name.clone(), *value));
        }
    }
    if let Some(increments) = &rule.counter_increment {
        for (name, amount) in increments {
            if let Some(entry) = stack.iter_mut().rev().find(|(key, _)| key == name) {
                entry.1 = entry.1.saturating_add(*amount);
            } else {
                stack.push((name.clone(), *amount));
            }
        }
    }
    if let Some(snap) = snapshots.get_mut(node as usize) {
        snap.before = stack.clone();
    }
    if let Some(children) = tree.children.get(node as usize) {
        walk_counter_siblings(tree, sheet, children, stack, snapshots);
    }
    if let Some(snap) = snapshots.get_mut(node as usize) {
        snap.after = stack.clone();
    }
}

/// Applies the custom properties of an inline `style` attribute to `env`.
fn apply_attr_custom_props(env: &mut VarMap, attr: &Attr) {
    let mut own: Vec<(String, String)> = Vec::new();
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("style") {
            for (name, value) in css::declarations(value) {
                if name.starts_with("--") && name.len() > 2 {
                    css::set_custom_prop(&mut own, &name, &value);
                }
            }
        }
    }
    if !own.is_empty() {
        *env = css::resolve_custom_props(env, &own);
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

    pub(super) fn target_cursor(&self) -> usize {
        self.inline.len()
    }

    fn block_cursor(&self, node: u32) -> usize {
        self.inline.len() + 1 + node as usize
    }
}

impl ElementChain for CssChain<'_> {
    fn element(&self, node: usize) -> ElementData<&Attr> {
        let len = self.inline.len();
        if node < len {
            self.inline[node].borrowed()
        } else if node == len {
            self.target
        } else {
            self.tree.element((node - len - 1) as u32)
        }
    }

    fn parent(&self, node: usize) -> Option<usize> {
        let len = self.inline.len();
        if node == 0 {
            self.block.map(|b| self.block_cursor(b))
        } else if node <= len {
            Some(node - 1)
        } else {
            self.tree
                .parent((node - len - 1) as u32)
                .map(|b| self.block_cursor(b))
        }
    }
}

/// Makes the element data of an inline element or a synthetic tag.
pub(super) fn inline_element<'a>(tag: &'static str, attr: &'a Attr) -> ElementData<&'a Attr> {
    ElementData::new(tag, attr, 0, 0)
}

#[inline(never)]
fn apply_style_attr(rule: &mut BoxRule, attr: &Attr, env: &[(String, Option<String>)]) {
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("style") {
            let decls = css::declarations(value);
            let mut overlay = BoxRule::default();
            css::parse_box_declarations(&decls, &mut overlay);
            let local_env = if overlay.custom_props.is_empty() {
                env.to_vec()
            } else {
                css::resolve_custom_props(env, &overlay.custom_props)
            };
            overlay.resolve_deferred(&local_env);
            rule.merge(&overlay);
        }
    }
}

impl<'d> Layout<'d, '_> {
    /// Resolves the custom properties that apply to an inline element chain.
    pub(super) fn inline_vars(&self, chain: &CssChain) -> VarMap {
        let mut env: VarMap = match chain.block {
            Some(block) => self.css_tree.node_vars(block).to_vec(),
            None => self.s.sheet.root_vars(),
        };
        for index in 0..chain.inline.len() {
            let mut next = self.s.sheet.resolve_custom_in(chain, index, &env);
            apply_attr_custom_props(&mut next, &chain.inline[index].attr);
            env = next;
        }
        let mut next = self
            .s
            .sheet
            .resolve_custom_in(chain, chain.target_cursor(), &env);
        apply_attr_custom_props(&mut next, chain.target.attr);
        next
    }

    /// Resolves the stylesheet and inline `style` of an inline element. The
    /// chain is the target, the open inline ancestors and the current block.
    #[inline(never)]
    pub(super) fn resolve_inline_box_rule(&self, tag: &'static str, attr: &Attr) -> BoxRule {
        let target = inline_element(tag, attr);
        let chain = CssChain::new(
            target,
            &self.inline_ancestors,
            self.inline_block,
            &self.css_tree,
        );
        let env = self.inline_vars(&chain);
        let mut rule = self
            .s
            .sheet
            .resolve_box_in_env(&chain, chain.target_cursor(), &env);
        apply_style_attr(&mut rule, attr, &env);
        rule
    }

    /// Resolves a block element rule from its node in the element tree.
    #[inline(never)]
    pub(super) fn resolve_element_box_rule(&self, tag: &'static str, attr: &Attr) -> BoxRule {
        let Some(node) = self.css_tree.node_for_attr(attr) else {
            return self.resolve_inline_box_rule(tag, attr);
        };
        let env = self.css_tree.node_vars(node).to_vec();
        let element = self.css_tree.element(node);
        let mut rule = if element.tag.eq_ignore_ascii_case(tag) {
            self.s
                .sheet
                .resolve_box_in_env(&self.css_tree, node as usize, &env)
        } else {
            let target = inline_element(tag, attr);
            let chain = CssChain::new(target, &[], Some(node), &self.css_tree);
            self.s
                .sheet
                .resolve_box_in_env(&chain, chain.target_cursor(), &env)
        };
        apply_style_attr(&mut rule, attr, &env);
        rule
    }

    /// Resolves the rule of a paragraph block (including a paragraph that a
    /// wrapper `Div` carried into the native tree).
    pub(super) fn paragraph_box_rule(&self, block: &Block) -> BoxRule {
        self.paragraph_box_rule_for(block, None)
    }

    #[inline(never)]
    pub(super) fn paragraph_box_rule_for(&self, block: &Block, attr: Option<&Attr>) -> BoxRule {
        if let Some(node) = self.css_tree.node_for_block(block) {
            let env = self.css_tree.node_vars(node).to_vec();
            let mut rule = self
                .s
                .sheet
                .resolve_box_in_env(&self.css_tree, node as usize, &env);
            let attr = self.css_tree.element(node).attr;
            apply_style_attr(&mut rule, attr, &env);
            rule
        } else if let Some(attr) = attr {
            self.resolve_inline_box_rule("p", attr)
        } else {
            BoxRule::default()
        }
    }

    /// Resolves the `::before` or `::after` style and content of a node.
    pub(super) fn resolve_node_pseudo(
        &self,
        node: u32,
        pos: LinkPseudoPos,
    ) -> Option<ResolvedPseudo> {
        let env = self.css_tree.node_vars(node);
        self.s
            .sheet
            .resolve_pseudo_in(&self.css_tree, node as usize, pos, false, env)
    }

    /// Resolves the `::before` or `::after` style and content of an inline element.
    pub(super) fn resolve_inline_pseudo(
        &self,
        tag: &'static str,
        attr: &Attr,
        pos: LinkPseudoPos,
    ) -> Option<ResolvedPseudo> {
        let target = inline_element(tag, attr);
        let chain = CssChain::new(
            target,
            &self.inline_ancestors,
            self.inline_block,
            &self.css_tree,
        );
        let env = self.inline_vars(&chain);
        self.s
            .sheet
            .resolve_pseudo_in(&chain, chain.target_cursor(), pos, false, &env)
    }

    /// Applies the text properties of a rule, except `font-size`.
    #[inline(never)]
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
    #[inline(never)]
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
        let env = self.css_tree.node_vars(node);
        self.s
            .sheet
            .resolve_box_in_env(&self.css_tree, node as usize, env)
    }
}
