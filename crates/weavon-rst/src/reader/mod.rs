mod blocks;
mod date;
mod directives;
mod inlines;
mod postprocess;
mod tables;

use crate::gather::Gather as _;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::CrateResult as Result;
use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::shared::{IdentifierSet, IntoText as _};
use weavon_core::{Context, Error, Extension, ReaderOptions, SourcePos, Sources};

type Options = Vec<(String, String)>;

#[derive(Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    source: &'a str,
    number: u32,
    column: u32,
}

impl<'a> Line<'a> {
    fn with(self, text: &'a str) -> Self {
        Self { text, ..self }
    }

    fn cut(self, bytes: usize) -> Self {
        Self {
            text: self.text.get(bytes..).unwrap_or_default(),
            column: self
                .column
                .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)),
            ..self
        }
    }

    fn pos(self) -> SourcePos {
        SourcePos::new(self.source, self.number, self.column)
    }

    fn indent(self) -> usize {
        self.text
            .as_bytes()
            .iter()
            .position(|&b| b != b' ')
            .unwrap_or(self.text.len())
    }

    fn indent_capped(self, limit: usize) -> usize {
        let bytes = self.text.as_bytes();
        let end = limit.min(bytes.len());
        bytes[..end].iter().position(|&b| b != b' ').unwrap_or(end)
    }

    fn blank(self) -> bool {
        let bytes = self.text.as_bytes();
        let Some(first) = bytes.iter().position(|&b| b != b' ' && b != b'\t') else {
            return true;
        };
        if bytes[first].is_ascii() && !bytes[first].is_ascii_whitespace() {
            return false;
        }
        weavon_core::shared::str_from(self.text, first)
            .trim()
            .is_empty()
    }
}

fn lines<'a>(text: &'a str, source: &'a str, start: u32) -> impl Iterator<Item = Line<'a>> {
    text.lines().enumerate().map(move |(i, text)| Line {
        text: text.trim_end_matches('\r'),
        source,
        number: start.saturating_add(u32::try_from(i).unwrap_or(u32::MAX)),
        column: 1,
    })
}

fn expand_tabs(text: &str, stop: i64) -> Cow<'_, str> {
    let stop = usize::try_from(stop).unwrap_or(4).clamp(1, 256);
    if !text.contains('\t') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                out.extend(std::iter::repeat_n(' ', stop - column));
                column = 0;
            }
            '\n' => {
                out.push(c);
                column = 0;
            }
            _ => {
                out.push(c);
                column = (column + 1) % stop;
            }
        }
    }
    Cow::Owned(out)
}

#[derive(Clone)]
enum TargetDef {
    Url(String),
    Indirect(String),
}

#[derive(Clone)]
enum Reference {
    Link(String, Vec<Inline>),
    Anonymous(Vec<Inline>),
    Note(String),
    Substitution(String, bool),
}

#[derive(Clone)]
struct Role {
    base: String,
    fields: Options,
}

struct IncludeFrame {
    name: String,
    path_key: PathBuf,
    source: String,
    pos: SourcePos,
}

struct NameIndex(HashMap<weavon_ast::Text, usize>);

impl NameIndex {
    fn new() -> Self {
        Self(HashMap::new())
    }

    #[inline(never)]
    fn slot(&mut self, key: String, next: usize) -> Option<usize> {
        if let Some(&existing) = self.0.get(key.as_str()) {
            Some(existing)
        } else {
            self.0.insert(key.into(), next);
            None
        }
    }

    #[inline(never)]
    fn get(&self, key: &str) -> Option<usize> {
        self.0.get(key).copied()
    }
}

struct NameMap<V> {
    index: NameIndex,
    values: Vec<V>,
}

impl<V> NameMap<V> {
    fn new() -> Self {
        Self {
            index: NameIndex::new(),
            values: Vec::new(),
        }
    }

    #[inline(never)]
    fn insert(&mut self, key: String, value: V) {
        if let Some(existing) = self.index.slot(key, self.values.len())
            && let Some(slot) = self.values.get_mut(existing)
        {
            *slot = value;
        } else {
            self.values.push(value);
        }
    }

    fn get(&self, key: &str) -> Option<&V> {
        self.values.get(self.index.get(key)?)
    }
}

struct Parser<'a> {
    options: &'a ReaderOptions,
    context: &'a mut Context,
    adornments: Vec<(char, bool)>,
    ids: IdentifierSet,
    targets: NameMap<TargetDef>,
    anonymous: VecDeque<TargetDef>,
    substitutions: NameMap<Vec<Block>>,
    notes: NameMap<Vec<Block>>,
    auto_notes: [VecDeque<Vec<Block>>; 2],
    citations: Vec<(String, Vec<Block>)>,
    roles: Vec<(String, Role)>,
    default_role: String,
    highlight: Option<String>,
    end_pos: SourcePos,
    references: Vec<(Option<Reference>, SourcePos)>,
    include_stack: Vec<IncludeFrame>,
    working_dir: PathBuf,
    file_cache: Vec<(PathBuf, (Rc<str>, usize))>,
    cached_bytes: usize,
    bytes: u64,
    cells: usize,
    has_field_div: bool,
}

