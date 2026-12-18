mod content;
mod filter;
mod font;
mod geometry;
mod layers;
mod lex;
mod space;
mod state;
mod xmp;
mod xref;

use crate::shield::tables::Message;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use weavon_ast::{SortCold as _, slicing::SliceExt as _};

use lex::{
    Comment, Dict, Lexer, Object, binary_comment_offset, get, is_version, object_header,
    text_string,
};

use super::markup;
use super::rules::{self, Rule};
use super::{ShieldSeverity, Sink, Site, find};

const ANNOTATION_HIDDEN: usize = 2;
const ANNOTATION_NO_VIEW: usize = 32;

/// The most form XObjects that all the pages of one document may draw.
const MAX_DOCUMENT_FORMS: usize = 1 << 16;

fn object_site(number: u32) -> Site {
    Site::part(weavon_ast::join_text!("obj ", number))
}

fn find_from(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    find(bytes.get(from..)?, needle).map(|offset| from + offset)
}

/// Tells, for offsets in increasing order, if an offset is in a comment
/// (ISO 32000-1, clause 7.2.3). A jump past the end of an object starts a
/// new state, so the `%` of a string in an object does not count.
#[derive(Default)]
struct CommentLines {
    at: usize,
    comment: bool,
}

impl CommentLines {
    fn contains(&mut self, bytes: &[u8], offset: usize) -> bool {
        while self.at < offset {
            match bytes.get(self.at) {
                Some(b'\n' | b'\r') => self.comment = false,
                Some(b'%') => self.comment = true,
                Some(_) => {}
                None => break,
            }
            self.at += 1;
        }
        self.comment
    }

    fn skip_to(&mut self, offset: usize) {
        if offset > self.at {
            self.at = offset;
            self.comment = false;
        }
    }
}

/// Tells, for offsets in increasing order, if an offset is outside the
/// objects and the comments of the file.
struct Outside<'r> {
    objects: std::iter::Peekable<std::slice::Iter<'r, (usize, usize)>>,
    lines: CommentLines,
}

impl Outside<'_> {
    fn contains(&mut self, bytes: &[u8], offset: usize) -> bool {
        while let Some(&(_, end)) = self.objects.next_if(|&&(_, end)| end <= offset) {
            self.lines.skip_to(end);
        }
        let in_object = self
            .objects
            .peek()
            .is_some_and(|&&(start, _)| start <= offset);
        !in_object && !self.lines.contains(bytes, offset)
    }
}

struct Revision {
    number: u32,
    offset: usize,
    source_stm: Option<u32>,
    object: Object,
}

struct Document<'a> {
    bytes: &'a [u8],
    revisions: Vec<Revision>,
    current: HashMap<usize, usize>,
    /// Sort by object number for a stable order of findings.
    order: Vec<(usize, usize)>,
    older: Vec<usize>,
    ranges: Vec<(usize, usize)>,
    trailers: Vec<(usize, Dict)>,
    comments: Vec<Comment<'a>>,
    max_depth: usize,
    too_deep: bool,
    max_stream: u64,
    budget: Cell<u64>,
    fonts: RefCell<HashMap<u32, Rc<font::Font>>>,
    entries: RefCell<font::Entries>,
    forms_left: Cell<usize>,
    layers: layers::Layers,
}

pub(crate) fn scan(sink: &mut Sink<'_>, bytes: &[u8]) {
    let Some(document) = Document::load(sink, bytes) else {
        return;
    };
    document.walk(sink);
    if document.trailer("Encrypt").is_some() {
        sink.incomplete(&Site::default(), Message::Encrypted.text().to_owned());
        return;
    }
    document.information(sink);
    document.metadata(sink);
    document.fields(sink);
    document.file_comments(sink);
    document.pages(sink);
    document.older_text(sink);
}

