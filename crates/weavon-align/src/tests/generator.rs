use std::collections::{HashMap, HashSet};

use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
use weavon_scene::tokens::node_tokens;
use weavon_scene::tree::{self, MetaPath, NodeKind, NodeRef, PandocCell, Slot, TreePath};
use weavon_scene::*;

use super::{doc, floating_box, inlines, para_of, pieces, plain, text_run};
use crate::{Format, InlineSpan, Linked, Step, TreeIx, link};

const WORDS: &[&str] = &[
    "report", "budget", "river", "garden", "engine", "signal", "harbor", "winter", "copper",
    "ledger", "orbit", "meadow", "canvas", "beacon", "quartz", "timber", "valley", "anchor",
    "pixel", "sonnet", "the", "of", "and", "to", "in", "a", "is", "for", "with", "東京", "市場",
    "数据", "报告",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

struct Gen {
    rng: Rng,
    serial: u32,
}

impl Gen {
    fn text(&mut self) -> String {
        let mut words: Vec<String> = (0..1 + self.rng.below(10))
            .map(|_| WORDS[self.rng.below(WORDS.len())].to_string())
            .collect();
        if self.rng.chance(70) {
            self.serial += 1;
            let at = self.rng.below(words.len() + 1);
            words.insert(at, format!("w{}", self.serial));
        }
        words.join(" ")
    }

    fn leaf(&mut self) -> Block {
        let text = self.text();
        match self.rng.below(12) {
            0 => Block::Plain(inlines(&text)),
            1 => Block::header(
                1 + self.rng.below(3) as i64,
                Attr::default(),
                inlines(&text),
            ),
            2 => Block::CodeBlock(Box::new((Attr::default(), text.into()))),
            3 => Block::RawBlock(Box::new((
                weavon_ast::Format("openxml".into()),
                text.into(),
            ))),
            4 => Block::HorizontalRule,
            5 => Block::LineBlock(vec![inlines(&text)]),
            6 => Block::Para(Vec::new()),
            7 => {
                let mut para = inlines(&text);
                let body = (0..1 + self.rng.below(2))
                    .map(|_| Block::Para(inlines(&self.text())))
                    .collect();
                para.push(Inline::Note(body));
                Block::Para(para)
            }
            _ => Block::Para(inlines(&text)),
        }
    }

    fn blocks(&mut self, depth: u32, max: usize) -> Vec<Block> {
        (0..1 + self.rng.below(max))
            .map(|_| self.block(depth))
            .collect()
    }

    fn block(&mut self, depth: u32) -> Block {
        if depth >= 2 || !self.rng.chance(30) {
            return self.leaf();
        }
        let d = depth + 1;
        match self.rng.below(8) {
            0 => Block::BlockQuote(self.blocks(d, 3)),
            1 => Block::Div(Box::new((Attr::default(), self.blocks(d, 3)))),
            2 => {
                let attr = Attr {
                    attributes: vec![("custom-style".into(), "Callout".into())],
                    ..Default::default()
                };
                Block::Div(Box::new((attr, self.blocks(d, 2))))
            }
            3 => Block::BulletList(
                (0..1 + self.rng.below(3))
                    .map(|_| self.blocks(d, 2))
                    .collect(),
            ),
            4 => Block::OrderedList(Box::new((
                Default::default(),
                (0..1 + self.rng.below(3))
                    .map(|_| self.blocks(d, 2))
                    .collect(),
            ))),
            5 => Block::DefinitionList(
                (0..1 + self.rng.below(2))
                    .map(|_| {
                        let term = inlines(&self.text());
                        let defs = (0..1 + self.rng.below(2))
                            .map(|_| self.blocks(d, 2))
                            .collect();
                        (term, defs)
                    })
                    .collect(),
            ),
            6 => {
                let caption = weavon_ast::Caption {
                    short: None,
                    long: vec![Block::Para(inlines(&self.text()))],
                };
                Block::Figure(Box::new((Attr::default(), caption, vec![self.leaf()])))
            }
            _ => self.table(),
        }
    }

    fn table(&mut self) -> Block {
        let cols = 1 + self.rng.below(3);
        let rows = (0..1 + self.rng.below(3))
            .map(|_| weavon_ast::Row {
                attr: Attr::default(),
                cells: (0..cols).map(|_| self.cell()).collect(),
            })
            .collect();
        Block::Table(Box::new(weavon_ast::Table {
            bodies: vec![weavon_ast::TableBody {
                body: rows,
                ..Default::default()
            }],
            ..Default::default()
        }))
    }

    fn cell(&mut self) -> weavon_ast::Cell {
        let content = match self.rng.below(6) {
            0 => Vec::new(),
            1 => vec![
                Block::Para(inlines(&self.text())),
                Block::Para(inlines(&self.text())),
            ],
            _ => vec![Block::Para(inlines(&self.text()))],
        };
        weavon_ast::Cell {
            content,
            ..Default::default()
        }
    }

    fn document(&mut self) -> Pandoc {
        let mut out = doc(self.blocks(0, 30));
        if self.rng.chance(50) {
            out.meta.0.insert(
                "title".into(),
                MetaValue::MetaInlines(inlines(&self.text())),
            );
        }
        out
    }
}

struct Source {
    doc: Pandoc,
    built: Built,
    unheld: usize,
    header_paras: HashSet<ParaId>,
    header_boxes: Vec<DrawingId>,
}

struct SceneMaker<'g> {
    gen_: &'g mut Gen,
    b: SceneBuilder,
    family: Family,
    unheld: usize,
    header_paras: HashSet<ParaId>,
    header_boxes: Vec<DrawingId>,
}

