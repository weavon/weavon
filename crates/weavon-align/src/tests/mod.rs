mod cases;
mod containers;
mod docx;
mod generator;
mod parts;
mod scale;

use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_scene::tree::TreePath;
use weavon_scene::*;

use crate::{Format, Linked, StoryRef, StorySpan, TreeIx, link};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Para,
    Heading(i64),
    Code,
    Rule,
}

#[derive(Debug, Clone)]
pub(super) struct S {
    pub(super) text: String,
    pub(super) sec: usize,
    pub(super) boxed: Option<usize>,
    pub(super) kind: Kind,
}

pub(super) fn p(text: &str) -> S {
    S {
        text: text.into(),
        sec: 0,
        boxed: None,
        kind: Kind::Para,
    }
}

impl S {
    pub(super) fn sec(mut self, sec: usize) -> Self {
        self.sec = sec;
        self
    }

    pub(super) fn boxed(mut self, k: usize) -> Self {
        self.boxed = Some(k);
        self
    }

    pub(super) fn heading(mut self, level: i64) -> Self {
        self.kind = Kind::Heading(level);
        self
    }

    pub(super) fn code(mut self) -> Self {
        self.kind = Kind::Code;
        self
    }

    pub(super) fn rule(mut self) -> Self {
        self.kind = Kind::Rule;
        self
    }
}

pub(super) fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(word.into()));
    }
    out
}

pub(super) fn block(s: &S) -> Block {
    match s.kind {
        Kind::Para => Block::Para(inlines(&s.text)),
        Kind::Heading(level) => Block::header(level, Attr::default(), inlines(&s.text)),
        Kind::Code => Block::CodeBlock(Box::new((Attr::default(), s.text.as_str().into()))),
        Kind::Rule => Block::HorizontalRule,
    }
}

pub(super) fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

pub(super) fn tree(blocks: &[S]) -> Pandoc {
    doc(blocks.iter().map(block).collect())
}

pub(super) fn builder() -> SceneBuilder {
    SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 30)
}

pub(super) fn text_run(b: &SceneBuilder, text: &str) -> Run {
    Run::new(
        RunKind::Text { text: text.into() },
        b.current_defaults().run,
    )
}

pub(super) fn para_of(b: &mut SceneBuilder, story: StoryId, runs: Vec<Run>) -> ParaId {
    let d = b.current_defaults();
    let mut para = Paragraph::new(d.para, d.run);
    para.runs = runs;
    b.para(story, para).unwrap()
}

pub(super) fn pieces(para: ParaId, runs: std::ops::Range<u32>) -> Attach {
    Attach::Paras {
        pieces: NonEmpty::one(ParaPiece::new(para, runs)),
    }
}

pub(super) fn word_section() -> Section {
    Section::new(SectionKind::Word {
        section: Box::default(),
    })
}

pub(super) fn floating_box(b: &mut SceneBuilder, owner: StoryId) -> (DrawingId, StoryId) {
    let content = DrawingContent::TextBox {
        format: TextBoxFormat::default(),
    };
    let placement = DrawingPlacement::Floating {
        floating: Floating::default(),
    };
    let (id, story) = b
        .drawing(owner, Drawing::new(placement, Extent::default(), content))
        .unwrap();
    (id, story.unwrap())
}

pub(super) struct Fixture {
    pub(super) built: Built,
    pub(super) texts: Vec<String>,
    pub(super) boxes: Vec<DrawingId>,
}

