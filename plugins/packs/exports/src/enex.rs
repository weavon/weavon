use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Inline, Target};
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, join, words};
use weavon_plugin_kit::markup::{Dialect, Role, Walker, html_role};
use weavon_plugin_kit::read;
use weavon_plugin_kit::work::{Kept, append, check_fuel, collect};
use weavon_plugin_kit::xml::{self, MAX_XML_BYTES, attr, child, children, text};
use weavon_plugin_sdk::{Failure, Input, Output, has_room, proceed};

use crate::MAX_TAG_BYTES;
use crate::md5::Md5;

const CHUNK: u64 = 16 << 10;

struct Stream<'i> {
    input: &'i Input,
    buf: Vec<u8>,
    at: usize,
    read: u64,
}

impl<'i> Stream<'i> {
    fn new(input: &'i Input) -> Self {
        Stream {
            input,
            buf: Vec::new(),
            at: 0,
            read: 0,
        }
    }

    fn window(&mut self, len: usize) -> Result<&[u8], Failure> {
        if self.buf.len() - self.at < len && self.read < self.input.len() {
            self.buf.drain(..self.at);
            self.at = 0;
            let size = CHUNK.min(self.input.len() - self.read);
            self.buf.extend(read(self.input, self.read, size, CHUNK)?);
            self.read += size;
        }
        Ok(self.buf.get(self.at..).unwrap_or_default())
    }

    fn skip(&mut self, count: usize) {
        self.at = (self.at + count).min(self.buf.len());
    }

    fn starts_with(&mut self, prefix: &[u8]) -> Result<bool, Failure> {
        Ok(self.window(prefix.len())?.starts_with(prefix))
    }

    fn at_tag(&mut self, name: &[u8]) -> Result<bool, Failure> {
        let window = self.window(name.len() + 2)?;
        let after = window.get(name.len() + 1).copied();
        Ok(window.get(1..=name.len()) == Some(name)
            && window.first() == Some(&b'<')
            && after.is_some_and(|byte| matches!(byte, b'>' | b'/') || byte.is_ascii_whitespace()))
    }

    fn seek_tag(
        &mut self,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), Failure>,
    ) -> Result<bool, Failure> {
        loop {
            check_fuel(0)?;
            let window = self.window(1)?;
            if window.is_empty() {
                return Ok(false);
            }
            let found = window.iter().position(|&byte| byte == b'<');
            let end = found.unwrap_or(window.len());
            sink(window.get(..end).unwrap_or_default())?;
            self.at += end;
            if found.is_some() {
                return Ok(true);
            }
        }
    }

    fn past(
        &mut self,
        needle: &[u8],
        sink: &mut dyn FnMut(&[u8]) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        const UNITS_PER_SEARCHED_BYTE: u64 = 120;
        loop {
            let window = self.window(needle.len())?;
            if window.len() < needle.len() {
                return Err(Failure::Malformed);
            }
            check_fuel(window.len() as u64 * UNITS_PER_SEARCHED_BYTE)?;
            if let Some(at) = find(window, needle) {
                sink(window.get(..at).unwrap_or_default())?;
                self.at += at + needle.len();
                return Ok(());
            }
            let done = window.len() + 1 - needle.len();
            sink(window.get(..done).unwrap_or_default())?;
            self.at += done;
        }
    }
}

