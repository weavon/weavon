# Upgrading Rust code from Weavon 0.3.x to 0.4.0

Start with your imports. Then update the code that creates file IDs, reads
Office documents or builds templates. The C mode numbers and the Pandoc
document JSON stay the same.

## PDF output

In native mode, Weavon stops before it writes a PDF if a font lacks a
visible character. The error lists the missing Unicode code points.
Pass a local font with `-V pdf-font=FILE` or install the suggested font pack.
For a preview, use `--allow-missing-glyphs`. The embedded engine warns and
puts a question mark in place of each missing character.

The same check applies to book builds, diff, merge, redact, HTTP, MCP and
WebAssembly. In Rust, call `context.set_allow_missing_pdf_glyphs(true)`
for a preview and read the warnings from `context.diagnostics()`.

With `--compat=pandoc`, missing characters in the TeX log produce warnings.
Use `--fail-if-warnings` to stop before writing the PDF in either mode.

## Loss reports

Use the event counts and `status` in `weavon::audit::LossSummary`.
Version 2 of the JSON report removes `fidelity_score`. An empty report has
the status `no_recorded_events`. It says only what the converter recorded.

## Imports and compatibility

- Import options, diagnostics, spans, controls, input detection, Office types
  and `CompatMode` from the root of `weavon` or `weavon_core`. Keep
  `weavon_core::error::BoxError` where you need a boxed error.
- Match on `CompatMode::Pandoc` and `CompatMode::Native`. `CompatMode::Pandoc`
  replaces `CompatMode::Pandoc3_14` and `CompatMode::Pandoc3_15`. The
  `--compat` option accepts the same names as before.
- Use `weavon_ast::Text` for document strings. It replaces the export of
  `CompactString`.
- Construct `Table::col_specs` with `weavon_ast::ColSpecs::new` or `.into()`
  from a `Vec<ColSpec>`. `ColSpecs` dereferences to `Vec<ColSpec>` for reads
  and mutations. Mutable access to the underlying vector or mutable iteration
  makes the widths explicit, even if the values stay the same. Call
  `is_automatic()` to check whether automatic pipe-table widths are still
  active, and `into_vec()` to recover the inner `Vec<ColSpec>`.
  `ColSpecs::clone` keeps automatic pipe-table width provenance, while
  `table.col_specs.to_vec().into()` produces explicit widths. Structural
  equality and Pandoc JSON ignore automatic provenance.
- Replace the array `API_VERSION` with the slice `PANDOC_API_VERSION`. The
  array held the version that an earlier release wrote.
- Remove calls to `Error::uncaught_io`. It returned the error unchanged.
- Remove calls to `weavon_layout::set_skip_drop_on_exit`. Libraries and servers
  should keep the default of zero. A program that exits after writing one
  document can set a byte budget with `weavon_layout::keep_dropped_documents`.

## Source locations

Use `weavon_ast::source::SpanTable` or `weavon_core::SpanTable` for the
positions of document nodes. Keep `weavon_core::SourceMap` for file names,
source text and line numbers.

```rust
use weavon_core::{ByteSpan, SourceMap, SpanTable};

let mut files = SourceMap::new();
let input = files.add_file("notes.md", "Hello");
let span = ByteSpan::new(input, 0, 5);
assert_eq!(files.file_id(input.index()), Some(span.file));
let nodes = SpanTable::new();
assert!(nodes.is_empty());
```

The number inside a `FileId` is private. Keep the ID that `add_file` or
`add_included_file` returns. If you saved a numeric index, look it up in the
same map with `file_id` and handle `None`.

Pass the input ID to `ShieldFinding::to_diagnostic_entry` or
`ShieldReport::to_diagnostic_entries`. A finding then points to the right file
when a conversion has several inputs.

## Office documents

