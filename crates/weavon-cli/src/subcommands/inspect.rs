//! `weavon inspect`: the format, the extensions and the tree of a document
//! (ADR 34 item 5).

use crate::Result;
use crate::lists::CollectVec as _;

use weavon::ast::json::JsonWriter;
use weavon::ast::walk::{Visitor, query};
use weavon::ast::{Block, Inline, Pandoc};
use weavon::locator::{BlockNo, Locator, Part};
use weavon::parts::Pieces;
use weavon::{CompatMode, FormatId, Host as _, NativeHost, SniffConfidence, shared::stringify};

use super::args::{Arg, Args};
use super::document::{LoadOptions, Loaded, native_context};
use weavon::shared::block_kind_name as block_kind;

/// The counts of the elements of a document.
#[derive(Debug, Default)]
struct Counts {
    blocks: usize,
    inlines: usize,
    headings: usize,
    tables: usize,
    code_blocks: usize,
    images: usize,
    links: usize,
}

impl Visitor for Counts {
    fn block(&mut self, block: &Block) {
        self.blocks += 1;
        match block {
            Block::Header(..) => self.headings += 1,
            Block::Table(..) => self.tables += 1,
            Block::CodeBlock(..) => self.code_blocks += 1,
            _ => {}
        }
    }

    fn inline(&mut self, inline: &Inline) {
        self.inlines += 1;
        match inline {
            Inline::Image(..) => self.images += 1,
            Inline::Link(..) => self.links += 1,
            _ => {}
        }
    }
}

/// The sections that the output shows.
struct Sections {
    summary: bool,
    extensions: bool,
    meta: bool,
    ast: bool,
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("inspect", arguments);
    let mut load_options = LoadOptions::default();
    let (mut extensions, mut meta, mut ast, mut json) = (false, false, false, false);
    let mut input = None;
    let mut at = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name) => {
                let target = weavon::ast::match_name! { name,
                    "-f" | "--from" => {
                        load_options.from = Some(args.text()?);
                        continue;
                    },
                    "--at" => { if at.is_some() {return Err(args.unknown());}
                        at=Some(args.text()?);
                        continue;
                    },
                    "--password-env" => {
                        load_options.password = weavon::Password::new(crate::native::password_env(
                            args.text()?,
                        )?);
                        continue;
                    },
                    "--extensions" => &mut extensions,
                    "--meta" => &mut meta,
                    "--ast" => &mut ast,
                    "--json" => &mut json,
                    _ => return Err(args.unknown()),
                };
                args.flag()?;
                *target = true;
            }
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
        }
    }
    let mut context = native_context();
    let raw = input.unwrap_or("-");
    let (path, part) = weavon::locator::parse_locator(raw, at)
        .map_err(|e| weavon::error::unresolved(raw, &e.to_string()))?;
    let path = path.as_str();
    load_options.quiet = json;
    let bytes = super::document::read_bytes(Some(path), &mut context)?;
    let mut loaded = super::document::load_bytes(
        &bytes,
        if path == "-" { "" } else { path },
        &load_options,
        &mut context,
    )?;
    if !json {
        super::document::note_diagnostics(&context);
    }
    let addressable = !matches!(
        FormatId::from_name(&loaded.format),
        Some(FormatId::Pdf | FormatId::Pptx | FormatId::Xlsx)
    ) && !weavon::parts::is_ods_format(&loaded.format);
    let mut first = 1;
    if let Some(part) = part {
        use weavon::document_tools::{AddressedDocument, Selected, SelectionError};
        let doc = AddressedDocument::read(
            &bytes,
            Some(path),
            load_options.from,
            false,
            false,
            &mut context,
        )?;
        let locator = Locator::new(path, part.clone())
            .map_err(|_| weavon::Error::address(raw, None))?
            .to_string();
        let failed = |e: SelectionError| match e {
            SelectionError::Ambiguous(reason) => weavon::error::ambiguous(&locator, &reason),
            SelectionError::Address(_) if matches!(part, Part::DocBlock { .. }) && addressable => {
                weavon::Error::address(&locator, doc.last_address(&context).as_deref())
            }
            SelectionError::Address(reason) => weavon::error::unresolved(&locator, &reason),
            SelectionError::Write(error) => error,
            _ => weavon::error::unresolved(&locator, "The address did not match one part."),
        };
        match doc.selection_checked(&part, &context).map_err(failed)? {
            Selected::Blocks(range) => {
                first = range.start + 1;
                loaded.doc.blocks = loaded.doc.blocks.drain(range).collect();
            }
            _ => {
                let text = if json {
                    doc.inspect_part_checked(context.source_map(), Some(&locator), &context)
                        .map_err(failed)?
                } else {
                    doc.editable_text_checked(Some(&part), &context)
                        .map_err(failed)?
                };
                crate::write_output(text.as_bytes())?;
                return Ok(0);
            }
        }
    }
    let start = input
        .filter(|path| *path != "-")
        .and_then(|path| std::path::Path::new(path).parent())
        .map(|parent| parent.to_string_lossy().into_owned())
        .filter(|parent| !parent.is_empty())
        .unwrap_or_else(|| ".".to_owned());
    let config = crate::native::config::discover(&start, NativeHost.as_dyn());
    let sections = Sections {
        summary: !(extensions || meta),
        extensions: extensions || !meta,
        meta: meta || !extensions,
        ast,
    };
    let text = if json {
        report_json(
            &loaded,
            config.as_deref(),
            &sections,
            addressable.then_some(path),
            first,
        )
    } else {
        report_text(&loaded, config.as_deref(), &sections)
    };
    crate::write_output(text.as_bytes())?;
    Ok(0)
}

