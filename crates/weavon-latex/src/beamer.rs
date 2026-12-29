//! Beamer slides: frames, blocks, columns and notes.

use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::{Attr, Block, Inline};
use weavon_core::shared::sections::slide_level;

use crate::shared::{Dimension, blocks_any, inlines_any, parse_dimension};
use crate::{LatexWriter, Result};

/// The frame options that a class or an attribute of a slide heading can set.
const FRAME_OPTIONS: &str = "allowdisplaybreaks allowframebreaks b c t environment label plain \
    shrink standout noframenumbering squeeze";

/// A part of the document: a block, a section that a heading starts, or a
/// div that holds headings but is not a section.
enum Node<'b> {
    Block(&'b Block),
    /// A horizontal rule of the document level, which starts a new slide.
    Rule,
    Section {
        level: i64,
        /// The attributes of the heading and of its section div.
        attr: Cow<'b, Attr>,
        /// The attributes of the heading.
        heading: &'b Attr,
        /// A rule before a section div opens an empty frame also at the slide level.
        from_div: bool,
        title: &'b [Inline],
        children: Vec<Node<'b>>,
    },
    /// A div that holds headings. The children are in sections of their
    /// own. When the first blocks of the div start with a heading,
    /// `heading_level` is its level, and the div closes the open sections of
    /// that level or deeper, as a heading does.
    Div {
        attr: &'b Attr,
        heading_level: Option<i64>,
        children: Vec<Node<'b>>,
    },
}

/// An open section: its level, its heading and its children so far.
type Frame<'b> = (i64, Option<(&'b Attr, &'b [Inline])>, Vec<Node<'b>>);

/// Groups the blocks into sections by heading level.
///
/// A div whose first block is a heading, with only deeper headings after it,
/// is the section of that heading: the heading takes the identifier, the
/// classes and the attributes of the div. Each other div that holds a heading
/// at some level of divs is a [`Node::Div`].
///
/// Fails when the sections or the divs are nested deeper than `max_depth`.
#[inline(never)]
fn sections<'b>(
    blocks: crate::BlockSlice<'b>,
    slide_level: i64,
    max_depth: usize,
    split_rules: bool,
) -> Result<Vec<Node<'b>>> {
    let mut stack: Vec<Frame<'b>> = vec![(i64::MIN, None, Vec::new())];
    let mut i = 0;
    while let Some(block) = blocks.get(i) {
        i += 1;
        let node = match block {
            Block::Header(b) => {
                let (level, attr, title) = &**b;
                close_sections(&mut stack, *level);
                if stack.len() > max_depth {
                    return Err(crate::too_deep());
                }
                stack.push((*level, Some((attr, title)), Vec::new()));
                continue;
            }
            Block::Div(b) => {
                let (attr, inner) = &**b;
                let depth = max_depth
                    .checked_sub(stack.len())
                    .ok_or_else(crate::too_deep)?;
                // A rule in a div is a block.
                let mut children =
                    sections(crate::BlockSlice::Direct(inner), slide_level, depth, false)?;
                let holds_heading = children
                    .iter()
                    .any(|child| matches!(child, Node::Section { .. } | Node::Div { .. }));
                if !holds_heading {
                    Node::Block(block)
                } else if let Some(Block::Header(b)) = inner.first()
                    && is_section_div(attr, b.0, inner.at(1..), max_depth)
                    && let [
                        Node::Section {
                            attr: section,
                            from_div,
                            ..
                        },
                    ] = children.as_mut_slice()
                {
                    *from_div = true;
                    let (level, heading, _) = &**b;
                    *section = Cow::Owned(combine(heading, attr));
                    close_sections(&mut stack, *level);
                    if let (Some(top), Some(node)) = (stack.last_mut(), children.pop()) {
                        top.2.push(node);
                    }
                    continue;
                } else {
                    // The div ends the open sections as the heading at the
                    // start of its first blocks does.
                    let heading_level = match children.first() {
                        Some(Node::Section { level, .. }) => Some(*level),
                        Some(Node::Div { heading_level, .. }) => *heading_level,
                        _ => None,
                    };
                    if let Some(level) = heading_level {
                        close_sections(&mut stack, level);
                    }
                    Node::Div {
                        attr,
                        heading_level,
                        children,
                    }
                }
            }
            Block::HorizontalRule if split_rules => {
                // A rule ends the blocks of a slide and starts a new slide.
                close_sections(&mut stack, slide_level.saturating_add(1));
                Node::Rule
            }
            other => Node::Block(other),
        };
        if let Some(top) = stack.last_mut() {
            top.2.push(node);
        }
    }
    close_sections(&mut stack, i64::MIN);
    Ok(stack.pop().map(|entry| entry.2).unwrap_or_default())
}

