//! The Word XML of a merge. A merged block takes its XML from ours or from
//! theirs when it can, because a block that Weavon writes again can lose its
//! format and its list number.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use weavon::ast::align::{Budget, Edit, SearchLimits, myers};
use weavon::ast::diff::{DELETION_CLASS, INSERTION_CLASS};
use weavon::ast::walk::{query_blocks, walk_mut};
use weavon::ast::{Block, Inline, Pandoc, Text};
use weavon::shared::stringify;
use weavon::{
    BlockHash, CompatMode, Context, Error, Extensions, OfficeShadow, Reader, ReaderOptions, Result,
    SourcePackage, TrackChanges, default_extensions, formats, hash_block,
};
use weavon_archive::media::sha1_hex;
use weavon_archive::ooxml::{Dialect, RunPiece, extract_run_text};
use weavon_archive::zip::ArchiveLimits;
use weavon_docx::edit::{
    Attribution, CommentAnchor, DocxComment, DocxEditError, DocxEditOutput, DocxIndex,
    DocxParagraph, EditTarget, TextEdit, comment_docx, edit_docx_text, index_docx,
};

use super::super::super::diff::{MediaNames, NameMedia};
use super::super::super::document::run_context;
use super::comments::{self, Comments, Marker};
use super::{change_attr, docx_extensions};

/// Each edit reads and checks the full file, so a merge has few edits.
const MAX_EDITS: usize = 200;
const SOURCE: &str = "merge.docx";
const COMMENTS_PART: &str = "word/comments.xml";
const EXTENDED_COMMENTS: &str = "word/commentsExtended.xml";

/// The name of the comments in a message of the merge.
pub(super) const COMMENTS: &str = "the comments";

pub(super) struct Side {
    pub(super) bytes: Vec<u8>,
    pub(super) doc: Pandoc,
    pub(super) comments: Comments,
    source: OfficeShadow,
}

impl Side {
    pub(super) fn read(bytes: Vec<u8>, names: &mut MediaNames) -> Result<Self> {
        let mut context = run_context(true);
        context.set_preserve_office_shadow(true);
        let doc = read_docx(&bytes, docx_extensions(), &mut context)?;
        let source = context
            .office_shadow
            .take()
            .ok_or_else(|| Error::UnknownReader("docx".into()))?;
        let mut side = Self {
            bytes,
            doc,
            comments: Comments::new(),
            source,
        };
        side.change(|doc, comments| {
            let from = &context.media;
            walk_mut(doc, &mut NameMedia { from, names });
            *comments = comments::take(doc);
        });
        // The reader drops the text of a comment when it keeps the styles.
        if side
            .comments
            .values()
            .any(|comment| comment.text.is_empty())
        {
            let extensions = default_extensions("docx");
            let mut doc = read_docx(&side.bytes, extensions, &mut run_context(true))?;
            side.comments.extend(comments::take(&mut doc));
        }
        Ok(side)
    }

    /// Changes the document. A block then has another hash, and its XML stays.
    pub(super) fn change(&mut self, change: impl FnOnce(&mut Pandoc, &mut Comments)) {
        let old_hashes: Vec<_> = self.doc.blocks.iter().map(hash_block).collect();
        change(&mut self.doc, &mut self.comments);
        let mut old_blocks = std::mem::take(&mut self.source.blocks);
        for (old, block) in old_hashes.iter().zip(&self.doc.blocks) {
            if let Some(xml) = old_blocks.remove(old) {
                let sources = self.source.blocks.entry(hash_block(block));
                sources.or_default().extend(xml);
            }
        }
        for (hash, xml) in old_blocks {
            self.source.blocks.entry(hash).or_insert(xml);
        }
    }

    /// Writes the texts of `merged` into the file, and its comments when
    /// `comments` has them.
    pub(super) fn with_texts(
        self,
        merged: &Pandoc,
        comments: Option<&Comments>,
        by: &Attribution,
        names: &mut MediaNames,
    ) -> Result<Self> {
        match put_texts(&self, merged, comments, by) {
            Some(bytes) => Self::read(bytes, names),
            None => Ok(self),
        }
    }

    fn package(&self) -> &SourcePackage {
        &self.source.package
    }

