use std::num::NonZeroU32;
use std::ops::Range;

use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::error::{DocxEditError, EditResult};
use super::index::{DocxParagraph, FreshParaIds, Package, PackagePart};
use super::output::{
    Budget, Sink, concat_parts, push_hex8, push_parts, push_u64, push_xml_text_preserve_cr,
};
use super::publish::{DocxEditOutput, Origin, PartEdit, publish};
use super::replace::{EditTarget, check_new_text, resolve, set_paragraph};
use super::scan::{Node, NodeKind};

const PARAGRAPH_DROPS: [&str; 8] = [
    "sectPr",
    "cnfStyle",
    "pPrChange",
    "rPrChange",
    "ins",
    "del",
    "moveFrom",
    "moveTo",
];
const RUN_DROPS: [&str; 1] = ["rPrChange"];
const PARA_MARK_RUN_DROPS: [&str; 5] = ["ins", "del", "moveFrom", "moveTo", "rPrChange"];
const ROW_DROPS: [&str; 6] = [
    "tblHeader",
    "cnfStyle",
    "trPrChange",
    "tblPrExChange",
    "ins",
    "del",
];
const CELL_DROPS: [&str; 6] = [
    "vMerge",
    "cnfStyle",
    "tcPrChange",
    "cellIns",
    "cellDel",
    "cellMerge",
];

/// The paragraph that a new paragraph follows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParagraphAnchor {
    /// One paragraph of the main document part, by its block number.
    Block(NonZeroU32),
    /// The one paragraph with this `w14:paraId`, with the rules of
    /// [`EditTarget::ParaId`].
    ParaId {
        /// The `w14:paraId`.
        para_id: u32,
        /// The SHA-256 of the text of the paragraph when the caller read it.
        expect_text_sha256: Sha256Digest,
    },
}

/// A new paragraph or a new table row.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocxInsert {
    /// A paragraph after the anchor, in the same part and the same parent.
    /// It has the paragraph properties of the anchor and the run properties
    /// of the first run of the anchor. It has no section break and no
    /// tracked change of the anchor.
    Paragraph {
        /// The paragraph that the new paragraph follows.
        after: ParagraphAnchor,
        /// The text. A `\t` is a `w:tab`, and a `\n` is a `w:br`.
        text: String,
    },
    /// A row of a table of the main document part. The new row copies the
    /// properties of the row before it, or of the first row when the new
    /// row goes first, without a header mark. Each new cell copies the
    /// properties of its cell in that row, without a vertical merge, and
    /// has one paragraph like the first paragraph of that cell.
    TableRow {
        /// The table, by its position in the main document part. A table in
        /// a table has its own position.
        table: NonZeroU32,
        /// The number of rows before the new row. `0` puts the new row first.
        after_row: u32,
        /// The text of each cell. The row that the new row copies must have
        /// this number of cells.
        cells: Vec<String>,
    },
}

/// Inserts a paragraph or a table row into the DOCX package `bytes`, and
/// returns the edited package after the check before publish.
///
/// Each new paragraph with a `w14:paraId` gets one that no paragraph of the
/// package has. A new row has no `w14:paraId`. Each ZIP entry other than the
/// edited part is a byte copy of the source entry, as for
/// [`edit_docx_text`](super::edit_docx_text).
///
/// # Errors
///
/// The package or a part is not valid, the anchor is stale, the table does
/// not exist or cannot take the row, a text has a character that a DOCX
/// part cannot hold, the edited part is larger than the limits, or the
/// written package fails the check.
pub fn insert_docx(
    bytes: &[u8],
    source_id: &str,
    insert: &DocxInsert,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    insert_docx_inner(bytes, source_id, insert, limits).map_err(|err| *err)
}