fn key(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !key.is_empty() {
            key.push(' ');
        }
        key.push_str(word);
    }
    if key.is_ascii() {
        key.make_ascii_lowercase();
        return key;
    }
    key.to_lowercase()
}

fn attr(id: impl Into<weavon_ast::Text>, classes: &[&str]) -> weavon_ast::Attr {
    attr_inner(id.into(), classes)
}

#[inline(never)]
fn attr_inner(id: weavon_ast::Text, classes: &[&str]) -> weavon_ast::Attr {
    weavon_ast::Attr::new(
        id,
        classes
            .iter()
            .map(|&c| weavon_core::shared::text_from(c))
            .gather(),
        Vec::new(),
    )
}

fn str_inline(text: impl Into<weavon_ast::Text>) -> Inline {
    Inline::Str(text.into())
}

fn too_large() -> Error {
    crate::parse_err("The reStructuredText input exceeds the byte limit.")
}

impl Parser<'_> {
    fn check_depth(&self, depth: usize) -> Result<()> {
        if depth >= self.context.limits.max_nesting_depth.min(128) {
            return Err(crate::BoxError::from(Error::Parse(
                weavon_core::shared::text_from(
                    "The reStructuredText document is nested too deeply.",
                ),
            )));
        }
        Ok(())
    }

    fn enabled(&self, extension: Extension) -> bool {
        self.options.extensions.contains(extension)
    }

    fn reference(&mut self, reference: Reference, _pos: &SourcePos) -> Inline {
        let index = self.references.len();
        self.references
            .push((Some(reference), self.end_pos.clone()));
        Inline::span(
            attr(crate::u64_str(index as u64), &["\0rst-reference"]),
            Vec::new(),
        )
    }
}

pub(super) fn read(
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let bytes = sources.0.iter().fold(0_u64, |total, source| {
        total.saturating_add(source.text.len() as u64)
    });
    if bytes > context.limits.max_input_size {
        return Err(crate::BoxError::from(too_large()));
    }

    let expanded: Vec<_> = sources
        .0
        .iter()
        .map(|s| expand_tabs(&s.text, options.tab_stop))
        .collect();
    let mut input = Vec::new();
    for (source, text) in sources.0.iter().zip(&expanded) {
        input.extend(lines(text, &source.name, 1));
        input.push(Line {
            text: "",
            source: &source.name,
            number: 0,
            column: 1,
        });
    }

    let end_pos = input
        .iter()
        .rev()
        .find(|line| line.number != 0)
        .map_or_else(SourcePos::default, |l| {
            SourcePos::new(l.source, l.number.saturating_add(2), 1)
        });
    let working_dir = PathBuf::from(context.host().working_directory().unwrap_or_default());
    let mut parser = Parser {
        options,
        context,
        bytes,
        cells: 0,
        has_field_div: false,
        adornments: Vec::new(),
        ids: IdentifierSet::new(),
        targets: NameMap::new(),
        anonymous: VecDeque::new(),
        substitutions: NameMap::new(),
        notes: NameMap::new(),
        auto_notes: [VecDeque::new(), VecDeque::new()],
        citations: Vec::new(),
        roles: Vec::new(),
        highlight: None,
        end_pos,
        default_role: "title-reference".into(),
        references: Vec::new(),
        include_stack: Vec::new(),
        working_dir,
        file_cache: Vec::new(),
        cached_bytes: 0,
    };
    let blocks = parser.blocks(&input, 0)?;
    parser.finish(blocks)
}

fn include_loop(source: &str, pos: &SourcePos) -> Error {
    Error::Parse(
        crate::concat_slices(&[
            "Include file loop at ",
            &weavon_ast::json::show_string(source),
            " (line ",
            &crate::u64_str(u64::from(pos.line)),
            ", column ",
            &crate::u64_str(u64::from(pos.column)),
            ")",
        ])
        .into_text(),
    )
}

fn resolve_include_source(source: &str, arg: &str) -> String {
    let arg_path = Path::new(arg);
    let is_abs = arg.starts_with('/') || arg_path.is_absolute();
    let keep_backslash = source.contains('\\') || arg.contains('\\');
    let joined = if is_abs {
        arg_path.to_path_buf()
    } else {
        let parent = Path::new(source).parent().unwrap_or_else(|| Path::new(""));
        parent.join(arg_path)
    };
    let normalized = normalize_path(&joined);
    if keep_backslash {
        normalized.to_string_lossy().into_owned()
    } else {
        normalized.to_string_lossy().replace('\\', "/")
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out
}