fn find(window: &[u8], needle: &[u8]) -> Option<usize> {
    let first = *needle.first()?;
    let mut from = 0;
    while let Some(skip) = window.get(from..)?.iter().position(|&byte| byte == first) {
        let at = from + skip;
        if window.get(at..)?.starts_with(needle) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

const SKIP: u8 = 0xFF;
const PAD: u8 = 0xFE;

const DIGITS: [u8; 256] = {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut table = [SKIP; 256];
    let mut at = 0;
    while at < alphabet.len() {
        table[alphabet[at] as usize] = at as u8;
        at += 1;
    }
    table[b'=' as usize] = PAD;
    table
};

struct DataDigest {
    md5: Md5,
    size: u64,
    bits: u32,
    count: u8,
    done: bool,
    bytes: Vec<u8>,
}

impl DataDigest {
    fn new() -> Self {
        DataDigest {
            md5: Md5::new(),
            size: 0,
            bits: 0,
            count: 0,
            done: false,
            bytes: Vec::new(),
        }
    }

    fn push(&mut self, text: &[u8]) {
        self.bytes.clear();
        for &byte in text {
            match DIGITS[usize::from(byte)] {
                SKIP => {}
                PAD => self.done = true,
                _ if self.done => {}
                value => {
                    self.bits = self.bits << 6 | u32::from(value);
                    self.count += 1;
                    if self.count == 4 {
                        self.bytes.extend_from_slice(&self.bits.to_be_bytes()[1..]);
                        (self.bits, self.count) = (0, 0);
                    }
                }
            }
        }
        self.add();
    }

    fn add(&mut self) {
        self.md5.update(&self.bytes);
        self.size += self.bytes.len() as u64;
    }

    fn element(mut self) -> String {
        self.bytes.clear();
        match self.count {
            2 => self.bytes.push((self.bits >> 4) as u8),
            3 => self
                .bytes
                .extend_from_slice(&((self.bits >> 2) as u16).to_be_bytes()),
            _ => {}
        }
        self.add();
        format!(
            "<data hash=\"{}\" size=\"{}\"/>",
            self.md5.finish(),
            self.size
        )
    }
}

fn push(note: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Failure> {
    let is_long = (note.len() + bytes.len()) as u64 > MAX_XML_BYTES;
    if is_long || !has_room(note.try_reserve(bytes.len())) {
        return Err(Failure::Limit);
    }
    note.extend_from_slice(bytes);
    Ok(())
}

fn note_with_digests(stream: &mut Stream<'_>) -> Result<Vec<u8>, Failure> {
    /// The fuel to decode a character of an attachment and to add it to the digest.
    const UNITS_PER_DATA_BYTE: u64 = 105;
    let mut note = Vec::new();
    loop {
        if !stream.seek_tag(&mut |bytes| push(&mut note, bytes))? {
            return Err(Failure::Malformed);
        }
        if stream.starts_with(b"<![CDATA[")? {
            push(&mut note, b"<![CDATA[")?;
            stream.skip(9);
            stream.past(b"]]>", &mut |bytes| push(&mut note, bytes))?;
            push(&mut note, b"]]>")?;
        } else if stream.starts_with(b"<!--")? {
            stream.skip(4);
            stream.past(b"-->", &mut |_| Ok(()))?;
        } else if stream.at_tag(b"/note")? {
            stream.past(b">", &mut |_| Ok(()))?;
            push(&mut note, b"</note>")?;
            return Ok(note);
        } else if stream.at_tag(b"data")? {
            let mut tag = Vec::new();
            stream.past(b">", &mut |bytes| {
                if tag.len() + bytes.len() > MAX_TAG_BYTES {
                    return Err(Failure::Limit);
                }
                tag.extend_from_slice(bytes);
                Ok(())
            })?;
            let mut data = DataDigest::new();
            if !tag.ends_with(b"/") {
                stream.past(b"</data>", &mut |bytes| {
                    check_fuel(bytes.len() as u64 * UNITS_PER_DATA_BYTE)?;
                    data.push(bytes);
                    Ok(())
                })?;
            }
            push(&mut note, data.element().as_bytes())?;
        } else {
            push(&mut note, b"<")?;
            stream.skip(1);
        }
    }
}

struct Resource {
    hash: String,
    name: String,
    mime: String,
    size: String,
}

fn resource(number: usize, element: &XmlElement) -> Resource {
    let data = child(element, "data");
    let hash = data.and_then(|data| attr(data, "hash")).unwrap_or_default();
    let name = child(element, "resource-attributes")
        .and_then(|attributes| child(attributes, "file-name"))
        .map(text)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("resource-{number}"));
    Resource {
        hash: copy(hash),
        name,
        mime: child(element, "mime").map(text).unwrap_or_default(),
        size: copy(data.and_then(|data| attr(data, "size")).unwrap_or_default()),
    }
}

struct Enml<'r> {
    resources: &'r [Resource],
    /// The fuel to compare a hash with the hash of each resource.
    units_per_search: u64,
}

impl<'r> Enml<'r> {
    fn new(resources: &'r [Resource]) -> Self {
        const UNITS_PER_RESOURCE: u64 = 40;
        const UNITS_PER_BYTE: u64 = 5;
        let units = resources.iter().map(|resource| {
            let bytes = resource.hash.len() as u64;
            UNITS_PER_RESOURCE + bytes * UNITS_PER_BYTE
        });
        Enml {
            resources,
            units_per_search: units.sum(),
        }
    }

    fn find(&self, hash: &str) -> Option<&'r Resource> {
        let mut resources = self.resources.iter();
        proceed(self.units_per_search)
            .then(|| resources.find(|resource| resource.hash == hash))
            .flatten()
    }
}

impl Dialect for Enml<'_> {
    fn role(&self, element: &XmlElement) -> Role {
        match element.name.local.as_str() {
            "en-todo" | "en-media" | "en-crypt" => Role::Custom,
            "h1" => Role::Heading(2),
            "h2" => Role::Heading(3),
            "h3" => Role::Heading(4),
            "h4" => Role::Heading(5),
            "h5" | "h6" => Role::Heading(6),
            local => html_role(local),
        }
    }

    fn custom(&self, element: &XmlElement) -> Vec<Inline> {
        match element.name.local.as_str() {
            "en-todo" => {
                let checked = attr(element, "checked") == Some("true");
                let mark = if checked { "\u{2612}" } else { "\u{2610}" };
                vec![Inline::Str(mark.into()), Inline::Space]
            }
            "en-media" => {
                let hash = attr(element, "hash").unwrap_or_default();
                let Some(resource) = self.find(hash) else {
                    return words(attr(element, "type").unwrap_or("attachment"));
                };
                let target = Target::new(copy(&resource.name), "");
                if resource.mime.starts_with("image/") {
                    vec![Inline::image(
                        Attr::default(),
                        words(&resource.name),
                        target,
                    )]
                } else {
                    vec![Inline::link(Attr::default(), words(&resource.name), target)]
                }
            }
            _ => vec![Inline::Str("[encrypted]".into())],
        }
    }
}

