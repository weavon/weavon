use weavon_ast::{Inline, Meta, MetaValue};
use weavon_core::DecodedText;
use weavon_plugin_kit::doc::{code, copy, push_words, trim_end, words};
use weavon_plugin_kit::text::{self, find, split, split_once};
use weavon_plugin_kit::work::{Kept, check_fuel, for_each, push, push_text};
use weavon_plugin_sdk::{Failure, Output, fueled, has_room};

use crate::charset;
use crate::page::{Page, cell, code_cell, join_lines};

const HEAD: [&str; 6] = [
    "Context",
    "Source",
    "Translation",
    "State",
    "Notes",
    "References",
];

/// The value of the header field `Project-Id-Version` in a new template.
const EMPTY_TITLE: &str = "PACKAGE VERSION";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    Domain,
    Context,
    Source,
    Plural,
    Translation,
    /// The source text before a change, after the mark `#|`.
    Previous,
}

#[derive(Default)]
struct Message {
    context: String,
    source: Option<String>,
    plural: String,
    translations: Vec<String>,
    previous: String,
    comments: Vec<String>,
    references: Vec<String>,
    flags: Vec<String>,
    is_obsolete: bool,
}

struct Reader {
    messages: Vec<Message>,
    message: Message,
    field: Field,
}

fn keyword(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '[' | ']')))
        .unwrap_or(text.len());
    text.split_at(end)
}

impl Reader {
    fn line(&mut self, line: &str) -> Result<(), Failure> {
        let mut line = line.trim();
        if let Some(rest) = line.strip_prefix("#~") {
            line = rest.trim_start();
            if !line.starts_with('"') && !line.starts_with("msgstr") {
                self.finish_translated()?;
            }
            self.message.is_obsolete = true;
            if let Some(previous) = line.strip_prefix('|') {
                return self.previous(previous);
            }
        } else if let Some(comment) = line.strip_prefix('#') {
            self.finish_translated()?;
            return self.comment(comment);
        }
        if line.is_empty() {
            return Ok(());
        }
        if line.starts_with('"') {
            return self.string(line);
        }
        let (word, rest) = keyword(line);
        self.start(word)?;
        self.string(rest.trim_start())
    }

    fn finish_translated(&mut self) -> Result<(), Failure> {
        if self.message.translations.is_empty() {
            return Ok(());
        }
        self.finish()
    }

    fn finish(&mut self) -> Result<(), Failure> {
        let message = Kept::new(std::mem::take(&mut self.message));
        self.field = Field::None;
        match (&message.source, message.translations.is_empty()) {
            (Some(_), false) => push(&mut self.messages, Kept::into_inner(message)),
            (None, true) if message.context.is_empty() => Ok(()),
            _ => Err(Failure::Malformed),
        }
    }

    fn comment(&mut self, comment: &str) -> Result<(), Failure> {
        let mark = comment.chars().next();
        let text = comment.get(1..).unwrap_or_default().trim();
        let message = &mut self.message;
        match mark {
            Some('|') => self.previous(text),
            Some(':') => for_each(fueled(text.split_whitespace()), |reference| {
                push(&mut message.references, copy(reference))
            }),
            Some(',' | '=') => for_each(fueled(text.split(',')), |flag| {
                push(&mut message.flags, copy(flag.trim()))
            }),
            Some('.') => push(&mut message.comments, copy(text)),
            _ => push(&mut message.comments, copy(comment.trim())),
        }
    }

    fn previous(&mut self, line: &str) -> Result<(), Failure> {
        let line = line.trim_start();
        if line.starts_with('"') {
            self.field = Field::Previous;
            return self.string(line);
        }
        let (word, rest) = keyword(line);
        if word == "msgid" {
            self.field = Field::Previous;
            return self.string(rest.trim_start());
        }
        Ok(())
    }

    fn start(&mut self, word: &str) -> Result<(), Failure> {
        let message = &self.message;
        self.field = match word {
            "domain" => Field::Domain,
            "msgctxt" | "msgid" => {
                self.finish_translated()?;
                if self.message.source.is_some() {
                    return Err(Failure::Malformed);
                }
                if word == "msgid" {
                    self.message.source = Some(String::new());
                    Field::Source
                } else {
                    Field::Context
                }
            }
            "msgid_plural" if message.source.is_some() && message.translations.is_empty() => {
                Field::Plural
            }
            _ if word.starts_with("msgstr") && message.source.is_some() => {
                let next = format!("msgstr[{}]", message.translations.len());
                if word != next && (word != "msgstr" || !message.translations.is_empty()) {
                    return Err(Failure::Malformed);
                }
                push(&mut self.message.translations, String::new())?;
                Field::Translation
            }
            _ => return Err(Failure::Malformed),
        };
        Ok(())
    }