    pub(super) fn unseen(&self) -> Unseen {
        let mut unseen = Unseen::default();
        for (path, bytes) in &self.package().entries {
            if path == "word/document.xml" {
                let xml = String::from_utf8_lossy(bytes);
                // The section of the last paragraphs is not a break.
                let xml = xml.rsplit_once("</w:p>").map_or("", |(xml, _)| xml);
                let count = |name: &&str| xml.matches(name).count();
                let drawings = ["<w:drawing", "<w:pict", "<w:object"];
                let breaks = ["<w:sectPr", "w:type=\"page\"", "w:type=\"column\""];
                unseen.drawings = drawings.iter().map(count).sum();
                unseen.breaks = breaks.iter().map(count).sum();
            } else if path == COMMENTS_PART {
                let xml = String::from_utf8_lossy(bytes);
                let comments = xml.split("<w:comment ").skip(1);
                let unseen_comments = comments.filter(|xml| {
                    let id = attributes(xml, "w:id").next().unwrap_or_default();
                    !self.comments.contains_key(id)
                });
                unseen.comments = unseen_comments.map(run_text).collect();
            } else if path == EXTENDED_COMMENTS {
                let xml = String::from_utf8_lossy(bytes);
                let states = ["w15:done=\"1\"", "w15:paraIdParent="];
                unseen.comment_states = states.map(|state| xml.matches(state).count());
            } else if path.starts_with("word/header") || path.starts_with("word/footer") {
                unseen.headers.insert(header_text(bytes));
            } else if [
                "word/charts/chart",
                "word/diagrams/data",
                "word/embeddings/",
            ]
            .iter()
            .any(|start| path.starts_with(start))
            {
                unseen.objects.insert(sha1_hex(bytes));
            }
        }
        unseen
    }

    /// Returns `None` when a block has no source. A Word paragraph with a text
    /// box becomes two or more blocks, and the reader records no source for
    /// them.
    fn blocks(&self) -> Option<Vec<SourceBlock<'_>>> {
        let mut used = HashMap::<_, usize>::new();
        let blocks = self.doc.blocks.iter().map(|block| {
            let hash = hash_block(block);
            let used = used.entry(hash).or_default();
            let xml = self.source.blocks.get(&hash)?.get(*used)?;
            *used += 1;
            Some(SourceBlock {
                hash: hash_without_start(block),
                xml,
            })
        });
        blocks.collect()
    }
}

fn read_docx(bytes: &[u8], extensions: Extensions, context: &mut Context) -> Result<Pandoc> {
    let mut options = ReaderOptions::default();
    options.extensions = extensions;
    options.native_features = true;
    options.track_changes = TrackChanges::AllChanges;
    match formats::reader_with_mode("docx", CompatMode::Native) {
        Some(Reader::Binary(reader)) => reader.read(bytes, &options, context),
        _ => Err(Error::UnknownReader("docx".into())),
    }
}

struct SourceBlock<'a> {
    hash: BlockHash,
    xml: &'a Arc<str>,
}

/// The parts of a Word file that the document does not have, so that a merge of
/// two documents does not see their changes.
#[derive(Default)]
pub(super) struct Unseen {
    headers: BTreeSet<String>,
    objects: BTreeSet<String>,
    drawings: usize,
    breaks: usize,
    /// The texts of the comments with no marker in the document, for example a
    /// comment on a place and not on words.
    comments: BTreeSet<String>,
    /// The number of resolved comments and of replies.
    comment_states: [usize; 2],
}

impl Unseen {
    /// Returns the name of each part with a change of theirs that the merged
    /// file does not have.
    pub(super) fn missing([base, ours, theirs]: &[Self; 3], merged: &Self) -> Vec<&'static str> {
        let has_change = |part: fn(&Self) -> &BTreeSet<String>| {
            part(theirs) != part(base) && part(theirs) != part(merged)
        };
        let has_other_count =
            |count: fn(&Self) -> usize| count(merged) + count(base) != count(ours) + count(theirs);
        let mut missing = Vec::new();
        if has_change(|file| &file.headers) {
            missing.push("the headers and the footers");
        }
        if has_change(|file| &file.objects) || has_other_count(|file| file.drawings) {
            missing.push("the pictures, the charts and the shapes");
        }
        if has_other_count(|file| file.breaks) {
            missing.push("the sections and the page breaks");
        }
        if has_change(|file| &file.comments)
            || has_other_count(|file| file.comment_states[0])
            || has_other_count(|file| file.comment_states[1])
        {
            missing.push(COMMENTS);
        }
        missing
    }
}