impl SceneMaker<'_> {
    fn para(&mut self, story: StoryId, text: &str, extra: Vec<Run>) -> ParaId {
        let mut runs = Vec::new();
        if !text.is_empty() {
            runs.push(text_run(&self.b, text));
        }
        runs.extend(extra);
        para_of(&mut self.b, story, runs)
    }

    fn header_story(&mut self, footer: bool) -> StoryId {
        let story = if footer {
            self.b.footer().unwrap()
        } else {
            self.b.header().unwrap()
        };
        let text = self.gen_.text();
        let mut extra = Vec::new();
        if self.gen_.rng.chance(50) {
            let (drawing, inner) = floating_box(&mut self.b, story);
            let text = self.gen_.text();
            let para = self.para(inner, &text, Vec::new());
            self.header_paras.insert(para);
            self.header_boxes.push(drawing);
            extra.push(Run::new(
                RunKind::Drawing { drawing },
                self.b.current_defaults().run,
            ));
        }
        let para = self.para(story, &text, extra);
        self.header_paras.insert(para);
        story
    }

    fn end_section(&mut self) {
        let kind = match self.family {
            Family::Docx => {
                let mut section = WordSection::default();
                if self.gen_.rng.chance(50) {
                    section.headers.default = Some(self.header_story(false));
                }
                if self.gen_.rng.chance(30) {
                    section.footers.default = Some(self.header_story(true));
                }
                SectionKind::Word {
                    section: Box::new(section),
                }
            }
            Family::Pptx => SectionKind::Slide {
                slide: SlideSection::default(),
            },
            _ => SectionKind::Sheet {
                sheet: SheetSection::default(),
            },
        };
        self.b.end_section(Section::new(kind)).unwrap();
    }

    fn table(
        &mut self,
        story: StoryId,
        path: &TreePath,
        table: &weavon_ast::Table,
        at: u32,
        cells: &mut HashMap<(u32, u32, u32), StoryId>,
    ) {
        let rows: Vec<&weavon_ast::Row> = tree::table_rows(table).collect();
        let cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(1);
        let word_cells: Vec<Cell> = rows
            .iter()
            .enumerate()
            .flat_map(|(r, row)| (0..row.cells.len()).map(move |c| Cell::new(r as u32, c as u32)))
            .collect();
        let grid = Table::new(
            vec![Length::twips(1000); cols],
            vec![weavon_scene::Row::default(); rows.len()],
            word_cells,
            TableFormat::default(),
        )
        .unwrap();
        let (id, stories) = self.b.table(story, grid).unwrap();
        self.b
            .attach(path.clone(), Attach::Table { table: id })
            .unwrap();
        let mut k = 0;
        for (r, row) in rows.iter().enumerate() {
            for c in 0..row.cells.len() {
                cells.insert((at, r as u32, c as u32), stories[k]);
                self.b
                    .attach_cell(path.clone(), PandocCell::new(r as u32, c as u32), k as u32)
                    .unwrap();
                k += 1;
            }
        }
    }
}