/// Replaces the full text of one addressed paragraph, including an originally
/// empty paragraph, while keeping its paragraph properties and `w14:paraId`.
///
/// # Errors
///
/// The package or part is invalid, the anchor is stale, the text contains an
/// invalid XML character, the edited part exceeds `limits`, or verification
/// fails.
pub fn set_docx_paragraph_text(
    bytes: &[u8],
    source_id: &str,
    target: &ParagraphAnchor,
    text: &str,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    set_docx_paragraph_text_inner(bytes, source_id, target, text, limits).map_err(|err| *err)
}

fn set_docx_paragraph_text_inner(
    bytes: &[u8],
    source_id: &str,
    anchor: &ParagraphAnchor,
    text: &str,
    limits: ArchiveLimits,
) -> EditResult<DocxEditOutput> {
    check_new_text(text)?;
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
    let package = Package::open(bytes, source_id, limits)?;
    let resolved = resolve(&package, &target)?
        .into_iter()
        .next()
        .ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_PARA_ANCHOR))?;
    let part = resolved.part;
    let at = resolved.paragraphs.start;
    let base = package.paragraphs(part);
    let current = base
        .get(at)
        .ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_PARA_ANCHOR))?;
    if current.text == text {
        return publish(package.source, &package.index.revision, Vec::new(), limits);
    }
    if !current.text.is_empty() {
        let edit = set_paragraph(&package, part, at, text, &mut Budget::new(limits))?;
        return publish(package.source, &package.index.revision, vec![edit], limits);
    }
    let node = part
        .tree
        .paragraphs()
        .nth(at)
        .ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_PARA_ANCHOR))?;
    let source = Source::of(part)?;
    let mut xml = String::new();
    part.tree
        .check_review(node.content.end..node.content.end, &part.path)?;
    let run_xml = source.empty_para_run(node, text)?;
    let mut budget = Budget::new(limits);
    let mut out = budget.part(&part.path, &part.bytes);
    if node.content.start == node.range.end {
        out.copy(0..node.range.start)?;
        xml.push_str(source.get(source.unclosed_start_tag(node)));
        xml.push('>');
        xml.push_str(&run_xml);
        push_end_tag(&source, node, &mut xml);
        out.push(xml.as_bytes())?;
        out.copy(node.range.end..part.bytes.len())?;
    } else {
        out.copy(0..node.content.end)?;
        out.push(run_xml.as_bytes())?;
        out.copy(node.content.end..part.bytes.len())?;
    }
    let mut origins: Vec<Origin> = base
        .iter()
        .enumerate()
        .map(|(index, paragraph)| Origin {
            source_paragraph: Some(index),
            text_sha256: paragraph.text_sha256,
        })
        .collect();
    if let Some(origin) = origins.get_mut(at) {
        origin.text_sha256 = Sha256Digest::of(text.as_bytes());
    }
    let edit = PartEdit {
        path: part.path.clone(),
        kind: part.kind,
        source_bytes: Some(&part.bytes),
        base,
        bytes: out.into_bytes(),
        origins,
    };
    publish(package.source, &package.index.revision, vec![edit], limits)
}

fn insert_docx_inner(
    bytes: &[u8],
    source_id: &str,
    insert: &DocxInsert,
    limits: ArchiveLimits,
) -> EditResult<DocxEditOutput> {
    let package = Package::open(bytes, source_id, limits)?;
    let mut para_ids = package.index.fresh_para_ids();
    let new = match insert {
        DocxInsert::Paragraph { after, text } => paragraph(&package, after, text, &mut para_ids)?,
        DocxInsert::TableRow {
            table,
            after_row,
            cells,
        } => table_row(&package, *table, *after_row, cells, &mut para_ids)?,
    };
    let edit = new.write(&package, limits)?;
    publish(package.source, &package.index.revision, vec![edit], limits)
}

struct New<'p> {
    part: &'p PackagePart,
    at: usize,
    xml: String,
    texts: Vec<Sha256Digest>,
}