    fn string(&mut self, text: &str) -> Result<(), Failure> {
        let message = &mut self.message;
        let mut domain = String::new();
        let field = match self.field {
            Field::None => return Err(Failure::Malformed),
            Field::Domain => &mut domain,
            Field::Context => &mut message.context,
            Field::Source => message.source.as_mut().ok_or(Failure::Malformed)?,
            Field::Plural => &mut message.plural,
            Field::Translation => message.translations.last_mut().ok_or(Failure::Malformed)?,
            Field::Previous => &mut message.previous,
        };
        let mut rest = text;
        if rest.is_empty() {
            return Err(Failure::Malformed);
        }
        // A string without its escapes is not longer than the text.
        if !has_room(field.try_reserve(text.len())) {
            return Err(Failure::Limit);
        }
        while !rest.is_empty() {
            let string = rest.strip_prefix('"').ok_or(Failure::Malformed)?;
            rest = push_string(field, string)?.trim_start();
        }
        Ok(())
    }
}

fn push_string<'t>(out: &mut String, text: &'t str) -> Result<&'t str, Failure> {
    let mut rest = text;
    loop {
        let end = rest.find(['"', '\\']).ok_or(Failure::Malformed)?;
        let (plain, mark) = rest.split_at(end);
        out.push_str(plain);
        let Some(escape) = mark.strip_prefix('\\') else {
            return Ok(mark.get(1..).unwrap_or_default());
        };
        let escaped = escape.chars().next().ok_or(Failure::Malformed)?;
        if matches!(escaped, '0'..='7' | 'x') {
            check_fuel(0)?;
            rest = push_bytes(out, mark)?;
            continue;
        }
        rest = escape.get(escaped.len_utf8()..).unwrap_or_default();
        match escaped {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'a' | 'b' | 'f' | 'r' | 'v' => out.push(' '),
            other => out.push(other),
        }
    }
}

/// The escapes `\303\251` are the two UTF-8 bytes of one character, so this
/// function decodes adjacent numeric escapes together.
fn push_bytes<'t>(out: &mut String, text: &'t str) -> Result<&'t str, Failure> {
    let mut bytes = Vec::new();
    let mut rest = text;
    while let Some(escape) = rest.strip_prefix('\\') {
        let (digits, radix, max_len) = match escape.strip_prefix('x') {
            Some(digits) => (digits, 16, 2),
            None if escape.starts_with(|c: char| c.is_digit(8)) => (escape, 8, 3),
            None => break,
        };
        let digit_count = digits.chars().take(max_len);
        let digit_count = digit_count.take_while(|c| c.is_digit(radix)).count();
        let (number, after) = digits.split_at(digit_count);
        let byte = u8::from_str_radix(number, radix).map_err(|_| Failure::Malformed)?;
        push(&mut bytes, byte)?;
        rest = after;
    }
    match String::from_utf8(bytes) {
        Ok(text) => out.push_str(&text),
        Err(error) => out.extend(error.into_bytes().into_iter().map(char::from)),
    }
    Ok(rest)
}

fn is_po(text: &str) -> bool {
    let is_blank = |line: &&str| line.is_empty() || line.starts_with('#');
    if find(text, "#~ msgid").is_some() {
        return true;
    }
    let mut lines = text::lines(text).map(str::trim);
    let first = lines.find(|line| !is_blank(line)).unwrap_or_default();
    matches!(keyword(first).0, "msgid" | "msgctxt" | "domain")
}

/// The names and the values of the fields of `header`, while the run has fuel.
fn header_fields(header: &str) -> impl Iterator<Item = (&str, &str)> {
    text::lines(header).filter_map(|line| split_once(line, ":"))
}

fn header_field<'h>(header: &'h str, name: &str) -> &'h str {
    let mut fields = header_fields(header);
    let field = fields.find(|(field, _)| field.eq_ignore_ascii_case(name));
    field.map_or("", |(_, value)| value.trim())
}

/// The fuel to read one byte of a line, which can be an escape or a reference.
const UNITS_PER_LINE_BYTE: u64 = 200;
/// The fuel to find the header and to count the translated messages.
const UNITS_PER_MESSAGE: u64 = 150;
const UNITS_PER_BYTE: u64 = 70;