impl<'a> Document<'a> {
    fn direct(sink: &mut Sink<'_>, bytes: &'a [u8]) -> Option<Self> {
        if find(bytes.get(..1024).unwrap_or(bytes), b"%PDF-").is_none() {
            sink.incomplete(&Site::default(), Message::NoPdfHeader.text().to_owned());
            return None;
        }
        let limits = &sink.options.limits;
        let mut document = Document {
            bytes,
            revisions: Vec::new(),
            current: HashMap::new(),
            order: Vec::new(),
            ranges: Vec::new(),
            trailers: Vec::new(),
            comments: Vec::new(),
            max_depth: limits.max_nesting_depth,
            too_deep: false,
            max_stream: limits.max_resource_size,
            budget: Cell::new(limits.max_archive_size),
            older: Vec::new(),
            fonts: RefCell::new(HashMap::new()),
            entries: RefCell::new(font::Entries {
                used: 0,
                capped: false,
            }),
            forms_left: Cell::new(MAX_DOCUMENT_FORMS),
            layers: layers::Layers::default(),
        };
        let mut at = 0;
        let mut lines = CommentLines::default();
        while let Some(found) = find_from(bytes, at, b"obj") {
            at = found + 3;
            if bytes
                .get(at)
                .is_some_and(|&byte| !lex::is_white(byte) && !lex::is_delimiter(byte))
            {
                continue;
            }
            let Some((number, start)) = object_header(bytes, found) else {
                continue;
            };
            if lines.contains(bytes, start) {
                continue;
            }
            if document.revisions.len() >= limits.max_archive_entries {
                sink.incomplete(
                    &Site::default(),
                    weavon_ast::join_text!(
                        "The PDF has more than ",
                        limits.max_archive_entries,
                        " objects, so the scan did not read the rest."
                    ),
                );
                break;
            }
            let mut lexer = Lexer::new(bytes, at, document.max_depth);
            let object = lexer.object().unwrap_or(Object::Null);
            let end = find_from(bytes, lexer.at, b"endobj")
                .filter(|&end| end <= lexer.at + 64)
                .map_or(lexer.at, |end| end + 6);
            document.comments.append(&mut lexer.comments);
            document.too_deep |= lexer.too_deep;
            document.ranges.push((start, end));
            document.revisions.push(Revision {
                number,
                offset: start,
                source_stm: None,
                object,
            });
            at = end;
            lines.skip_to(end);
        }
        if document.revisions.is_empty() {
            sink.incomplete(&Site::default(), Message::NoObjects.text().to_owned());
            return None;
        }
        Some(document)
    }

    fn index_object(&mut self, index: usize) {
        let number = self.revisions.at(index).number;
        if let Some(old) = self.current.insert(number as usize, index) {
            self.older.push(old);
        }
    }

    fn order_objects(&mut self) {
        self.order.clear();
        self.order
            .extend(self.current.iter().map(|(&number, &index)| (number, index)));
        self.order.sort_cold();
    }

    fn load(sink: &mut Sink<'_>, bytes: &'a [u8]) -> Option<Self> {
        let mut document = Self::direct(sink, bytes)?;
        for index in 0..document.revisions.len() {
            document.index_object(index);
        }
        document.order_objects();
        document.fix_indirect_lengths();
        document.read_trailers();
        document.object_streams(sink);
        xref::apply(&mut document, sink);
        document.layers = layers::Layers::read(&document);
        if document.too_deep {
            sink.incomplete(&Site::default(), Message::ObjectDepth.text().to_owned());
        }
        Some(document)
    }

    fn fix_indirect_lengths(&mut self) {
        let mut fixes = Vec::new();
        for (index, revision) in self.revisions.iter().enumerate() {
            let Object::Stream(dict, start, end) = &revision.object else {
                continue;
            };
            let Some(Object::Ref(_)) = get(dict, "Length") else {
                continue;
            };
            let Some(length) = self
                .value(dict, "Length")
                .and_then(Object::number)
                .and_then(lex::whole)
            else {
                continue;
            };
            let new_end = start.saturating_add(length);
            if new_end <= self.bytes.len() && new_end != *end {
                let after = self.bytes.get(new_end..).unwrap_or(&[]);
                let mut skip = 0;
                while after.get(skip).is_some_and(|&b| lex::is_white(b)) {
                    skip += 1;
                }
                if after
                    .get(skip..)
                    .is_some_and(|s| s.starts_with(b"endstream"))
                {
                    fixes.push((index, new_end));
                }
            }
        }
        for (index, new_end) in fixes {
            if let Object::Stream(_, _, ref mut end) = self.revisions[index].object {
                *end = new_end;
            }
        }
    }

