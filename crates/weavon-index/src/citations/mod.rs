//! A graph of the citations and cross-references of a corpus.

mod parse;

use std::collections::HashMap;
use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;

use self::parse::{Entry, Word};
use crate::document::{BlockKind, DocumentText, address};
use crate::entity::{EntityKind, extract_entities};
use crate::error::{IndexError, Result};
use crate::index::CorpusIndex;
use crate::limits::Interrupt;

const OWN_ID_BLOCKS: usize = 3;
const MIN_TITLE_WORDS: usize = 3;
const MAX_ENTRIES: usize = 10_000;
/// The target of a heading key that two blocks have or that no block has.
const NO_BLOCK: usize = usize::MAX;

/// How a citation names the document that it cites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CitationMatch {
    /// The DOI of the cited document.
    Doi,
    /// The arXiv identifier of the cited document.
    Arxiv,
    /// The title of the cited document.
    Title,
}

impl CitationMatch {
    /// Returns the name: `doi`, `arxiv` or `title`.
    pub fn name(self) -> &'static str {
        match self {
            CitationMatch::Doi => "doi",
            CitationMatch::Arxiv => "arxiv",
            CitationMatch::Title => "title",
        }
    }
}

/// A document of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphDocument {
    /// The document path.
    pub path: String,
    /// The title.
    pub title: String,
    /// The DOI that the first blocks give on a line of its own, in lowercase.
    pub doi: Option<String>,
    /// The arXiv identifier that the first blocks give, without a version.
    pub arxiv: Option<String>,
}

/// A place in a document, as `PATH#LOCATOR`, with its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The document path and the block locator.
    pub locator: String,
    /// The byte range in the text of the block.
    pub span: Range<usize>,
    /// The text in that range.
    pub text: String,
}

/// An edge from one document to a document that it cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    /// The path of the citing document.
    pub from: String,
    /// The path of the cited document.
    pub to: String,
    /// The best match of the edge: a DOI, then an arXiv identifier, then a
    /// title.
    pub by: CitationMatch,
    /// The first reference entry or text that names the cited document.
    pub place: Place,
    /// The markers such as `[3]` and the author and year citations such as
    /// `(Lima et al., 2021)` that point at an entry of this edge. A
    /// document without a reference list has no mentions.
    pub mentions: Vec<Place>,
}

/// A reference such as `Section 4.2` to a heading of the same document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossReference {
    /// The document path.
    pub path: String,
    /// The key, as in `section 4.2`.
    pub key: String,
    /// The reference.
    pub from: Place,
    /// The locator of the heading, as `PATH#LOCATOR`.
    pub to: String,
}

/// What an unresolved reference is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnresolvedKind {
    /// A reference entry that names no document of the corpus.
    Entry,
    /// A marker such as `[9]` without an entry of that number.
    Marker,
    /// An author and year citation that names no single entry.
    AuthorYear,
    /// A cross-reference without a heading of that key.
    CrossReference,
}

impl UnresolvedKind {
    /// Returns the name: `entry`, `marker`, `author-year` or
    /// `cross-reference`.
    pub fn name(self) -> &'static str {
        match self {
            UnresolvedKind::Entry => "entry",
            UnresolvedKind::Marker => "marker",
            UnresolvedKind::AuthorYear => "author-year",
            UnresolvedKind::CrossReference => "cross-reference",
        }
    }
}

/// A reference that the graph could not follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved {
    /// What the reference is.
    pub kind: UnresolvedKind,
    /// The path of the document.
    pub path: String,
    /// The reference.
    pub place: Place,
}