fn extension_names(loaded: &Loaded) -> Vec<&'static str> {
    loaded
        .extensions
        .iter()
        .map(weavon::Extension::name)
        .collect_vec()
}

fn meta_keys(doc: &Pandoc) -> Vec<String> {
    doc.meta.0.keys().map(ToString::to_string).collect_vec()
}

fn counts(doc: &Pandoc) -> Counts {
    let mut counts = Counts::default();
    query(doc, &mut counts);
    counts
}

fn sniffed_text(loaded: &Loaded) -> String {
    match &loaded.sniffed {
        None => loaded.format.clone(),
        Some(sniffed) => say!(
            "{} (sniffed, {} confidence: {})",
            loaded.format,
            confidence(sniffed.confidence),
            sniffed.reason
        ),
    }
}

fn confidence(level: SniffConfidence) -> &'static str {
    match level {
        SniffConfidence::High => "high",
        SniffConfidence::Medium => "medium",
        SniffConfidence::Fallback => "fallback",
    }
}

#[inline(never)]
fn report_text(loaded: &Loaded, config: Option<&str>, sections: &Sections) -> String {
    let mut out = String::new();
    if sections.summary {
        weavon_data::push_slices(
            &mut out,
            &[
                "format: ",
                &sniffed_text(loaded),
                "\nmode: ",
                CompatMode::Native.as_str(),
                "\nconfig: ",
                config.unwrap_or("none"),
                "\n",
            ],
        );
    }
    if sections.extensions {
        weavon_data::push_slices(
            &mut out,
            &["extensions: ", &extension_names(loaded).join(" "), "\n"],
        );
    }
    if sections.meta {
        weavon_data::push_slices(
            &mut out,
            &["metadata: ", &meta_keys(&loaded.doc).join(", "), "\n"],
        );
    }
    if sections.summary {
        let counts = counts(&loaded.doc);
        out.push_str(&say!("counts: blocks {}, inlines {}, headings {}, tables {}, code blocks {}, images {}, links {}\n", display: counts.blocks, counts.inlines, counts.headings, counts.tables, counts.code_blocks, counts.images, counts.links));
        out.push_str("outline:\n");
        for (level, title) in headings(&loaded.doc) {
            let n = usize::try_from(level).unwrap_or(1).max(1);
            weavon_data::push_slices(
                &mut out,
                &[&"  ".repeat(n), &"#".repeat(n), " ", &title, "\n"],
            );
        }
    }
    if sections.ast {
        out.push_str("ast:\n");
        let blocks: Vec<&Block> = loaded.doc.blocks.iter().collect_vec();
        block_tree(&blocks, 1, &mut out);
    }
    weavon::terminal_text(&out).into_owned()
}