fn leaf_text(node: &tree::TreeNode<'_>) -> String {
    if let Some(inlines) = node.inlines() {
        return plain(inlines);
    }
    match node.node {
        NodeRef::Block(Block::CodeBlock(b)) => b.1.to_string(),
        NodeRef::Block(Block::RawBlock(b)) => b.1.to_string(),
        NodeRef::Block(Block::LineBlock(lines)) => {
            lines.first().map(|l| plain(l)).unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn note_count(node: &tree::TreeNode<'_>) -> u32 {
    node.inlines().map_or(0, |i| {
        i.iter().filter(|x| matches!(x, Inline::Note(_))).count() as u32
    })
}

fn source(gen_: &mut Gen, family: Family) -> Source {
    let document = gen_.document();
    let mut m = SceneMaker {
        gen_,
        b: SceneBuilder::new(family, DocSettings::default(), 1 << 30),
        family,
        unheld: 0,
        header_paras: HashSet::new(),
        header_boxes: Vec::new(),
    };
    let body = m.b.body();
    if let Some(MetaValue::MetaInlines(title)) = document.meta.0.get("title") {
        let para = m.para(body, &plain(title), Vec::new());
        m.b.attach_meta(MetaPath::key("title"), pieces(para, 0..1))
            .unwrap();
    }
    let list = tree::nodes(&document);
    let mut paths: Vec<Option<TreePath>> = Vec::with_capacity(list.len());
    let mut stories: Vec<StoryId> = Vec::with_capacity(list.len());
    let mut cells = HashMap::new();
    let mut notes: HashMap<(u32, u32), StoryId> = HashMap::new();
    let mut pending: Vec<DrawingId> = Vec::new();
    let mut open_box: Option<StoryId> = None;
    for (i, node) in list.iter().enumerate() {
        let at = i as u32;
        if node.kind() == NodeKind::Meta {
            paths.push(None);
            stories.push(body);
            continue;
        }
        let path = match node.parent {
            None => TreePath::top(node.index),
            Some(p) => paths[p as usize]
                .clone()
                .unwrap()
                .child(node.slot, node.index),
        };
        let story = match (node.parent, node.slot) {
            (None, _) => {
                if i > 0 && m.gen_.rng.chance(12) {
                    m.end_section();
                }
                if m.gen_.rng.chance(8) {
                    let text = if m.gen_.rng.chance(50) {
                        m.gen_.text()
                    } else {
                        String::new()
                    };
                    m.para(body, &text, Vec::new());
                    m.unheld += 1;
                }
                let para = matches!(node.node, NodeRef::Block(Block::Para(_)));
                if para && m.gen_.rng.chance(15) {
                    match open_box {
                        Some(s) if m.gen_.rng.chance(50) => s,
                        _ => {
                            let (id, s) = floating_box(&mut m.b, body);
                            pending.push(id);
                            open_box = Some(s);
                            s
                        }
                    }
                } else {
                    open_box = None;
                    body
                }
            }
            (Some(p), Slot::Cell { row, col }) => cells[&(p, row, col)],
            (Some(p), Slot::Note { note }) => notes[&(p, note)],
            (Some(p), _) => stories[p as usize],
        };
        match node.node {
            NodeRef::Block(Block::Table(table)) => m.table(story, &path, table, at, &mut cells),
            _ if node.is_leaf() => {
                let mut extra = Vec::new();
                for n in 0..note_count(node) {
                    let (id, s) = m.b.note(Note::new(NoteKind::Footnote)).unwrap();
                    notes.insert((at, n), s);
                    extra.push(Run::new(
                        RunKind::NoteRef { note: id },
                        m.b.current_defaults().run,
                    ));
                }
                let text = leaf_text(node);
                let held = u32::from(!text.is_empty()) + extra.len() as u32;
                if story == body {
                    for drawing in pending.drain(..) {
                        extra.push(Run::new(
                            RunKind::Drawing { drawing },
                            m.b.current_defaults().run,
                        ));
                    }
                }
                let para = m.para(story, &text, extra);
                m.b.attach(path.clone(), pieces(para, 0..held)).unwrap();
            }
            _ => {}
        }
        paths.push(Some(path));
        stories.push(story);
    }
    if !pending.is_empty() {
        let runs = pending
            .drain(..)
            .map(|drawing| Run::new(RunKind::Drawing { drawing }, m.b.current_defaults().run))
            .collect();
        m.para(body, "", runs);
        m.unheld += 1;
    }
    m.end_section();
    let built = m.b.finish(&document);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    Source {
        doc: document,
        built,
        unheld: m.unheld,
        header_paras: m.header_paras,
        header_boxes: m.header_boxes,
    }
}

fn child_lists(block: &mut Block) -> Vec<&mut Vec<Block>> {
    match block {
        Block::BlockQuote(v) => vec![v],
        Block::Div(b) => vec![&mut b.1],
        Block::Figure(b) => {
            let (_, caption, body) = &mut **b;
            vec![&mut caption.long, body]
        }
        Block::BulletList(items) => items.iter_mut().collect(),
        Block::OrderedList(b) => b.1.iter_mut().collect(),
        Block::DefinitionList(items) => items.iter_mut().flat_map(|(_, d)| d.iter_mut()).collect(),
        Block::Table(t) => t
            .bodies
            .iter_mut()
            .flat_map(|b| b.body.iter_mut())
            .flat_map(|r| r.cells.iter_mut())
            .map(|c| &mut c.content)
            .collect(),
        Block::Para(inlines) => inlines
            .iter_mut()
            .filter_map(|i| match i {
                Inline::Note(v) => Some(v),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn visit(blocks: &mut Vec<Block>, count: &mut usize, f: &mut dyn FnMut(usize, &mut Vec<Block>)) {
    f(*count, blocks);
    *count += 1;
    for block in blocks.iter_mut() {
        for child in child_lists(block) {
            visit(child, count, f);
        }
    }
}

fn words_of(block: &mut Block) -> Option<&mut Vec<Inline>> {
    match block {
        Block::Para(i) | Block::Plain(i) => Some(i),
        Block::Header(h) => Some(&mut h.2),
        _ => None,
    }
}

fn edit_words(g: &mut Gen, block: &mut Block) {
    let word = WORDS[g.rng.below(WORDS.len())];
    if let Block::CodeBlock(b) = block {
        b.1 = format!("{} {word}", b.1).into();
        return;
    }
    let Some(inlines) = words_of(block) else {
        return;
    };
    let strs: Vec<usize> = (0..inlines.len())
        .filter(|&k| matches!(inlines[k], Inline::Str(_)))
        .collect();
    match (strs.is_empty(), g.rng.below(3)) {
        (false, 0) => inlines[strs[g.rng.below(strs.len())]] = Inline::Str(word.into()),
        (false, 1) if strs.len() > 1 => {
            let k = strs[g.rng.below(strs.len())];
            inlines.remove(k);
            if k < inlines.len() && inlines[k] == Inline::Space {
                inlines.remove(k);
            } else if k > 0 && inlines[k - 1] == Inline::Space {
                inlines.remove(k - 1);
            }
        }
        _ => {
            if !inlines.is_empty() {
                inlines.push(Inline::Space);
            }
            inlines.push(Inline::Str(word.into()));
        }
    }
}

fn mutate(g: &mut Gen, v: &mut Vec<Block>) {
    let n = v.len();
    if n == 0 {
        v.push(g.block(1));
        return;
    }
    let i = g.rng.below(n);
    match g.rng.below(14) {
        0 => {
            v.remove(i);
        }
        1 => {
            let block = g.block(1);
            v.insert(g.rng.below(n + 1), block);
        }
        2 => edit_words(g, &mut v[i]),
        3 => v.insert(i + 1, v[i].clone()),
        4 => {
            let block = v.remove(i);
            v.insert(g.rng.below(n), block);
        }
        5 => {
            if let Block::Para(inlines) = &v[i]
                && let Some(cut) = inlines.iter().position(|x| *x == Inline::Space)
            {
                let tail = inlines[cut + 1..].to_vec();
                let head = inlines[..cut].to_vec();
                v[i] = Block::Para(head);
                v.insert(i + 1, Block::Para(tail));
            }
        }
        6 => {
            if i + 1 < n
                && let (Block::Para(a), Block::Para(b)) = (&v[i], &v[i + 1])
            {
                let mut joined = a.clone();
                joined.push(Inline::Space);
                joined.extend(b.iter().cloned());
                v[i] = Block::Para(joined);
                v.remove(i + 1);
            }
        }
        7 => {
            let block = v.remove(i);
            v.insert(i, Block::Div(Box::new((Attr::default(), vec![block]))));
        }
        8 => {
            let inner = match &mut v[i] {
                Block::BlockQuote(c) => Some(std::mem::take(c)),
                Block::Div(b) => Some(std::mem::take(&mut b.1)),
                _ => None,
            };
            if let Some(inner) = inner {
                v.splice(i..=i, inner);
            }
        }
        9 => {
            if let Block::Para(inlines) = &v[i] {
                v[i] = Block::header(2, Attr::default(), inlines.clone());
            }
        }
        10 => {
            if let Block::Table(t) = &mut v[i] {
                let rows = &mut t.bodies[0].body;
                if rows.len() > 1 && g.rng.chance(50) {
                    rows.remove(g.rng.below(rows.len()));
                } else {
                    for row in rows.iter_mut() {
                        let cell = g.cell();
                        row.cells.insert(0, cell);
                    }
                }
            }
        }
        11 => match &mut v[i] {
            Block::BulletList(items) if items.len() > 1 => {
                items.remove(g.rng.below(items.len()));
            }
            Block::BulletList(items) => items.push(vec![g.leaf()]),
            _ => edit_words(g, &mut v[i]),
        },
        12 => {
            let gone = (n - i).min(1 + g.rng.below(2));
            v.drain(i..i + gone);
            for _ in 0..1 + g.rng.below(3) {
                let block = g.block(1);
                v.insert(i, block);
            }
        }
        _ => v[i] = g.block(1),
    }
}

fn filtered(g: &mut Gen, source: &Pandoc) -> Pandoc {
    let mut out = source.clone();
    for _ in 0..1 + g.rng.below(6) {
        let mut lists = 0;
        visit(&mut out.blocks, &mut lists, &mut |_, _| {});
        let pick = g.rng.below(lists);
        let mut count = 0;
        visit(&mut out.blocks, &mut count, &mut |k, v| {
            if k == pick {
                mutate(g, v);
            }
        });
    }
    match g.rng.below(6) {
        0 => {
            out.meta.0.remove("title");
        }
        1 => {
            let text = g.text();
            out.meta
                .0
                .insert("title".into(), MetaValue::MetaInlines(inlines(&text)));
        }
        _ => {}
    }
    out
}

fn check(src: &Source, linked: &Linked<'_, '_>, label: &str) {
    let nodes = linked.nodes();
    assert!(
        linked.warnings().is_empty(),
        "{label}: {:?}",
        linked.warnings()
    );
    let meta_start = nodes
        .iter()
        .position(|n| n.parent.is_none() && n.kind() == NodeKind::Meta)
        .unwrap_or(nodes.len());
    let mut top: Option<SectionId> = None;
    for (i, node) in nodes.iter().enumerate() {
        let ix = TreeIx::new(i as u32);
        let placed = linked
            .placed(ix)
            .unwrap_or_else(|| panic!("{label}: node {i} has no place"));
        let first = placed.at.sections.first;
        if i < meta_start {
            assert!(
                top.is_none_or(|t| first >= t),
                "{label}: section of node {i} goes back"
            );
            top = Some(first);
        }
        let Some(tokens) = node_tokens(node) else {
            continue;
        };
        let held = placed.format.source().is_some();
        let Some(inline) = linked.inline(ix) else {
            assert!(
                !held || node.kind() == NodeKind::Meta,
                "{label}: leaf {i} with a source has no inline link"
            );
            continue;
        };
        let mut next = 0;
        for span in inline.spans() {
            match span {
                InlineSpan::Kept { tree, .. } | InlineSpan::Typed { tree, .. } => {
                    assert_eq!(tree.start, next, "{label}: spans of leaf {i}");
                    assert!(tree.end > tree.start, "{label}: empty span of leaf {i}");
                    next = tree.end;
                }
                InlineSpan::SourceOnly { .. } => {}
            }
        }
        assert_eq!(
            next as usize,
            tokens.tokens().len(),
            "{label}: spans of leaf {i}"
        );
    }
    for ghost in linked.ghosts() {
        if let Content::Para { para } = ghost.content {
            assert!(
                !src.header_paras.contains(&para),
                "{label}: a header paragraph is a ghost"
            );
        }
        let size = match ghost.at.parent {
            None => nodes
                .iter()
                .filter(|n| n.parent.is_none() && n.slot == Slot::Top)
                .count(),
            Some(p) => tree::children(nodes, p.get())
                .filter(|&c| nodes[c as usize].slot == ghost.at.slot)
                .count(),
        };
        assert!(
            ghost.at.index as usize <= size,
            "{label}: ghost gap outside its slot"
        );
    }
    let mut blocks = Vec::new();
    let (mut ghosts, mut metas) = (0, 0);
    for step in linked.walk() {
        match step {
            Step::Block { ix, .. } => blocks.push(ix.get()),
            Step::Ghost { .. } => ghosts += 1,
            Step::Meta { .. } => metas += 1,
        }
    }
    let expect: Vec<u32> = (0..nodes.len() as u32)
        .filter(|&i| matches!(nodes[i as usize].node, NodeRef::Block(_)))
        .collect();
    assert_eq!(blocks, expect, "{label}: walk order");
    assert_eq!(ghosts, linked.ghosts().len(), "{label}: ghosts in the walk");
    assert_eq!(metas, linked.meta().len(), "{label}: meta in the walk");
    let scene = linked.scene();
    for k in 0..scene.sections().len() {
        let id = scene.section_id(k).unwrap();
        for drawn in linked.drawings(id) {
            assert!(
                !src.header_boxes.contains(&drawn.drawing),
                "{label}: a header text box is drawn"
            );
        }
    }
}

fn check_same(src: &Source, label: &str) {
    let linked = link(&src.built.scene, &src.doc, 1 << 30);
    check(src, &linked, label);
    for (i, node) in linked.nodes().iter().enumerate() {
        if !node.is_leaf() {
            continue;
        }
        let format = linked.placed(TreeIx::new(i as u32)).unwrap().format;
        assert!(
            matches!(format, Format::Unchanged { source } if source.index() == i),
            "{label}: leaf {i} is {format:?}"
        );
    }
    assert_eq!(linked.ghosts().len(), src.unheld, "{label}: ghosts");
}

#[test]
fn random_documents_keep_the_invariants_of_the_link() {
    for family in [Family::Docx, Family::Pptx, Family::Xlsx] {
        for seed in 0..150u64 {
            let mut g = Gen {
                rng: Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ family as u64),
                serial: 0,
            };
            let src = source(&mut g, family);
            check_same(&src, &format!("{family:?} {seed} same"));
            for round in 0..4 {
                let tree = filtered(&mut g, &src.doc);
                let linked = link(&src.built.scene, &tree, 1 << 30);
                check(&src, &linked, &format!("{family:?} {seed} {round}"));
            }
        }
    }
}