/// The citations between the documents of a corpus and the
/// cross-references inside each document.
///
/// A document cites another document when one of its reference entries or
/// its text gives the DOI, the arXiv identifier or the title of the other
/// document. A DOI or an arXiv identifier that names a document outside
/// the corpus stops a title match to a document that has an identifier of
/// that kind. A title counts when it has three words or more, and in an
/// entry it must stand between marks such as `.` or `"`. When two titles
/// match, the longer one wins.
///
/// ```
/// use weavon_index::{CitationGraph, DocPath, DocumentText, FileStamp, IndexBuilder,
///     IndexConfig, Interrupt, SourceDocument};
///
/// let mut builder = IndexBuilder::new(IndexConfig::default());
/// for (path, title, text) in [
///     ("a.txt", "Sparse Attention for Clinical Notes", "DOI: 10.5555/a.1\n\nAs shown [1].\n\n# References\n\n[1] B. Okafor. Dense Retrieval at Scale. 2020."),
///     ("b.txt", "Dense Retrieval at Scale", "Text."),
/// ] {
///     builder.insert(SourceDocument {
///         path: DocPath::new(path)?,
///         stamp: FileStamp { mtime_secs: 1, mtime_nanos: 0, size: 1 },
///         content_hash: [0; 32],
///         text: DocumentText::from_plain_text("text", title, text),
///     })?;
/// }
/// let index = builder.build(&Interrupt::none())?;
/// let graph = CitationGraph::build(&index, &Interrupt::none())?;
/// assert_eq!(graph.citations[0].to, "b.txt");
/// assert_eq!(graph.citations[0].mentions[0].text, "[1]");
/// assert!(graph.to_dot().contains("\"a.txt\" -> \"b.txt\""));
/// # Ok::<(), weavon_index::IndexError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CitationGraph {
    /// The documents, in the order of the index.
    pub documents: Vec<GraphDocument>,
    /// The citations, in the order of their citing and cited paths.
    pub citations: Vec<Citation>,
    /// The cross-references, in document and block order.
    pub cross_references: Vec<CrossReference>,
    /// The references that the graph could not follow, in document order.
    pub unresolved: Vec<Unresolved>,
}

struct Titles {
    words: Vec<Vec<String>>,
    /// The last document for the first words of a title.
    starts: HashMap<String, usize>,
    /// For each document, the document before it whose title has the same
    /// first words.
    earlier: Vec<Option<usize>>,
}

/// Writes the first words of a title to `key`. No word holds a line feed.
fn title_key<'w>(key: &mut String, words: impl Iterator<Item = &'w String>) {
    key.clear();
    for word in words.take(MIN_TITLE_WORDS) {
        key.push_str(word);
        key.push('\n');
    }
}

impl Titles {
    fn new(documents: &[GraphDocument]) -> Self {
        let mut titles = Titles {
            words: Vec::new(),
            starts: HashMap::new(),
            earlier: Vec::new(),
        };
        for (index, document) in documents.iter().enumerate() {
            let mut title = Vec::new();
            for word in parse::words(&document.title) {
                title.push(word.folded);
            }
            let mut earlier = None;
            if title.len() >= MIN_TITLE_WORDS {
                let mut key = String::new();
                title_key(&mut key, title.iter());
                earlier = titles.starts.insert(key, index);
            }
            titles.earlier.push(earlier);
            titles.words.push(title);
        }
        titles
    }

    fn find(&self, text: &str, words: &[Word], marked: bool) -> Vec<(usize, Range<usize>)> {
        let mut out: Vec<(usize, Range<usize>)> = Vec::new();
        let mut key = String::new();
        let mut at = 0;
        while at + MIN_TITLE_WORDS <= words.len() {
            title_key(&mut key, words[at..].iter().map(|word| &word.folded));
            let mut best: Option<(usize, usize)> = None;
            let mut tied = false;
            let mut next = self.starts.get(&key).copied();
            while let Some(document) = next {
                next = self.earlier[document];
                let title = &self.words[document];
                let end = at + title.len();
                let fits = end <= words.len()
                    && words[at..end]
                        .iter()
                        .zip(title)
                        .all(|(word, title)| word.folded == *title)
                    && (!marked
                        || stands_alone(text, words[at].span.start, words[end - 1].span.end));
                match best {
                    _ if !fits => {}
                    Some((_, length)) if length > title.len() => {}
                    Some((_, length)) if length == title.len() => tied = true,
                    _ => {
                        best = Some((document, title.len()));
                        tied = false;
                    }
                }
            }
            match best.filter(|_| !tied) {
                Some((document, length)) => {
                    out.push((
                        document,
                        words[at].span.start..words[at + length - 1].span.end,
                    ));
                    at += length;
                }
                None => at += 1,
            }
        }
        out
    }
}

fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let mark = |c: char| {
        matches!(
            c,
            '.' | ','
                | ';'
                | ':'
                | '"'
                | '\u{201C}'
                | '\u{201D}'
                | '?'
                | '!'
                | '('
                | ')'
                | '['
                | ']'
                | '_'
                | '*'
        )
    };
    let before = text.at(..start).trim_end_matches(' ').chars().next_back();
    let after = text.at(end..).trim_start_matches(' ').chars().next();
    before.is_none_or(mark) && after.is_none_or(mark)
}

impl CitationGraph {
    /// Builds the graph of the documents of `index`.
    ///
    /// # Errors
    ///
    /// [`IndexError::Cancelled`] or [`IndexError::Timeout`] from `interrupt`.
    pub fn build(index: &CorpusIndex, interrupt: &Interrupt) -> Result<Self, IndexError> {
        let mut texts = Vec::with_capacity(index.len());
        let mut documents = Vec::with_capacity(index.len());
        for info in index.documents() {
            interrupt.poll()?;
            let text = info.text();
            let (doi, arxiv) = own_ids(&text);
            documents.push(GraphDocument {
                path: info.path().to_owned(),
                title: text.title.clone(),
                doi,
                arxiv,
            });
            texts.push(text);
        }
        let titles = Titles::new(&documents);
        let dois = unique(documents.iter().map(|document| &document.doi));
        let arxiv = unique(documents.iter().map(|document| &document.arxiv));
        let mut graph = CitationGraph {
            documents,
            ..CitationGraph::default()
        };
        for (from, text) in texts.iter().enumerate() {
            interrupt.poll()?;
            let reader = Reader {
                graph: &graph,
                from,
                text,
                titles: &titles,
                dois: &dois,
                arxiv: &arxiv,
            };
            let mut found = reader.read(interrupt)?;
            found.citations.sort_cold_by_key(|found| found.0);
            let first = graph.citations.len();
            let mut last = None;
            for (to, by, place, mentions) in found.citations {
                match graph.citations.last_mut() {
                    Some(edge) if last == Some(to) => {
                        if by < edge.by {
                            edge.by = by;
                            edge.place = place;
                        }
                        edge.mentions.extend(mentions);
                    }
                    _ => graph.citations.push(Citation {
                        from: graph.documents[from].path.clone(),
                        to: graph.documents[to].path.clone(),
                        by,
                        place,
                        mentions,
                    }),
                }
                last = Some(to);
            }
            for edge in &mut graph.citations[first..] {
                edge.mentions.sort_cold_by(|a, b| {
                    (&a.locator, a.span.start).cmp(&(&b.locator, b.span.start))
                });
                edge.mentions.dedup();
            }
            graph.cross_references.extend(found.cross_references);
            graph.unresolved.extend(found.unresolved);
        }
        graph
            .citations
            .sort_cold_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
        Ok(graph)
    }

    /// Writes the graph as one line of JSON with the keys `schema`
    /// (`weavon.citations`), `schema_version`, `documents`, `citations`,
    /// `cross_references` and `unresolved`. A document with no DOI or no
    /// arXiv identifier has no `doi` or `arxiv` key. The same graph gives
    /// the same bytes.
    pub fn to_json(&self) -> String {
        let mut out = JsonWriter::new();
        out.object(|out| {
            out.field_str("schema", "weavon.citations")
                .field_str("schema_version", "1.0");
            out.field("documents", |out| {
                out.array(|out| {
                    for document in &self.documents {
                        out.item(|out| {
                            out.object(|out| {
                                out.field_str("path", &document.path);
                                out.field_str("title", &document.title);
                                if let Some(doi) = &document.doi {
                                    out.field_str("doi", doi);
                                }
                                if let Some(arxiv) = &document.arxiv {
                                    out.field_str("arxiv", arxiv);
                                }
                            });
                        });
                    }
                });
            });
            out.field("citations", |out| {
                out.array(|out| {
                    for citation in &self.citations {
                        out.item(|out| {
                            out.object(|out| {
                                out.field_str("from", &citation.from);
                                out.field_str("to", &citation.to);
                                out.field_str("by", citation.by.name());
                                out.field("place", |out| write_place(out, &citation.place));
                                out.field("mentions", |out| {
                                    out.array(|out| {
                                        for mention in &citation.mentions {
                                            out.item(|out| write_place(out, mention));
                                        }
                                    });
                                });
                            });
                        });
                    }
                });
            });
            out.field("cross_references", |out| {
                out.array(|out| {
                    for reference in &self.cross_references {
                        out.item(|out| {
                            out.object(|out| {
                                out.field_str("path", &reference.path);
                                out.field_str("key", &reference.key);
                                out.field("from", |out| write_place(out, &reference.from));
                                out.field_str("to", &reference.to);
                            });
                        });
                    }
                });
            });
            out.field("unresolved", |out| {
                out.array(|out| {
                    for unresolved in &self.unresolved {
                        out.item(|out| {
                            out.object(|out| {
                                out.field_str("kind", unresolved.kind.name());
                                out.field_str("path", &unresolved.path);
                                out.field("place", |out| write_place(out, &unresolved.place));
                            });
                        });
                    }
                });
            });
        });
        out.into_string()
    }

