use std::borrow::Cow;

use weavon_archive::xml::{XmlElement, XmlNode};
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue};
use weavon_plugin_kit::doc::{DocumentWriter, meta_text, push_word, push_words, trim_end, words};
use weavon_plugin_kit::read_all;
use weavon_plugin_kit::text::{can_look_up, split, upper_case};
use weavon_plugin_kit::work::{Kept, abandon, can_hold, check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, Input, Output, fueled, has_room, proceed};

use crate::meta::insert_values;
use crate::{MAX_INLINES, MAX_XML_BYTES, is_space, xml};

pub(crate) const ROOT: &str = "FinalDraft";
const IN_DIALOGUE: [&str; 3] = ["Parenthetical", "Dialogue", "Lyrics"];

fn class(text: &str) -> Attr {
    /// A text doubles its memory when it is full.
    const MEMORY_PER_BYTE: usize = 3;
    if !can_look_up(text) || !can_hold(text.len() * MEMORY_PER_BYTE) {
        return Attr::default();
    }
    let name: String = text
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    Attr::new("", vec![name.into()], Vec::new())
}

type Wrap = fn(Vec<Inline>) -> Inline;

const STYLES: [(&str, Wrap); 6] = [
    ("Bold", Inline::Strong),
    ("Italic", Inline::Emph),
    ("Underline", Inline::Underline),
    ("Strikeout", Inline::Strikeout),
    ("Superscript", Inline::Superscript),
    ("Subscript", Inline::Subscript),
];

#[derive(Debug, Clone, Copy, Default)]
struct Style {
    wraps: [bool; STYLES.len()],
    all_caps: bool,
}

impl Style {
    fn parse(text: &str) -> Style {
        const UNITS_PER_BYTE: u64 = 150;
        let mut style = Style::default();
        if !proceed(text.len() as u64 * UNITS_PER_BYTE) {
            return style;
        }
        for part in text.split('+').map(str::trim) {
            if part == "AllCaps" {
                style.all_caps = true;
            } else if let Some(index) = STYLES.iter().position(|(name, _)| *name == part) {
                style.wraps[index] = true;
            }
        }
        style
    }

    fn apply(self, inlines: Vec<Inline>) -> Vec<Inline> {
        STYLES
            .iter()
            .zip(self.wraps)
            .filter(|(_, wraps)| *wraps)
            .fold(inlines, |inner, ((_, wrap), _)| vec![wrap(inner)])
    }
}

fn push_space(inlines: &mut Vec<Inline>) -> Result<(), Failure> {
    match inlines.last() {
        None | Some(Inline::Space | Inline::LineBreak) => Ok(()),
        _ => push(inlines, Inline::Space),
    }
}

fn push_line_break(inlines: &mut Vec<Inline>) -> Result<(), Failure> {
    if matches!(inlines.last(), Some(Inline::Space)) {
        inlines.pop();
    }
    if inlines.is_empty() {
        return Ok(());
    }
    push(inlines, Inline::LineBreak)
}

fn push_line(inlines: &mut Vec<Inline>, style: Style, line: &str) -> Result<(), Failure> {
    if line.starts_with(is_space) {
        push_space(inlines)?;
    }
    let mut words = Vec::new();
    push_words(&mut words, line.trim_matches(is_space));
    if words.is_empty() {
        return Ok(());
    }
    let mut words = style.apply(words).into_iter();
    if let (Some(Inline::Str(last)), Some(Inline::Str(_))) =
        (inlines.last_mut(), words.as_slice().first())
        && let Some(Inline::Str(first)) = words.next()
    {
        push_word(last, &first);
    }
    if !has_room(inlines.try_reserve(words.len())) {
        abandon(words);
        return Err(Failure::Limit);
    }
    inlines.extend(words);
    if line.ends_with(is_space) {
        push_space(inlines)?;
    }
    Ok(())
}

/// The text of `run` with no text of its child elements.
fn text_of(run: &XmlElement) -> Result<Cow<'_, str>, Failure> {
    if let [XmlNode::Text(text)] = run.children.as_slice() {
        return Ok(Cow::Borrowed(text));
    }
    let mut all = String::new();
    for node in fueled(&run.children) {
        if let XmlNode::Text(text) = node {
            push_text(&mut all, text)?;
        }
    }
    Ok(Cow::Owned(all))
}

fn paragraph_inlines(paragraph: &XmlElement) -> Result<Vec<Inline>, Failure> {
    /// To find the lines of a text and the spaces at their ends.
    const UNITS_PER_BYTE: u64 = 50;
    let mut inlines = Kept::new(Vec::new());
    for run in xml::children(paragraph, "Text") {
        let mut text = text_of(run)?;
        let style = Style::parse(xml::attr(run, "Style").unwrap_or_default());
        check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
        if style.all_caps {
            text = Cow::Owned(upper_case(&text));
        }
        for (number, line) in split(&text, "\n").enumerate() {
            if number > 0 {
                push_line_break(&mut inlines)?;
            }
            push_line(&mut inlines, style, line.strip_suffix('\r').unwrap_or(line))?;
        }
        if inlines.len() > MAX_INLINES {
            return Err(Failure::Limit);
        }
    }
    trim_end(&mut inlines);
    Ok(Kept::into_inner(inlines))
}

fn kind(paragraph: &XmlElement) -> &str {
    xml::attr(paragraph, "Type").unwrap_or("General")
}

type Emit<'e> = dyn FnMut(Block) -> Result<(), Failure> + 'e;