fn close_sections(stack: &mut Vec<Frame<'_>>, level: i64) {
    while stack.len() > 1 && stack.last().is_some_and(|top| top.0 >= level) {
        let Some((level, heading, children)) = stack.pop() else {
            break;
        };
        let Some((attr, title)) = heading else {
            continue;
        };
        if let Some(parent) = stack.last_mut() {
            parent.2.push(Node::Section {
                level,
                attr: Cow::Borrowed(attr),
                heading: attr,
                from_div: false,
                title,
                children,
            });
        }
    }
}

/// The level of the heading that starts a block, also in divs.
pub(crate) fn leading_heading(block: &Block, depth: usize) -> Option<i64> {
    match block {
        Block::Header(b) => Some(b.0),
        Block::Div(b) => leading_heading(b.1.first()?, depth.checked_sub(1)?),
        _ => None,
    }
}

/// `true` for a div that is the section of its first heading. No later block
/// starts with a heading of the same level or above, and the div is not a
/// `columns` or `column` div.
pub(crate) fn is_section_div(attr: &Attr, level: i64, rest: &[Block], depth: usize) -> bool {
    !attr.has_class("column")
        && !attr.has_class("columns")
        && rest
            .iter()
            .all(|block| leading_heading(block, depth).is_none_or(|next| next > level))
}

/// The attributes of a heading with those of its section div: the identifier
/// of the div, if it has one, and the classes and keys that the heading lacks.
fn combine(heading: &Attr, div: &Attr) -> Attr {
    let mut attr = heading.clone();
    if !div.id.is_empty() {
        attr.id = div.id.clone();
    }
    for class in &div.classes {
        if !attr.has_class(class) {
            attr.classes.push(class.clone());
        }
    }
    for (key, value) in &div.attributes {
        if attr.get(key).is_none() {
            attr.attributes.push((key.clone(), value.clone()));
        }
    }
    attr
}

