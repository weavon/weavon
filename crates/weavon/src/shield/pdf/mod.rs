mod content;
mod filter;
mod font;
mod geometry;
mod image;
mod layers;
mod lex;
mod room;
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
    Comment, Dict, Lexer, MAX_UNCLOSED, Object, binary_comment_offset, get, is_version,
    object_header, text_string,
};

use super::cache::Cache;
use super::markup::{self, Words};
use super::rules::{self, Rule};
use super::{ShieldSeverity, Sink, Site, find};

const ACTIVE_ACTIONS: Words =
    Words("JavaScript Launch GoToR GoToE SubmitForm ImportData RichMediaExecute SetOCGState");

const ANNOTATION_HIDDEN: usize = 2;
const ANNOTATION_NO_VIEW: usize = 32;

/// The most form XObjects that all the pages of one document may draw.
const MAX_DOCUMENT_FORMS: usize = 1 << 16;

/// The most values and comments that the objects of one document may hold.
const MAX_DOCUMENT_ITEMS: usize = 1 << 20;

/// The limit counts an object of an object stream as this many values.
const OBJECT_ITEMS: usize = 4;

#[inline(never)]
fn object_site(number: u32) -> Site {
    Site::part(weavon_ast::join_text!("obj ", number))
}

pub(super) const MAX_EMBEDDED_DEPTH: usize = 4;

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

#[inline(never)]
fn push_dictionaries<'o>(
    found: &mut Vec<(u32, &'o Object, &'o Dict)>,
    number: u32,
    object: &'o Object,
) {
    let mut stack = vec![object];
    while let Some(object) = stack.pop() {
        match object {
            Object::Dict(dict) | Object::Stream(dict, _, _) => {
                stack.extend(dict.iter().map(|(_, value)| value));
                found.push((number, object, dict));
            }
            Object::Array(items) => stack.extend(items),
            _ => {}
        }
    }
}

#[inline(never)]
fn note(sink: &mut Sink<'_>, message: Message) {
    sink.note(&Site::default(), message);
}

#[inline(never)]
fn sorted(indexes: &HashMap<usize, usize>) -> Vec<(usize, usize)> {
    let mut pairs = Vec::with_capacity(indexes.len());
    for (&key, &index) in indexes {
        pairs.push((key, index));
    }
    pairs.sort_cold();
    pairs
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
    room: room::Room,
    max_stream: u64,
    budget: Cell<u64>,
    image_budget: Cell<u64>,
    blank_images: RefCell<Cache<bool>>,
    fonts: RefCell<Cache<Rc<font::Font>>>,
    entries: RefCell<font::Entries>,
    forms_left: Cell<usize>,
    layers: layers::Layers,
}

pub(crate) fn scan(sink: &mut Sink<'_>, bytes: &[u8]) {
    scan_depth(sink, bytes, 0, None);
}

pub(crate) fn scan_top(
    sink: &mut Sink<'_>,
    bytes: &[u8],
    trailing_archive: Option<Option<std::ops::Range<usize>>>,
) {
    scan_depth(sink, bytes, 0, trailing_archive);
}

pub(super) fn scan_depth(
    sink: &mut Sink<'_>,
    bytes: &[u8],
    depth: usize,
    trailing_archive: Option<Option<std::ops::Range<usize>>>,
) {
    let Some(document) = Document::load(sink, bytes) else {
        if let Some(archive) = trailing_archive {
            super::text_after_pdf(sink, bytes, archive);
        }
        return;
    };
    document.walk(sink);
    if document.trailer("Encrypt").is_some() {
        note(sink, Message::Encrypted);
    } else {
        document.information(sink);
        xmp::scan_metadata(&document, sink, depth);
        document.fields(sink);
        document.file_comments(sink);
        document.pages(sink);
        document.older_text(sink);
    }
    if let Some(archive) = trailing_archive {
        for (from, to) in xref::trailing_gaps(&document, archive) {
            super::scan_pdf_trailing(sink, bytes, from, to);
        }
    }
}