#[inline(never)]
fn report_json(
    loaded: &Loaded,
    config: Option<&str>,
    sections: &Sections,
    path: Option<&str>,
    first: usize,
) -> String {
    let mut writer = JsonWriter::pretty(2);
    writer.object(|w| {
        w.field_str("schema", "weavon.inspect")
            .field_str("schema_version", "1.0");
        if sections.ast {
            w.field("ast", |w| {
                w.array(|w| {
                    for block in &loaded.doc.blocks {
                        w.item(|w| write_block_json(block, w));
                    }
                });
            });
        }
        if sections.summary {
            if let Some(path) = path {
                w.field("addresses", |w| {
                    w.array(|w| {
                        for (number, block) in (first..).zip(&loaded.doc.blocks) {
                            let Some(block_no) = u32::try_from(number).ok().and_then(BlockNo::new)
                            else {
                                break;
                            };
                            let part = [Part::DocBlock { block: block_no }];
                            let pieces = Pieces::of_blocks(std::slice::from_ref(block), &part);
                            if pieces.texts().is_empty() {
                                continue;
                            }
                            let [part] = part;
                            if let Ok(locator) = Locator::new(path, part) {
                                w.item_str(&locator.to_string());
                            }
                        }
                    });
                });
            }
            w.field_opt_str("config", config);
            let counts = counts(&loaded.doc);
            w.field("counts", |w| {
                w.object(|w| {
                    w.field_usize("blocks", counts.blocks)
                        .field_usize("code_blocks", counts.code_blocks)
                        .field_usize("headings", counts.headings)
                        .field_usize("images", counts.images)
                        .field_usize("inlines", counts.inlines)
                        .field_usize("links", counts.links)
                        .field_usize("tables", counts.tables);
                });
            });
        }
        if sections.extensions {
            w.field("extensions", |w| {
                w.array(|w| {
                    for ext in extension_names(loaded) {
                        w.item_str(ext);
                    }
                });
            });
        }
        if sections.summary {
            w.field_str("format", &loaded.format);
        }
        if sections.meta {
            w.field("metadata", |w| {
                w.array(|w| {
                    for key in meta_keys(&loaded.doc) {
                        w.item_str(&key);
                    }
                });
            });
        }
        if sections.summary {
            w.field_str("mode", CompatMode::Native.as_str());
            w.field("outline", |w| {
                w.array(|w| {
                    for (level, title) in headings(&loaded.doc) {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_i64("level", level).field_str("title", &title);
                            });
                        });
                    }
                });
            });
            w.field("sniffed", |w| match loaded.sniffed {
                None => {
                    w.null();
                }
                Some(sniffed) => {
                    w.object(|w| {
                        w.field_str("confidence", confidence(sniffed.confidence))
                            .field_str("reason", sniffed.reason);
                    });
                }
            });
        }
    });
    let mut text = writer.into_string();
    text.push('\n');
    text
}

/// Returns the level and the text of each heading in document order.
#[inline(never)]
fn headings(doc: &Pandoc) -> Vec<(i64, String)> {
    struct Headings(Vec<(i64, String)>);
    impl Visitor for Headings {
        fn block(&mut self, block: &Block) {
            if let Block::Header(b) = block {
                let (level, _, inlines) = &**b;
                self.0.push((*level, stringify(inlines).into_string()));
            }
        }
    }
    let mut found = Headings(Vec::new());
    query(doc, &mut found);
    found.0
}

/// Returns the blocks inside a block.
fn children(block: &Block) -> Vec<&Block> {
    match block {
        Block::BlockQuote(blocks) => blocks.iter().collect_vec(),
        Block::Div(b) => {
            let (_, blocks) = &**b;
            blocks.iter().collect_vec()
        }
        Block::BulletList(items) => items.iter().flatten().collect_vec(),
        Block::OrderedList(b) => {
            let (_, items) = &**b;
            items.iter().flatten().collect_vec()
        }
        Block::DefinitionList(items) => items
            .iter()
            .flat_map(|(_, definitions)| definitions.iter().flatten())
            .collect_vec(),
        Block::Figure(b) => {
            let (_, _, blocks) = &**b;
            blocks.iter().collect_vec()
        }
        _ => Vec::new(),
    }
}

#[inline(never)]
fn block_tree(blocks: &[&Block], depth: usize, out: &mut String) {
    for block in blocks {
        weavon_data::push_slices(out, &[&"  ".repeat(depth), block_kind(block), "\n"]);
        block_tree(&children(block), depth + 1, out);
    }
}

#[inline(never)]
fn write_block_json(block: &Block, writer: &mut JsonWriter) {
    let inner = children(block);
    writer.object(|w| {
        if !inner.is_empty() {
            w.field("children", |w| {
                w.array(|w| {
                    for child in &inner {
                        w.item(|w| write_block_json(child, w));
                    }
                });
            });
        }
        w.field_str("type", block_kind(block));
    });
}
