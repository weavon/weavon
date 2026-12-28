use std::ops::Range;

use weavon_archive::ooxml::ReplaceError;
use weavon_archive::opc::{parse_relationships, rels_part_for};
use weavon_archive::xml::{XmlDoc, XmlOptions, parse};
use weavon_archive::zip::ArchiveLimits;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::attribution::Attribution;
use super::error::{DocxEditError, EditResult};
use super::index::{FreshIds, Package, PackagePart, PartKind, xml_limits};
use super::insert::{ParagraphAnchor, push_text};
use super::output::{Budget, Sink, concat_parts, push_parts, push_u64};
use super::publish::{DocxEditOutput, Origin, PartEdit, publish};
use super::replace::{EditTarget, TextEdit, check_new_text, find_matches, resolve, write_part};
use super::runs::{Markup, comment_end, comment_start};
use super::scan::{STRICT_WORD_URI, WORD_URI, WordPrefix};

const CONTENT_TYPES: &str = "[Content_Types].xml";
const RELATIONSHIPS_URI: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// The text that a comment marks. The text is in the main document part.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommentAnchor {
    /// The content of one paragraph.
    Paragraph(ParagraphAnchor),
    /// The one match of `find` in `target`. A match can cross run boundaries
    /// but not paragraph boundaries.
    Text {
        /// The paragraphs to search.
        target: EditTarget,
        /// The text to mark.
        find: String,
    },
}

/// A new comment of a DOCX package.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxComment {
    /// The text that the comment marks.
    pub anchor: CommentAnchor,
    /// The text of the comment. A `\t` is a `w:tab`, and a `\n` is a `w:br`.
    pub text: String,
    /// The author and the date of the comment.
    pub by: Attribution,
}

impl DocxComment {
    /// Returns the comment `text` by `by` on `anchor`.
    pub fn new(anchor: CommentAnchor, text: impl Into<String>, by: Attribution) -> Self {
        DocxComment {
            anchor,
            text: text.into(),
            by,
        }
    }
}

/// Adds a comment to the DOCX package `bytes`, and returns the edited
/// package after the check before publish.
///
/// The main document part gets a `w:commentRangeStart` and a
/// `w:commentRangeEnd` around the anchor, and a run with a
/// `w:commentReference` after it (ECMA-376 Part 1 section 17.13.4). A run
/// that the anchor starts or ends in splits into two runs with the same
/// properties. The comments part gets a `w:comment` with a `w:id` that no
/// element of a text part has. A package with no comments part gets a new
/// part next to the main document part, its relationship, and its content
/// type. Each other ZIP entry is a byte copy of the source entry.
///
/// # Errors
///
/// The package or a part is not valid, the anchor is stale or not in the
/// main document part, the text to mark does not occur exactly once, the
/// comment text has a character that a DOCX part cannot hold, an edited
/// part is larger than the limits, or the written package fails the check.
pub fn comment_docx(
    bytes: &[u8],
    source_id: &str,
    comment: &DocxComment,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    comment_docx_inner(bytes, source_id, comment, limits).map_err(|err| *err)
}

fn comment_docx_inner(
    bytes: &[u8],
    source_id: &str,
    comment: &DocxComment,
    limits: ArchiveLimits,
) -> EditResult<DocxEditOutput> {
    check_new_text(&comment.text)?;
    let mut package = Package::open(bytes, source_id, limits)?;
    if let CommentAnchor::Text { target, find } = &comment.anchor {
        if find.is_empty() {
            return Err(DocxEditError::replace_err(ReplaceError::EmptyOld));
        }
        if let EditTarget::Part(path) = target {
            package.load_part(path)?;
        }
    }
    let main = package.main_part()?.path.clone();
    let rels_path = rels_part_for(&main);
    let rels = package.read_entry(&rels_path)?;
    let types = package.read_entry(CONTENT_TYPES)?;
    let mut ids = package.fresh_ids();
    let id = ids.take()?;
    let mut budget = Budget::new(limits);
    let mut edits = vec![anchor(&package, comment, id, &mut ids, &mut budget)?];
    match package
        .parts
        .iter()
        .find(|part| part.kind == PartKind::Comments)
    {
        Some(part) => edits.push(append_comment(&package, part, comment, id, &mut budget)?),
        None => {
            let new = NewCommentsPart {
                main: &main,
                rels_path: &rels_path,
                rels: rels.as_deref(),
                types: types
                    .as_deref()
                    .ok_or_else(|| DocxEditError::missing_part(CONTENT_TYPES))?,
                limits,
            };
            edits.extend(new.edits(&package, comment, id, &mut budget)?);
        }
    }
    publish(package.source, &package.index.revision, edits, limits)
}