impl<'p> New<'p> {
    fn write(self, package: &'p Package<'_>, limits: ArchiveLimits) -> EditResult<PartEdit<'p>> {
        let part = self.part;
        let base = package.paragraphs(part);
        let mut budget = Budget::new(limits);
        let mut out = budget.part(&part.path, &part.bytes);
        out.copy(0..self.at)?;
        out.push(self.xml.as_bytes())?;
        out.copy(self.at..part.bytes.len())?;
        let bytes = out.into_bytes();
        let kept = |(at, paragraph): (usize, &DocxParagraph)| Origin {
            source_paragraph: Some(at),
            text_sha256: paragraph.text_sha256,
        };
        let mut origins: Vec<Origin> = base.iter().enumerate().map(kept).collect();
        let before = base.partition_point(|paragraph| paragraph.xml_range.start < self.at);
        let mut tail = origins.split_off(before);
        for text_sha256 in self.texts {
            origins.push(Origin {
                source_paragraph: None,
                text_sha256,
            });
        }
        origins.append(&mut tail);
        Ok(PartEdit {
            path: part.path.clone(),
            kind: part.kind,
            source_bytes: Some(&part.bytes),
            base,
            bytes,
            origins,
        })
    }
}

fn paragraph<'p>(
    package: &'p Package<'_>,
    after: &ParagraphAnchor,
    text: &str,
    para_ids: &mut FreshParaIds,
) -> EditResult<New<'p>> {
    check_new_text(text)?;
    let target = match after {
        ParagraphAnchor::Block(block) => EditTarget::Block(*block),
        ParagraphAnchor::ParaId {
            para_id,
            expect_text_sha256,
        } => EditTarget::ParaId {
            para_id: *para_id,
            expect_text_sha256: *expect_text_sha256,
        },
    };
    let anchor = resolve(package, &target)?
        .into_iter()
        .next()
        .and_then(|found| {
            let node = found.part.tree.paragraphs().nth(found.paragraphs.start)?;
            Some((found.part, node))
        });
    let (part, node) =
        anchor.ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_PARA_ANCHOR))?;
    let mut xml = String::new();
    Source::of(part)?.paragraph(node, text, para_ids, &mut xml)?;
    Ok(New {
        part,
        at: node.range.end,
        xml,
        texts: vec![Sha256Digest::of(text.as_bytes())],
    })
}