Handle `weavon_core::Extension::XNotes` and `Extension::XHidden` in exhaustive
matches. Enable them on the PPTX reader to include speaker notes and hidden
slides, respectively. Native PPTX exports omit both by default. A PPTX
round trip keeps both.

`weavon_docx::word_fonts` and `weavon_docx::WordFonts` are gone. For the page
count that a DOCX file records, call `weavon_docx::stored_page_count`. For the
fonts, call `Context::set_capture_scene(true)` before a native read and inspect
the runs of the captured layout.

To keep the source data of a DOCX or PPTX file, call
`Context::set_preserve_office_shadow(true)` before a native read. The field
`Context::office_shadow` is private. Borrow its value with `office_shadow()`,
move it out with `take_office_shadow()`, and restore or clear it with
`set_office_shadow`.

The fields of `OfficeShadow` are private too. Use these methods.

| Task | Methods on `OfficeShadow` |
| --- | --- |
| Identify the source and read its parts or the original ZIP | `family()`, `package()`, `archive()` |
| Change the source package and discard the old ZIP | `replace_package` |
| Match repeated blocks in document order | `record_block`, `block_occurrences`, `rekey_blocks`, `remove_block` |
| Save or read field instructions | `insert_citation`, `citation`, `insert_live_field`, `live_field` |
| Read or extend the slide list | `slides()`, `push_slide` |

Create a shadow with `OfficeShadow::new`. Get a `BlockHash` from `hash_block`
or `OfficeShadow::hash_blocks`, and compare the hashes directly. To mark
content as unchanged without its XML, call `record_hash`.

## Templates

Use `weavon_templates::Doc` and `weavon_templates::Parts`. `weavon_core`
exports them as `TemplateDoc` and `TemplateParts`. A document keeps its line
breaks and spacing open until you render it at a line width.

```rust
use weavon_core::{TemplateDoc, TemplateParts as _};
use weavon_templates::{Context, Template};

let mut body = TemplateDoc::default();
body.push(TemplateDoc::literal("Hello"));
body.push_items(TemplateDoc::literal(" world"));
let mut fields = Context::new();
fields.insert("body", body);
let template = Template::compile("test", "<$body$>", 8, &mut |_| Err::<String, ()>(())).unwrap();
assert_eq!(template.render(&fields).render(None), "<Hello world>");
```

- Use `Val::text` for plain text and `Val::Simple` for a template document.
- Return a template document from both callbacks of `Context::from_meta` and
  `Val::from_meta_value`.
- Expect a template document from `render`, `render_doc_limited`,
  `render_doc_until`, `render_around` and `render_around_until`. Call
  `Doc::render_limited` on the result for a byte limit.
- Replace `weavon_core::Context::finish_template_body`. Put the body in the
  fields and call `weavon_core::Context::render_template_owned`, which also
  handles a large body.

## Caches, citations and host code

- Import the persistent cache and its helpers from `weavon::cache`.
- Replace `BatchCache::get_or_parse_bibliography` with
  `BatchCache::get_or_parse_references`. Pass the format as a
  `weavon_citeproc::filter::BibFormat`.
- Replace `BatchCache::get_or_parse_csl_style` and
  `BatchCache::get_or_parse_csl_locale` with
  `BatchCache::get_or_parse_keyed_with_context`. Pass your parser and a key
  that includes the parser settings.
- Import `Hooks` and `process_citations` from `weavon::citeproc::filter`. For
  any other citation type or function, add a dependency on the
  `weavon-citeproc` crate of the same version.
- Replace a call to `check_address` with an `AddressPolicy` on the request.
  Set it with `FetchRequest::with_addresses`.
- Replace `terminal_bytes` with `terminal_text` for text or `terminal_line`
  for a single line.

The hidden modules `weavon::parts` and `weavon_core::host` connect Weavon's own
crates, and they can change in a patch release. `weavon::parts::SceneContext`
replaces the field `Context::scene`. Borrow the layout with `scene()`, share it
with `scene_arc()`, replace it with `set_scene`, or move it out with
`take_scene()`.