fn header_text(xml: &[u8]) -> String {
    let Ok(runs) = extract_run_text(xml, 0..xml.len(), Dialect::Word) else {
        return sha1_hex(xml);
    };
    // Word saves the last page number in the header.
    let texts = runs
        .pieces()
        .iter()
        .filter_map(|piece| runs.text().get(piece.text.clone()));
    texts
        .filter(|text| !text.bytes().all(|byte| byte.is_ascii_digit()))
        .collect()
}

fn run_text(xml: &str) -> String {
    let runs = xml.split("<w:t").skip(1);
    let texts = runs.filter_map(|run| run.split_once('>')?.1.split('<').next());
    texts.collect()
}

/// Returns the package of ours with the XML of each merged block, and the
/// place of each merged block that has no XML. Refuses a file of ours with a
/// block that has no source, because the merged file would lose a part of ours.
/// `merged` gets its comments again.
pub(super) fn of_merge(
    merged: &mut Pandoc,
    comments: &Comments,
    ours: &Side,
    theirs: Side,
    by: &Attribution,
    names: &mut MediaNames,
) -> Result<(OfficeShadow, Vec<usize>)> {
    let our_blocks = ours.blocks().ok_or_else(|| {
        crate::opt_err(
            "weavon git-setup: Weavon cannot write this merge, because the merged file would lose a part of the file of ours, such as a text box.",
        )
    })?;
    let mut blocks: Vec<_> = merged
        .blocks
        .iter()
        .map(|block| (hash_without_start(block), None))
        .collect();
    add_sources(&mut blocks, &our_blocks, |xml| Some(Arc::clone(xml)));
    if same_format(ours.package(), theirs.package()) {
        if let Some(their_blocks) = theirs.blocks() {
            add_sources(&mut blocks, &their_blocks, copy_to_other_file);
        }
        if blocks.iter().any(|(_, xml)| xml.is_none()) {
            let theirs = theirs.with_texts(merged, None, by, names)?;
            if let Some(their_blocks) = theirs.blocks() {
                add_sources(&mut blocks, &their_blocks, copy_to_other_file);
            }
        }
    }
    let mut source = ours.source.clone();
    for block in &ours.doc.blocks {
        source.blocks.remove(&hash_block(block));
    }
    let mut deleted: HashSet<_> = ours.comments.keys().map(Text::to_string).collect();
    for (id, _) in comments::listed(merged, comments) {
        deleted.remove(id.as_str());
    }
    if !deleted.is_empty() {
        source.archive = None;
        delete_comments(Arc::make_mut(&mut source.package), &deleted);
    }
    // The writer writes the text of a comment only when it writes the block.
    for (block, (_, xml)) in merged.blocks.iter().zip(&mut blocks) {
        if comments::has_change(block, comments, &ours.comments) {
            *xml = None;
        }
    }
    comments::put(merged, comments);
    let mut missing = Vec::new();
    for (at, (block, (_, xml))) in merged.blocks.iter().zip(blocks).enumerate() {
        match xml {
            Some(xml) => source.record_block(block, xml),
            None => missing.push(at),
        }
    }
    Ok((source, missing))
}

fn delete_comments(package: &mut SourcePackage, ids: &HashSet<String>) {
    let comment = ["w:comment", "w:id", "</w:comment>"];
    let paragraphs = delete_elements(package, COMMENTS_PART, comment, ids);
    let state = ["w15:commentEx", "w15:paraId", "/>"];
    delete_elements(package, EXTENDED_COMMENTS, state, &paragraphs);
}

