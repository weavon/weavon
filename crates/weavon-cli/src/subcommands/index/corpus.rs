//! Block locators follow ADR 0002 rules 9, 10 and 19 to 22.

use crate::BoxError;
use crate::Result;
use crate::lists::CollectVec as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use weavon::parts::SceneContext as _;

use weavon::ast::{Pandoc, SortCold as _};
use weavon::locator::Part;
use weavon::parts::sheets::{self, MAX_PART_BYTES, Sheet};
use weavon::parts::{self, PartErrorKind, PartText, Pieces, block_parts, is_ods_file};
use weavon::shared::stringify_meta;
use weavon::{FormatId, formats};
use weavon_index::{
    BlockKind, BlockLocator, Corpus, CorpusEntry, CorpusIndex, DocPath, DocumentText, FileStamp,
    IndexBuilder, IndexConfig, IndexError, IndexLimits, IndexStore, Interrupt, TextBlock,
};

use super::super::document::{ExtractionCoverage, LoadOptions, load_bytes, native_context, note};

const STORE: &str = ".weavon/index";
const DOCUMENT_TIME: Duration = Duration::from_secs(30);
const TITLE_CHARS: usize = 160;
const _: () = assert!(MAX_PART_BYTES == BlockLocator::MAX_BYTES);

pub(super) fn store(root: &Path) -> IndexStore {
    IndexStore::new(root.join(STORE))
}

pub(super) fn index_error(error: IndexError) -> BoxError {
    crate::app_err_fmt(format_args!("{error}"))
}

pub(super) struct Folder {
    root: PathBuf,
    pub(super) failed: Vec<(String, String)>,
}

impl Folder {
    pub(super) fn new(root: &Path) -> Self {
        Folder {
            root: root.to_path_buf(),
            failed: Vec::new(),
        }
    }

    fn fail(&mut self, path: &str, cause: impl std::fmt::Display) {
        self.failed.push((path.to_owned(), cause.to_string()));
    }
}

impl Corpus for Folder {
    fn list(&mut self) -> std::result::Result<Vec<CorpusEntry>, IndexError> {
        let mut entries = Vec::new();
        if self.root.is_file() {
            let name = self
                .root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if !excluded(name) {
                let path = DocPath::new(name)?;
                entries.push(CorpusEntry {
                    path,
                    stamp: stamp(&self.root.metadata().map_err(IndexError::Io)?),
                });
            }
            return Ok(entries);
        }
        let mut folders = vec![(self.root.clone(), String::new())];
        while let Some((dir, prefix)) = folders.pop() {
            let listing = match std::fs::read_dir(&dir) {
                Ok(listing) => listing,
                Err(error) if prefix.is_empty() => return Err(IndexError::Io(error)),
                Err(error) => {
                    self.fail(&prefix, error);
                    continue;
                }
            };
            for entry in listing {
                let entry = entry.map_err(IndexError::Io)?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.starts_with('.') || excluded(&name) {
                    continue;
                }
                let path = if prefix.is_empty() {
                    name.clone()
                } else {
                    weavon_data::concat3(&prefix, "/", &name)
                };
                let kind = entry.file_type().map_err(IndexError::Io)?;
                if kind.is_dir() {
                    folders.push((entry.path(), path));
                } else if kind.is_file()
                    && indexed(&name)
                    && let Ok(path) = DocPath::new(path)
                {
                    let meta = entry.metadata().map_err(IndexError::Io)?;
                    entries.push(CorpusEntry {
                        path,
                        stamp: stamp(&meta),
                    });
                }
            }
        }
        self.failed.sort_cold();
        Ok(entries)
    }

    fn read(&mut self, path: &DocPath, max_bytes: u64) -> std::result::Result<Vec<u8>, IndexError> {
        let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        let file = if self.root.is_file() {
            self.root.clone()
        } else {
            self.root.join(path.as_str())
        };
        match weavon::read_regular_nofollow_file(&file, Some(limit)) {
            Ok(bytes) => Ok(bytes),
            Err(error) => {
                self.fail(path.as_str(), error);
                Ok(Vec::new())
            }
        }
    }

    fn extract(
        &mut self,
        path: &DocPath,
        bytes: &[u8],
    ) -> std::result::Result<DocumentText, IndexError> {
        let name = self.root.join(path.as_str());
        match Source::read(&name.to_string_lossy(), bytes).and_then(|mut source| {
            if source.coverage.has_missing() {
                self.fail(path.as_str(), source.coverage.summary());
                source.about.format.clear();
            }
            source.for_index()
        }) {
            Ok(text) => Ok(text),
            Err(error) => {
                self.fail(path.as_str(), error);
                Ok(DocumentText::default())
            }
        }
    }
}

