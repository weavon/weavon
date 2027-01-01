use super::*;
use weavon_archive::gather::{Gather as _, one};
use weavon_core::Context;
use weavon_core::shared::IntoText;

// Blocks.

/// The blocks of a structure tree, each with its first page, and the
/// pages whose text the tree uses.
pub(crate) struct Built {
    pub(crate) blocks: Vec<(Option<usize>, Block)>,
    pub(crate) used_pages: Vec<usize>,
}

pub(super) enum Wrap {
    Plain,
    Strong,
    Emph,
    Code,
    Link(String),
}

pub(super) enum Piece<'r> {
    Run(&'r TextRun),
    Wrap(Wrap, Vec<Piece<'r>>),
    Image(String),
    Text(String),
}

pub(super) struct Builder<'r> {
    context: &'r Context,
    pub(super) contents: &'r [PageContent],
    pub(super) runs: Vec<((usize, i64), Vec<&'r TextRun>)>,
    pub(super) used_pages: Vec<usize>,
    pub(super) cells_left: usize,
    pub(super) named_dests: &'r [(String, usize, Option<f64>)],
    pub(super) headings: Anchors,
    pub(super) notes: Anchors,
}

/// Converts a structure tree to blocks.
#[inline(never)]
pub(crate) fn build(
    tree: &Tree,
    contents: &[PageContent],
    max_cells: usize,
    context: &Context,
) -> Result<Built> {
    let mut flat_runs: Vec<((usize, i64), &TextRun)> = Vec::new();
    for (page, content) in contents.iter().enumerate() {
        for run in &content.runs {
            if let (Some(mcid), false) = (run.mcid, run.is_artifact) {
                flat_runs.put(((page, mcid), run));
            }
        }
    }
    weavon_ast::SortCold::sort_cold_by_key(flat_runs.as_mut_slice(), |&(k, _)| k);
    let mut runs: Vec<((usize, i64), Vec<&TextRun>)> = Vec::new();
    for (k, run) in flat_runs {
        if let Some(last) = runs.last_mut()
            && last.0 == k
        {
            last.1.push(run);
        } else {
            runs.put((k, one(run)));
        }
    }
    let mut explicit_dests: Vec<(usize, Option<f64>)> = Vec::new();
    let mut named_links: HashSet<String> = HashSet::new();
    collect_internal_targets(&tree.nodes, &mut explicit_dests, &mut named_links);
    let mut search = AnchorSearch {
        runs: &runs,
        named_dests: &tree.named_dests,
        explicit_dests: &explicit_dests,
        named_links: &named_links,
        used_slugs: tree
            .named_dests
            .iter()
            .map(|(name, _, _)| name.clone())
            .collect(),
        claimed_named: HashSet::new(),
        note_count: 0,
    };
    let [headings, notes] = [AnchorKind::Heading, AnchorKind::Note].map(|kind| {
        let mut anchors = Anchors::default();
        search.collect(kind, &tree.nodes, &mut anchors);
        weavon_ast::SortCold::sort_cold_by_key(anchors.ids.as_mut_slice(), |&(k, _)| k);
        anchors
    });
    let mut builder = Builder {
        context,
        contents,
        runs,
        used_pages: Vec::new(),
        cells_left: max_cells,
        named_dests: &tree.named_dests,
        headings,
        notes,
    };
    let mut blocks = Vec::new();
    let refs: Vec<&Node> = tree.nodes.iter().collect();
    builder.top(&refs, &mut blocks)?;
    Ok(Built {
        blocks,
        used_pages: builder.used_pages,
    })
}

pub(super) fn is_inline(node: &Node) -> bool {
    match node {
        Node::Content { .. } | Node::Annot(_) => true,
        Node::Elem(elem) => crate::cold_tables::text(crate::cold_tables::INLINE_TAGS)
            .split(' ')
            .any(|name| name == elem.tag),
    }
}

pub(super) fn first_page(node: &Node) -> Option<usize> {
    match node {
        Node::Content { page, .. } => Some(*page),
        Node::Annot(_) => None,
        Node::Elem(elem) => elem.kids.iter().find_map(first_page),
    }
}

pub(super) fn heading_level(tag: &str) -> Option<i64> {
    weavon_ast::match_name! { tag,
        "H" | "Title" => Some(1),
        "H1" => Some(1),
        "H2" => Some(2),
        "H3" => Some(3),
        "H4" => Some(4),
        "H5" => Some(5),
        "H6" => Some(6),
        _ => None,
    }
}

pub(super) fn elem_kids(elem: &Elem) -> Vec<&Node> {
    elem.kids.iter().collect()
}

/// Returns a span value as a count of at least 1.
pub(super) fn span(value: i64) -> usize {
    usize::try_from(value).unwrap_or(1).max(1)
}

pub(super) fn image(alt: &str) -> Inline {
    Inline::image(Attr::default(), words(alt), Target::new("", ""))
}

impl<'r> Builder<'r> {
    /// Takes the runs of a marked-content sequence. Each sequence gives
    /// its runs once, so a tree that names one sequence many times does
    /// no extra work.
    pub(super) fn runs_of(&mut self, page: usize, mcid: i64) -> Vec<&'r TextRun> {
        match self.runs.binary_search_by_key(&(page, mcid), |&(k, _)| k) {
            Ok(i) => {
                let runs = std::mem::take(&mut self.runs[i].1);
                if !runs.is_empty() && !self.used_pages.contains(&page) {
                    self.used_pages.push(page);
                }
                runs
            }
            Err(_) => Vec::new(),
        }
    }

    /// Adds the blocks of top-level nodes. Containers open, so each block
    /// gets its own first page.
    pub(super) fn top(
        &mut self,
        nodes: &[&Node],
        out: &mut Vec<(Option<usize>, Block)>,
    ) -> Result<()> {
        let mut index = 0;
        while index < nodes.len() {
            self.context.check_deadline()?;
            let node = nodes[index];
            if let Node::Elem(elem) = node
                && crate::cold_tables::text(crate::cold_tables::CONTAINER_TAGS)
                    .split(' ')
                    .any(|name| name == elem.tag)
            {
                self.top(&elem_kids(elem), out)?;
                index += 1;
                continue;
            }
            let end = if is_inline(node) {
                let mut end = index;
                while end < nodes.len() && is_inline(nodes[end]) {
                    end += 1;
                }
                end
            } else {
                index + 1
            };
            let slice = nodes.get(index..end).unwrap_or_default();
            let page = slice.iter().find_map(|node| first_page(node));
            for block in self.blocks(slice) {
                out.put((page, block));
            }
            index = end;
        }
        Ok(())
    }

    /// Returns the blocks of nodes. Each group of inline nodes becomes a
    /// paragraph.
    pub(super) fn blocks(&mut self, nodes: &[&Node]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < nodes.len() {
            if is_inline(nodes[index]) {
                let mut end = index;
                while end < nodes.len() && is_inline(nodes[end]) {
                    end += 1;
                }
                let inlines =
                    self.inlines(nodes.get(index..end).unwrap_or_default(), Ignore::default());
                if !inlines.is_empty() {
                    out.push(Block::Para(inlines));
                }
                index = end;
                continue;
            }
            if let Node::Elem(elem) = nodes[index] {
                out.extend(self.elem_blocks(elem));
            }
            index += 1;
        }
        out
    }

    #[inline(never)]
    pub(super) fn elem_blocks(&mut self, elem: &Elem) -> Vec<Block> {
        let kids = elem_kids(elem);
        if let Some(level) = heading_level(elem.tag) {
            let inlines = self.uniform_inlines(&kids);
            return if inlines.is_empty() {
                Vec::new()
            } else {
                let attr = match self.headings.id_of(elem) {
                    Some(id) => Attr::new(id, Vec::new(), Vec::new()),
                    None => Attr::default(),
                };
                one(Block::header(level, attr, inlines))
            };
        }
        weavon_ast::match_name! { elem.tag,
            "Artifact" => Vec::new(),
            "L" => self.list(elem),
            "Table" => self.table(elem),
            "BlockQuote" => {
                let blocks = self.blocks(&kids);
                if blocks.is_empty() {
                    Vec::new()
                } else {
                    vec![Block::BlockQuote(blocks)]
                }
            },
            "Code" => {
                let runs = self.all_runs(&kids);
                if runs.is_empty() {
                    Vec::new()
                } else {
                    one(Block::code_block(Attr::default(), code_text(&runs).into()))
                }
            },
            "Note" | "FENote" => {
                let blocks = self.blocks(&kids);
                if blocks.is_empty() {
                    Vec::new()
                } else if let Some(id) = self.notes.id_of(elem) {
                    one(Block::div(
                        Attr::new(id, one("footnote".into_text()), Vec::new()),
                        blocks,
                    ))
                } else {
                    blocks
                }
            },
            "Div" => match self.figure(elem) {
                Some(block) => vec![block],
                None => self.blocks(&kids),
            },
            _ => self.blocks(&kids),
        }
    }

    /// Returns a figure block for a `Div` with one `Figure` with alt text
    /// and one `Caption`.
    #[inline(never)]
    pub(super) fn figure(&mut self, elem: &Elem) -> Option<Block> {
        let mut figure = None;
        let mut caption = None;
        for kid in &elem.kids {
            match kid {
                Node::Elem(child) if child.tag == "Figure" && figure.is_none() => {
                    let alt = child.alt.clone().filter(|alt| !alt.trim().is_empty())?;
                    figure = Some((child, alt));
                }
                Node::Elem(child) if child.tag == "Caption" && caption.is_none() => {
                    caption = Some(child);
                }
                _ => return None,
            }
        }
        let ((fig_elem, alt), caption) = (figure?, caption?);
        let fig_kids = elem_kids(fig_elem);
        let inner = self.blocks(&fig_kids);
        let long = self.blocks(&elem_kids(caption));
        let body = if inner.is_empty() {
            one(Block::Plain(one(image(&alt))))
        } else {
            inner
        };
        Some(Block::figure(
            Attr::default(),
            Caption { short: None, long },
            body,
        ))
    }

    /// Returns each run of nodes in order.
    pub(super) fn all_runs(&mut self, nodes: &[&Node]) -> Vec<&'r TextRun> {
        let mut out = Vec::new();
        for node in nodes {
            match node {
                Node::Content { page, mcid } => out.extend(self.runs_of(*page, *mcid)),
                Node::Annot(_) => {}
                Node::Elem(elem) => out.extend(self.all_runs(&elem_kids(elem))),
            }
        }
        out
    }

    pub(super) fn inlines(&mut self, nodes: &[&Node], ignore: Ignore) -> Vec<Inline> {
        let rules = nodes
            .iter()
            .find_map(|n| first_page(n))
            .and_then(|p| self.contents.get(p))
            .map_or(&[][..], |c| c.rules.as_slice());
        let pieces = self.pieces(nodes);
        let mut previous = None;
        clean(render(&pieces, rules, ignore, &mut previous))
    }

    /// Returns the inlines of nodes without the styles that each run has,
    /// for example the bold of a heading.
    pub(super) fn uniform_inlines(&mut self, nodes: &[&Node]) -> Vec<Inline> {
        let rules = nodes
            .iter()
            .find_map(|n| first_page(n))
            .and_then(|p| self.contents.get(p))
            .map_or(&[][..], |c| c.rules.as_slice());
        let pieces = self.pieces(nodes);
        let mut runs = Vec::new();
        collect_runs(&pieces, &mut runs);
        let mut previous = None;
        clean(render(
            &pieces,
            rules,
            Ignore::uniform(&runs),
            &mut previous,
        ))
    }

    pub(super) fn pieces(&mut self, nodes: &[&Node]) -> Vec<Piece<'r>> {
        let mut out = Vec::new();
        for node in nodes {
            match node {
                Node::Content { page, mcid } => {
                    out.put_all(self.runs_of(*page, *mcid).into_iter().map(Piece::Run));
                }
                Node::Annot(_) => {}
                Node::Elem(elem) => {
                    let kids = elem_kids(elem);
                    let wrap = weavon_ast::match_name! { elem.tag,
                        "Artifact" => continue,
                        "Figure" | "Formula" => {
                            let inner = self.pieces(&kids);
                            if inner.is_empty() {
                                match elem.alt.as_deref().map(str::trim) {
                                    Some(alt) if !alt.is_empty() => {
                                        out.push(if elem.tag == "Figure" {
                                            Piece::Image(alt.to_owned())
                                        } else {
                                            Piece::Text(alt.to_owned())
                                        });
                                    }
                                    _ => {}
                                }
                            } else {
                                out.push(Piece::Wrap(Wrap::Plain, inner));
                            }
                            continue;
                        },
                        "Strong" => Wrap::Strong,
                        "Em" => Wrap::Emph,
                        "Code" => Wrap::Code,
                        "Link" => {
                            let uri = elem
                                .kids
                                .iter()
                                .find_map(|kid| match kid {
                                    Node::Annot(Some(target)) => {
                                        Some(self.resolve_annot_target(target))
                                    }
                                    _ => None,
                                })
                                .unwrap_or_default();
                            Wrap::Link(uri)
                        },
                        _ => Wrap::Plain,
                    };
                    let inner = self.pieces(&kids);
                    if !inner.is_empty() {
                        out.push(Piece::Wrap(wrap, inner));
                    }
                }
            }
        }
        out
    }

    pub(super) fn resolve_annot_target(&self, target: &AnnotTarget) -> String {
        match target {
            AnnotTarget::Uri(uri) => uri.clone(),
            AnnotTarget::Named(name) => {
                if name.starts_with('#') {
                    name.clone()
                } else {
                    weavon_ast::join_text!("#", name)
                }
            }
            AnnotTarget::Explicit { page, y } => {
                // Compare exact Y-distance across named destinations, footnote
                // anchors, and headings so an exact footnote anchor is preferred
                // over a nearby heading on the same page.
                let mut best: Option<(f64, u8, &str)> = None;
                fn consider<'a>(
                    best: &mut Option<(f64, u8, &'a str)>,
                    dist: f64,
                    priority: u8,
                    id: &'a str,
                ) {
                    let better = match *best {
                        None => true,
                        Some((best_dist, best_prio, _)) => match dist.total_cmp(&best_dist) {
                            std::cmp::Ordering::Less => true,
                            std::cmp::Ordering::Equal => priority < best_prio,
                            std::cmp::Ordering::Greater => false,
                        },
                    };
                    if better {
                        *best = Some((dist, priority, id));
                    }
                }
                for (name, p, ny) in self.named_dests {
                    if *p != *page {
                        continue;
                    }
                    match (y, ny) {
                        (Some(ty), Some(ny)) => {
                            let d = (ty - ny).abs();
                            if d <= 24.0 {
                                consider(&mut best, d, 0, name);
                            }
                        }
                        (None, _) => consider(&mut best, 0.0, 0, name),
                        (Some(_), None) => consider(&mut best, 12.0, 2, name),
                    }
                }
                for (anchors, reach, rank) in [(&self.notes, 36.0, 1), (&self.headings, 30.0, 2)] {
                    for (p, at, id) in &anchors.places {
                        let d = y.map_or(0.0, |ty| (ty - at).abs());
                        if *p == *page && d <= reach {
                            consider(&mut best, d, rank, id);
                        }
                    }
                }
                if let Some((_, _, id)) = best {
                    return weavon_ast::join_text!("#", id);
                }
                weavon_ast::join_text!("#page-", page + 1)
            }
        }
    }

    pub(super) fn list(&mut self, elem: &Elem) -> Vec<Block> {
        let mut items: Vec<(Vec<Inline>, String, Vec<Block>)> = Vec::new();
        for kid in &elem.kids {
            match kid {
                Node::Elem(item) if item.tag == "LI" => {
                    let mut label_inlines = Vec::new();
                    let mut label = String::new();
                    let mut body = Vec::new();
                    let mut loose: Vec<&Node> = Vec::new();
                    for part in &item.kids {
                        match part {
                            Node::Elem(lbl) if lbl.tag == "Lbl" => {
                                let inlines = self.uniform_inlines(&elem_kids(lbl));
                                let text = text::plain(&inlines);
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    if !label.is_empty() {
                                        label.push(' ');
                                        label_inlines.push(Inline::Space);
                                    }
                                    label.push_str(trimmed);
                                    label_inlines.extend(inlines);
                                }
                            }
                            Node::Elem(lbody) if lbody.tag == "LBody" => {
                                body.extend(self.blocks(&loose));
                                loose.clear();
                                body.extend(self.blocks(&elem_kids(lbody)));
                            }
                            other => loose.put(other),
                        }
                    }
                    body.extend(self.blocks(&loose));
                    items.push((label_inlines, label, body));
                }
                Node::Elem(nested) if nested.tag == "L" => {
                    let blocks = self.list(nested);
                    match items.last_mut() {
                        Some((_, _, body)) => body.extend(blocks),
                        None => items.push((Vec::new(), String::new(), blocks)),
                    }
                }
                other => {
                    let blocks = self.blocks(&[other]);
                    if !blocks.is_empty() {
                        items.push((Vec::new(), String::new(), blocks));
                    }
                }
            }
        }
        if items.is_empty() {
            return Vec::new();
        }
        let labels: Vec<&str> = items.iter().map(|(_, label, _)| label.as_str()).collect();
        let attributes = ordered_attributes(&labels);
        if attributes.is_none() && items.iter().any(|(_, label, _)| is_definition_term(label)) {
            let def_items: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = items
                .into_iter()
                .map(|(term, _, mut body)| {
                    if let [Block::Para(_)] = body.as_slice()
                        && let Some(Block::Para(inlines)) = body.pop()
                    {
                        body.push(Block::Plain(inlines));
                    }
                    (term, vec![body])
                })
                .collect();
            return one(Block::DefinitionList(def_items));
        }
        let mut bodies: Vec<Vec<Block>> = items
            .into_iter()
            .map(|(_, label, mut body)| {
                if label.is_empty() {
                    strip_marker(&mut body);
                }
                body
            })
            .collect();
        tighten(&mut bodies);
        one(match attributes {
            Some(attributes) => Block::ordered_list(attributes, bodies),
            None => Block::BulletList(bodies),
        })
    }

    #[inline(never)]
    pub(super) fn table(&mut self, elem: &Elem) -> Vec<Block> {
        #[derive(Clone, Copy, PartialEq)]
        enum Section {
            Auto,
            Head,
            Body,
            Foot,
        }
        let mut rows: Vec<(Section, &Elem)> = Vec::new();
        let mut caption = Vec::new();
        for kid in &elem.kids {
            let Node::Elem(child) = kid else { continue };
            let section = weavon_ast::match_name! { child.tag,
                "TR" => {
                    rows.push((Section::Auto, child));
                    continue;
                },
                "Caption" => {
                    caption = self.blocks(&elem_kids(child));
                    continue;
                },
                "THead" => Section::Head,
                "TBody" => Section::Body,
                "TFoot" => Section::Foot,
                _ => continue,
            };
            for row in &child.kids {
                if let Node::Elem(row) = row
                    && row.tag == "TR"
                {
                    rows.push((section, row));
                }
            }
        }
        let (mut head, mut body, mut foot) = (Vec::new(), Vec::new(), Vec::new());
        for (section, row) in rows {
            let cells: Vec<(&Elem, bool)> = row
                .kids
                .iter()
                .filter_map(|cell| match cell {
                    Node::Elem(cell) if cell.tag == "TH" || cell.tag == "TD" => {
                        Some((cell, cell.tag == "TH"))
                    }
                    _ => None,
                })
                .gather();
            // A cell with spans fills `col_span × row_span` grid cells, so
            // the spans take from the cell budget too.
            let grid_cells = cells
                .iter()
                .map(|(cell, _)| span(cell.col_span).saturating_mul(span(cell.row_span)))
                .fold(0usize, usize::saturating_add);
            if cells.is_empty() || grid_cells > self.cells_left {
                continue;
            }
            self.cells_left -= grid_cells;
            let all_header = cells.iter().all(|(_, header)| *header);
            let row = Row {
                attr: Attr::default(),
                cells: cells
                    .into_iter()
                    .map(|(cell, header)| self.cell(cell, header))
                    .gather(),
            };
            match section {
                Section::Head => head.push(row),
                Section::Foot => foot.push(row),
                Section::Body => body.push(row),
                Section::Auto if all_header && body.is_empty() => head.push(row),
                Section::Auto => body.push(row),
            }
        }
        let columns = head
            .iter()
            .chain(&body)
            .chain(&foot)
            .map(|row: &Row| {
                row.cells
                    .iter()
                    .map(|cell| cell.col_span.max(1))
                    .sum::<i64>()
            })
            .max()
            .unwrap_or(0);
        if columns == 0 {
            return Vec::new();
        }
        let bodies = if body.is_empty() {
            Vec::new()
        } else {
            one(TableBody {
                body,
                ..TableBody::default()
            })
        };
        vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption {
                short: None,
                long: caption,
            },
            col_specs: vec![ColSpec::default(); columns as usize],
            head: TableHead {
                attr: Attr::default(),
                rows: head,
            },
            bodies,
            foot: TableFoot {
                attr: Attr::default(),
                rows: foot,
            },
        }))]
    }

    #[inline(never)]
    pub(super) fn cell(&mut self, cell: &Elem, header: bool) -> Cell {
        let kids = elem_kids(cell);
        let content = if kids.iter().all(|kid| is_inline(kid)) {
            let inlines = if header {
                self.uniform_inlines(&kids)
            } else {
                self.inlines(&kids, Ignore::default())
            };
            if inlines.is_empty() {
                Vec::new()
            } else {
                vec![Block::Plain(inlines)]
            }
        } else {
            let mut blocks = self.blocks(&kids);
            if let [Block::Para(_)] = blocks.as_slice()
                && let Some(Block::Para(inlines)) = blocks.pop()
            {
                blocks.push(Block::Plain(inlines));
            }
            blocks
        };
        Cell {
            col_span: cell.col_span,
            row_span: cell.row_span,
            content,
            ..Cell::default()
        }
    }
}