impl LatexWriter<'_> {
    /// Renders the blocks of a Beamer document into `self.out`, separated by
    /// blank lines.
    pub(crate) fn write_slides(&mut self, blocks: &[&Block]) -> Result<()> {
        let level = match self.options.slide_level {
            Some(level) => level,
            None => slide_level(blocks.iter().copied()),
        };
        if blocks.is_empty() {
            return self.write_untitled_frame(&[]);
        }
        let tree = sections(crate::BlockSlice::Refs(blocks), level, self.max_depth, true)?;
        self.slide_level = level;
        let mut wrote = false;
        // A document that does not start with a slide or a section starts
        // with a frame, also when a div ends that frame at once.
        let starts_with_heading = match blocks.first() {
            Some(Block::Header(b)) => {
                let (n, _, _) = &**b;
                *n <= level
            }
            Some(Block::Div(b)) => {
                let (_, inner) = &**b;
                matches!(inner.first(), Some(Block::Header(b)) if b.0 <= level)
            }
            _ => false,
        };
        if !starts_with_heading
            && matches!(tree.first(), Some(Node::Div { heading_level: Some(n), .. }) if *n <= level)
        {
            self.write_untitled_frame(&[])?;
            wrote = true;
        }
        self.write_top_level(&tree, level, None, false, false, &mut wrote)
    }

    fn write_top_level(
        &mut self,
        nodes: &[Node<'_>],
        level: i64,
        outer_title: Option<(&Attr, &[Inline])>,
        then_slide: bool,
        mut bare: bool,
        wrote: &mut bool,
    ) -> Result<()> {
        let mut run: Vec<&Node<'_>> = Vec::new();
        // A rule opens a frame with no title. The frame exists even when it
        // is empty, but not when a slide follows it.
        let mut opened_by_rule = false;
        for (index, node) in nodes.iter().enumerate() {
            let next_is_slide = match nodes.get(index + 1) {
                Some(Node::Section {
                    level: next,
                    from_div,
                    ..
                }) => *next == level && !from_div,
                Some(Node::Block(_) | Node::Rule | Node::Div { .. }) => false,
                None => then_slide,
            };
            match node {
                Node::Rule => {
                    self.write_end_run(&mut run, wrote, outer_title, opened_by_rule, false, bare)?;
                    opened_by_rule = true;
                }
                // In the blocks of a section above the slide level, the div
                // stays in the frame of the section. It ends the frame of a rule.
                Node::Div {
                    attr,
                    heading_level: Some(div_level),
                    children,
                } if *div_level <= level && (outer_title.is_none() || opened_by_rule) => {
                    self.write_end_run(&mut run, wrote, outer_title, opened_by_rule, false, bare)?;
                    opened_by_rule = false;
                    vsep_item!(self, wrote, self.write_div_node(attr, children))?;
                    bare = true;
                }
                Node::Section {
                    level: section_level,
                    attr,
                    heading,
                    from_div,
                    title,
                    children,
                } if *section_level <= level => {
                    self.write_end_run(
                        &mut run,
                        wrote,
                        outer_title,
                        opened_by_rule,
                        *section_level == level && !from_div,
                        bare,
                    )?;
                    opened_by_rule = false;
                    if *section_level < level {
                        // An incremental class holds the title and the slides of the section.
                        let was_incremental = self.incremental;
                        self.apply_incremental_class(attr);
                        // A heading with its own identifier keeps it, and the
                        // div keeps an anchor.
                        let own_id = !heading.id.is_empty() && heading.id != attr.id;
                        let mut heading = Cow::Borrowed(*heading);
                        if heading.id.is_empty() && !attr.id.is_empty() {
                            heading.to_mut().id.clone_from(&attr.id);
                        }
                        let result = vsep_item!(self, wrote, {
                            let guard = self.open_anchored_div(attr, own_id);
                            let mut inner_wrote = false;
                            let res = vsep_item!(self, &mut inner_wrote, {
                                self.empty_line = true;
                                self.enter()?;
                                let header =
                                    self.write_header_command(*section_level, &heading, title);
                                self.leave();
                                header?;
                                self.flush_pending_notes();
                                Ok(())
                            })
                            .and_then(|()| {
                                self.write_top_level(
                                    children,
                                    level,
                                    Some((attr, title)),
                                    next_is_slide,
                                    false,
                                    &mut inner_wrote,
                                )
                            });
                            self.close_anchored_div(attr, guard);
                            res
                        });
                        self.incremental = was_incremental;
                        result?;
                    } else {
                        self.write_frames(attr, title, children, next_is_slide, wrote)?;
                    }
                    // Loose blocks after a section come from a div; they get no frame.
                    bare = true;
                }
                other => run.push(other),
            }
        }
        self.write_end_run(
            &mut run,
            wrote,
            outer_title,
            opened_by_rule,
            then_slide,
            bare,
        )
    }

    fn write_end_run(
        &mut self,
        run: &mut Vec<&Node<'_>>,
        wrote: &mut bool,
        title: Option<(&Attr, &[Inline])>,
        opened_by_rule: bool,
        then_slide: bool,
        bare: bool,
    ) -> Result<()> {
        if opened_by_rule && run.is_empty() && then_slide {
            return Ok(());
        }
        if opened_by_rule {
            let nodes = std::mem::take(run);
            if *wrote {
                self.out.blankline();
            }
            *wrote = true;
            return self.write_untitled_frame(&nodes);
        }
        self.write_flush_run(run, wrote, title, bare)
    }

    fn write_flush_run(
        &mut self,
        run: &mut Vec<&Node<'_>>,
        wrote: &mut bool,
        title: Option<(&Attr, &[Inline])>,
        bare: bool,
    ) -> Result<()> {
        if run.is_empty() {
            return Ok(());
        }
        let nodes = std::mem::take(run);
        let only_notes = match nodes.as_slice() {
            [Node::Block(Block::Div(b))] => b.0.has_class("notes"),
            [Node::Div { attr, .. }] => attr.has_class("notes"),
            _ => false,
        };
        if bare || (title.is_some() && only_notes) {
            return vsep_item!(self, wrote, self.write_nodes(&nodes));
        }
        if *wrote {
            self.out.blankline();
        }
        *wrote = true;
        match title {
            Some((attr, title)) => self.write_titled_frame(attr, title, &nodes, false),
            None => self.write_untitled_frame(&nodes),
        }
    }

    fn write_titled_frame(
        &mut self,
        attr: &Attr,
        title: &[Inline],
        nodes: &[&Node<'_>],
        anchor: bool,
    ) -> Result<()> {
        self.empty_line = true;
        let options = frame_options(attr, nodes_hold_code(nodes, self.max_depth));
        self.out.text_parts(&["\\begin{frame}", &options, "{"]);
        self.write_inlines(title)?;
        self.out.text("}");
        if anchor && !attr.id.is_empty() {
            self.out.cr();
            self.write_anchor(&attr.id);
        }
        self.out.cr();
        let envs = self.open_columns_and_envs(attr);
        let res = self.write_nodes(nodes);
        self.close_columns_and_envs(attr, envs);
        res?;
        self.out.cr();
        self.out.text("\\end{frame}");
        self.flush_pending_notes();
        Ok(())
    }

    fn write_untitled_frame(&mut self, nodes: &[&Node<'_>]) -> Result<()> {
        let fragile = nodes_hold_code(nodes, self.max_depth);
        let options = if fragile { "[fragile]" } else { "" };
        self.out.text_parts(&["\\begin{frame}", options]);
        self.out.cr();
        self.write_nodes(nodes)?;
        self.out.cr();
        self.out.text("\\end{frame}");
        self.flush_pending_notes();
        Ok(())
    }

    fn write_frames(
        &mut self,
        attr: &Attr,
        title: &[Inline],
        children: &[Node<'_>],
        then_slide: bool,
        wrote: &mut bool,
    ) -> Result<()> {
        let mut parts: Vec<Vec<&Node<'_>>> = vec![Vec::new()];
        for child in children {
            if matches!(child, Node::Rule) {
                parts.push(Vec::new());
            } else if let Some(part) = parts.last_mut() {
                part.push(child);
            }
        }
        // A rule at the end of a slide starts no empty slide when a slide follows.
        if then_slide && parts.len() > 1 && parts.last().is_some_and(Vec::is_empty) {
            parts.pop();
        }
        let mut parts = parts.into_iter();
        let first = parts.next().unwrap_or_default();
        if *wrote {
            self.out.blankline();
        }
        *wrote = true;
        if matches!(title, [Inline::Str(marker)] if marker == "\0") {
            self.write_untitled_frame(&first)?;
        } else {
            self.write_titled_frame(attr, title, &first, true)?;
        }
        for part in parts {
            self.out.blankline();
            self.write_untitled_frame(&part)?;
        }
        Ok(())
    }

    fn write_nodes(&mut self, nodes: &[&Node<'_>]) -> Result<()> {
        let mut wrote = false;
        for node in nodes {
            vsep_item!(self, &mut wrote, self.write_node(node))?;
        }
        Ok(())
    }

    fn write_node(&mut self, node: &Node<'_>) -> Result<()> {
        match node {
            Node::Block(block) => self.write_block_with_notes(block),
            Node::Rule => self.write_block(&Block::HorizontalRule),
            Node::Div { attr, children, .. } => self.write_div_node(attr, children),
            Node::Section {
                attr,
                title,
                children,
                ..
            } => {
                self.enter()?;
                let environment = if attr.has_class("example") {
                    "exampleblock"
                } else if attr.has_class("alert") {
                    "alertblock"
                } else {
                    "block"
                };
                let envs = self.open_columns_and_envs(attr);
                let result = (|| -> Result<()> {
                    self.empty_line = true;
                    self.out.text_parts(&["\\begin{", environment, "}{"]);
                    self.write_inlines(title)?;
                    self.out.text("}");
                    if !attr.id.is_empty() {
                        self.out.cr();
                        self.write_anchor(&attr.id);
                    }
                    self.out.cr();
                    let child_refs: Vec<&Node<'_>> = children.iter().collect();
                    self.write_nodes(&child_refs)?;
                    self.out.cr();
                    self.out.text_parts(&["\\end{", environment, "}"]);
                    Ok(())
                })();
                self.close_columns_and_envs(attr, envs);
                self.leave();
                result?;
                self.flush_block_notes();
                Ok(())
            }
        }
    }

    pub(crate) fn apply_incremental_class(&mut self, attr: &Attr) {
        if attr.has_class("incremental") {
            self.incremental = true;
        } else if attr.has_class("nonincremental") {
            self.incremental = false;
        }
    }

    /// Renders a div that holds headings: its anchor, then its sections in
    /// the environments of its language, its direction and its Beamer class.
    fn write_div_node(&mut self, attr: &Attr, children: &[Node<'_>]) -> Result<()> {
        let was_incremental = self.incremental;
        self.apply_incremental_class(attr);
        let guard = self.open_anchored_div(attr, true);
        let result = self.enter().and_then(|()| {
            let mut wrote = false;
            let res =
                self.write_top_level(children, self.slide_level, None, false, true, &mut wrote);
            self.leave();
            res
        });
        self.close_anchored_div(attr, guard);
        self.incremental = was_incremental;
        result
    }

    fn open_anchored_div(
        &mut self,
        attr: &Attr,
        anchored: bool,
    ) -> (
        Option<weavon_layout::sink::DeferredCr>,
        (Option<&'static str>, Option<&'static str>),
    ) {
        let deferred = if anchored && !attr.has_class("notes") && !attr.id.is_empty() {
            self.write_anchor(&attr.id);
            Some(self.out.defer_cr())
        } else {
            None
        };
        let envs = self.open_beamer_div(attr);
        (deferred, envs)
    }

    fn close_anchored_div(
        &mut self,
        attr: &Attr,
        guard: (
            Option<weavon_layout::sink::DeferredCr>,
            (Option<&'static str>, Option<&'static str>),
        ),
    ) {
        self.close_beamer_div(attr, guard.1);
        if let Some(deferred) = guard.0 {
            self.out.end_deferred_cr(deferred);
        }
    }

    #[inline(never)]
    pub(crate) fn open_beamer_div(
        &mut self,
        attr: &Attr,
    ) -> (Option<&'static str>, Option<&'static str>) {
        if attr.has_class("notes") {
            self.out.text("\\note{");
        }
        self.open_columns_and_envs(attr)
    }

    #[inline(never)]
    pub(crate) fn close_beamer_div(
        &mut self,
        attr: &Attr,
        envs: (Option<&'static str>, Option<&'static str>),
    ) {
        self.close_columns_and_envs(attr, envs);
        if attr.has_class("notes") {
            self.out.text("}");
        }
    }

    #[inline(never)]
    fn open_columns_and_envs(
        &mut self,
        attr: &Attr,
    ) -> (Option<&'static str>, Option<&'static str>) {
        self.open_columns(attr);
        self.open_attr_envs(attr)
    }

    #[inline(never)]
    fn close_columns_and_envs(
        &mut self,
        attr: &Attr,
        envs: (Option<&'static str>, Option<&'static str>),
    ) {
        self.close_environments(envs);
        self.close_columns(attr);
    }

    fn open_columns(&mut self, attr: &Attr) {
        if attr.has_class("columns") {
            let align = column_align(attr.get("align")).unwrap_or("T");
            let total = attr
                .get("totalwidth")
                .map(|width| weavon_ast::join_text!(",totalwidth=", width))
                .unwrap_or_default();
            let text_width = if attr.has_class("onlytextwidth") {
                ",onlytextwidth"
            } else {
                ""
            };
            self.out
                .text_parts(&["\\begin{columns}[", align, &total, text_width, "]"]);
            self.out.cr();
        }
        if attr.has_class("column") {
            let width = match attr.get("width") {
                Some(width) => match parse_dimension(width) {
                    Some(Dimension::Percent(percent)) => crate::shared::show_fl(percent / 100.0),
                    _ => width.to_owned(),
                },
                None => "0.48".to_owned(),
            };
            let align = column_align(attr.get("align"))
                .map(|align| weavon_ast::join_text!("[", align, "]"))
                .unwrap_or_default();
            self.out
                .text_parts(&["\\begin{column}", &align, "{", &width, "\\linewidth}"]);
            self.out.cr();
        }
    }

    fn close_columns(&mut self, attr: &Attr) {
        for (class, end) in [("column", "\\end{column}"), ("columns", "\\end{columns}")] {
            if attr.has_class(class) {
                self.out.cr();
                self.out.text(end);
            }
        }
    }
}

/// `true` when the nodes of a frame hold code, also code that the writer
/// does not render.
fn nodes_hold_code(nodes: &[&Node<'_>], depth: usize) -> bool {
    fn is_code_inline(inline: &Inline) -> bool {
        matches!(inline, Inline::Code(_))
    }
    fn is_code_block(block: &Block) -> bool {
        matches!(block, Block::CodeBlock(_))
    }
    let mut nodes = nodes.to_vec();
    while let Some(node) = nodes.pop() {
        let (holds, children): (_, &[Node<'_>]) = match node {
            Node::Block(one) => (
                blocks_any(
                    std::slice::from_ref(*one),
                    depth,
                    is_code_inline,
                    is_code_block,
                ),
                &[],
            ),
            Node::Rule => (false, &[]),
            Node::Section {
                title, children, ..
            } => (
                inlines_any(title, depth, is_code_inline, is_code_block),
                children,
            ),
            Node::Div { children, .. } => (false, children),
        };
        if holds {
            return true;
        }
        nodes.extend(children);
    }
    false
}

/// The Beamer alignment option of a column or of columns. An unknown value
/// stays as it is.
fn column_align(align: Option<&str>) -> Option<&str> {
    align.map(|align| match align {
        "top" => "T",
        "top-baseline" => "t",
        "center" => "c",
        "bottom" => "b",
        other => other,
    })
}

/// The frame options of a slide heading: `fragile` for code, the classes
/// and attributes that Beamer knows, and the `frameoptions` attribute.
fn frame_options(attr: &Attr, has_code: bool) -> String {
    let is_option = |name: &str| FRAME_OPTIONS.split(' ').any(|opt| opt == name);
    let mut options: Vec<String> = Vec::new();
    // A `fragile` class keeps its place among the classes.
    if has_code && !attr.has_class("fragile") && attr.get("fragile").is_none() {
        options.push("fragile".into());
    }
    for class in &attr.classes {
        let fragile = class == "fragile" && attr.get("fragile").is_none();
        if fragile || is_option(class) {
            options.push(class.to_string());
        }
    }
    for (key, value) in &attr.attributes {
        if key == "fragile" || is_option(key) {
            options.push(weavon_ast::join_text!(key, "=", value));
        }
    }
    if let Some(extra) = attr.get("frameoptions") {
        options.push(extra.to_owned());
    }
    if options.is_empty() {
        String::new()
    } else {
        weavon_ast::join_text!("[", options.join(","), "]")
    }
}