/// Deletes the elements with these identifiers and returns the identifier of
/// each paragraph in them.
fn delete_elements(
    package: &mut SourcePackage,
    path: &str,
    [tag, id, end]: [&str; 3],
    ids: &HashSet<String>,
) -> HashSet<String> {
    let mut paragraphs = HashSet::new();
    let Some(bytes) = package.entries.get_mut(path) else {
        return paragraphs;
    };
    let xml = String::from_utf8_lossy(bytes).into_owned();
    let start = format!("<{tag} ");
    let mut parts = xml.split(&start);
    let mut kept = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if attributes(part, id)
            .next()
            .is_some_and(|id| ids.contains(id))
        {
            let (element, rest) = part.split_once(end).unwrap_or((part, ""));
            paragraphs.extend(attributes(element, "w14:paraId").map(str::to_owned));
            kept.push_str(rest);
        } else {
            kept.push_str(&start);
            kept.push_str(part);
        }
    }
    *bytes = kept.into_bytes();
    paragraphs
}

fn attributes<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    let values = xml.split(name).skip(1);
    values.filter_map(|rest| Some(rest.strip_prefix("=\"")?.split_once('"')?.0))
}

/// Gives the XML of `side` to each block that has no XML. The place of a block
/// decides between equal blocks, because an empty paragraph can have a page
/// break or a section break that the document does not show.
fn add_sources(
    blocks: &mut [(BlockHash, Option<Arc<str>>)],
    side: &[SourceBlock<'_>],
    copy: impl Fn(&Arc<str>) -> Option<Arc<str>>,
) {
    let old: Vec<_> = side.iter().map(|block| block.hash).collect();
    let new: Vec<_> = blocks.iter().map(|(hash, _)| *hash).collect();
    let places = same_places(&old, &new);
    let used: HashSet<_> = places.iter().flatten().copied().collect();
    let mut moved = HashMap::<_, VecDeque<_>>::new();
    for (at, hash) in old.iter().enumerate() {
        if !used.contains(&at) {
            moved.entry(hash).or_default().push_back(at);
        }
    }
    for ((hash, xml), place) in blocks.iter_mut().zip(places) {
        if xml.is_none() {
            let place = place.or_else(|| moved.get_mut(hash)?.pop_front());
            *xml = place.and_then(|at| copy(side.get(at)?.xml));
        }
    }
}

/// An identifier has another meaning in a different file, and a drawing has
/// identifiers with many names.
fn copy_to_other_file(xml: &Arc<str>) -> Option<Arc<str>> {
    let mut names = [":id", ":drawing", ":pict", ":object"].iter();
    (!names.any(|name| xml.contains(name))).then(|| without_paragraph_ids(xml).into())
}

fn without_paragraph_ids(xml: &str) -> String {
    let mut parts = xml.split(" w14:paraId=\"");
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text.push_str(part.split_once('"').map_or(part, |(_, rest)| rest));
    }
    text
}

/// Word counts the items of a list, so the source of a list does not have its
/// start number.
fn hash_without_start(block: &Block) -> BlockHash {
    match block {
        Block::OrderedList(list) => {
            let mut list = list.clone();
            list.0.start = 1;
            hash_block(&Block::OrderedList(list))
        }
        block => hash_block(block),
    }
}

fn same_format(ours: &SourcePackage, theirs: &SourcePackage) -> bool {
    let namespaces = |package: &SourcePackage| {
        let xml = std::str::from_utf8(package.get("word/document.xml")?).ok()?;
        Some(xml.split_once("<w:body")?.0.to_owned())
    };
    namespaces(ours).is_some()
        && namespaces(ours) == namespaces(theirs)
        && ["word/styles.xml", "word/numbering.xml"]
            .iter()
            .all(|part| ours.get(part) == theirs.get(part))
}

/// The text has the side of ours of each conflict.
#[derive(Default, PartialEq)]
struct Paragraph {
    text: String,
    conflicts: Vec<TextConflict>,
    /// The identifier and the words of each comment. A comment that ends in
    /// another paragraph has no words.
    comments: Vec<(Text, Range<usize>)>,
}

#[derive(PartialEq)]
struct TextConflict {
    ours: Range<usize>,
    theirs: Text,
}