struct NewCommentsPart<'a> {
    main: &'a str,
    rels_path: &'a str,
    rels: Option<&'a [u8]>,
    types: &'a [u8],
    limits: ArchiveLimits,
}

impl<'a> NewCommentsPart<'a> {
    fn edits(
        &self,
        package: &Package<'_>,
        comment: &DocxComment,
        id: u32,
        budget: &mut Budget,
    ) -> EditResult<Vec<PartEdit<'a>>> {
        let (uri, kind) = if package.main_part()?.tree.strict {
            (
                STRICT_WORD_URI,
                crate::cold::get(crate::cold::REL_COMMENTS_STRICT),
            )
        } else {
            (WORD_URI, crate::cold::get(crate::cold::REL_COMMENTS))
        };
        let types = utf8(CONTENT_TYPES, self.types)?;
        let folder = self.main.rsplit_once('/').map_or("", |(folder, _)| folder);
        let document = parse_part(CONTENT_TYPES, types, self.limits)?;
        let path = free_part_name(package, folder, &document);
        let file = path.rsplit('/').next().unwrap_or(&path).to_owned();
        let entry = comment_element(
            &WordPrefix {
                prefix: "w:".into(),
                declaration: String::new(),
            },
            id,
            comment,
        );
        let part = concat_parts(&[
            crate::cold::get(crate::cold::XML_DECL_STANDALONE),
            "<w:comments xmlns:w=\"",
            uri,
            "\">",
            &entry,
            "</w:comments>",
        ]);
        let mut out = budget.part(&path, &[]);
        out.push(part.as_bytes())?;
        let mut edits = vec![PartEdit {
            path: path.clone(),
            kind: PartKind::Comments,
            source_bytes: None,
            base: &[],
            bytes: out.into_bytes(),
            origins: new_origins(comment).collect(),
        }];
        let relationship_part = |id: &str, prefix: &str| {
            concat_parts(&[
                "<",
                prefix,
                "Relationship Id=\"",
                id,
                "\" Type=\"",
                kind,
                "\" Target=\"",
                &file,
                "\"/>",
            ])
        };
        let mut overrides = vec![concat_parts(&[
            "Override PartName=\"/",
            &path,
            "\" ContentType=\"",
            crate::cold::get(crate::cold::MIME_COMMENTS),
            "\"",
        ])];
        let rels = match self.rels {
            Some(rels) => {
                let text = utf8(self.rels_path, rels)?;
                let id = free_relationship_id(self.rels_path, text, self.limits)?;
                let root = root_of(self.rels_path, text)?;
                let element = relationship_part(&id, &root.prefix);
                let mut out = budget.part(self.rels_path, rels);
                push_into_root(&root, text, &element, &mut out)?;
                out.into_bytes()
            }
            None => {
                if !has_rels_type(&document, self.rels_path) {
                    overrides.push(concat_parts(&[
                        "Default Extension=\"rels\" ContentType=\"",
                        crate::cold::get(crate::cold::MIME_RELS),
                        "\"",
                    ]));
                }
                let rel_elem = relationship_part("rId1", "");
                let part = concat_parts(&[
                    crate::cold::get(crate::cold::XML_DECL_STANDALONE),
                    "<Relationships xmlns=\"",
                    RELATIONSHIPS_URI,
                    "\">",
                    &rel_elem,
                    "</Relationships>",
                ]);
                let mut out = budget.part(self.rels_path, &[]);
                out.push(part.as_bytes())?;
                out.into_bytes()
            }
        };
        edits.push(PartEdit {
            path: self.rels_path.to_owned(),
            kind: PartKind::Other,
            source_bytes: self.rels,
            base: &[],
            bytes: rels,
            origins: Vec::new(),
        });
        let root = root_of(CONTENT_TYPES, types)?;
        let mut elements = String::new();
        for element in &overrides {
            push_parts(&mut elements, &["<", &root.prefix, element, "/>"]);
        }
        let mut out = budget.part(CONTENT_TYPES, self.types);
        push_into_root(&root, types, &elements, &mut out)?;
        edits.push(PartEdit {
            path: CONTENT_TYPES.to_owned(),
            kind: PartKind::Other,
            source_bytes: Some(self.types),
            base: &[],
            bytes: out.into_bytes(),
            origins: Vec::new(),
        });
        Ok(edits)
    }
}