    fn read_trailers(&mut self) {
        let mut at = 0;
        let mut outside = Outside {
            objects: self.ranges.iter().peekable(),
            lines: CommentLines::default(),
        };
        while let Some(found) = find_from(self.bytes, at, b"trailer") {
            at = found + 7;
            if !outside.contains(self.bytes, found) {
                continue;
            }
            let mut lexer = Lexer::new(self.bytes, at, self.max_depth);
            if let Some(Object::Dict(dict)) = lexer.object() {
                self.trailers.push((found, dict));
            }
            self.too_deep |= lexer.too_deep;
        }
    }

    /// The last update that sets a key wins. Only direct objects can be
    /// cross-reference streams (ISO 32000-1, clauses 7.5.6 and 7.5.7).
    fn trailer(&self, key: &str) -> Option<&Object> {
        let entry = self
            .trailers
            .iter()
            .rev()
            .find_map(|(at, dict)| get(dict, key).map(|value| (*at, value)));
        for revision in self.revisions.at(..self.ranges.len()).iter().rev() {
            if entry.is_some_and(|(at, _)| at > revision.offset) {
                break;
            }
            if let Some(dict) = revision.object.dict()
                && get(dict, "Type").and_then(Object::name) == Some("XRef")
                && let Some(value) = get(dict, key)
            {
                return Some(value);
            }
        }
        entry.map(|(_, value)| value)
    }

    /// Reads the objects of each object stream. A later copy of an object
    /// in the file replaces an earlier one, as an incremental update does
    /// (ISO 32000-1, clause 7.5.6).
    fn object_streams(&mut self, sink: &mut Sink<'_>) {
        let direct = self.revisions.len();
        for i in 0..self.order.len() {
            let index = self.order.at(i).1;
            let Revision {
                number: stm_number,
                offset: position,
                ref object,
                ..
            } = *self.revisions.at(index);
            let Some(dict) = object.dict() else { continue };
            if get(dict, "Type").and_then(Object::name) != Some("ObjStm") {
                continue;
            }
            let site = object_site(stm_number);
            let Some(data) = self.stream_data(sink, object, &site) else {
                continue;
            };
            let count = get(dict, "N")
                .and_then(Object::number)
                .and_then(lex::whole)
                .unwrap_or(0);
            let first = get(dict, "First")
                .and_then(Object::number)
                .and_then(lex::whole)
                .unwrap_or(0);
            let mut header = Lexer::new(&data, 0, self.max_depth);
            for _ in 0..count.min(data.len()) {
                let (Some(Object::Number(number)), Some(Object::Number(offset))) =
                    (header.object(), header.object())
                else {
                    break;
                };
                let (Some(inner), Some(offset)) = (
                    lex::whole(number).and_then(|inner| u32::try_from(inner).ok()),
                    lex::whole(offset),
                ) else {
                    continue;
                };
                let mut lexer = Lexer::new(&data, first.saturating_add(offset), self.max_depth);
                let object = lexer.object();
                self.too_deep |= lexer.too_deep;
                if let Some(object) = object
                    && self
                        .current
                        .get(&(inner as usize))
                        .is_none_or(|&index| self.revisions.at(index).offset < position)
                {
                    self.revisions.push(Revision {
                        number: inner,
                        offset: position,
                        source_stm: Some(stm_number),
                        object,
                    });
                    self.index_object(self.revisions.len() - 1);
                }
            }
            self.too_deep |= header.too_deep;
        }
        if self.revisions.len() != direct {
            self.order_objects();
        }
    }

    fn resolve<'o>(&'o self, mut object: &'o Object) -> &'o Object {
        for _ in 0..32 {
            match object {
                Object::Ref(number) => match self.current.get(&(*number as usize)) {
                    Some(&index) => object = &self.revisions.at(index).object,
                    None => return &Object::Null,
                },
                _ => return object,
            }
        }
        &Object::Null
    }

    fn resolve_dict<'o>(&'o self, object: Option<&'o Object>) -> Option<&'o Dict> {
        object
            .map(|object| self.resolve(object))
            .and_then(Object::dict)
    }