pub(super) fn source(blocks: &[S]) -> Fixture {
    let mut b = builder();
    let body = b.body();
    let count = blocks
        .iter()
        .filter_map(|s| s.boxed)
        .max()
        .map_or(0, |k| k + 1);
    let boxes: Vec<(DrawingId, StoryId)> = (0..count).map(|_| floating_box(&mut b, body)).collect();
    let mut anchors: Vec<Vec<DrawingId>> = vec![Vec::new(); blocks.len()];
    for (k, &(id, _)) in boxes.iter().enumerate() {
        let first = blocks.iter().position(|s| s.boxed == Some(k)).unwrap_or(0);
        let anchor = (0..first)
            .rev()
            .chain(first..blocks.len())
            .find(|&i| blocks[i].boxed.is_none())
            .unwrap_or(0);
        anchors[anchor].push(id);
    }
    let mut sec = 0;
    for (i, s) in blocks.iter().enumerate() {
        let story = match s.boxed {
            Some(k) => boxes[k].1,
            None => {
                while sec < s.sec {
                    b.end_section(word_section()).unwrap();
                    sec += 1;
                }
                body
            }
        };
        let mut runs = Vec::new();
        if s.kind != Kind::Rule && !s.text.is_empty() {
            runs.push(text_run(&b, &s.text));
        }
        let text_runs = runs.len() as u32;
        for &drawing in &anchors[i] {
            runs.push(Run::new(
                RunKind::Drawing { drawing },
                b.current_defaults().run,
            ));
        }
        let para = para_of(&mut b, story, runs);
        b.attach(TreePath::top(i as u32), pieces(para, 0..text_runs))
            .unwrap();
    }
    let last = blocks.iter().map(|s| s.sec).max().unwrap_or(0);
    while sec <= last {
        b.end_section(word_section()).unwrap();
        sec += 1;
    }
    let doc = tree(blocks);
    let built = b.finish(&doc);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    Fixture {
        built,
        texts: blocks.iter().map(|s| s.text.clone()).collect(),
        boxes: boxes.iter().map(|&(id, _)| id).collect(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Res {
    pub(super) text: String,
    pub(super) kind: &'static str,
    pub(super) fmt: String,
    pub(super) sec: usize,
    pub(super) story: String,
}

impl Fixture {
    pub(super) fn section_index(&self, id: SectionId) -> usize {
        (0..self.built.scene.sections().len())
            .find(|&k| self.built.scene.section_id(k) == Some(id))
            .unwrap_or(usize::MAX)
    }

    pub(super) fn story_name(&self, story: StorySpan) -> String {
        match story {
            StorySpan::One {
                story: StoryRef::Body,
            } => "body".into(),
            StorySpan::One {
                story: StoryRef::TextBox { drawing },
            } => format!(
                "box{}",
                self.boxes.iter().position(|&d| d == drawing).unwrap_or(99)
            ),
            _ => "mixed".into(),
        }
    }

    pub(super) fn fmt_name(&self, format: Format) -> (&'static str, String) {
        match format {
            Format::Unchanged { source } => ("Unchanged", self.texts[source.index()].clone()),
            Format::Edited { source } => ("Edited", self.texts[source.index()].clone()),
            Format::New { .. } => ("New", "-".into()),
        }
    }

    pub(super) fn rows(&self, linked: &Linked<'_, '_>) -> Vec<Res> {
        let mut out = Vec::new();
        for (i, node) in linked.nodes().iter().enumerate() {
            if node.parent.is_some() {
                continue;
            }
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            let (kind, fmt) = self.fmt_name(placed.format);
            let text = match node.inlines() {
                Some(inlines) => crate::tests::plain(inlines),
                None => "HR".into(),
            };
            out.push(Res {
                text,
                kind,
                fmt,
                sec: self.section_index(placed.at.sections.first),
                story: self.story_name(placed.at.stories),
            });
        }
        out
    }
}

pub(super) fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Str(s) => out.push_str(s),
            Inline::Space => out.push(' '),
            _ => {}
        }
    }
    out
}

pub(super) fn run(src: &[S], tree_blocks: &[S]) -> Vec<Res> {
    let fixture = source(src);
    let filtered = tree(tree_blocks);
    let linked = link(&fixture.built.scene, &filtered, 1 << 30);
    fixture.rows(&linked)
}

pub(super) fn fmts(rows: &[Res]) -> Vec<String> {
    rows.iter().map(|r| r.fmt.clone()).collect()
}