fn anchor<'p>(
    package: &'p Package<'_>,
    comment: &DocxComment,
    id: u32,
    ids: &mut FreshIds,
    budget: &mut Budget,
) -> EditResult<PartEdit<'p>> {
    let outside = |part: &PackagePart| {
        Box::new(DocxEditError::CommentOutsideBody {
            part: part.path.clone(),
        })
    };
    match &comment.anchor {
        CommentAnchor::Text { target, find } => {
            let edit = TextEdit::new(target.clone(), find.as_str(), find.as_str());
            let found = find_matches(package, &edit)?;
            let (part, groups) = found
                .into_iter()
                .next()
                .ok_or_else(|| Box::new(DocxEditError::NoMatch))?;
            if part.kind != PartKind::Document {
                return Err(outside(part));
            }
            write_part(
                package,
                part,
                &groups,
                Some(Markup::Comment { id }),
                ids,
                budget,
            )
        }
        CommentAnchor::Paragraph(anchor) => {
            let target = match anchor {
                ParagraphAnchor::Block(block) => EditTarget::Block(*block),
                ParagraphAnchor::ParaId {
                    para_id,
                    expect_text_sha256,
                } => EditTarget::ParaId {
                    para_id: *para_id,
                    expect_text_sha256: *expect_text_sha256,
                },
            };
            let found = resolve(package, &target)?
                .into_iter()
                .next()
                .ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_PARA_ANCHOR))?;
            let part = found.part;
            if part.kind != PartKind::Document {
                return Err(outside(part));
            }
            let node = part
                .tree
                .paragraphs()
                .nth(found.paragraphs.start)
                .ok_or_else(|| {
                    DocxEditError::verify_box(Some(&part.path), "the paragraph is missing")
                })?;
            let source = utf8(&part.path, &part.bytes)?;
            let name = source.get(node.name.clone()).unwrap_or_default();
            let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
            let word = part.tree.word_prefix(node.name.start, prefix);
            let (start, end) = (comment_start(&word, id), comment_end(&word, id));
            let mut out = budget.part(&part.path, &part.bytes);
            if node.content.start == node.range.end {
                let tag = source.get(node.range.clone()).unwrap_or_default();
                let open = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
                out.copy(0..node.range.start)?;
                let closed = concat_parts(&[open, ">", &start, &end, "</", name, ">"]);
                out.push(closed.as_bytes())?;
                out.copy(node.range.end..part.bytes.len())?;
            } else {
                let at = after_properties(source, node.content.clone());
                out.copy(0..at)?;
                out.push(start.as_bytes())?;
                out.copy(at..node.content.end)?;
                out.push(end.as_bytes())?;
                out.copy(node.content.end..part.bytes.len())?;
            }
            let base = package.paragraphs(part);
            Ok(PartEdit {
                path: part.path.clone(),
                kind: part.kind,
                source_bytes: Some(&part.bytes),
                base,
                bytes: out.into_bytes(),
                origins: kept(base.iter().map(|paragraph| paragraph.text_sha256)),
            })
        }
    }
}

fn after_properties(source: &str, content: Range<usize>) -> usize {
    let bytes = source.as_bytes().get(content.clone()).unwrap_or_default();
    let mut scanner = Scanner::new(bytes);
    let mut depth = 0usize;
    let mut properties = false;
    loop {
        let Ok(token) = scanner.read() else {
            return content.start;
        };
        let body = source
            .get(content.start + token.body.start..content.start + token.body.end)
            .unwrap_or_default();
        match token.kind {
            Kind::Text if depth == 0 && body.bytes().all(xml_scan::is_space) => {}
            Kind::Start | Kind::Empty if depth == 0 => {
                if local(xml_scan::split_name(body).0) != "pPr" {
                    return content.start;
                }
                if token.kind == Kind::Empty {
                    return content.start + scanner.position();
                }
                properties = true;
                depth = 1;
            }
            Kind::Start => depth += 1,
            Kind::End if properties => {
                depth -= 1;
                if depth == 0 {
                    return content.start + scanner.position();
                }
            }
            Kind::Comment | Kind::Pi => {}
            _ if depth > 0 => {}
            _ => return content.start,
        }
    }
}