fn end_dialogue(dialogue: &mut Option<Vec<Block>>, emit: &mut Emit<'_>) -> Result<(), Failure> {
    match dialogue.take() {
        Some(blocks) => emit(Block::div(class("dialogue"), blocks)),
        None => Ok(()),
    }
}

fn script(content: &XmlElement, emit: &mut Emit<'_>) -> Result<(), Failure> {
    let mut dialogue: Kept<Option<Vec<Block>>> = Kept::default();
    for element in xml::children(content, "Paragraph") {
        if let Some(dual) = xml::child(element, "DualDialogue") {
            end_dialogue(&mut dialogue, emit)?;
            let mut blocks = Kept::new(Vec::new());
            script(dual, &mut |block| push(&mut blocks, block))?;
            emit(Block::div(class("dual-dialogue"), Kept::into_inner(blocks)))?;
            continue;
        }
        let inlines = paragraph_inlines(element)?;
        if inlines.is_empty() {
            continue;
        }
        let kind = kind(element);
        if let (Some(blocks), true) = (dialogue.as_mut(), IN_DIALOGUE.contains(&kind)) {
            let block = match kind {
                "Dialogue" => Block::Para(inlines),
                other => Block::div(class(other), vec![Block::Plain(inlines)]),
            };
            push(blocks, block)?;
            continue;
        }
        end_dialogue(&mut dialogue, emit)?;
        match kind {
            "Character" => {
                *dialogue = Some(vec![Block::div(
                    class("character"),
                    vec![Block::Plain(inlines)],
                )]);
            }
            "Scene Heading" => {
                let number = xml::attr(element, "Number").map(str::trim);
                let attributes = number
                    .filter(|number| !number.is_empty())
                    .map(|number| vec![("number".into(), number.into())])
                    .unwrap_or_default();
                emit(Block::header(
                    2,
                    Attr::new("", Vec::new(), attributes),
                    inlines,
                ))?;
            }
            "Action" | "General" => emit(Block::Para(inlines))?,
            other => emit(Block::div(class(other), vec![Block::Para(inlines)]))?,
        }
    }
    end_dialogue(&mut dialogue, emit)
}

/// Adds the text of `inlines` to `text`, while the run has the fuel and the memory for it.
fn push_plain(text: &mut String, inlines: &[Inline]) {
    for inline in fueled(inlines) {
        let more = match inline {
            Inline::Str(word) => word.as_str(),
            Inline::Space | Inline::LineBreak => " ",
            Inline::Strong(inner)
            | Inline::Emph(inner)
            | Inline::Underline(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner) => {
                push_plain(text, inner);
                continue;
            }
            _ => continue,
        };
        if push_text(text, more).is_err() {
            break;
        }
    }
}

/// Tells whether the line after `text` is the name of an author.
fn is_marker(text: &str) -> bool {
    let text = text.trim();
    let end = text.len().checked_sub(3).and_then(|at| text.get(at..));
    text.eq_ignore_ascii_case("by") || end.is_some_and(|end| end.eq_ignore_ascii_case(" by"))
}

fn title_page(root: &XmlElement) -> Result<(Kept<Meta>, Kept<Vec<Block>>), Failure> {
    /// To look for the marker of an author some times.
    const UNITS_PER_BYTE: u64 = 80;
    let mut meta = Kept::new(Meta::default());
    let mut lines = Kept::new(Vec::new());
    let mut texts: Kept<Vec<String>> = Kept::default();
    let content = xml::child(root, "TitlePage").and_then(|page| xml::child(page, "Content"));
    for paragraph in content
        .into_iter()
        .flat_map(|content| xml::children(content, "Paragraph"))
    {
        let inlines = paragraph_inlines(paragraph)?;
        if !inlines.is_empty() {
            let mut text = String::new();
            push_plain(&mut text, &inlines);
            push(&mut lines, Block::Para(inlines))?;
            check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
            push(&mut texts, text)?;
        }
    }
    if let Some(title) = fueled(texts.iter()).find(|text| !is_marker(text)) {
        meta.insert("title", MetaValue::MetaInlines(words(title)));
    }
    let mut authors = Kept::new(Vec::new());
    for (index, text) in fueled(texts.iter()).enumerate() {
        let author = if is_marker(text) {
            let next = texts.get(index + 1).map(String::as_str);
            next.filter(|next| !is_marker(next))
        } else {
            let start = text.get(..3);
            start
                .filter(|start| start.eq_ignore_ascii_case("by "))
                .and_then(|_| text.get(3..))
        };
        if let Some(author) = author.and_then(meta_text) {
            push(&mut authors, author)?;
        }
    }
    insert_values(&mut meta, "author", Kept::into_inner(authors));
    let blocks = if lines.is_empty() {
        Vec::new()
    } else {
        vec![Block::div(class("title-page"), Kept::into_inner(lines))]
    };
    Ok((meta, Kept::new(blocks)))
}

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let bytes = read_all(input, MAX_XML_BYTES)?;
    let tree = match xml::parse(&bytes) {
        Ok(tree) => tree,
        Err(_) if !xml::has_start_tag(&bytes, ROOT)? => return Err(Failure::UnknownFormat),
        Err(failure) => return Err(failure),
    };
    drop(bytes);
    let root = tree.root();
    if root.name.local != ROOT {
        return Err(Failure::UnknownFormat);
    }
    let (meta, title_blocks) = title_page(root)?;
    let mut doc = DocumentWriter::start(output, meta)?;
    doc.blocks(Kept::into_inner(title_blocks))?;
    if let Some(content) = xml::child(root, "Content") {
        script(content, &mut |block| doc.block(block))?;
    }
    doc.finish()
}