    /// Returns the value of `key` in `dict`, with an indirect reference
    /// resolved.
    fn value<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o Object> {
        get(dict, key).map(|value| self.resolve(value))
    }

    fn stream_data(&self, sink: &mut Sink<'_>, object: &Object, site: &Site) -> Option<Vec<u8>> {
        let Object::Stream(dict, start, end) = self.resolve(object) else {
            return None;
        };
        let mut data = self.bytes.get(*start..*end).unwrap_or(&[]).to_vec();
        let filters = match self.value(dict, "Filter") {
            Some(Object::Array(names)) => names.as_slice(),
            Some(name @ Object::Name(_)) => std::slice::from_ref(name),
            _ => &[],
        };
        let parms = self
            .value(dict, "DecodeParms")
            .and_then(|parameters| match parameters {
                Object::Array(items) => items.iter().find_map(|item| self.resolve(item).dict()),
                other => other.dict(),
            });
        let parameter = |key, default| {
            parms
                .and_then(|d| self.value(d, key))
                .and_then(Object::number)
                .and_then(lex::whole)
                .unwrap_or(default)
        };
        let predictor = parameter("Predictor", 1);
        let png_stride = ((10..=15).contains(&predictor) && parameter("BitsPerComponent", 8) == 8)
            .then(|| parameter("Columns", 1).saturating_mul(parameter("Colors", 1)))
            .filter(|&stride| stride > 0);
        if predictor > 1 && png_stride.is_none() {
            sink.incomplete(site, Message::Predictor.text().to_owned());
            return None;
        }
        for name in filters.iter().filter_map(|item| self.resolve(item).name()) {
            match filter::decode(name, &data, self.max_stream) {
                Ok(decoded) => data = decoded,
                Err(error) => {
                    sink.incomplete(
                        site,
                        weavon_ast::join_text!(
                            "The scan could not decode the stream, because ",
                            error,
                            "."
                        ),
                    );
                    return None;
                }
            }
        }
        if let Some(stride) = png_stride {
            match filter::unpredict_png(&data, stride, self.max_stream) {
                Ok(decoded) => data = decoded,
                Err(error) => {
                    sink.incomplete(
                        site,
                        format!("The scan could not decode the stream, because {error}."),
                    );
                    return None;
                }
            }
        }
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if size > self.budget.get() {
            sink.incomplete(site, Message::StreamLimit.text().to_owned());
            return None;
        }
        self.budget.set(self.budget.get() - size);
        Some(data)
    }

    fn dictionaries(&self) -> impl Iterator<Item = (u32, &Object, &Dict)> {
        self.order
            .iter()
            .map(|(_, index)| index)
            .chain(&self.older)
            .flat_map(|&index| {
                let Revision {
                    number, ref object, ..
                } = *self.revisions.at(index);
                let mut stack = vec![object];
                std::iter::from_fn(move || {
                    while let Some(object) = stack.pop() {
                        match object {
                            Object::Dict(dict) | Object::Stream(dict, _, _) => {
                                stack.extend(dict.iter().map(|(_, value)| value));
                                return Some((number, object, dict));
                            }
                            Object::Array(items) => stack.extend(items),
                            _ => {}
                        }
                    }
                    None
                })
            })
    }

    fn walk(&self, sink: &mut Sink<'_>) {
        for (number, _, dict) in self.dictionaries() {
            self.dictionary(sink, &object_site(number), dict);
        }
    }