fn append_comment<'p>(
    package: &'p Package<'_>,
    part: &'p PackagePart,
    comment: &DocxComment,
    id: u32,
    budget: &mut Budget,
) -> EditResult<PartEdit<'p>> {
    let source = utf8(&part.path, &part.bytes)?;
    let root = root_of(&part.path, source)?;
    let word = part
        .tree
        .word_prefix(root.start_tag.start + 1, &root.prefix);
    let entry = comment_element(&word, id, comment);
    let mut out = budget.part(&part.path, &part.bytes);
    push_into_root(&root, source, &entry, &mut out)?;
    let base = package.paragraphs(part);
    let mut origins = kept(base.iter().map(|paragraph| paragraph.text_sha256));
    origins.extend(new_origins(comment));
    Ok(PartEdit {
        path: part.path.clone(),
        kind: part.kind,
        source_bytes: Some(&part.bytes),
        base,
        bytes: out.into_bytes(),
        origins,
    })
}

fn comment_element(word: &WordPrefix, id: u32, comment: &DocxComment) -> String {
    let prefix = &word.prefix;
    let mut xml = concat_parts(&["<", prefix, "comment"]);
    comment.by.push_attributes(word, id, &mut xml);
    push_parts(
        &mut xml,
        &[
            "><",
            prefix,
            "p><",
            prefix,
            "r><",
            prefix,
            "annotationRef/></",
            prefix,
            "r>",
        ],
    );
    if !comment.text.is_empty() {
        push_parts(&mut xml, &["<", prefix, "r>"]);
        push_text(prefix, &comment.text, &mut xml);
        push_parts(&mut xml, &["</", prefix, "r>"]);
    }
    push_parts(&mut xml, &["</", prefix, "p></", prefix, "comment>"]);
    xml
}

fn kept(texts: impl Iterator<Item = Sha256Digest>) -> Vec<Origin> {
    texts
        .enumerate()
        .map(|(at, text_sha256)| Origin {
            source_paragraph: Some(at),
            text_sha256,
        })
        .collect()
}

fn new_origins(comment: &DocxComment) -> impl Iterator<Item = Origin> {
    std::iter::once(Origin {
        source_paragraph: None,
        text_sha256: Sha256Digest::of(comment.text.as_bytes()),
    })
}

fn free_part_name(package: &Package<'_>, folder: &str, types: &XmlDoc) -> String {
    let mut overrides: Vec<String> = types
        .root
        .elements()
        .filter(|element| element.name.local.as_str() == "Override")
        .filter_map(|element| element.attr_local("PartName"))
        .map(|name| name.trim_start_matches('/').to_ascii_lowercase())
        .collect();
    overrides.sort_cold();
    for number in 0u32.. {
        let mut path = String::new();
        if !folder.is_empty() {
            push_parts(&mut path, &[folder, "/"]);
        }
        path.push_str("comments");
        if number > 0 {
            push_u64(&mut path, u64::from(number));
        }
        path.push_str(".xml");
        let lower = path.to_ascii_lowercase();
        if !package.has_entry(&path) && overrides.binary_search(&lower).is_err() {
            return path;
        }
    }
    String::new()
}

fn free_relationship_id(path: &str, text: &str, limits: ArchiveLimits) -> EditResult<String> {
    let relationships = parse_relationships(&parse_part(path, text, limits)?);
    let rel_comments = crate::cold::get(crate::cold::REL_COMMENTS);
    let rel_strict = crate::cold::get(crate::cold::REL_COMMENTS_STRICT);
    if relationships
        .iter()
        .any(|rel| rel.kind.as_str() == rel_comments || rel.kind.as_str() == rel_strict)
    {
        return Err(DocxEditError::malformed(
            path,
            0,
            crate::cold::get(crate::cold::VER_NO_COMMENTS_PART),
        ));
    }
    let used: Vec<String> = relationships
        .into_iter()
        .map(|relationship| relationship.id.to_string())
        .collect();
    let next = used
        .iter()
        .filter_map(|id| id.strip_prefix("rId")?.parse::<u64>().ok())
        .max()
        .map_or(1, |max| max.saturating_add(1));
    for number in next.. {
        let mut id = String::from("rId");
        push_u64(&mut id, number);
        if !used.iter().any(|existing| existing == &id) {
            return Ok(id);
        }
    }
    Ok(String::new())
}