    /// Writes the graph in the Graphviz DOT language. Each document is a
    /// node with its title as the label, and each citation is an edge with
    /// its match as the label. The cross-references of a document are
    /// edges between block nodes in a cluster of that document.
    pub fn to_dot(&self) -> String {
        let mut out = String::from("digraph citations {\n  rankdir=LR;\n  node [shape=box];\n");
        for document in &self.documents {
            dot_line(&mut out, "  ", &[&document.path], &document.title);
        }
        for citation in &self.citations {
            let ends = [&*citation.from, &citation.to];
            dot_line(&mut out, "  ", &ends, citation.by.name());
        }
        let mut references: Vec<&CrossReference> = self.cross_references.iter().collect();
        references.sort_cold_by(|a, b| a.path.cmp(&b.path));
        for (cluster, references) in references.chunk_by(|a, b| a.path == b.path).enumerate() {
            out.push_str(&format!("  subgraph \"cluster_{cluster}\" {{\n    label="));
            dot_id(&mut out, &references[0].path);
            out.push_str(";\n");
            for reference in references {
                let ends = [&*reference.from.locator, &reference.to];
                dot_line(&mut out, "    ", &ends, &reference.key);
            }
            out.push_str("  }\n");
        }
        out.push_str("}\n");
        out
    }
}

fn write_place(out: &mut JsonWriter, place: &Place) {
    out.object(|out| {
        out.field_str("locator", &place.locator);
        out.field("span", |out| {
            out.array(|out| {
                out.item(|out| {
                    out.usize(place.span.start);
                });
                out.item(|out| {
                    out.usize(place.span.end);
                });
            });
        });
        out.field_str("text", &place.text);
    });
}

/// Writes a node, or the edge between two nodes, with its label.
fn dot_line(out: &mut String, indent: &str, nodes: &[&str], label: &str) {
    let mut before = indent;
    for node in nodes {
        out.push_str(before);
        dot_id(out, node);
        before = " -> ";
    }
    out.push_str(" [label=");
    dot_id(out, label);
    out.push_str("];\n");
}

fn dot_id(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The index of each key that one document has.
fn unique<'k>(keys: impl Iterator<Item = &'k Option<String>>) -> HashMap<String, usize> {
    let mut found = HashMap::new();
    let mut shared = Vec::new();
    for (index, key) in keys.enumerate() {
        if let Some(key) = key
            && found.insert(key.clone(), index).is_some()
        {
            shared.push(key);
        }
    }
    for key in shared {
        found.remove(key);
    }
    found
}

fn own_ids(text: &DocumentText) -> (Option<String>, Option<String>) {
    let mut doi = None;
    let mut arxiv = None;
    let front = text
        .blocks
        .iter()
        .skip_while(|block| block.text == text.title)
        .take(OWN_ID_BLOCKS)
        .flat_map(|block| block.text.lines());
    for line in text.ids.lines().chain(front) {
        let lower = line.trim_start().to_ascii_lowercase();
        if lower.starts_with("doi") || lower.starts_with("https://doi.org/") {
            doi = doi.or_else(|| parse::dois(line).into_iter().next().map(|found| found.1));
        }
        if lower.starts_with("arxiv") || lower.starts_with("https://arxiv.org/") {
            arxiv = arxiv.or_else(|| {
                parse::arxiv_ids(line)
                    .into_iter()
                    .next()
                    .map(|found| found.1)
            });
        }
    }
    (doi, arxiv)
}