fn time(text: &str) -> String {
    let digits = |range: std::ops::Range<usize>| {
        text.get(range)
            .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    let parts = (
        digits(0..4),
        digits(4..6),
        digits(6..8),
        digits(9..11),
        digits(11..13),
        digits(13..15),
    );
    match parts {
        (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second))
            if text.len() == 16 && text.get(8..9) == Some("T") && text.ends_with('Z') =>
        {
            format!("{year}-{month}-{day}T{hour}:{minute}:{second}Z")
        }
        _ => copy(text),
    }
}

fn fields(note: &XmlElement) -> Vec<(Vec<Inline>, Vec<Vec<Block>>)> {
    let attributes = child(note, "note-attributes");
    let field = |local: &str| attributes.and_then(|attributes| child(attributes, local));
    let tags: Kept<Vec<String>> = Kept::new(children(note, "tag").map(text).collect());
    let mut fields = vec![
        (
            "Created",
            child(note, "created").map(|e| words(&time(&text(e)))),
        ),
        (
            "Updated",
            child(note, "updated").map(|e| words(&time(&text(e)))),
        ),
        (
            "Tags",
            (!tags.is_empty()).then(|| words(&join(&tags, ", "))),
        ),
        ("Author", field("author").map(|e| words(&text(e)))),
    ];
    let source = field("source-url").map(text).filter(|url| !url.is_empty());
    let source = source.map(|url| {
        let target = Target::new(copy(&url), "");
        vec![Inline::link(Attr::default(), words(&url), target)]
    });
    fields.push(("Source", source));
    fields
        .into_iter()
        .filter_map(|(term, value)| {
            let value = value.filter(|value| !value.is_empty())?;
            Some((words(term), vec![vec![Block::Plain(value)]]))
        })
        .collect()
}

fn write_note(
    doc: &mut DocumentWriter<'_>,
    note: &XmlElement,
    number: usize,
) -> Result<(), Failure> {
    let title = child(note, "title").map(text).unwrap_or_default();
    let id = format!("note-{number}");
    doc.block(Block::header(
        1,
        Attr::new(id, vec![], vec![]),
        words(&title),
    ))?;
    let fields = fields(note);
    if !fields.is_empty() {
        doc.block(Block::DefinitionList(fields))?;
    }
    let resources = children(note, "resource").enumerate();
    let resources = resources.map(|(at, element)| resource(at + 1, element));
    let resources: Kept<Vec<Resource>> = Kept::new(resources.collect());
    if let Some(content) = child(note, "content") {
        let enml = xml::parse(text(content).as_bytes(), true)?;
        let dialect = Enml::new(&resources);
        Walker::new(&dialect).write(&enml.root().children, 2, doc)?;
    }
    if resources.is_empty() {
        return Ok(());
    }
    doc.block(Block::header(2, Attr::default(), words("Attachments")))?;
    let items = resources.iter().map(|resource| {
        let target = Target::new(copy(&resource.name), "");
        let mut inlines = vec![Inline::link(Attr::default(), words(&resource.name), target)];
        let size = (!resource.size.is_empty()).then(|| concat(&[&resource.size, " bytes"]));
        let details: Vec<&str> = [resource.mime.as_str()]
            .into_iter()
            .chain(size.as_deref())
            .filter(|part| !part.is_empty())
            .collect();
        if !details.is_empty() {
            inlines.push(Inline::Space);
            let details = concat(&["(", &join(&details, ", "), ")"]);
            append(&mut inlines, words(&details))?;
        }
        Ok(vec![Block::Plain(inlines)])
    });
    doc.block(Block::BulletList(collect(items)?))
}

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let mut stream = Stream::new(input);
    let mut doc = DocumentWriter::start(output, Kept::default())?;
    let mut number = 0;
    while stream.seek_tag(&mut |_| Ok(()))? {
        if stream.starts_with(b"<!--")? {
            stream.skip(4);
            stream.past(b"-->", &mut |_| Ok(()))?;
        } else if stream.at_tag(b"note")? {
            number += 1;
            let bytes = note_with_digests(&mut stream)?;
            let note = xml::parse(&bytes, false)?;
            write_note(&mut doc, note.root(), number)?;
        } else {
            stream.skip(1);
        }
    }
    doc.finish()
}