fn has_rels_type(document: &XmlDoc, path: &str) -> bool {
    let part = concat_parts(&["/", path]);
    document
        .root
        .elements()
        .any(|element| match element.name.local.as_ref() {
            "Default" => element
                .attr_local("Extension")
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rels")),
            "Override" => element
                .attr_local("PartName")
                .is_some_and(|name| name.eq_ignore_ascii_case(&part)),
            _ => false,
        })
}

fn parse_part(path: &str, text: &str, limits: ArchiveLimits) -> EditResult<XmlDoc> {
    parse(text, &xml_limits(limits), XmlOptions::default())
        .map_err(|error| DocxEditError::malformed(path, 0, &error.to_string()))
}

struct Root {
    name: String,
    prefix: String,
    start_tag: Range<usize>,
    end_tag: Option<Range<usize>>,
}

fn root(source: &str) -> Option<Root> {
    let mut scanner = Scanner::new(source.as_bytes());
    let mut depth = 0usize;
    let mut found: Option<Root> = None;
    loop {
        let at = scanner.position();
        let token = scanner.read().ok()?;
        match token.kind {
            Kind::Eof => return found,
            Kind::Start | Kind::Empty if depth == 0 => {
                let (name, _) = xml_scan::split_name(source.get(token.body)?);
                let prefix = name
                    .rsplit_once(':')
                    .map_or(String::new(), |(prefix, _)| concat_parts(&[prefix, ":"]));
                found = Some(Root {
                    name: name.to_owned(),
                    prefix,
                    start_tag: at..scanner.position(),
                    end_tag: None,
                });
                if token.kind == Kind::Empty {
                    return found;
                }
                depth = 1;
            }
            Kind::Start => depth += 1,
            Kind::End => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let root = found.as_mut()?;
                    root.end_tag = Some(at..scanner.position());
                    return found;
                }
            }
            _ => {}
        }
    }
}

fn root_of(path: &str, source: &str) -> EditResult<Root> {
    root(source).ok_or_else(|| {
        DocxEditError::malformed(path, 0, crate::cold::get(crate::cold::SCAN_NO_ROOT))
    })
}

fn push_into_root(root: &Root, source: &str, content: &str, out: &mut dyn Sink) -> EditResult<()> {
    match &root.end_tag {
        Some(end) => {
            out.copy(0..end.start)?;
            out.push(content.as_bytes())?;
            out.copy(end.start..source.len())
        }
        None => {
            let tag = source.get(root.start_tag.clone()).unwrap_or_default();
            let open = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
            out.copy(0..root.start_tag.start)?;
            let closed = concat_parts(&[open, ">", content, "</", &root.name, ">"]);
            out.push(closed.as_bytes())?;
            out.copy(root.start_tag.end..source.len())
        }
    }
}

fn utf8<'b>(part: &str, bytes: &'b [u8]) -> EditResult<&'b str> {
    std::str::from_utf8(bytes).map_err(|error| {
        DocxEditError::malformed(part, error.valid_up_to(), "the bytes are not UTF-8")
    })
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use weavon_archive::zip::{ArchiveLimits, ArchiveWriter};

    use super::*;

    #[test]
    fn comment_docx_skips_unsorted_case_insensitive_content_type_overrides() {
        let mut zip = ArchiveWriter::new();
        let types = concat!(
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
            r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
            r#"<Override PartName="/word/comments2.xml" ContentType="x"/>"#,
            r#"<Override PartName="/WORD/COMMENTS1.XML" ContentType="x"/>"#,
            r#"<Override PartName="/word/comments.xml" ContentType="x"/>"#,
            r#"</Types>"#,
        );
        let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
        let doc = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#;
        zip.write_deflated("[Content_Types].xml", types.as_bytes())
            .unwrap();
        zip.write_deflated("_rels/.rels", rels.as_bytes()).unwrap();
        zip.write_deflated("word/document.xml", doc.as_bytes())
            .unwrap();
        let bytes = zip.finish().unwrap();

        let by = Attribution::new("Alice", "2026-12-18T00:00:00Z").unwrap();
        let comment = DocxComment::new(
            CommentAnchor::Paragraph(ParagraphAnchor::Block(NonZeroU32::MIN)),
            "Note",
            by,
        );
        let output = comment_docx(&bytes, "test", &comment, ArchiveLimits::default()).unwrap();
        assert!(
            output
                .added_parts
                .iter()
                .any(|part| part == "word/comments3.xml"),
            "added parts: {:?}",
            output.added_parts
        );
    }
}