fn table_row<'p>(
    package: &'p Package<'_>,
    table: NonZeroU32,
    after_row: u32,
    cells: &[String],
    para_ids: &mut FreshParaIds,
) -> EditResult<New<'p>> {
    for cell in cells {
        check_new_text(cell)?;
    }
    let refuse = |detail: String| Box::new(DocxEditError::TableRow { table, detail });
    let refuse_num = |prefix: &str, n: usize, suffix: &str| {
        let mut msg = String::from(prefix);
        push_u64(&mut msg, n as u64);
        msg.push_str(suffix);
        Box::new(DocxEditError::TableRow { table, detail: msg })
    };
    let part = package.main_part()?;
    let source = Source::of(part)?;
    let nodes = &part.tree.nodes;
    let tables = || {
        nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == NodeKind::Table)
    };
    let position = usize::try_from(table.get() - 1).unwrap_or(usize::MAX);
    let (table_at, _) = tables()
        .nth(position)
        .ok_or_else(|| refuse_num("the main document part has ", tables().count(), " tables"))?;
    let rows = children(nodes, table_at, NodeKind::Row);
    let after = usize::try_from(after_row).unwrap_or(usize::MAX);
    if after > rows.len() {
        return Err(refuse_num("the table has ", rows.len(), " rows"));
    }
    if let Some(&(next, _)) = rows.get(after)
        && source.continues_merge(nodes, next)?
    {
        return Err(refuse_num("row ", after + 1, " continues a vertical merge"));
    }
    let &(like_at, like) = rows
        .get(after.saturating_sub(1))
        .ok_or_else(|| refuse("the table has no row".to_owned()))?;
    let like_cells = children(nodes, like_at, NodeKind::Cell);
    if like_cells.len() != cells.len() {
        let mut msg = String::from("the row has ");
        push_u64(&mut msg, like_cells.len() as u64);
        msg.push_str(" cells, and the insert gives ");
        push_u64(&mut msg, cells.len() as u64);
        return Err(refuse(msg));
    }
    let mut xml = String::new();
    source.push_without_ids(source.unclosed_start_tag(like), &mut xml);
    let elements = source.elements(like.content.clone())?;
    let kept = [source.qname(like, "tblPrEx"), source.qname(like, "trPr")];
    for element in elements
        .iter()
        .filter(|element| element.depth == 0 && kept.iter().any(|name| name == element.name))
    {
        source.copy_without(element, &elements, &ROW_DROPS, &mut xml);
    }
    for (number, (&(cell_at, cell), text)) in like_cells.iter().zip(cells).enumerate() {
        xml.push_str(source.get(source.unclosed_start_tag(cell)));
        xml.push('>');
        let elements = source.elements(cell.content.clone())?;
        let tc_pr = source.qname(cell, "tcPr");
        if let Some(element) = elements
            .iter()
            .find(|element| element.depth == 0 && element.name == tc_pr)
        {
            source.copy_without(element, &elements, &CELL_DROPS, &mut xml);
        }
        let (_, first) = children(nodes, cell_at, NodeKind::Paragraph)
            .into_iter()
            .next()
            .ok_or_else(|| refuse_num("cell ", number + 1, " has no paragraph"))?;
        source.paragraph(first, text, para_ids, &mut xml)?;
        push_end_tag(&source, cell, &mut xml);
    }
    push_end_tag(&source, like, &mut xml);
    Ok(New {
        part,
        at: if after == 0 {
            like.range.start
        } else {
            like.range.end
        },
        xml,
        texts: cells
            .iter()
            .map(|cell| Sha256Digest::of(cell.as_bytes()))
            .collect(),
    })
}

fn children(nodes: &[Node], parent: usize, kind: NodeKind) -> Vec<(usize, &Node)> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind == kind && node.enclosing_node == Some(parent))
        .collect()
}

fn push_end_tag(source: &Source<'_>, node: &Node, out: &mut String) {
    out.push_str("</");
    out.push_str(source.get(node.name.clone()));
    out.push('>');
}

struct Element<'s> {
    name: &'s str,
    depth: usize,
    tag: Range<usize>,
    range: Range<usize>,
}

impl Element<'_> {
    fn contains(&self, other: &Element<'_>) -> bool {
        other.range.start > self.range.start && other.range.end <= self.range.end
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

struct Source<'p> {
    path: &'p str,
    text: &'p str,
}

impl<'p> Source<'p> {
    fn of(part: &'p PackagePart) -> EditResult<Self> {
        let text = std::str::from_utf8(&part.bytes)
            .map_err(|_| DocxEditError::verify_box(Some(&part.path), "the part is not UTF-8"))?;
        Ok(Source {
            path: &part.path,
            text,
        })
    }