impl Paragraph {
    fn new(inlines: &[Inline], by: &Attribution) -> Self {
        let [deletion, insertion] =
            [DELETION_CLASS, INSERTION_CLASS].map(|class| change_attr(class, by));
        let mut paragraph = Self::default();
        let mut open = HashMap::new();
        for inline in inlines {
            let start = paragraph.text.len();
            match comments::marker(inline) {
                Some((Marker::Start, id)) => {
                    open.insert(id.clone(), paragraph.comments.len());
                    paragraph.comments.push((id, start..start));
                    continue;
                }
                Some((Marker::End, id)) => {
                    let place = open.get(&id);
                    if let Some((_, words)) = place.and_then(|at| paragraph.comments.get_mut(*at)) {
                        words.end = start;
                    }
                    continue;
                }
                None => {}
            }
            let text = stringify(std::slice::from_ref(inline));
            match inline {
                Inline::Span(span) if span.0 == insertion => match paragraph.conflicts.last_mut() {
                    Some(conflict) if conflict.ours.end == start && conflict.theirs.is_empty() => {
                        conflict.theirs = text;
                    }
                    _ => paragraph.conflicts.push(TextConflict {
                        ours: start..start,
                        theirs: text,
                    }),
                },
                Inline::Span(span) if span.0 == deletion => {
                    paragraph.text.push_str(&text);
                    paragraph.conflicts.push(TextConflict {
                        ours: start..paragraph.text.len(),
                        theirs: Text::default(),
                    });
                }
                _ => paragraph.text.push_str(&text),
            }
        }
        paragraph
    }
}

fn paragraphs(doc: &Pandoc, by: &Attribution) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    query_blocks(doc, |block| match block {
        Block::Para(inlines) | Block::Plain(inlines) => {
            paragraphs.push(Paragraph::new(inlines, by));
        }
        Block::Header(header) => paragraphs.push(Paragraph::new(&header.2, by)),
        _ => {}
    });
    paragraphs
}

/// Leaves a paragraph as it is when its place is not sure or an edit fails.
/// The merge then writes the block again or stops.
fn put_texts(
    side: &Side,
    merged: &Pandoc,
    comments: Option<&Comments>,
    by: &Attribution,
) -> Option<Vec<u8>> {
    let index = index_docx(&side.bytes, SOURCE, ArchiveLimits::default()).ok()?;
    let body = &index.paragraphs.first()?.part_path;
    let body_xml = side.package().get(body)?;
    let mut places = HashMap::<_, VecDeque<_>>::new();
    for paragraph in &index.paragraphs {
        if paragraph.part_path == *body {
            let places = places.entry(paragraph.text.as_str()).or_default();
            places.push_back(paragraph);
        }
    }
    let (old, new) = (paragraphs(&side.doc, by), paragraphs(merged, by));
    let mut counts = HashMap::<_, usize>::new();
    for paragraph in &old {
        *counts.entry(paragraph.text.as_str()).or_default() += 1;
    }
    // Word can have text that the document does not have, for example in a cell
    // below a merged cell. The place of the same text is then not sure.
    places.retain(|text, places| counts.get(text) == Some(&places.len()));
    let places: Vec<_> = old
        .iter()
        .map(|paragraph| places.get_mut(paragraph.text.as_str())?.pop_front())
        .collect();
    let mut package = EditedPackage {
        source: &side.bytes,
        edited: None,
        left: MAX_EDITS,
    };
    for (removed, added) in changed_ranges(&old, &new)? {
        if removed.len() != added.len() {
            continue;
        }
        for (at, paragraph) in removed.zip(new.get(added)?) {
            let Some(Some(place)) = places.get(at) else {
                continue;
            };
            let Some(edits) = edits(place, body_xml, paragraph, by) else {
                continue;
            };
            package.edit_all(&edits, edit_docx_text);
            let old = old.get(at).map_or(&[][..], |old| &old.comments);
            let comments = comments.map(|comments| new_comments(old, paragraph, comments, place));
            for comment in comments.unwrap_or_default() {
                package.edit_all(&[comment], comment_docx);
            }
        }
    }
    if let (Some(comments), Some(part)) = (comments, comments_part(&index)) {
        for (old, new) in comments::changed_texts(merged, comments, &side.comments) {
            if let (Some(old), Some(new)) = (plain_text(old), plain_text(new)) {
                let edit = TextEdit::new(EditTarget::Part(part.to_owned()), old, new);
                package.edit_all(&[edit], edit_docx_text);
            }
        }
    }
    package.edited
}