    fn dictionary(&self, sink: &mut Sink<'_>, site: &Site, dict: &Dict) {
        let action = self.value(dict, "S").and_then(Object::name);
        let script = self.value(dict, "JS");
        let kind = match (action, script) {
            (Some("JavaScript"), _) | (_, Some(_)) => Some(("JavaScript", ShieldSeverity::High)),
            (Some("Launch"), _) => Some(("Launch", ShieldSeverity::High)),
            (Some("SubmitForm"), _) => Some(("SubmitForm", ShieldSeverity::Medium)),
            (Some("ImportData"), _) => Some(("ImportData", ShieldSeverity::Medium)),
            _ => None,
        };
        if let Some((name, severity)) = kind {
            let snippet = match script {
                Some(Object::String(bytes)) => text_string(bytes),
                _ => weavon_ast::join_text!("/S /", name),
            };
            sink.push(
                rules::PDF_ACTIVE,
                severity,
                site,
                &snippet,
                weavon_ast::join_text!(
                    "The PDF has a ",
                    name,
                    " action, which runs when a reader opens the file or activates a link."
                ),
            );
        }
        if action == Some("URI")
            && let Some(Object::String(uri)) = self.value(dict, "URI")
        {
            let uri = text_string(uri);
            let lower = uri.trim().to_ascii_lowercase();
            if lower.starts_with("javascript:") || lower.starts_with("data:text/html") {
                sink.push(
                    rules::PDF_ACTIVE,
                    ShieldSeverity::High,
                    site,
                    &uri,
                    Message::ActiveLink.text().to_owned(),
                );
            }
        }
        for key in ["Alt", "ActualText", "E", "TU"] {
            if let Some(Object::String(value)) = self.value(dict, key) {
                check(sink, rules::PDF_ATTR, site, &text_string(value));
            }
        }
    }