    fn get(&self, range: Range<usize>) -> &'p str {
        self.text.get(range).unwrap_or_default()
    }

    fn qname(&self, node: &Node, local: &str) -> String {
        match self.get(node.name.clone()).rsplit_once(':') {
            Some((prefix, _)) => concat_parts(&[prefix, ":", local]),
            None => local.to_owned(),
        }
    }

    fn unclosed_start_tag(&self, node: &Node) -> Range<usize> {
        let tag = self.get(node.range.start..node.content.start);
        let open = tag
            .strip_suffix("/>")
            .or_else(|| tag.strip_suffix('>'))
            .unwrap_or(tag)
            .trim_end();
        node.range.start..node.range.start + open.len()
    }

    fn elements(&self, range: Range<usize>) -> EditResult<Vec<Element<'p>>> {
        let offset = range.start;
        let text = self.get(range);
        let mut scanner = Scanner::new(text.as_bytes());
        let mut found: Vec<Element<'p>> = Vec::new();
        let mut open = Vec::new();
        loop {
            let start = offset + scanner.position();
            let token = scanner
                .read()
                .map_err(|error| DocxEditError::verify_box(Some(self.path), error.message()))?;
            let end = offset + scanner.position();
            match token.kind {
                Kind::Eof => return Ok(found),
                Kind::Start | Kind::Empty => {
                    let body = text.get(token.body).unwrap_or_default();
                    let (name, _) = xml_scan::split_name(body);
                    let depth = open.len();
                    if token.kind == Kind::Start {
                        open.push(found.len());
                    }
                    found.push(Element {
                        name,
                        depth,
                        tag: start..end,
                        range: start..end,
                    });
                }
                Kind::End => {
                    if let Some(element) = open.pop().and_then(|at| found.get_mut(at)) {
                        element.range.end = end;
                    }
                }
                _ => {}
            }
        }
    }

    fn copy_without(
        &self,
        element: &Element<'_>,
        all: &[Element<'_>],
        drops: &[&str],
        out: &mut String,
    ) {
        let mut at = element.range.start;
        for inner in all.iter().filter(|inner| element.contains(inner)) {
            if inner.range.start >= at && drops.contains(&local(inner.name)) {
                out.push_str(self.get(at..inner.range.start));
                at = inner.range.end;
            }
        }
        out.push_str(self.get(at..element.range.end));
    }

    fn attribute(&self, element: &Element<'_>, wanted: &str) -> Option<&'p str> {
        let body = self.get(element.tag.start + 1..element.tag.end - 1);
        let body = body.strip_suffix('/').unwrap_or(body);
        let mut attributes = Attributes::new(body, element.name.len());
        while let Ok(Some(attribute)) = attributes.read() {
            if local(attribute.name) == wanted {
                return Some(attribute.value);
            }
        }
        None
    }

    fn push_without_ids(&self, open: Range<usize>, out: &mut String) {
        let tag = self.get(open);
        let body = tag.get(1..).unwrap_or_default();
        let (name, _) = xml_scan::split_name(body);
        let mut attributes = Attributes::new(body, name.len());
        let mut at = 0;
        out.push('<');
        while let Ok(Some(attribute)) = attributes.read() {
            if !matches!(local(attribute.name), "paraId" | "textId") {
                continue;
            }
            let after_name = attribute.at + attribute.name.len();
            let quote = body
                .get(after_name..)
                .and_then(|rest| rest.find(['"', '\'']))
                .unwrap_or_default();
            let start = body
                .get(..attribute.at)
                .unwrap_or_default()
                .trim_end()
                .len();
            out.push_str(body.get(at..start).unwrap_or_default());
            at = after_name + quote + 1 + attribute.value.len() + 1;
        }
        out.push_str(body.get(at..).unwrap_or_default());
        out.push('>');
    }

    fn continues_merge(&self, nodes: &[Node], row: usize) -> EditResult<bool> {
        for (_, cell) in children(nodes, row, NodeKind::Cell) {
            let elements = self.elements(cell.content.clone())?;
            let tc_pr = self.qname(cell, "tcPr");
            let v_merge = self.qname(cell, "vMerge");
            let props = elements
                .iter()
                .find(|element| element.depth == 0 && element.name == tc_pr);
            let merge = props.and_then(|props| {
                elements.iter().find(|element| {
                    props.contains(element) && element.depth == 1 && element.name == v_merge
                })
            });
            if merge.is_some_and(|merge| {
                self.attribute(merge, "val")
                    .is_none_or(|value| value == "continue")
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn paragraph(
        &self,
        like: &Node,
        text: &str,
        para_ids: &mut FreshParaIds,
        out: &mut String,
    ) -> EditResult<()> {
        let open = self.unclosed_start_tag(like);
        match &like.para_id_value {
            Some(value) => {
                out.push_str(self.get(open.start..value.start));
                push_hex8(out, para_ids.take(self.path)?);
                out.push_str(self.get(value.end..open.end));
            }
            None => out.push_str(self.get(open)),
        }
        out.push('>');
        let elements = self.elements(like.content.clone())?;
        let p_pr = self.qname(like, "pPr");
        if let Some(element) = elements
            .iter()
            .find(|element| element.depth == 0 && element.name == p_pr)
        {
            self.copy_without(element, &elements, &PARAGRAPH_DROPS, out);
        }
        if !text.is_empty() {
            let (run, r_pr) = (self.qname(like, "r"), self.qname(like, "rPr"));
            push_parts(out, &["<", &run, ">"]);
            let first = elements.iter().find(|element| element.name == run);
            let props = first.and_then(|first| {
                elements.iter().find(|element| {
                    first.contains(element)
                        && element.depth == first.depth + 1
                        && element.name == r_pr
                })
            });
            if let Some(props) = props {
                self.copy_without(props, &elements, &RUN_DROPS, out);
            }
            push_text(&self.qname(like, ""), text, out);
            push_parts(out, &["</", &run, ">"]);
        }
        push_end_tag(self, like, out);
        Ok(())
    }

    fn empty_para_run(&self, node: &Node, text: &str) -> EditResult<String> {
        let mut out = String::new();
        if text.is_empty() {
            return Ok(out);
        }
        let elements = self.elements(node.content.clone())?;
        let (run, r_pr, p_pr) = (
            self.qname(node, "r"),
            self.qname(node, "rPr"),
            self.qname(node, "pPr"),
        );
        let run_props = elements
            .iter()
            .find(|element| element.name == run)
            .and_then(|first| {
                elements.iter().find(|element| {
                    first.contains(element)
                        && element.depth == first.depth + 1
                        && element.name == r_pr
                })
            });
        let (props, drops): (Option<&Element<'_>>, &[&str]) = match run_props {
            Some(props) => (Some(props), &RUN_DROPS),
            None => (
                elements
                    .iter()
                    .find(|element| element.depth == 0 && element.name == p_pr)
                    .and_then(|ppr| {
                        elements.iter().find(|element| {
                            ppr.contains(element) && element.depth == 1 && element.name == r_pr
                        })
                    }),
                &PARA_MARK_RUN_DROPS,
            ),
        };
        push_parts(&mut out, &["<", &run, ">"]);
        if let Some(props) = props {
            self.copy_without(props, &elements, drops, &mut out);
        }
        push_text(&self.qname(node, ""), text, &mut out);
        push_parts(&mut out, &["</", &run, ">"]);
        Ok(out)
    }
}

#[inline(never)]
pub(super) fn push_text_elem(prefix: &str, elem_local: &str, text: &str, out: &mut String) {
    if text.is_empty() {
        return;
    }
    let space = if text
        .chars()
        .next()
        .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        || text
            .chars()
            .next_back()
            .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
    {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    push_parts(out, &["<", prefix, elem_local, space, ">"]);
    push_xml_text_preserve_cr(text, out);
    push_parts(out, &["</", prefix, elem_local, ">"]);
}

pub(super) fn push_literal_text(prefix: &str, text: &str, out: &mut String) {
    push_text_elem(prefix, "t", text, out);
}

pub(super) fn push_text(prefix: &str, text: &str, out: &mut String) {
    for (line_at, line) in text.split('\n').enumerate() {
        if line_at > 0 {
            push_parts(out, &["<", prefix, "br/>"]);
        }
        for (piece_at, piece) in line.split('\t').enumerate() {
            if piece_at > 0 {
                push_parts(out, &["<", prefix, "tab/>"]);
            }
            push_literal_text(prefix, piece, out);
        }
    }
}