impl<'a> Document<'a> {
    #[inline(never)]
    fn direct(sink: &mut Sink<'_>, bytes: &'a [u8]) -> Option<Self> {
        if find(bytes.get(..1024).unwrap_or(bytes), b"%PDF-").is_none() {
            note(sink, Message::NoPdfHeader);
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
            room: room::Room {
                items_left: MAX_DOCUMENT_ITEMS,
                too_deep: false,
                full: false,
            },
            max_stream: limits.max_resource_size,
            budget: Cell::new(limits.max_archive_size),
            image_budget: Cell::new(image::byte_limit(bytes)),
            blank_images: RefCell::default(),
            older: Vec::new(),
            fonts: RefCell::default(),
            entries: RefCell::default(),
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
            let mut lexer = document.room.lexer(bytes, at, document.max_depth);
            let object = lexer.object().unwrap_or(Object::Null);
            let mut end = lexer.at;
            while bytes.get(end).copied().is_some_and(lex::is_white) {
                end += 1;
            }
            let end = match bytes.get(end..end + 6) {
                Some(b"endobj") => end + 6,
                _ => lexer.at,
            };
            document.room.settle(&lexer);
            document.comments.append(&mut lexer.comments);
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
            note(sink, Message::NoObjects);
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
        self.order = sorted(&self.current);
    }

    fn load(sink: &mut Sink<'_>, bytes: &'a [u8]) -> Option<Self> {
        let mut document = Self::direct(sink, bytes)?;
        for index in 0..document.revisions.len() {
            document.index_object(index);
        }
        document.order_objects();
        document.fix_indirect_lengths();
        document.read_trailers();
        let direct_replacements = document.older.len();
        document.object_streams(sink);
        xref::apply(&mut document, sink, direct_replacements);
        document.layers = layers::Layers::read(&document);
        if document.room.too_deep {
            note(sink, Message::ObjectDepth);
        }
        if document.room.full {
            note(sink, Message::PdfLimit);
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
            let Some(length) = self.whole(dict, "Length") else {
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
        let mut search = xref::KeywordSearch::new(self.bytes, &self.ranges, 0);
        while let Some(at) = search.end_of_next(b"trailer") {
            if self.room.full {
                break;
            }
            let mut lexer = self.room.lexer(self.bytes, at, self.max_depth);
            if let Some(Object::Dict(dict)) = lexer.object() {
                self.trailers.push((at, dict));
            }
            self.room.settle_read(&lexer, at);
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
                && self.name(dict, "Type") == Some("XRef")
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
    #[inline(never)]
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
            if self.name(dict, "Type") != Some("ObjStm") {
                continue;
            }
            let site = object_site(stm_number);
            let Some(data) = self.stream_data(sink, object, &site) else {
                continue;
            };
            let count = self.whole(dict, "N");
            let first = self.whole(dict, "First");
            let (Some(count), Some(first)) = (count, first) else {
                sink.note(&site, crate::shield::Message::ObjectStreamHeader);
                continue;
            };
            let mut header = Lexer::new(&data, 0, self.max_depth);
            let mut offsets = HashMap::new();
            let mut repeated = false;
            for _ in 0..count.min(data.len()) {
                let (Some(number), Some(offset)) = (header.next_float(), header.next_float())
                else {
                    break;
                };
                let (Some(key), Some(offset)) = (lex::whole(number), lex::whole(offset)) else {
                    continue;
                };
                let Ok(inner) = u32::try_from(key) else {
                    continue;
                };
                self.room.take(OBJECT_ITEMS);
                if self.room.full {
                    break;
                }
                let object = match offsets.get(&offset) {
                    None => {
                        offsets.insert(offset, key);
                        let start = first.saturating_add(offset);
                        let mut lexer = self.room.lexer(&data, start, self.max_depth);
                        let object = lexer.object();
                        self.room.settle_read(&lexer, start);
                        object
                    }
                    Some(&same) => {
                        repeated = true;
                        u32::try_from(same)
                            .ok()
                            .filter(|&same| same != inner)
                            .map(Object::Ref)
                    }
                };
                if let Some(object) = object
                    && self
                        .current
                        .get(&key)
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
            self.room.too_deep |= header.too_deep;
            let mut lexer = self.room.lexer(&data, 0, self.max_depth);
            lexer.unclosed_left = Some(MAX_UNCLOSED);
            lexer.skip_to_end();
            self.room.settle(&lexer);
            let comments: Vec<_> = lexer.comments.iter().map(|&(_, text)| text).collect();
            let comments = comments.join(&b'\n');
            check(
                sink,
                rules::PDF_COMMENT,
                &site,
                &String::from_utf8_lossy(&comments),
            );
            if repeated {
                sink.note(&site, Message::ObjectStreamOffset);
            }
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

    #[inline(never)]
    fn resolve_dict<'o>(&'o self, object: Option<&'o Object>) -> Option<&'o Dict> {
        object
            .map(|object| self.resolve(object))
            .and_then(Object::dict)
    }

    /// Returns the value of `key` in `dict`, with an indirect reference
    /// resolved.
    #[inline(never)]
    fn value<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o Object> {
        get(dict, key).map(|value| self.resolve(value))
    }

    #[inline(never)]
    fn name<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o str> {
        self.value(dict, key).and_then(Object::name)
    }

    #[inline(never)]
    fn whole(&self, dict: &Dict, key: &str) -> Option<usize> {
        self.number(dict, key).and_then(lex::whole)
    }

    #[inline(never)]
    fn number(&self, dict: &Dict, key: &str) -> Option<f64> {
        self.value(dict, key).and_then(Object::number)
    }

    #[inline(never)]
    fn array<'o>(&'o self, dict: &'o Dict, key: &str) -> &'o [Object] {
        self.value(dict, key).and_then(Object::array).unwrap_or(&[])
    }

    #[inline(never)]
    fn dict<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o Dict> {
        self.value(dict, key).and_then(Object::dict)
    }

    /// Returns the items of an array value, or the value as the only item.
    #[inline(never)]
    fn items<'o>(&'o self, dict: &'o Dict, key: &str) -> &'o [Object] {
        match self.value(dict, key) {
            Some(Object::Array(items)) => items,
            Some(value) => std::slice::from_ref(value),
            None => &[],
        }
    }

    /// Returns the names of the filters of a stream, in the order to apply them.
    #[inline(never)]
    fn filters<'o>(&'o self, dict: &'o Dict) -> Vec<&'o str> {
        let mut names = Vec::new();
        for item in self.items(dict, "Filter") {
            if let Some(name) = self.resolve(item).name() {
                names.push(name);
            }
        }
        names
    }

    fn stream_data(&self, sink: &mut Sink<'_>, object: &Object, site: &Site) -> Option<Vec<u8>> {
        let Object::Stream(dict, start, end) = self.resolve(object) else {
            return None;
        };
        let mut data = self.bytes.get(*start..*end).unwrap_or(&[]).to_vec();
        let parms = self
            .items(dict, "DecodeParms")
            .iter()
            .find_map(|item| self.resolve(item).dict());
        let parameter = |key, default| {
            parms
                .and_then(|parms| self.whole(parms, key))
                .unwrap_or(default)
        };
        let predictor = parameter("Predictor", 1);
        let png_stride = ((10..=15).contains(&predictor) && parameter("BitsPerComponent", 8) == 8)
            .then(|| parameter("Columns", 1).saturating_mul(parameter("Colors", 1)))
            .filter(|&stride| stride > 0);
        if predictor > 1 && png_stride.is_none() {
            sink.note(site, Message::Predictor);
            return None;
        }
        let mut decode = || {
            for name in self.filters(dict) {
                data = filter::decode(name, &data, self.max_stream)?;
            }
            if let Some(stride) = png_stride {
                data = filter::unpredict_png(&data, stride, self.max_stream)?;
            }
            Ok::<_, filter::FilterError>(())
        };
        if let Err(error) = decode() {
            sink.failed(site, "decode the stream", &error);
            return None;
        }
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if size > self.budget.get() {
            sink.note(site, Message::StreamLimit);
            return None;
        }
        self.budget.set(self.budget.get() - size);
        Some(data)
    }

    #[inline(never)]
    fn dictionaries(&self) -> Vec<(u32, &Object, &Dict)> {
        let mut found = Vec::new();
        for &index in self.order.iter().map(|(_, index)| index).chain(&self.older) {
            let Revision {
                number, ref object, ..
            } = *self.revisions.at(index);
            push_dictionaries(&mut found, number, object);
        }
        found
    }

    fn walk(&self, sink: &mut Sink<'_>) {
        for (number, _, dict) in self.dictionaries() {
            self.dictionary(sink, &object_site(number), dict);
        }
    }

    fn dictionary(&self, sink: &mut Sink<'_>, site: &Site, dict: &Dict) {
        let action = self.name(dict, "S");
        let script = self.value(dict, "JS");
        let kind = match script {
            Some(_) => Some("JavaScript"),
            None => action.filter(|name| ACTIVE_ACTIONS.contains(name)),
        };
        if let Some(name) = kind {
            let snippet = match script {
                Some(Object::String(bytes)) => text_string(bytes),
                _ => weavon_ast::join_text!("/S /", name),
            };
            sink.push(
                rules::PDF_ACTIVE,
                // A normal document has this action to show or hide a layer.
                if name == "SetOCGState" {
                    ShieldSeverity::Low
                } else {
                    ShieldSeverity::High
                },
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
            if markup::is_active_url(&uri) {
                sink.active(
                    rules::PDF_ACTIVE,
                    site,
                    &uri,
                    crate::shield::Message::ActiveLink,
                );
            }
            if markup::exfil_url(&uri) {
                sink.active(
                    rules::EXFIL_LINK,
                    site,
                    &uri,
                    crate::shield::Message::PdfLinkData,
                );
            }
        }
        self.check_keys(sink, rules::PDF_ATTR, site, dict, "Alt ActualText E TU");
    }

    #[inline(never)]
    fn check_string(&self, sink: &mut Sink<'_>, rule: Rule, site: &Site, value: &Object) {
        if let Object::String(bytes) = self.resolve(value) {
            check(sink, rule, site, &text_string(bytes));
        }
    }

    #[inline(never)]
    fn check_keys(&self, sink: &mut Sink<'_>, rule: Rule, site: &Site, dict: &Dict, keys: &str) {
        for value in keys.split(' ').filter_map(|key| get(dict, key)) {
            self.check_string(sink, rule, site, value);
        }
    }

    /// Returns the numbers of an array value.
    #[inline(never)]
    fn numbers(&self, dict: &Dict, key: &str) -> Vec<f64> {
        self.array(dict, key)
            .iter()
            .filter_map(|item| self.resolve(item).number())
            .collect()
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
                for value in self.items(dict, key) {
                    self.check_string(sink, rules::PDF_COMMENT, &site, value);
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
                self.check_string(sink, rules::PDF_META, &site, value);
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
            let kind = self.name(dict, "Type");
            let subtype = self.name(dict, "Subtype");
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
            if let Some(text) = content::form_text(self, sink, object, None, &site) {
                check(sink, rules::PDF_INVISIBLE, &site, &text.all());
            }
        }
    }

    fn file_comments(&self, sink: &mut Sink<'_>) {
        let binary_line = binary_comment_offset(self.bytes);
        let site = Site::part("comments");
        let read = |sink: &mut Sink<'_>, comments: &[Comment<'_>]| {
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
        read(sink, &self.comments);
        let mut full = false;
        let mut start = 0;
        for &(end, next) in self
            .ranges
            .iter()
            .chain(&[(self.bytes.len(), self.bytes.len())])
        {
            let bytes = self.bytes.get(..end).unwrap_or(self.bytes);
            let mut lexer = Lexer::new(bytes, start, self.max_depth);
            lexer.unclosed_left = Some(MAX_UNCLOSED);
            while let Some(token) = lexer.token() {
                if let lex::Token::Object(object) = token {
                    let mut found = Vec::new();
                    push_dictionaries(&mut found, 0, &object);
                    for (_, _, dict) in found {
                        self.dictionary(sink, &Site::default(), dict);
                    }
                }
            }
            read(sink, &lexer.comments);
            full |= lexer.full;
            start = next;
        }
        if full && !self.room.full {
            sink.note(&site, Message::PdfLimit);
        }
    }

    fn rect(&self, dict: &Dict, key: &str) -> Option<[f64; 4]> {
        let &[x1, y1, x2, y2] = self.numbers(dict, key).as_slice() else {
            return None;
        };
        Some([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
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

    #[inline(never)]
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
            note(sink, Message::PageDepth);
        }
        if pages.is_empty() {
            note(sink, Message::NoPages);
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
        seen: &mut HashSet<usize>,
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
        if number != 0 && !seen.insert(number as usize) {
            return;
        }
        let Some(dict) = self.resolve(node).dict() else {
            return;
        };
        let inherited = Inherited {
            media_box: self.rect(dict, "MediaBox").or(inherited.media_box),
            crop_box: self.rect(dict, "CropBox").or(inherited.crop_box),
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
    #[inline(never)]
    fn annotations(&self, sink: &mut Sink<'_>, page: &Page<'_>, site: &Site) {
        let Some(Object::Array(annotations)) = self.value(page.dict, "Annots") else {
            return;
        };
        for annotation in annotations {
            let Some(dict) = self.resolve(annotation).dict() else {
                continue;
            };
            self.check_keys(sink, rules::PDF_COMMENT, site, dict, "Contents RC Subj");
            let flags = self.whole(dict, "F").unwrap_or(0);
            let tiny = self
                .rect(dict, "Rect")
                .is_none_or(|[x1, y1, x2, y2]| x2 - x1 < 1.0 || y2 - y1 < 1.0);
            let hidden = flags & (ANNOTATION_HIDDEN | ANNOTATION_NO_VIEW) != 0
                || tiny
                || self.hidden_layer(get(dict, "OC"));
            let Some(appearances) = self.dict(dict, "AP") else {
                continue;
            };
            for (key, appearance) in appearances {
                let hidden = hidden || key != "N";
                match self.resolve(appearance) {
                    Object::Stream(..) => self.appearance(sink, page, site, appearance, hidden),
                    Object::Dict(states) => {
                        for (_, state) in states {
                            self.appearance(sink, page, site, state, hidden);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[inline(never)]
    fn appearance(
        &self,
        sink: &mut Sink<'_>,
        page: &Page<'_>,
        site: &Site,
        form: &Object,
        hidden: bool,
    ) {
        let Some(text) = content::form_text(self, sink, form, Some(page), site) else {
            return;
        };
        if hidden {
            check(sink, rules::PDF_COMMENT, site, &text.all());
        } else {
            visible(sink, site, &text.visible);
            let hidden = [text.invisible, text.outside].join("\n");
            check(sink, rules::PDF_INVISIBLE, site, &hidden);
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

fn visible(sink: &mut Sink<'_>, site: &Site, text: &str) {
    sink.unicode(site, text);
    markup::visible_paragraphs(sink, site, text);
}

fn check(sink: &mut Sink<'_>, rule: Rule, site: &Site, text: &str) {
    if super::unicode::has_text(text) {
        sink.hidden(rule, site, text);
    }
}