struct EditedPackage<'a> {
    source: &'a [u8],
    edited: Option<Vec<u8>>,
    /// The number of edits that the merge can still make.
    left: usize,
}

impl EditedPackage<'_> {
    /// Makes all edits, or none when one of them fails.
    fn edit_all<E>(
        &mut self,
        edits: &[E],
        edit: fn(
            &[u8],
            &str,
            &E,
            ArchiveLimits,
        ) -> std::result::Result<DocxEditOutput, DocxEditError>,
    ) {
        let Some(left) = self.left.checked_sub(edits.len()) else {
            return;
        };
        self.left = left;
        let mut bytes = None;
        for one in edits {
            let old = bytes.as_ref().or(self.edited.as_ref());
            let old = old.map_or(self.source, Vec::as_slice);
            match edit(old, SOURCE, one, ArchiveLimits::default()) {
                Ok(output) => bytes = Some(output.bytes),
                Err(_) => return,
            }
        }
        self.edited = bytes.or(self.edited.take());
    }
}

fn comments_part(index: &DocxIndex) -> Option<&str> {
    let mut parts = index
        .paragraphs
        .iter()
        .map(|paragraph| &*paragraph.part_path);
    parts.find(|part| part.starts_with("word/comments"))
}

/// Returns `None` for a text with a format, because an edit writes only text.
fn plain_text(inlines: &[Inline]) -> Option<String> {
    let mut text = String::new();
    for inline in inlines {
        match inline {
            Inline::Str(part) => text.push_str(part),
            Inline::Space | Inline::SoftBreak => text.push(' '),
            _ => return None,
        }
    }
    Some(text)
}

fn new_comments(
    old: &[(Text, Range<usize>)],
    new: &Paragraph,
    comments: &Comments,
    place: &DocxParagraph,
) -> Vec<DocxComment> {
    let old: HashSet<_> = old.iter().map(|(id, _)| id).collect();
    let added = new.comments.iter().filter(|(id, _)| !old.contains(id));
    let comments = added.filter_map(|(id, words)| {
        let comment = comments.get(id)?;
        let words = new
            .text
            .get(words.clone())
            .filter(|words| !words.is_empty())?;
        let by = Attribution::new(comment.field("author")?, comment.field("date")?).ok()?;
        let anchor = CommentAnchor::Text {
            target: EditTarget::Block(place.block_number),
            find: words.to_owned(),
        };
        Some(DocxComment::new(anchor, plain_text(&comment.text)?, by))
    });
    comments.collect()
}

fn edits(
    place: &DocxParagraph,
    body_xml: &[u8],
    new: &Paragraph,
    by: &Attribution,
) -> Option<Vec<TextEdit>> {
    let runs = extract_run_text(body_xml, place.xml_range.clone(), Dialect::Word).ok()?;
    let mut text = place.text.clone();
    if runs.text() != text {
        return None;
    }
    let format = |piece: &RunPiece| {
        let xml = body_xml.get(piece.run_bytes.start..piece.xml_bytes.start)?;
        let xml = std::str::from_utf8(xml).ok()?;
        xml.get(xml.find("rPr>")?..xml.rfind("rPr>")?)
    };
    let [old_words, new_words] =
        [&place.text, &new.text].map(|text| text.split_inclusive(' ').collect::<Vec<_>>());
    let target = EditTarget::Block(place.block_number);
    let mut edits = Vec::new();
    // The last edit comes first, so that the ranges before it stay correct.
    let mut unchanged_end = text.len();
    for (removed, added) in changed_ranges(&old_words, &new_words)?.into_iter().rev() {
        let at = old_words.get(..removed.start)?.concat().len();
        let removed = old_words.get(removed)?.concat();
        let added = new_words.get(added)?.concat();
        let (before, after) = same_ends(&removed, &added);
        let change = at + before..at + removed.len() - after;
        let added = added.get(before..added.len() - after)?;

        // The new text gets the format of the first run that it replaces.
        let touched =
            |piece: &&RunPiece| piece.text.start < change.end && change.start < piece.text.end;
        let mut formats: Vec<_> = runs.pieces().iter().filter(touched).map(format).collect();
        formats.dedup();
        if formats.len() > 1 && !added.is_empty() {
            return None;
        }
        let mut found = change.clone();
        if !is_unique(&text, &found) {
            let run = runs.pieces().iter().map(|piece| &piece.text).find(|run| {
                !run.is_empty() && run.start <= change.start && change.end <= run.end
            })?;
            let limit = run.start..run.end.min(unchanged_end);
            found = widen_to_unique(&text, found, limit)?;
        }
        let kept_before = text.get(found.start..change.start)?;
        let kept_after = text.get(change.end..found.end)?;
        let put = [kept_before, added, kept_after].concat();
        edits.push(TextEdit::new(target.clone(), text.get(found)?, put));
        unchanged_end = change.start;
        text.replace_range(change, added);
    }
    for conflict in new.conflicts.iter().rev() {
        let ours = text.get(conflict.ours.clone())?;
        let edit = TextEdit::new(target.clone(), ours, conflict.theirs.as_str());
        edits.push(edit.with_tracked_changes(by.clone()));
    }
    Some(edits)
}