## Index of old paths

Use this index to find an import in a compiler diagnostic. For a moved
import, keep the last name and use the module in the heading.

### Import from `weavon_core`

- `weavon_core::compat::CompatMode`
- `weavon_core::control::CancelToken`
- `weavon_core::control::ProgressEvent`
- `weavon_core::control::ProgressSink`
- `weavon_core::control::Stage`
- `weavon_core::diagnostics::Diagnostic`
- `weavon_core::diagnostics::DiagnosticEntry`
- `weavon_core::diagnostics::DiagnosticFix`
- `weavon_core::diagnostics::DiagnosticFormat`
- `weavon_core::diagnostics::FixKind`
- `weavon_core::diagnostics::LabeledSpan`
- `weavon_core::diagnostics::Paint`
- `weavon_core::diagnostics::SARIF_SCHEMA`
- `weavon_core::diagnostics::Severity`
- `weavon_core::diagnostics::TerminalText`
- `weavon_core::diagnostics::did_you_mean`
- `weavon_core::diagnostics::render_diagnostics_envelope`
- `weavon_core::diagnostics::render_human`
- `weavon_core::diagnostics::render_json`
- `weavon_core::diagnostics::render_sarif`
- `weavon_core::diagnostics::render_terminal`
- `weavon_core::diagnostics::terminal_text`
- `weavon_core::office_shadow::BlockHash`
- `weavon_core::office_shadow::OfficeFamily`
- `weavon_core::office_shadow::OfficeShadow`
- `weavon_core::office_shadow::SlideShadow`
- `weavon_core::office_shadow::SourcePackage`
- `weavon_core::office_shadow::hash_block`
- `weavon_core::options::Abbreviations`
- `weavon_core::options::CaptionPosition`
- `weavon_core::options::CiteMethod`
- `weavon_core::options::HighlightMethod`
- `weavon_core::options::HtmlMathMethod`
- `weavon_core::options::IpynbOutput`
- `weavon_core::options::LoadedFile`
- `weavon_core::options::ObfuscationMethod`
- `weavon_core::options::Password`
- `weavon_core::options::ReaderOptions`
- `weavon_core::options::ReferenceLocation`
- `weavon_core::options::TopLevelDivision`
- `weavon_core::options::TrackChanges`
- `weavon_core::options::WrapOption`
- `weavon_core::options::WriterOptions`
- `weavon_core::sniff::SniffConfidence`
- `weavon_core::sniff::SniffedFormat`
- `weavon_core::sniff::input_not_text_error`
- `weavon_core::sniff::is_binary_input`
- `weavon_core::sniff::sniff_format`
- `weavon_core::spans::ByteSpan`
- `weavon_core::spans::FileId`
- `weavon_core::spans::IncludeOrigin`
- `weavon_core::spans::LineCol`
- `weavon_core::spans::LineIndex`
- `weavon_core::spans::NodeKind`
- `weavon_core::spans::NodePath`
- `weavon_core::spans::RecorderMark`
- `weavon_core::spans::SourceMap`
- `weavon_core::spans::SourceRange`
- `weavon_core::spans::SourceSpan`
- `weavon_core::spans::SpanRecorder`
- `weavon_core::spans::SpanTable`

### Import from `weavon::cache`

- `weavon::cache::persistent::CACHE_SCHEMA_TAG`
- `weavon::cache::persistent::CACHE_SCHEMA_VERSION`
- `weavon::cache::persistent::CacheKeyBuilder`
- `weavon::cache::persistent::CachedAst`
- `weavon::cache::persistent::DEFAULT_CACHE_DIR`
- `weavon::cache::persistent::DepDigest`
- `weavon::cache::persistent::MAX_CACHE_ENTRY_BYTES`
- `weavon::cache::persistent::MAX_DECOMPRESSED_BYTES`
- `weavon::cache::persistent::MAX_DEP_FILE_BYTES`
- `weavon::cache::persistent::PersistentCache`
- `weavon::cache::persistent::PersistentCacheStats`
- `weavon::cache::persistent::hash_file_content`
- `weavon::cache::persistent::is_safe_cache_dir`
- `weavon::cache::persistent::is_valid_hex_key`
- `weavon::cache::persistent::verify_deps`

