use super::*;
use weavon_ast::slicing::EditExt as _;

struct Expansion {
    key: Option<String>,
    blocks: Vec<Block>,
    references: std::vec::IntoIter<(String, usize)>,
    /// Tells whether the blocks have note references or reference links.
    unresolved: bool,
    notes: Vec<Option<Vec<Block>>>,
}

impl Expansion {
    fn new(blocks: Vec<Block>, depth: usize, limit: usize, key: Option<String>) -> Result<Self> {
        let mut references = References {
            limit,
            items: Vec::new(),
            links: false,
        };
        references.blocks(&blocks, depth)?;
        Ok(Self {
            key,
            blocks,
            unresolved: references.links || !references.items.is_empty(),
            references: references.items.into_iter(),
            notes: Vec::new(),
        })
    }
}

fn is_note(node: &Inline) -> bool {
    matches!(node, Inline::RawInline(b) if b.0.0 == inlines::NOTE)
}

struct References {
    limit: usize,
    items: Vec<(String, usize)>,
    links: bool,
}

impl References {
    fn check(&self, depth: usize) -> Result<()> {
        if depth > self.limit {
            return Err(depth_error());
        }
        Ok(())
    }

    fn blocks(&mut self, blocks: &[Block], depth: usize) -> Result<()> {
        let next = depth + 1;
        for block in blocks {
            self.check(depth)?;
            match block {
                Block::Plain(nodes) | Block::Para(nodes) => self.inlines(nodes, depth)?,
                Block::Header(b) => self.inlines(&b.2, depth)?,
                Block::BlockQuote(blocks) => self.blocks(blocks, next)?,
                Block::Div(b) => self.blocks(&b.1, next)?,
                Block::BulletList(items) => self.items(items, next)?,
                Block::OrderedList(b) => self.items(&b.1, next)?,
                Block::DefinitionList(items) => {
                    for (term, bodies) in items {
                        self.inlines(term, next)?;
                        self.items(bodies, next)?;
                    }
                }
                Block::Table(table) => {
                    self.blocks(&table.caption.long, next)?;
                    let bodies = table.bodies.iter();
                    let rows = bodies.flat_map(|body| body.head.iter().chain(&body.body));
                    for row in table.head.rows.iter().chain(rows).chain(&table.foot.rows) {
                        for cell in &row.cells {
                            self.blocks(&cell.content, next)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn items(&mut self, items: &[Vec<Block>], depth: usize) -> Result<()> {
        items.iter().try_for_each(|item| self.blocks(item, depth))
    }

    fn inlines(&mut self, nodes: &[Inline], depth: usize) -> Result<()> {
        let next = depth + 1;
        for node in nodes {
            self.check(depth)?;
            match node {
                Inline::RawInline(b) if is_note(node) => {
                    self.items.push((b.1.to_string(), next));
                }
                Inline::Emph(nodes)
                | Inline::Strong(nodes)
                | Inline::Subscript(nodes)
                | Inline::Superscript(nodes) => self.inlines(nodes, next)?,
                Inline::Quoted(_, nodes) => self.inlines(nodes, next)?,
                Inline::Span(b) => self.inlines(&b.1, next)?,
                Inline::Link(b) | Inline::Image(b) => {
                    self.links |= b.0.get(inlines::REFERENCE).is_some();
                    self.inlines(&b.1, next)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl<'s> State<'_, 's> {
    pub(super) fn resolve(&mut self, blocks: &mut Vec<Block>, depth: usize) -> Result<()> {
        let limit = self.context.limits.max_nesting_depth;
        let mut frames = vec![Expansion::new(
            std::mem::take(blocks),
            depth,
            usize::MAX,
            None,
        )?];
        let mut active = HashSet::new();
        while !frames.is_empty() {
            let Some(frame) = frames.last_mut() else {
                break;
            };
            if let Some((key, next_depth)) = frame.references.next() {
                if let Some(lines) = self.notes.get(&key)
                    && !active.contains(&key)
                {
                    let bytes = lines.iter().fold(EXPANSION_OVERHEAD, |size, line| {
                        size.saturating_add(line.text.len() + 1)
                    });
                    self.check_depth(next_depth)?;
                    charge(&mut self.budget, bytes)?;
                    let lines = lines.clone();
                    let body = self.blocks(&lines, next_depth)?;
                    active.insert(key.clone());
                    frames.push(Expansion::new(body, next_depth, limit, Some(key))?);
                    continue;
                }
                frame.notes.push(None);
            } else if let Some(frame) = frames.pop() {
                let (key, body) = self.finish_expansion(frame)?;
                if let Some(key) = key {
                    active.remove(&key);
                }
                if let Some(parent) = frames.last_mut() {
                    parent.notes.push(Some(body));
                } else {
                    *blocks = body;
                }
            }
        }
        Ok(())
    }

    fn finish_expansion(&mut self, frame: Expansion) -> Result<(Option<String>, Vec<Block>)> {
        struct Resolve<'a, 'b, 's> {
            state: &'a mut State<'b, 's>,
            status: Result<()>,
            notes: std::vec::IntoIter<Option<Vec<Block>>>,
        }
        impl VisitorMut for Resolve<'_, '_, '_> {
            fn inline(&mut self, node: &mut Inline) {
                if is_note(node) {
                    if let Some(Some(blocks)) = self.notes.next() {
                        *node = Inline::Note(blocks);
                    }
                } else if self.status.is_ok() {
                    self.status = self.state.resolve_link(node);
                }
            }

            fn inlines(&mut self, nodes: &mut Vec<Inline>) {
                nodes.retain(|node| !is_note(node));
            }
        }
        if !frame.unresolved {
            return Ok((frame.key, frame.blocks));
        }
        let mut visitor = Resolve {
            state: self,
            status: Ok(()),
            notes: frame.notes.into_iter(),
        };
        let mut blocks = frame.blocks;
        walk_mut(&mut blocks, &mut visitor);
        visitor.status?;
        Ok((frame.key, blocks))
    }

    fn resolve_link(&mut self, node: &mut Inline) -> Result<()> {
        match node {
            Inline::Link(b) | Inline::Image(b) => {
                let (attr, _, target) = &mut **b;
                if let Some(index) = attr
                    .attributes
                    .iter()
                    .position(|(key, _)| key == inlines::REFERENCE)
                {
                    let (_, label) = attr.attributes.remove_at(index);
                    if let Some((ref_attr, url)) = self.references.get(label.as_str()) {
                        let size = url
                            .len()
                            .saturating_add(ref_attr.id.len())
                            .saturating_add(ref_attr.classes.iter().map(|c| c.len()).sum::<usize>())
                            .saturating_add(
                                ref_attr
                                    .attributes
                                    .iter()
                                    .map(|(k, v)| k.len().saturating_add(v.len()))
                                    .sum::<usize>(),
                            );
                        charge(&mut self.budget, size.saturating_add(EXPANSION_OVERHEAD))?;
                        attrs::merge(attr, ref_attr.clone());
                        *target = Target::new(url.as_str(), "");
                    } else if let Some(id) = self.headings.get(label.as_str()) {
                        charge(
                            &mut self.budget,
                            id.len().saturating_add(1 + EXPANSION_OVERHEAD),
                        )?;
                        target.url = weavon_core::shared::text_owned(weavon_data::concat2("#", id));
                    } else if !self.exact {
                        self.context.report(LogMessage::ReferenceNotFound(
                            label,
                            SourcePos::new("", 0, 0),
                        ));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