pub(super) fn excluded(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("undo"))
        || name.strip_suffix(".json").is_some_and(|stem| {
            Path::new(stem)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
}

fn indexed(name: &str) -> bool {
    formats::native_extension_format(name).is_some()
        || is_ods_file(name)
        || Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
}

fn stamp(meta: &std::fs::Metadata) -> FileStamp {
    let since_epoch = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .unwrap_or_default();
    FileStamp {
        mtime_secs: i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX),
        mtime_nanos: since_epoch.subsec_nanos(),
        size: meta.len(),
    }
}

#[inline(never)]
pub(super) fn open_index(
    root: &Path,
    config: &IndexConfig,
) -> std::result::Result<Option<CorpusIndex>, IndexError> {
    let store = store(root);
    let none = Interrupt::none();
    let Some(index) = store.load(config, &none)? else {
        return Ok(None);
    };
    let stale = index
        .documents()
        .filter(|doc| excluded(doc.path()))
        .map(|doc| DocPath::new(doc.path()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if stale.is_empty() {
        return Ok(Some(index));
    }
    store.edit(config, &none, |builder| {
        for path in &stale {
            builder.remove(path);
        }
        Ok(())
    })?;
    store.load(config, &none)
}

#[inline(never)]
pub(super) fn current_index(root: &Path, config: &IndexConfig) -> Result<(CorpusIndex, Folder)> {
    let none = Interrupt::none();
    let mut folder = Folder::new(root);
    let stored = if root.is_file() {
        None
    } else {
        open_index(root, config).ok().flatten()
    };
    let index = match stored {
        Some(stored) => stored.update(&mut folder, &none).map_err(index_error)?.0,
        None => {
            let mut builder = IndexBuilder::new(config.clone());
            builder.sync(&mut folder, &none).map_err(index_error)?;
            builder.build(&none).map_err(index_error)?
        }
    };
    folder.failed.sort_cold();
    Ok((index, folder))
}

pub(super) struct Source {
    pub(super) coverage: ExtractionCoverage,
    about: DocumentText,
    body: Body,
}

enum Body {
    Pieces(Pieces),
    Sheets {
        sheets: Vec<Sheet>,
        max_empty: usize,
    },
}

impl Source {
    #[inline(never)]
    pub(super) fn read(name: &str, bytes: &[u8]) -> Result<Self> {
        let mut context = native_context();
        context.set_deadline(Instant::now().checked_add(DOCUMENT_TIME));
        let format = if is_ods_file(name) {
            "ods"
        } else {
            formats::native_input_format(name, bytes)?
        };
        let id = FormatId::from_name(format);
        if is_ods_file(name) || id == Some(FormatId::Xlsx) {
            return Ok(Source {
                about: about(format),
                coverage: ExtractionCoverage::default(),
                body: Body::Sheets {
                    sheets: sheets::read(format, bytes, &context)?,
                    max_empty: context.limits.max_table_cells,
                },
            });
        }
        if id == Some(FormatId::Pdf) {
            let (parts, blocks, warnings) = parts::pdf_blocks(bytes, &context)?;
            if !warnings.is_empty() {
                let text = weavon::render_human(&warnings, context.source_map(), false);
                note(&weavon::ast::join_text!(name, ": ", text.trim_end()));
            }
            return Ok(Source {
                about: about(format),
                coverage: ExtractionCoverage::from_diagnostics(&warnings),
                body: Body::Pieces(Pieces::of_blocks(&blocks, &parts)),
            });
        }
        let numbered = id == Some(FormatId::Docx) && parts::has_word_numbers(bytes, &context)?;
        context.set_capture_scene(numbered);
        let options = LoadOptions {
            preserve_yaml_types: true,
            ..LoadOptions::default()
        };
        let loaded = load_bytes(bytes, name, &options, &mut context)?;
        let parts = block_parts(&loaded.format, &loaded.doc.blocks);
        Ok(Source {
            coverage: ExtractionCoverage::from_context(&context),
            about: DocumentText {
                title: title(&loaded.doc),
                ids: ids(&loaded.doc),
                ..about(&loaded.format)
            },
            body: Body::Pieces(Pieces::of_document(&loaded.doc, &parts, context.scene())),
        })
    }

    #[inline(never)]
    pub(super) fn for_index(self) -> Result<DocumentText> {
        let max_texts = IndexLimits::default().max_blocks as usize;
        let texts = match &self.body {
            Body::Pieces(pieces) => pieces.texts(),
            Body::Sheets { sheets, .. } => sheets::row_texts(sheets, max_texts),
        };
        text_of(self.about, texts).map(with_fallback_title)
    }

    #[inline(never)]
    pub(super) fn for_reader(self) -> Result<DocumentText> {
        let texts = match &self.body {
            Body::Pieces(pieces) => pieces.texts(),
            Body::Sheets { sheets, max_empty } => sheets::table_texts(sheets, *max_empty)
                .map_err(|error| read_error("", error.into()))?,
        };
        text_of(self.about, texts).map(with_fallback_title)
    }

    #[inline(never)]
    pub(super) fn select(self, path: &str, part: &Part) -> Result<DocumentText> {
        let format = self.about.format;
        let locator = weavon::locator::Locator::new(path, part.clone()).map_or_else(
            |_| say!("{}#{}", display: path, part),
            |loc| loc.to_string(),
        );
        parts::check_family(path, &format, part)
            .map_err(|error| read_error(&locator, error.into()))?;
        let texts = match (&self.body, part) {
            (Body::Sheets { sheets, max_empty }, Part::Range { range }) => {
                vec![
                    sheets::select(path, sheets, range, *max_empty)
                        .map_err(|error| read_error(&locator, error.into()))?,
                ]
            }
            (Body::Pieces(pieces), part) => {
                pieces
                    .select_checked(path, part)
                    .map_err(|error| read_error(&locator, error))?
                    .texts
            }
            (Body::Sheets { .. }, _) => Vec::new(),
        };
        text_of(about(&format), texts)
    }
}

#[inline(never)]
fn read_error(address: &str, error: PartErrorKind) -> BoxError {
    match error {
        PartErrorKind::Ambiguous(text) => weavon::error::ambiguous(address, &text).into(),
        PartErrorKind::Address(text) => weavon::error::unresolved(address, &text).into(),
        PartErrorKind::TooLarge(text) => app_err!("weavon read: {}", text),
        _ => weavon::error::unresolved(address, "The address did not match one part.").into(),
    }
}

fn about(format: &str) -> DocumentText {
    DocumentText {
        format: format.to_owned(),
        ..DocumentText::default()
    }
}

fn text_of(about: DocumentText, texts: Vec<PartText>) -> Result<DocumentText> {
    let block = |text: PartText| -> Result<_> {
        Ok(TextBlock {
            kind: if text.heading {
                BlockKind::Heading
            } else {
                BlockKind::Body
            },
            locator: BlockLocator::from_part(&text.part).map_err(index_error)?,
            text: text.text,
            source_span: None,
        })
    };
    Ok(DocumentText {
        blocks: texts.into_iter().map(block).try_collect_vec()?,
        ..about
    })
}

fn title(doc: &Pandoc) -> String {
    doc.meta
        .get("title")
        .map(|title| stringify_meta(title).trim().to_owned())
        .unwrap_or_default()
}

fn ids(doc: &Pandoc) -> String {
    let mut ids = String::new();
    for (key, value) in &doc.meta.0 {
        if key.eq_ignore_ascii_case("doi") || key.eq_ignore_ascii_case("arxiv") {
            parts::push_line(
                &mut ids,
                &weavon_data::concat3(key, ":", &stringify_meta(value)),
            );
        }
    }
    ids
}

fn with_fallback_title(mut text: DocumentText) -> DocumentText {
    if let Some(first) = text.blocks.first().filter(|_| text.title.is_empty()) {
        let line = !first.text.contains('\n') && first.text.chars().count() <= TITLE_CHARS;
        let sentence = first.text.ends_with(['.', '!', '?', ':', ';', ',']);
        if line && (first.kind == BlockKind::Heading || !sentence) {
            text.title = first.text.clone();
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use weavon::locator::{BlockNo, PageNo};

    use super::*;

    fn blocks(markdown: &str) -> Vec<(BlockKind, String, String)> {
        Source::read("a.md", markdown.as_bytes())
            .unwrap()
            .for_index()
            .unwrap()
            .blocks
            .into_iter()
            .map(|block| (block.kind, block.locator.as_str().to_owned(), block.text))
            .collect()
    }

    #[test]
    fn a_block_keeps_the_number_of_its_top_level_block() {
        let found = blocks("# Terms\n\nPay in *30* days.\n\n---\n\n- one\n- two\n");
        let want = [
            (BlockKind::Heading, "b1", "Terms"),
            (BlockKind::Body, "b2", "Pay in 30 days."),
            (BlockKind::Body, "b4", "one\ntwo"),
        ];
        assert_eq!(found.len(), want.len());
        for ((kind, locator, text), (want_kind, want_locator, want_text)) in found.iter().zip(want)
        {
            assert_eq!(
                (kind, locator.as_str(), text.as_str()),
                (&want_kind, want_locator, want_text)
            );
        }
    }

    #[test]
    fn a_document_with_no_title_takes_its_first_short_line() {
        let title = |text: &str| {
            let source = Source::read("a.txt", text.as_bytes()).unwrap();
            source.for_index().unwrap().title
        };
        assert_eq!(title("---\ntitle: Set\n---\n\nFirst Line\n"), "Set");
        assert_eq!(
            title("# Payment terms\n\nPay in 30 days.\n"),
            "Payment terms"
        );
        assert_eq!(
            title("Master Services Agreement\n\nText.\n"),
            "Master Services Agreement"
        );
        assert_eq!(title("Pay in 30 days.\n\nText\n"), "");
        assert_eq!(title(&"Long words ".repeat(20)), "");
        assert_eq!(title("One line\nand two\n"), "");
    }

    #[test]
    fn each_line_of_a_paragraph_stays_a_line() {
        let found = blocks("# R\n\n[1] A. One. *Title* One.\n[2] B. Two.  \nThree\n");
        assert_eq!(found[1].2, "[1] A. One. Title One.\n[2] B. Two.\nThree");
    }

    #[test]
    fn a_table_gives_one_line_for_each_row_and_the_caption_last() {
        let found = blocks("| Item | Price |\n|---|---|\n| Tea | 4 |\n| Cake | 6 |\n\n: Prices\n");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].2, "Item\tPrice\nTea\t4\nCake\t6\nPrices\t");
    }

    #[test]
    fn pdf_blocks_match_individual_pages_including_blank_pages_and_shared_fonts() {
        let mut pdf = String::from("%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n");
        let kids = (4..=11).map(|id| format!("{id} 0 R ")).collect::<String>();
        pdf.push_str(&format!(
            "2 0 obj <</Type/Pages/Count 8/Kids[{kids}]/MediaBox[0 0 612 792]/Resources<</Font<</F1 3 0 R>>>>>> endobj\n"
        ));
        pdf.push_str("3 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n");
        for id in 4..=11 {
            let stream = id + 8;
            let body = if id == 5 {
                String::new()
            } else {
                format!("BT /F1 12 Tf 72 760 Td (Header) Tj 0 -80 Td (Text {id}) Tj ET")
            };
            pdf.push_str(&format!(
                "{id} 0 obj <</Type/Page/Parent 2 0 R/Contents {stream} 0 R>> endobj\n\
                 {stream} 0 obj <</Length {}>>\nstream\n{body}\nendstream\nendobj\n",
                body.len()
            ));
        }
        pdf.push_str("trailer <</Root 1 0 R/Info <</Title (File title)>>>>\n%%EOF\n");
        let mut expected = DocumentText {
            format: "pdf".into(),
            ..Default::default()
        };
        for number in 1..=8 {
            let mut context = native_context();
            let copy = weavon::copy_pdf_page(pdf.as_bytes(), number, &context).unwrap();
            let loaded =
                load_bytes(&copy, "one.pdf", &LoadOptions::default(), &mut context).unwrap();
            let page = PageNo::new(number as u32).unwrap();
            let parts: Vec<Part> = (1..)
                .filter_map(BlockNo::new)
                .take(loaded.doc.blocks.len())
                .map(|block| Part::Block { page, block })
                .collect();
            let found = Pieces::of_blocks(&loaded.doc.blocks, &parts).texts();
            expected
                .blocks
                .extend(text_of(DocumentText::default(), found).unwrap().blocks);
        }
        let actual = Source::read("book.pdf", pdf.as_bytes())
            .unwrap()
            .for_index()
            .unwrap();
        assert_eq!(actual, with_fallback_title(expected));
        assert_eq!(actual.title, "Header");
        assert_eq!(actual.blocks.last().unwrap().locator.as_str(), "p8/b2");
    }
}