/// Returns the length of the same text at the start and at the end.
fn same_ends(old: &str, new: &str) -> (usize, usize) {
    fn same(pairs: impl Iterator<Item = (char, char)>) -> usize {
        let same = pairs.take_while(|(old, new)| old == new);
        same.map(|(letter, _)| letter.len_utf8()).sum()
    }
    let start = same(old.chars().zip(new.chars()));
    let [old, new] = [old, new].map(|text| text.get(start..).unwrap_or_default());
    (start, same(old.chars().rev().zip(new.chars().rev())))
}

fn is_unique(text: &str, range: &Range<usize>) -> bool {
    let found = text.get(range.clone()).unwrap_or_default();
    !found.is_empty() && text.matches(found).nth(1).is_none()
}

fn widen_to_unique(
    text: &str,
    mut range: Range<usize>,
    limit: Range<usize>,
) -> Option<Range<usize>> {
    let mut step = 1;
    while !is_unique(text, &range) {
        let before = text.get(limit.start..range.start)?;
        let after = text.get(range.end..limit.end)?;
        if before.is_empty() && after.is_empty() {
            return None;
        }
        range.start -= before
            .chars()
            .rev()
            .take(step)
            .map(char::len_utf8)
            .sum::<usize>();
        range.end += after.chars().take(step).map(char::len_utf8).sum::<usize>();
        step *= 2;
    }
    Some(range)
}

/// Returns for each item of `new` its place in `old`.
fn same_places<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Option<usize>> {
    let all = || vec![(0..old.len(), 0..new.len())];
    let mut changes = changed_ranges(old, new).unwrap_or_else(all);
    changes.push((old.len()..old.len(), new.len()..new.len()));
    let mut places = Vec::new();
    let mut next = 0;
    for (removed, added) in changes {
        places.extend((next..removed.start).map(Some));
        places.extend(added.map(|_| None));
        next = removed.end;
    }
    places
}

fn changed_ranges<T: PartialEq>(old: &[T], new: &[T]) -> Option<Vec<(Range<usize>, Range<usize>)>> {
    let limits = SearchLimits {
        max_edit_distance: 2 * MAX_EDITS,
        max_work: usize::MAX,
    };
    let mut go = || true;
    let mut budget = Budget::new(usize::MAX, &mut go);
    let same = |x: usize, y: usize| old.get(x) == new.get(y);
    let edits = myers(old.len(), new.len(), limits, &mut budget, same)?;
    let (mut x, mut y) = (0, 0);
    let mut changes = Vec::new();
    for run in edits.chunk_by(|a, b| (*a == Edit::Same) == (*b == Edit::Same)) {
        let start = (x, y);
        x += run.iter().filter(|edit| **edit != Edit::New).count();
        y += run.iter().filter(|edit| **edit != Edit::Old).count();
        if run.first() != Some(&Edit::Same) {
            changes.push((start.0..x, start.1..y));
        }
    }
    Some(changes)
}