pub(crate) fn write(decoded: &DecodedText, output: &mut Output) -> Result<(), Failure> {
    let text = decoded.text.as_str();
    check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
    if !is_po(text) {
        return Err(Failure::UnknownFormat);
    }
    let mut reader = Kept::new(Reader {
        messages: Vec::new(),
        message: Message::default(),
        field: Field::None,
    });
    for line in text::lines(text) {
        check_fuel(line.len() as u64 * UNITS_PER_LINE_BYTE)?;
        reader.line(line)?;
    }
    reader.finish()?;
    let mut messages = Kept::new(Kept::into_inner(reader).messages);
    check_fuel(messages.len() as u64 * UNITS_PER_MESSAGE)?;
    let is_header = |message: &Message| {
        message.source.as_deref() == Some("") && message.context.is_empty() && !message.is_obsolete
    };
    let header = messages.iter().position(is_header);
    let header = Kept::new(header.map(|at| messages.remove(at)).unwrap_or_default());
    let mut fields = String::new();
    for text in fueled(&header.translations) {
        push_text(&mut fields, text)?;
    }
    let content_type = header_field(&fields, "Content-Type");
    let charset = content_type.split_once("charset=");
    charset::check(decoded, charset.map_or("", |(_, charset)| charset.trim()))?;
    let mut meta = Kept::new(Meta::default());
    let title = header_field(&fields, "Project-Id-Version");
    if !title.is_empty() && title != EMPTY_TITLE {
        meta.insert("title", MetaValue::MetaInlines(words(title)));
    }
    let mut page = Page::start(output, meta)?;
    let comments = fueled(&header.comments);
    page.para(join_lines(comments.map(|line| words(line))))?;
    let count = messages.iter().filter(|message| !message.is_obsolete);
    let count = count.count().to_string();
    let translated = messages.iter().filter(|message| message.is_translated());
    let translated = translated.count().to_string();
    let counts = [
        ("Messages", words(&count)),
        ("Translated messages", words(&translated)),
    ];
    let fields = header_fields(&fields).map(|(name, value)| (name, words(value)));
    page.facts(fields.chain(counts))?;
    let rows = messages.iter().map(|message| {
        let sources = [
            message.source.as_deref().unwrap_or_default(),
            &message.plural,
        ];
        vec![
            code_cell(&message.context),
            cell(join_lines(sources.map(lines))),
            cell(join_lines(
                fueled(&message.translations).map(|text| lines(text)),
            )),
            cell(words(message.state())),
            cell(join_lines(message.notes())),
            cell(message.references()),
        ]
    });
    page.table(&HEAD, rows)?;
    page.finish()
}

fn lines(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for (index, line) in split(text, "\n").enumerate() {
        if index > 0 {
            trim_end_spaces(&mut inlines);
            if push(&mut inlines, Inline::LineBreak).is_err() {
                break;
            }
        }
        push_words(&mut inlines, line);
    }
    trim_end(&mut inlines);
    inlines
}

fn trim_end_spaces(inlines: &mut Vec<Inline>) {
    if matches!(inlines.last(), Some(Inline::Space)) {
        inlines.pop();
    }
}

impl Message {
    fn is_fuzzy(&self) -> bool {
        self.flags.iter().any(|flag| flag == "fuzzy")
    }

    fn is_translated(&self) -> bool {
        !self.is_obsolete
            && !self.is_fuzzy()
            && self.translations.iter().all(|text| !text.is_empty())
    }

    fn state(&self) -> &'static str {
        match (self.is_obsolete, self.is_fuzzy()) {
            (true, _) => "obsolete",
            (false, true) => "fuzzy",
            (false, false) => "",
        }
    }

    fn notes(&self) -> impl Iterator<Item = Vec<Inline>> {
        let comments = fueled(&self.comments).map(|comment| words(comment));
        let previous = (!self.previous.is_empty()).then(|| {
            let mut line = words("Previous source");
            line.push(Inline::Space);
            line.push(code(&self.previous));
            line
        });
        let flags = fueled(&self.flags).filter(|flag| *flag != "fuzzy");
        let flags = flags.map(|flag| vec![code(flag)]);
        comments.chain(previous).chain(flags)
    }

    fn references(&self) -> Vec<Inline> {
        let mut inlines = Vec::new();
        for reference in fueled(&self.references) {
            if !inlines.is_empty() {
                push_words(&mut inlines, ", ");
            }
            if push(&mut inlines, code(reference)).is_err() {
                break;
            }
        }
        inlines
    }
}