### Other old paths

- `weavon::citeproc`
- `weavon_ast::source::SourceMap`
- `weavon_ast_core::API_VERSION`
- `weavon_ast_core::CompactString`
- `weavon_core::check_address`
- `weavon_core::diagnostics::terminal_bytes`
- `weavon_core::terminal_bytes`

### Trait and method records

These are the exact records from the API comparison. The node table and
abbreviation implementations follow their types to the new paths. Template
bodies use `TemplateParts` and values accept `TemplateDoc`.

- `impl core::clone::Clone for weavon_ast::source::SourceMap [8e953cc7]`
- `impl core::clone::Clone for weavon_core::options::Abbreviations [06008193]`
- `impl core::cmp::Eq for weavon_ast::source::SourceMap [c04c0db1]`
- `impl core::cmp::Eq for weavon_core::options::Abbreviations [98be88b4]`
- `impl core::cmp::PartialEq for weavon_ast::source::SourceMap [9563b939]`
- `impl core::cmp::PartialEq for weavon_core::options::Abbreviations [12980686]`
- `impl core::convert::From for weavon_core::options::Abbreviations [fdeeeffb]`
- `impl core::convert::From for weavon_templates::Val [dd233ce0]`
- `impl core::default::Default for weavon_ast::source::SourceMap [80678e17]`
- `impl core::default::Default for weavon_core::options::Abbreviations [af6e09d0]`
- `impl core::fmt::Debug for weavon_ast::source::SourceMap [7a135c9a]`
- `impl core::fmt::Debug for weavon_core::options::Abbreviations [f76a450b]`
- `impl core::iter::traits::collect::FromIterator for weavon_core::options::Abbreviations [9620298c]`
- `impl core::marker::Freeze for weavon_ast::source::SourceMap [c154b1c5]`
- `impl core::marker::Freeze for weavon_core::options::Abbreviations [d4a1b00e]`
- `impl core::marker::Send for weavon_ast::source::SourceMap [2260d5f0]`
- `impl core::marker::Send for weavon_core::options::Abbreviations [6c2f9909]`
- `impl core::marker::StructuralPartialEq for weavon_ast::source::SourceMap [d3768fe4]`
- `impl core::marker::Sync for weavon_ast::source::SourceMap [b30a49e8]`
- `impl core::marker::Sync for weavon_core::options::Abbreviations [7baa09a7]`
- `impl core::marker::Unpin for weavon_ast::source::SourceMap [22315fd3]`
- `impl core::marker::Unpin for weavon_core::options::Abbreviations [1ec72b7c]`
- `impl core::marker::UnsafeUnpin for weavon_ast::source::SourceMap [6097e644]`
- `impl core::marker::UnsafeUnpin for weavon_core::options::Abbreviations [bfcc20f5]`
- `impl core::panic::unwind_safe::RefUnwindSafe for weavon_ast::source::SourceMap [87aec26f]`
- `impl core::panic::unwind_safe::RefUnwindSafe for weavon_core::options::Abbreviations [c5e151fe]`
- `impl core::panic::unwind_safe::UnwindSafe for weavon_ast::source::SourceMap [311b0258]`
- `impl core::panic::unwind_safe::UnwindSafe for weavon_core::options::Abbreviations [ae4962db]`
- `impl inherent for weavon_ast::source::SourceMap [9a80db65]`
- `impl inherent for weavon_core::options::Abbreviations [dcb2c14f]`
- `impl weavon_layout::Parts for weavon_core::TemplateBody [29d5608c]`