    /// Reads the values of the interactive form fields (ISO 32000-1, clause
    /// 12.7.3).
    fn fields(&self, sink: &mut Sink<'_>) {
        for (number, _, dict) in self.dictionaries() {
            if get(dict, "FT").is_none()
                && get(dict, "T").is_none()
                && get(dict, "Parent").is_none()
            {
                continue;
            }
            let site = object_site(number);
            for key in ["V", "DV"] {
                match self.value(dict, key) {
                    Some(Object::String(value)) => {
                        check(sink, rules::PDF_COMMENT, &site, &text_string(value));
                    }
                    Some(Object::Array(values)) => {
                        for value in values {
                            if let Object::String(value) = self.resolve(value) {
                                check(sink, rules::PDF_COMMENT, &site, &text_string(value));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn information(&self, sink: &mut Sink<'_>) {
        let site = Site::part("Info");
        let Some(info_ref) = self.trailer("Info") else {
            return;
        };
        let mut scan_dict = |dict: &Dict| {
            for (_, value) in dict {
                if let Object::String(bytes) = self.resolve(value) {
                    check(sink, rules::PDF_META, &site, &text_string(bytes));
                }
            }
        };
        if let Some(info) = self.resolve_dict(Some(info_ref)) {
            scan_dict(info);
        }
        if let Object::Ref(number) = info_ref {
            for &index in &self.older {
                if self.revisions.at(index).number == *number
                    && let Some(dict) = self.revisions.at(index).object.dict()
                {
                    scan_dict(dict);
                }
            }
        }
    }

    fn metadata(&self, sink: &mut Sink<'_>) {
        let mut files: Vec<(u32, &Object)> = Vec::new();
        for (number, object, dict) in self.dictionaries() {
            match self.value(dict, "Type").and_then(Object::name) {
                Some("Metadata") if matches!(object, Object::Stream(..)) => {
                    let site = object_site(number);
                    if let Some(data) = self.stream_data(sink, object, &site) {
                        let text = xmp::text(sink, &String::from_utf8_lossy(&data));
                        check(sink, rules::PDF_META, &site, &text);
                    }
                }
                Some("EmbeddedFile") if matches!(object, Object::Stream(..)) => {
                    files.push((number, object));
                }
                _ => {}
            }
            let Some(streams) = self.resolve_dict(get(dict, "EF")) else {
                continue;
            };
            for (_, stream) in streams {
                if let Object::Ref(inner) = stream
                    && let resolved @ Object::Stream(..) = self.resolve(stream)
                {
                    files.push((*inner, resolved));
                }
            }
        }
        let mut seen = HashSet::new();
        for (number, object) in files {
            if let Object::Stream(_, start, _) = object
                && seen.insert((number, *start))
            {
                self.embedded_file(sink, number, object);
            }
        }
    }

    fn embedded_file(&self, sink: &mut Sink<'_>, number: u32, object: &Object) {
        let site = object_site(number);
        let Some(data) = self.stream_data(sink, object, &site) else {
            return;
        };
        let text = std::str::from_utf8(&data)
            .ok()
            .filter(|text| !text.contains('\0'));
        match text {
            Some(text) => {
                let kind = markup::sniff(text);
                markup::scan(sink, text, kind, &site);
            }
            None => sink.incomplete(&site, Message::UnreadAttachment.text().to_owned()),
        }
    }

    /// Reads the text of the content streams of older revisions, which an
    /// incremental update replaced. A reader shows only the last revision,
    /// so the older text is text that a person cannot see.
    fn older_text(&self, sink: &mut Sink<'_>) {
        for &index in &self.older {
            let Revision {
                number, ref object, ..
            } = *self.revisions.at(index);
            let Object::Stream(dict, start, end) = object else {
                continue;
            };
            let kind = self.value(dict, "Type").and_then(Object::name);
            let subtype = self.value(dict, "Subtype").and_then(Object::name);
            if kind.is_some_and(|kind| kind != "XObject")
                || subtype.is_some_and(|subtype| subtype != "Form")
            {
                continue;
            }
            let raw = self.bytes.get(*start..*end).unwrap_or(&[]);
            if get(dict, "Filter").is_none() && find(raw, b"BT").is_none() {
                continue;
            }
            let site = object_site(number);
            let text = content::loose_text(self, sink, object, &site);
            check(sink, rules::PDF_INVISIBLE, &site, &text);
        }
    }

    fn file_comments(&self, sink: &mut Sink<'_>) {
        let binary_line = binary_comment_offset(self.bytes);
        let site = Site::part("comments");
        let mut read = |comments: &[Comment<'_>]| {
            for &(offset, comment) in comments {
                let text = String::from_utf8_lossy(comment);
                let marker = is_version(text.trim_end())
                    || text.trim_end() == "%EOF"
                    || (Some(offset) == binary_line
                        && comment
                            .iter()
                            .all(|&byte| byte >= 0x80 || lex::is_white(byte)));
                if !marker {
                    check(sink, rules::PDF_COMMENT, &site, &text);
                }
            }
        };
        read(&self.comments);
        let mut start = 0;
        for &(end, next) in self
            .ranges
            .iter()
            .chain(&[(self.bytes.len(), self.bytes.len())])
        {
            let mut lexer = Lexer::new(
                self.bytes.get(..end).unwrap_or(self.bytes),
                start,
                self.max_depth,
            );
            while lexer.at < end {
                lexer.skip_white();
                if lexer.token().is_none() {
                    break;
                }
            }
            read(&lexer.comments);
            start = next;
        }
    }

    fn catalog(&self) -> Option<&Dict> {
        self.resolve_dict(self.trailer("Root")).or_else(|| {
            self.order
                .iter()
                .map(|&(_, index)| &self.revisions.at(index).object)
                .filter_map(Object::dict)
                .find(|dict| get(dict, "Type").and_then(Object::name) == Some("Catalog"))
        })
    }

    fn pages(&self, sink: &mut Sink<'_>) {
        let root = self.catalog().and_then(|catalog| get(catalog, "Pages"));
        let mut pages = Vec::new();
        let mut seen = HashSet::new();
        let mut too_deep = false;
        if let Some(root) = root {
            self.collect_pages(
                root,
                Inherited::default(),
                0,
                &mut seen,
                &mut pages,
                &mut too_deep,
            );
        }
        if too_deep {
            sink.incomplete(&Site::default(), Message::PageDepth.text().to_owned());
        }
        if pages.is_empty() {
            sink.incomplete(&Site::default(), Message::NoPages.text().to_owned());
            return;
        }
        for (index, page) in pages.iter().enumerate() {
            let site =
                object_site(page.number).with_locator(Some(weavon_ast::join_text!("p", index + 1)));
            content::page(self, sink, page, &site);
            self.annotations(sink, page, &site);
        }
    }

    fn collect_pages<'d>(
        &'d self,
        node: &'d Object,
        inherited: Inherited<'d>,
        depth: usize,
        seen: &mut HashSet<u32>,
        pages: &mut Vec<Page<'d>>,
        too_deep: &mut bool,
    ) {
        let number = match node {
            Object::Ref(number) => *number,
            _ => 0,
        };
        if depth > self.max_depth {
            *too_deep = true;
            return;
        }
        if number != 0 && !seen.insert(number) {
            return;
        }
        let Some(dict) = self.resolve(node).dict() else {
            return;
        };
        let inherited = Inherited {
            media_box: rect(self, get(dict, "MediaBox")).or(inherited.media_box),
            crop_box: rect(self, get(dict, "CropBox")).or(inherited.crop_box),
            resources: get(dict, "Resources")
                .map(|resources| self.resolve(resources))
                .or(inherited.resources),
        };
        match get(dict, "Kids").map(|kids| self.resolve(kids)) {
            Some(Object::Array(kids)) => {
                for kid in kids {
                    self.collect_pages(kid, inherited, depth + 1, seen, pages, too_deep);
                }
            }
            _ => pages.push(Page {
                number,
                dict,
                visible_box: inherited
                    .crop_box
                    .or(inherited.media_box)
                    .unwrap_or([0.0, 0.0, 612.0, 792.0]),
                resources: inherited.resources.and_then(Object::dict),
            }),
        }
    }

    /// Reads the text of the annotations of a page. The normal appearance of
    /// a shown annotation is page text. An annotation that a flag hides or
    /// that has almost no area, and the rollover and down appearances, are
    /// text that a person does not see.
    fn annotations(&self, sink: &mut Sink<'_>, page: &Page<'_>, site: &Site) {
        let Some(Object::Array(annotations)) = self.value(page.dict, "Annots") else {
            return;
        };
        for annotation in annotations {
            let Some(dict) = self.resolve(annotation).dict() else {
                continue;
            };
            for key in ["Contents", "RC", "Subj"] {
                if let Some(Object::String(value)) = self.value(dict, key) {
                    check(sink, rules::PDF_COMMENT, site, &text_string(value));
                }
            }
            let flags = self
                .value(dict, "F")
                .and_then(Object::number)
                .and_then(lex::whole)
                .unwrap_or(0);
            let tiny = rect(self, get(dict, "Rect"))
                .is_none_or(|[x1, y1, x2, y2]| x2 - x1 < 1.0 || y2 - y1 < 1.0);
            let hidden = flags & (ANNOTATION_HIDDEN | ANNOTATION_NO_VIEW) != 0
                || tiny
                || self.hidden_layer(get(dict, "OC"));
            let Some(appearances) = self.resolve_dict(get(dict, "AP")) else {
                continue;
            };
            for (key, appearance) in appearances {
                let forms: Vec<&Object> = match self.resolve(appearance) {
                    stream @ Object::Stream(..) => vec![stream],
                    Object::Dict(states) => states
                        .iter()
                        .map(|(_, state)| self.resolve(state))
                        .collect(),
                    _ => Vec::new(),
                };
                for form in forms {
                    let text = content::form_text(self, sink, form, page, site);
                    if hidden || key != "N" {
                        check(
                            sink,
                            rules::PDF_COMMENT,
                            site,
                            &[text.visible, text.hidden].join("\n"),
                        );
                    } else {
                        sink.unicode(site, &text.visible);
                        markup::visible_paragraphs(sink, site, &text.visible);
                        check(sink, rules::PDF_INVISIBLE, site, &text.hidden);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Inherited<'d> {
    media_box: Option<[f64; 4]>,
    crop_box: Option<[f64; 4]>,
    resources: Option<&'d Object>,
}

struct Page<'d> {
    number: u32,
    dict: &'d Dict,
    visible_box: [f64; 4],
    resources: Option<&'d Dict>,
}

impl Page<'_> {
    fn contents(&self) -> Option<&Object> {
        get(self.dict, "Contents")
    }
}

fn rect(document: &Document<'_>, object: Option<&Object>) -> Option<[f64; 4]> {
    let items = document.resolve(object?).array()?;
    let values: Vec<f64> = items
        .iter()
        .filter_map(|item| document.resolve(item).number())
        .collect();
    let [x1, y1, x2, y2] = values.as_slice() else {
        return None;
    };
    Some([x1.min(*x2), y1.min(*y2), x1.max(*x2), y1.max(*y2)])
}

fn check(sink: &mut Sink<'_>, rule: Rule, site: &Site, text: &str) {
    if text.chars().any(char::is_alphanumeric) {
        sink.hidden(rule, site, text);
    }
}