type Found = (usize, CitationMatch, Place, Vec<Place>);

enum Target {
    Document(usize, CitationMatch),
    Itself,
    Outside,
}

#[derive(Default)]
struct Findings {
    citations: Vec<Found>,
    cross_references: Vec<CrossReference>,
    unresolved: Vec<Unresolved>,
}

struct Reader<'a> {
    graph: &'a CitationGraph,
    from: usize,
    text: &'a DocumentText,
    titles: &'a Titles,
    dois: &'a HashMap<String, usize>,
    arxiv: &'a HashMap<String, usize>,
}

impl Reader<'_> {
    fn place(&self, block: usize, span: Range<usize>) -> Place {
        let block = &self.text.blocks[block];
        Place {
            locator: address(self.path(), block.locator.as_str()),
            text: block.text.get(span.clone()).unwrap_or_default().to_owned(),
            span,
        }
    }

    #[inline(never)]
    fn unresolved(&self, kind: UnresolvedKind, block: usize, span: Range<usize>) -> Unresolved {
        Unresolved {
            kind,
            path: self.path().to_owned(),
            place: self.place(block, span),
        }
    }

    fn path(&self) -> &str {
        &self.graph.documents[self.from].path
    }

    fn read(&self, interrupt: &Interrupt) -> Result<Findings> {
        let mut out = Findings::default();
        let blocks = &self.text.blocks;
        let mut entries: Vec<Entry> = Vec::new();
        let mut in_references = false;
        for (index, block) in blocks.iter().enumerate() {
            if block.kind == BlockKind::Heading {
                in_references = parse::is_reference_heading(&block.text);
            } else if in_references && entries.len() < MAX_ENTRIES {
                parse::entries(index, &block.text, &mut entries);
            }
        }
        let resolved: Vec<Target> = entries
            .iter()
            .map(|entry| self.resolve(&self.text.blocks[entry.block].text[entry.span.clone()]))
            .collect();
        let mut mentions: Vec<Vec<Place>> = entries.iter().map(|_| Vec::new()).collect();
        let mut in_references = false;
        for (index, block) in blocks.iter().enumerate() {
            interrupt.poll()?;
            if block.kind == BlockKind::Heading {
                in_references = parse::is_reference_heading(&block.text);
            }
            if in_references {
                continue;
            }
            self.inline_citations(index, &mut out);
            if entries.is_empty() {
                continue;
            }
            for (span, numbers) in parse::markers(&block.text) {
                for number in numbers {
                    match entries
                        .iter()
                        .position(|entry| entry.number == Some(number))
                    {
                        Some(entry) => mentions[entry].push(self.place(index, span.clone())),
                        None => out.unresolved.push(self.unresolved(
                            UnresolvedKind::Marker,
                            index,
                            span.clone(),
                        )),
                    }
                }
            }
            for cite in parse::author_years(&block.text) {
                let named: Vec<usize> = (0..entries.len())
                    .filter(|&entry| {
                        let entry = &entries[entry];
                        let text = &blocks[entry.block].text[entry.span.clone()];
                        parse::entry_matches(text, &cite.surname, &cite.year)
                    })
                    .collect();
                match named.as_slice() {
                    [entry] => mentions[*entry].push(self.place(index, cite.span)),
                    _ => out.unresolved.push(self.unresolved(
                        UnresolvedKind::AuthorYear,
                        index,
                        cite.span,
                    )),
                }
            }
        }
        for ((entry, found), mentions) in entries.iter().zip(resolved).zip(mentions) {
            let (block, span) = (entry.block, entry.span.clone());
            match found {
                Target::Document(to, by) => {
                    let place = self.place(block, span);
                    out.citations.push((to, by, place, mentions));
                }
                Target::Itself => {}
                Target::Outside => {
                    let entry = self.unresolved(UnresolvedKind::Entry, block, span);
                    out.unresolved.push(entry);
                }
            }
        }
        self.cross_references(&mut out);
        Ok(out)
    }

    fn resolve(&self, entry: &str) -> Target {
        let target = |to: usize, by| {
            if to == self.from {
                Target::Itself
            } else {
                Target::Document(to, by)
            }
        };
        let dois = parse::dois(entry);
        if let Some(&to) = dois.iter().find_map(|(_, key)| self.dois.get(key)) {
            return target(to, CitationMatch::Doi);
        }
        let arxiv = parse::arxiv_ids(entry);
        if let Some(&to) = arxiv.iter().find_map(|(_, key)| self.arxiv.get(key)) {
            return target(to, CitationMatch::Arxiv);
        }
        let words = parse::words(entry);
        let found = self.titles.find(entry, &words, true);
        let Some(&(to, _)) = found.first() else {
            return Target::Outside;
        };
        if to == self.from {
            return Target::Itself;
        }
        let other = &self.graph.documents[to];
        let excluded = (!dois.is_empty() && other.doi.is_some())
            || (!arxiv.is_empty() && other.arxiv.is_some());
        if excluded {
            Target::Outside
        } else {
            Target::Document(to, CitationMatch::Title)
        }
    }

    fn inline_citations(&self, index: usize, out: &mut Findings) {
        let block = &self.text.blocks[index];
        let mut found = Vec::new();
        for (span, key) in parse::dois(&block.text) {
            if let Some(&to) = self.dois.get(&key) {
                found.push((to, CitationMatch::Doi, span));
            }
        }
        for (span, key) in parse::arxiv_ids(&block.text) {
            if let Some(&to) = self.arxiv.get(&key) {
                found.push((to, CitationMatch::Arxiv, span));
            }
        }
        let words = parse::words(&block.text);
        for (to, span) in self.titles.find(&block.text, &words, false) {
            found.push((to, CitationMatch::Title, span));
        }
        for (to, by, span) in found {
            if to != self.from {
                out.citations
                    .push((to, by, self.place(index, span), Vec::new()));
            }
        }
    }

    fn cross_references(&self, out: &mut Findings) {
        let blocks = &self.text.blocks;
        let mut headings: HashMap<String, usize> = HashMap::new();
        for (index, block) in blocks.iter().enumerate() {
            if block.kind == BlockKind::Heading {
                for key in heading_keys(&block.text) {
                    let place = headings.entry(key).or_insert(index);
                    if *place != index {
                        *place = NO_BLOCK;
                    }
                }
            }
        }
        for (index, block) in blocks.iter().enumerate() {
            for entity in extract_entities(&block.text) {
                if entity.kind != EntityKind::CrossReference
                    || (block.kind == BlockKind::Heading && entity.span.start == 0)
                {
                    continue;
                }
                let mut key = entity.key.as_str();
                let target = loop {
                    if let Some(&found) = headings.get(key) {
                        break found;
                    }
                    match key.strip_suffix(')').and_then(|rest| rest.rfind('(')) {
                        Some(open) => key = key.at(..open),
                        None => break NO_BLOCK,
                    }
                };
                match blocks.get(target) {
                    Some(_) if target == index => {}
                    Some(heading) => out.cross_references.push(CrossReference {
                        path: self.path().to_owned(),
                        key: key.to_owned(),
                        from: self.place(index, entity.span),
                        to: address(self.path(), heading.locator.as_str()),
                    }),
                    None => out.unresolved.push(self.unresolved(
                        UnresolvedKind::CrossReference,
                        index,
                        entity.span,
                    )),
                }
            }
        }
    }
}

fn heading_keys(heading: &str) -> Vec<String> {
    let mut keys: Vec<String> = extract_entities(heading)
        .into_iter()
        .filter(|entity| entity.kind == EntityKind::CrossReference && entity.span.start == 0)
        .map(|entity| entity.key)
        .collect();
    let number_end = heading
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(heading.len());
    let number = heading.at(..number_end).trim_end_matches('.');
    if number.starts_with(|c: char| c.is_ascii_digit()) {
        keys.push(format!("section {number}"));
        keys.push(format!("clause {number}"));
    }
    keys
}
