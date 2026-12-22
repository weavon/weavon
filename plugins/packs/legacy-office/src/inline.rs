use std::rc::Rc;

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_plugin_kit::doc::{push_words, trim_end};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Script {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) script: Script,
}

#[derive(Debug)]
enum Content {
    Text(String),
    LineBreak,
    Note(Vec<Block>),
    Anchor(Rc<str>),
}

#[derive(Debug)]
struct Run {
    content: Content,
    style: Style,
    link: Option<Rc<str>>,
}

#[derive(Debug, Default)]
pub(crate) struct Runs(Vec<Run>);

impl Runs {
    pub(crate) fn push(&mut self, ch: char, style: Style, link: Option<&Rc<str>>) {
        self.push_str(ch.encode_utf8(&mut [0; 4]), style, link);
    }

    pub(crate) fn push_str(&mut self, text: &str, style: Style, link: Option<&Rc<str>>) {
        if text.is_empty() {
            return;
        }
        if let Some(Run {
            content: Content::Text(last),
            style: last_style,
            link: last_link,
        }) = self.0.last_mut()
            && *last_style == style
            && last_link.as_ref() == link
        {
            last.push_str(text);
            return;
        }
        self.0.push(Run {
            content: Content::Text(text.into()),
            style,
            link: link.cloned(),
        });
    }

    pub(crate) fn line_break(&mut self, link: Option<&Rc<str>>) {
        self.0.push(Run {
            content: Content::LineBreak,
            style: Style::default(),
            link: link.cloned(),
        });
    }

    pub(crate) fn note(&mut self, blocks: Vec<Block>) {
        self.0.push(Run {
            content: Content::Note(blocks),
            style: Style::default(),
            link: None,
        });
    }

    pub(crate) fn anchor(&mut self, id: Rc<str>) {
        self.0.push(Run {
            content: Content::Anchor(id),
            style: Style::default(),
            link: None,
        });
    }

    pub(crate) fn into_inlines(self) -> Vec<Inline> {
        let mut inlines = Vec::new();
        let mut runs = self.0.into_iter().peekable();
        while let Some(run) = runs.next() {
            let Some(url) = run.link.clone() else {
                push_run(&mut inlines, run);
                continue;
            };
            let leading_space = starts_with_space(&run.content);
            let mut inner = Vec::new();
            push_run(&mut inner, run);
            while let Some(run) = runs.next_if(|run| run.link.as_ref() == Some(&url)) {
                push_run(&mut inner, run);
            }
            push_wrapped(&mut inlines, leading_space, inner, |inner| {
                let target = Target {
                    url: (*url).into(),
                    title: "".into(),
                };
                Inline::link(Attr::default(), inner, target)
            });
        }
        trim_end(&mut inlines);
        inlines
    }
}

fn starts_with_space(content: &Content) -> bool {
    matches!(content, Content::Text(text) if text.starts_with([' ', '\t']))
}

fn push_wrapped(
    out: &mut Vec<Inline>,
    leading_space: bool,
    mut inner: Vec<Inline>,
    wrap: impl FnOnce(Vec<Inline>) -> Inline,
) {
    let trailing_space = matches!(inner.last(), Some(Inline::Space));
    if trailing_space {
        inner.pop();
    }
    if leading_space {
        push_words(out, " ");
    }
    if !inner.is_empty() {
        out.push(wrap(inner));
    }
    if trailing_space {
        push_words(out, " ");
    }
}

fn push_run(out: &mut Vec<Inline>, run: Run) {
    match run.content {
        Content::LineBreak => {
            trim_end(out);
            out.push(Inline::LineBreak);
        }
        Content::Note(blocks) => out.push(Inline::Note(blocks)),
        Content::Anchor(id) => {
            let attr = Attr::new(&*id, vec!["anchor".into()], Vec::new());
            out.push(Inline::span(attr, Vec::new()));
        }
        Content::Text(ref text) if run.style == Style::default() => push_words(out, text),
        Content::Text(ref text) => {
            let mut inner = Vec::new();
            push_words(&mut inner, text);
            let leading_space = starts_with_space(&run.content);
            push_wrapped(out, leading_space, inner, |inner| styled(run.style, inner));
        }
    }
}

fn styled(style: Style, inner: Vec<Inline>) -> Inline {
    let script = match style.script {
        Script::Baseline => None,
        Script::Superscript => Some(Inline::Superscript as fn(Vec<Inline>) -> Inline),
        Script::Subscript => Some(Inline::Subscript as fn(Vec<Inline>) -> Inline),
    };
    let wrappers = [
        script,
        style.underline.then_some(Inline::Underline as _),
        style.italic.then_some(Inline::Emph as _),
        style.bold.then_some(Inline::Strong as _),
        style.strike.then_some(Inline::Strikeout as _),
    ];
    let mut inlines = inner;
    for wrap in wrappers.into_iter().flatten() {
        inlines = vec![wrap(inlines)];
    }
    inlines.pop().unwrap_or(Inline::Space)
}
