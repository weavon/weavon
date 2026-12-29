//! BibTeX, BibLaTeX and RIS format entry points.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod bib;
mod endnote;
mod names;
mod ris;
mod syntax;
mod write;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::source::{NodeKind, NodePath, SourceSpan};
use weavon_ast::{Citation, CitationMode, Inline, Meta, MetaValue, OrderedMap, Pandoc};
use weavon_citeproc::filter::BibFormat;
use weavon_core::{
    Context, Error, FormatId, Limits, Reader, ReaderOptions, Sources, TemplateWriter, Writer,
    WriterOptions,
};
use weavon_latex_reader::{FieldOptions, parse_field_inlines};

type Fields = OrderedMap<MetaValue>;

type Located = (Range<usize>, MetaValue);

/// Returns the text reader for BibTeX, BibLaTeX or RIS.
pub fn reader(format: &str) -> Option<Reader> {
    let format = match FormatId::from_name(format) {
        Some(FormatId::Bibtex) => BibFormat::BibTeX,
        Some(FormatId::Biblatex) => BibFormat::BibLaTeX,
        Some(FormatId::Ris) => BibFormat::Ris,
        Some(FormatId::Endnotexml) => {
            return Some(Reader::Text(Arc::new(
                |s: &Sources, o: &ReaderOptions, c: &mut Context| unboxed(endnote::read(s, o, c)),
            )));
        }
        _ => return None,
    };
    Some(Reader::Text(Arc::new(
        move |sources: &Sources, _: &ReaderOptions, context: &mut Context| {
            let text = joined(sources, context)?;
            let mut start = 0;
            let locations = Locations::Sources(
                sources
                    .0
                    .iter()
                    .map(|source| {
                        let location = (start, source.name.as_str());
                        start += source.text.len()
                            + usize::from(!source.text.is_empty() && !source.text.ends_with('\n'))
                            + 1;
                        location
                    })
                    .collect(),
            );
            let references = read_references(context, &text, format, &locations, None)?;
            Ok(document(references, format != BibFormat::Ris, context))
        },
    )))
}

/// Returns the text writer for BibTeX or BibLaTeX.
pub fn writer(format: &str) -> Option<Writer> {
    let latex = match FormatId::from_name(format) {
        Some(FormatId::Bibtex) => false,
        Some(FormatId::Biblatex) => true,
        _ => return None,
    };
    Some(Writer::Text(Arc::new(TemplateWriter(
        move |doc: &Pandoc, options: &WriterOptions, context: &mut Context| {
            unboxed(write::write(doc, options, context, latex))
        },
    ))))
}

fn joined<'a>(sources: &'a Sources, context: &Context) -> CrateResult<Cow<'a, str>> {
    let text = sources.as_cow();
    let mut remaining = context.limits.max_input_size;
    charge(&mut remaining, text.len())?;
    crate::check_deadline(context)?;
    Ok(text)
}

/// Reads bibliography references for the citation filter.
///
/// Cycles in the inheritance graph return an application error.
pub fn references(
    context: &mut Context,
    text: &str,
    file: &str,
    format: BibFormat,
) -> weavon_core::Result<Vec<MetaValue>> {
    references_with_language(context, text, file, format, None)
}

/// Reads a bibliography using the document language for entries without a language tag.
pub fn references_with_language(
    context: &mut Context,
    text: &str,
    file: &str,
    format: BibFormat,
    language: Option<&weavon_citeproc::Lang>,
) -> weavon_core::Result<Vec<MetaValue>> {
    let references = read_references(
        context,
        text,
        format,
        &Locations::Bibliography(file),
        language,
    )?;
    Ok(references.into_iter().map(|(_, value)| value).collect())
}

fn read_references(
    context: &Context,
    text: &str,
    format: BibFormat,
    locations: &Locations<'_>,
    language: Option<&weavon_citeproc::Lang>,
) -> CrateResult<Vec<Located>> {
    let mut remaining = context.limits.max_input_size;
    charge(&mut remaining, text.len())?;
    match format {
        BibFormat::Ris => ris::read(text, locations, context),
        BibFormat::BibTeX | BibFormat::BibLaTeX => {
            let mut limits = context.limits;
            // Field and citation case parsers use the thread stack.
            limits.max_nesting_depth = limits
                .max_nesting_depth
                .min(Limits::default().max_nesting_depth);
            let latex = format == BibFormat::BibLaTeX;
            bib::read(text, &limits, latex, locations, context, language)
        }
    }
}

/// The path of a span is the index of its reference in `references`. The
/// field `nocite` comes before `references` for BibTeX and after it for RIS
/// and EndNote (oracle).
fn document(references: Vec<Located>, nocite_first: bool, context: &mut Context) -> Pandoc {
    if context.track_source_spans() {
        for (index, (place, _)) in (0..).zip(&references) {
            if let Some(span) =
                SourceSpan::from_range(place.clone()).filter(|span| !span.is_empty())
            {
                let path = NodePath::from_indices([index]);
                let table = context.span_table_mut();
                table.insert(path, NodeKind::Cite, span);
            }
        }
    }
    let references = references.into_iter().map(|(_, value)| value).collect();
    let citation = Citation {
        id: weavon_core::shared::text_from("*"),
        prefix: Vec::new(),
        suffix: Vec::new(),
        mode: CitationMode::NormalCitation,
        note_num: 0,
        hash: 0,
    };
    let nocite = MetaValue::MetaInlines(vec![Inline::cite(
        vec![citation],
        vec![Inline::Str(weavon_core::shared::text_from("[@*]"))],
    )]);
    let mut fields = [
        ("nocite", nocite),
        ("references", MetaValue::MetaList(references)),
    ];
    if !nocite_first {
        fields.reverse();
    }
    let mut meta = Meta::default();
    for (key, value) in fields {
        meta.insert(key, value);
    }
    Pandoc {
        meta,
        blocks: Vec::new(),
    }
}

fn charge(remaining: &mut u64, amount: usize) -> CrateResult<()> {
    *remaining = remaining
        .checked_sub(amount as u64)
        .ok_or_else(|| crate::app_err("the bibliography exceeds the input size limit"))?;
    Ok(())
}

fn depth_error() -> BoxError {
    crate::app_err("the bibliography is nested too deeply").into()
}

fn words(text: &str) -> Vec<Inline> {
    let spaces = text.bytes().filter(|&byte| byte == b' ').count();
    let mut out = Vec::with_capacity(2 * spaces + 1);
    for word in text.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(weavon_core::shared::text_from(word)));
    }
    out
}

fn is_plain_latex_word(word: &str) -> bool {
    let mut previous = 0;
    let mut plain = |byte: u8| {
        let hyphen = byte == b'-' && previous != b'-';
        previous = byte;
        hyphen
            || byte.is_ascii_alphanumeric()
            || matches!(byte, b',' | b'.' | b';' | b':' | b'(' | b')' | b'/')
    };
    !word.is_empty() && word.bytes().all(&mut plain)
}

fn parse_field(
    text: &str,
    options: FieldOptions,
    limits: &Limits,
) -> CrateResult<Option<Vec<Inline>>> {
    match parse_field_inlines(text, options, limits) {
        Ok(parts) => Ok(Some(parts)),
        Err(Error::Parse(message)) if message == "the document is nested too deeply" => {
            Err(depth_error())
        }
        Err(Error::Parse(message))
            if message == "the bibliography field exceeds the input size limit" =>
        {
            Err(Error::App(message).into())
        }
        Err(Error::Parse(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The metadata map of a reference or a name. Pandoc sorts its keys.
fn sorted(mut fields: Fields) -> MetaValue {
    fields.sort_keys();
    MetaValue::MetaMap(fields)
}

#[inline(never)]
fn string(map: &mut Fields, key: &str, value: &str) {
    map.insert(
        weavon_core::shared::text_from(key),
        MetaValue::MetaString(weavon_core::shared::text_from(value)),
    );
}

enum Locations<'a> {
    Sources(Vec<(usize, &'a str)>),
    Bibliography(&'a str),
}

impl Locations<'_> {
    fn source(&self, mut offset: usize) -> (usize, &str) {
        let Self::Sources(sources) = self else {
            return (0, "");
        };
        offset = sources.partition_point(|(start, _)| *start <= offset);
        offset
            .checked_sub(1)
            .map_or((0, ""), |i| sources.copy_at(i))
    }
}

fn diagnostic(
    text: &str,
    offset: usize,
    expected: Option<&str>,
    locations: &Locations<'_>,
    end: EndOfInput,
) -> BoxError {
    let (start, name) = locations.source(offset);
    let text = weavon_core::shared::str_from(text, start);
    let offset = offset - start;
    let bom = text.len() - text.trim_start_matches('\u{feff}').len();
    let (text, offset) = (
        weavon_core::shared::str_from(text, bom),
        offset.saturating_sub(bom),
    );
    let before = weavon_core::shared::str_to(text, offset);
    let mut line = before.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |pos| pos + 1);
    let mut column = weavon_core::shared::str_from(before, start).chars().count() + 1;
    let unexpected = match weavon_core::shared::str_from(text, offset).chars().next() {
        None if matches!(end, EndOfInput::Bib) && matches!(locations, Locations::Sources(_)) => {
            line += 1;
            column = 1;
            "end of input".into()
        }
        None if matches!(end, EndOfInput::Ris) => "'\\n'".into(),
        None => "end of input".into(),
        Some('\n') => "'\\n'".into(),
        Some(c) => weavon_data::concat3("'", (c).encode_utf8(&mut [0; 4]), "'"),
    };
    let source = weavon_core::shared::str_from(text, start)
        .split('\n')
        .next()
        .unwrap_or("");
    let mut message = weavon_data::concat_slices(&[
        "(line ",
        &weavon_data::usize_str(line),
        ", column ",
        &weavon_data::usize_str(column),
        "):\nunexpected ",
        &unexpected,
    ]);
    if let Some(expected) = expected {
        message.push_str("\nexpecting ");
        message.push_str(expected);
    }
    if let Locations::Bibliography(file) = locations {
        return Error::Bibliography {
            file: weavon_core::shared::text_owned(weavon_data::concat3("'", file, "'")),
            message: weavon_core::shared::text_owned(message),
        }
        .into();
    }
    let location = if name.is_empty() {
        String::new()
    } else {
        format!("{name:?} ")
    };
    Error::Parse(weavon_core::shared::text_owned(weavon_data::concat_slices(
        &[
            "Error at ",
            &location,
            &message,
            "\n",
            source,
            "\n",
            &(format_args!("{:>column$}", "^")).to_string(),
        ],
    )))
    .into()
}

enum EndOfInput {
    Actual,
    Bib,
    Ris,
}

pub(crate) use weavon_core::error::{BoxError, app_err};

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[inline(never)]
fn unboxed<T>(result: CrateResult<T>) -> weavon_core::Result<T> {
    result.map_err(Into::into)
}

#[inline(never)]
fn check_deadline(context: &weavon_core::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}

#[cfg(test)]
mod tests {

    use super::*;

    fn bib(input: &str, format: BibFormat) -> weavon_core::Result<Vec<MetaValue>> {
        references(&mut Context::pure(), input, "test.bib", format)
    }

    fn map(value: &MetaValue) -> &Fields {
        let MetaValue::MetaMap(map) = value else {
            panic!("Expected a reference map")
        };
        map
    }

    #[test]
    fn resolves_strings_in_order() {
        let input = r#"@string{value="First"}
@book{one,note=value # " item"}
@string{value=value # " revision"}
@book{two,note=value}"#;
        let items = bib(input, BibFormat::BibTeX).unwrap();
        for (entry, expected) in items.iter().zip(["First item", "First revision"]) {
            assert_eq!(map(entry)["note"], MetaValue::MetaInlines(words(expected)));
        }
    }

    #[test]
    fn resolves_later_parents_with_local_fields_first() {
        let input = "@book{child,crossref={parent},xdata={first,last},title={Own}}
@book{parent,publisher={Parent},year=2010}
@xdata{first,publisher={First}}
@xdata{last,publisher={Last},title={Other}}";
        let items = bib(input, BibFormat::BibLaTeX).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            map(&items[0])["publisher"],
            MetaValue::MetaInlines(words("Last"))
        );
        assert_eq!(
            map(&items[0])["title"],
            MetaValue::MetaInlines(words("Own"))
        );
        assert_eq!(
            map(&items[0])["issued"],
            MetaValue::MetaString("2010".into())
        );
    }

    #[test]
    fn rejects_cycles_in_both_parent_fields() {
        for input in [
            "@book{a,crossref={b}} @book{b,crossref={a}}",
            "@xdata{a,xdata={b}} @xdata{b,xdata={a}}",
        ] {
            assert!(
                matches!(bib(input, BibFormat::BibLaTeX), Err(Error::App(message)) if message.contains("cycle"))
            );
        }
    }

    #[test]
    fn limits_expansion() {
        let mut context = Context::pure();
        context.limits.max_input_size = 256;
        let value = "a".repeat(64);
        let input = format!("@string{{a={{{value}}}}}@book{{key,title=a#a#a#a#a}}");
        assert!(matches!(
            references(&mut context, &input, "x", BibFormat::BibTeX),
            Err(Error::App(_))
        ));
        let input = format!(
            "@xdata{{a,title={{{value}}}}}{}",
            "@book{x,xdata={a}}".repeat(8)
        );
        assert!(input.len() < 256);
        assert!(matches!(
            references(&mut context, &input, "x", BibFormat::BibLaTeX),
            Err(Error::App(_))
        ));
    }

    #[test]
    fn default_limits_bound_twenty_doubling_strings() {
        let mut input = format!("@string{{s0={{{}}}}}", "a".repeat(1024));
        for level in 1..=20 {
            let previous = level - 1;
            input.push_str(&format!("@string{{s{level}=s{previous}#s{previous}}}"));
        }
        input.push_str("@book{k,title=s20}");
        assert!(input.len() < 1_500);
        assert!(matches!(
            bib(&input, BibFormat::BibLaTeX),
            Err(Error::App(message)) if message.contains("input size limit")
        ));
    }

    #[test]
    fn inherited_field_does_not_expand_twenty_doubling_macros() {
        let mut title = String::from(r"\def\zza{word}");
        for letter in b'b'..=b'u' {
            let previous = char::from(letter - 1);
            let letter = char::from(letter);
            title.push_str(&format!(r"\def\zz{letter}{{\zz{previous}\zz{previous}}}"));
        }
        title.push_str(r"\zzu");
        let input = format!("@xdata{{x,title={{{title}}}}}@book{{a,xdata=x}}@book{{b,xdata=x}}");
        let items = bib(&input, BibFormat::BibLaTeX).unwrap();
        assert_eq!(items.len(), 2);
        for item in &items {
            assert_eq!(
                map(item)["title"],
                MetaValue::MetaInlines(vec![Inline::raw_inline(
                    weavon_ast::Format::new("latex"),
                    r"\zzu".into(),
                )])
            );
        }
    }

    #[test]
    fn malformed_fields_do_not_remove_other_fields_or_entries() {
        for field in [
            "$x",
            "#1",
            r"\begin{itemize}",
            r"\verb\|a",
            r"a \section\| b",
        ] {
            let input = format!(
                "@book{{bad,title={{{field}}},author={{Doe, J. and {field}}},note={{ok}}}}@book{{good,title={{Good}}}}"
            );
            let items = bib(&input, BibFormat::BibLaTeX).unwrap();
            assert!(!map(&items[0]).contains_key("title"), "{field}");
            assert!(!map(&items[0]).contains_key("author"), "{field}");
            assert_eq!(map(&items[0])["note"], MetaValue::MetaInlines(words("ok")));
            assert_eq!(
                map(&items[1])["title"],
                MetaValue::MetaInlines(words("Good"))
            );
        }
    }

    #[test]
    fn nesting_limits_hold_on_a_two_mebibyte_stack() {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut context = Context::pure();
                let input = format!(
                    "@book{{key,title={{{}Word{}}}}}",
                    "{".repeat(4000),
                    "}".repeat(4000)
                );
                assert!(matches!(
                    references(&mut context, &input, "x", BibFormat::BibLaTeX),
                    Err(Error::App(_))
                ));
                let valid = format!(
                    "@book{{key,title={{{}Word{}}}}}",
                    "{".repeat(64),
                    "}".repeat(64)
                );
                assert!(references(&mut context, &valid, "x", BibFormat::BibLaTeX).is_ok());
                context.limits.max_nesting_depth = 16;
                let entries: Vec<_> = (1..200)
                    .map(|i| format!("@book{{k{i},crossref={{k{}}}}}", i - 1))
                    .collect();
                for reverse in [false, true] {
                    let input = if reverse {
                        entries.iter().rev().cloned().collect::<String>()
                    } else {
                        entries.concat()
                    };
                    assert!(matches!(
                        references(&mut context, &input, "x", BibFormat::BibLaTeX),
                        Err(Error::App(_))
                    ));
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn gives_file_diagnostics_for_bib_syntax() {
        let error = bib("@book(k,)", BibFormat::BibTeX).unwrap_err();
        assert_eq!(error.exit_code(), 25);
        assert_eq!(
            error.to_string(),
            "Error reading bibliography file 'test.bib':\n(line 1, column 6):\nunexpected '('"
        );
    }

    #[test]
    fn diagnostics_use_the_name_and_position_of_the_failed_source() {
        for (format, valid, invalid, column, unexpected) in [
            ("bibtex", "@book{k,}", "@book(k,)", 6, '('),
            ("ris", "TY  - BOOK\nER  -", "TY-BOOK\nER  -", 3, '-'),
        ] {
            let sources = Sources(vec![
                weavon_core::Source {
                    name: "ok.input".into(),
                    text: valid.into(),
                },
                weavon_core::Source {
                    name: "e.input".into(),
                    text: invalid.into(),
                },
            ]);
            let Reader::Text(reader) = reader(format).unwrap() else {
                panic!()
            };
            let error = reader
                .read(&sources, &ReaderOptions::default(), &mut Context::pure())
                .unwrap_err();
            let line = invalid.lines().next().unwrap();
            assert_eq!(error.exit_code(), 64);
            assert_eq!(
                error.to_string(),
                format!(
                    "Error at \"e.input\" (line 1, column {column}):\nunexpected '{unexpected}'\n{line}\n{:>column$}",
                    "^"
                )
            );
        }
    }

    #[test]
    fn ris_preserves_order_and_disambiguates_ids() {
        let input = "TY  - JOUR\nID  - key\nTI  - Title\nT1  - Later\nKW  - first\nKW  - second\nER  - \nID  - key\nER  - \n";
        let items = bib(input, BibFormat::Ris).unwrap();
        assert_eq!(
            map(&items[0])["title"],
            MetaValue::MetaInlines(words("Title"))
        );
        assert_eq!(
            map(&items[0])["keyword"],
            MetaValue::MetaString("second, first".into())
        );
        assert_eq!(map(&items[1])["id"], MetaValue::MetaString("keya".into()));
    }

    #[test]
    fn writer_keeps_braces_and_literal_names() {
        let Reader::Text(reader) = reader("bibtex").unwrap() else {
            panic!()
        };
        let mut context = Context::pure();
        let doc = reader
            .read(
                &Sources::from_text(
                    "@book{key,author={{A and B}},title={The {lower} and {ABC} Book}}",
                ),
                &ReaderOptions::default(),
                &mut context,
            )
            .unwrap();
        let Writer::Text(writer) = writer("bibtex").unwrap() else {
            panic!()
        };
        let output = writer
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        assert_eq!(
            output,
            "@book{key,\n  author = {{A and B}},\n  title = {The {lower} and {{ABC}} Book}\n}\n"
        );
    }

    fn read_doc(format: &str, input: &str) -> Pandoc {
        let Reader::Text(reader) = reader(format).unwrap() else {
            panic!()
        };
        reader
            .read(
                &Sources::from_text(input),
                &ReaderOptions::default(),
                &mut Context::pure(),
            )
            .unwrap()
    }

    fn write_doc(format: &str, doc: &Pandoc, options: &WriterOptions) -> String {
        let Writer::Text(writer) = writer(format).unwrap() else {
            panic!()
        };
        writer
            .write(doc, options, &mut Context::pure())
            .unwrap()
            .into_string()
    }

    fn standalone(format: &str, source: &str) -> WriterOptions {
        let mut options = WriterOptions::default();
        options.template = Some(
            weavon_templates::Template::compile::<String>(format, source, 32, &mut |path| {
                Err(path.to_owned())
            })
            .unwrap(),
        );
        options
    }

    #[test]
    fn reader_maps_howpublished_and_eventtitle_and_omits_the_techreport_genre() {
        let items = bib(
            "@techreport{r,institution={Inst},howpublished={Field bulletin},publisher={Pub},eventtitle={Annual Lamp Meeting}}",
            BibFormat::BibTeX,
        )
        .unwrap();
        let entry = map(&items[0]);
        assert!(!entry.contains_key("genre"));
        assert_eq!(
            entry["publisher"],
            MetaValue::MetaInlines(words("Inst; Field bulletin; Pub"))
        );
        assert_eq!(
            entry["event"],
            MetaValue::MetaInlines(words("Annual lamp meeting"))
        );
        let items = bib(
            "@inproceedings{t,crossref={p}}@proceedings{p,eventtitle={Annual Lamp Meeting}}",
            BibFormat::BibLaTeX,
        )
        .unwrap();
        for item in &items {
            assert_eq!(
                map(item)["event"],
                MetaValue::MetaInlines(words("Annual lamp meeting"))
            );
        }
    }

    #[test]
    fn an_empty_date_field_is_an_empty_date() {
        for format in [BibFormat::BibTeX, BibFormat::BibLaTeX] {
            for (fields, name, expected) in [
                ("date={}", "issued", Some("")),
                ("date={   }", "issued", Some("")),
                ("date={}, year={2024}", "issued", Some("")),
                ("date={}, year={2024}, month=may", "issued", Some("")),
                ("date={}, year={forthcoming}", "issued", Some("")),
                ("date={}, year={forthcoming}", "status", None),
                ("date={x}", "issued", None),
                ("date={x}, year={2024}", "issued", Some("2024")),
                ("origdate={}", "original-date", Some("")),
                ("origdate={}, origyear={1999}", "original-date", Some("")),
                (
                    "origdate={x}, origyear={1999}",
                    "original-date",
                    Some("1999"),
                ),
                ("origyear={}", "original-date", Some("")),
                ("origyear={ }", "original-date", Some(" ")),
                ("origyear={x}", "original-date", Some("x")),
                ("urldate={}", "accessed", Some("")),
                ("urldate={x}", "accessed", None),
                ("eventdate={ }", "event-date", Some("")),
            ] {
                let items = bib(&format!("@book{{k, {fields}}}"), format).unwrap();
                let expected = expected.map(|date| MetaValue::MetaString(date.into()));
                assert_eq!(map(&items[0]).get(name), expected.as_ref(), "{fields}");
            }
        }
    }

    #[test]
    fn ids_are_aliases_that_only_bibtex_inherits() {
        let source = "@book{p,ids={ old,older },title={P}} @inbook{c,crossref={p}}
            @book{e,ids={},title={E}}";
        let aliases = |format| -> Vec<Option<MetaValue>> {
            let items = bib(source, format).unwrap();
            items
                .iter()
                .map(|item| map(item).get("other-ids").cloned())
                .collect()
        };
        let text = |text: &str| Some(MetaValue::MetaString(text.into()));
        assert_eq!(
            aliases(BibFormat::BibLaTeX),
            [text("old,older"), None, text("")]
        );
        assert_eq!(
            aliases(BibFormat::BibTeX),
            [text("old,older"), text("old,older"), text("")]
        );
    }

    #[test]
    fn writer_uses_publisher_and_writes_only_thesis_types() {
        for (kind, genre, bibtex, biblatex, field_type) in [
            ("report", "Inspection report", "techreport", "report", None),
            ("thesis", "", "phdthesis", "phdthesis", None),
            (
                "thesis",
                "mathesis",
                "mastersthesis",
                "mastersthesis",
                Some("mastersthesis"),
            ),
            (
                "report",
                "phdthesis",
                "techreport",
                "report",
                Some("phdthesis"),
            ),
            ("book", "mathesis", "book", "book", Some("mastersthesis")),
        ] {
            let mut doc = read_doc("bibtex", "@misc{k,publisher={Lab}}");
            let Some(MetaValue::MetaList(items)) = doc.meta.0.get_mut("references") else {
                panic!()
            };
            let MetaValue::MetaMap(entry) = &mut items[0] else {
                panic!()
            };
            string(entry, "type", kind);
            if !genre.is_empty() {
                string(entry, "genre", genre);
            }
            for (format, name) in [("bibtex", bibtex), ("biblatex", biblatex)] {
                let mut expected = format!("@{name}{{k,\n  publisher = {{Lab}}");
                if let Some(value) = field_type {
                    expected.push_str(&format!(",\n  type = {{{value}}}"));
                }
                expected.push_str("\n}\n");
                assert_eq!(
                    write_doc(format, &doc, &WriterOptions::default()),
                    expected,
                    "{kind} {genre} {format}"
                );
            }
        }
    }

    #[test]
    fn standalone_output_uses_the_variables_and_the_default_template() {
        let doc = read_doc("biblatex", "@article{id,\n  annote = \"annotation\"\n}\n");
        let source = weavon_data::default_template("biblatex").unwrap();
        let mut options = standalone("default.biblatex", source);
        assert_eq!(
            write_doc("biblatex", &doc, &options),
            "@article{id,\n  annote = {annotation}\n}\n"
        );
        options.variables.insert("include-before", "Before.");
        options.variables.insert("header-includes", "<!-- h1 -->");
        let empty = Pandoc::default();
        assert_eq!(
            write_doc("bibtex", &empty, &options),
            "<!-- h1 -->\nBefore.\n"
        );
        assert!(writer("bibtex").unwrap().renders_template());
    }

    #[test]
    fn standalone_fields_go_through_the_template_like_pandoc() {
        let mut doc = read_doc("bibtex", "@book{k,title={T},note={a note}}");
        doc.meta
            .insert("title", MetaValue::MetaString("Ignored".into()));
        let mut options = standalone("t", "L1\n\nL2 $body$ $title$ $meta-json$|$foo$\n");
        options.variables.insert("foo", "bar");
        assert_eq!(
            write_doc("biblatex", &doc, &options),
            "L1\n\nL2 @book{k,\n  title = {L1 L2 T {}|bar},\n  note = {L1 L2 a note {}|bar}\n}  {}|bar\n"
        );
    }

    #[test]
    fn a_template_can_change_the_text_of_each_field() {
        let doc = read_doc("bibtex", "@book{k,title={{T} x},note={a note}}");
        for (template, expected) in [
            (
                "P $body/uppercase$ Q\n",
                "P @BOOK{K,\n  TITLE = {P {{T}} X Q},\n  NOTE = {P A NOTE Q}\n} Q\n",
            ),
            (
                "a$body$b\n",
                "a@book{k,\n  title = {a{{T}} xb},\n  note = {aa noteb}\n}b\n",
            ),
            (
                "weavonfieldmark $body$\n",
                "weavonfieldmark @book{k,\n  title = {weavonfieldmark {{T}} x},\n  note = {weavonfieldmark a note}\n}\n",
            ),
        ] {
            let options = standalone("t", template);
            assert_eq!(write_doc("bibtex", &doc, &options), expected);
        }
    }

    #[test]
    fn standalone_fields_share_one_template_budget() {
        let input = (0..8)
            .map(|i| format!("@book{{k{i},title={{T}},note={{N}}}}"))
            .collect::<String>();
        let doc = read_doc("bibtex", &input);
        let options = standalone("t", &format!("{}$body$\n", "x".repeat(64)));
        let Writer::Text(writer) = writer("bibtex").unwrap() else {
            panic!()
        };
        let mut context = Context::pure();
        context.limits.max_input_size = 1024;
        assert!(matches!(
            writer.write(&doc, &options, &mut context),
            Err(Error::App(message)) if message.contains("input size limit")
        ));
        context.limits.max_input_size = 4096;
        assert!(writer.write(&doc, &options, &mut context).is_ok());
    }

    #[test]
    fn latex_reads_and_writes_plain_words_as_they_are() {
        const LETTERS: &str = "aB1,.;:()/- ";
        let mut limits = Limits::default();
        let options = FieldOptions {
            keep_brace_spans: true,
        };
        let mut texts = vec![String::new()];
        let mut plain = 0;
        for length in 1..=4 {
            limits.max_nesting_depth = length;
            texts = (texts.iter())
                .flat_map(|text| LETTERS.chars().map(move |letter| format!("{text}{letter}")))
                .collect();
            for text in &texts {
                if !text.split(' ').all(is_plain_latex_word) {
                    continue;
                }
                plain += 1;
                let inlines = words(text);
                let read = parse_field(text, options, &limits).map_err(Error::from);
                assert_eq!(read.unwrap().as_ref(), Some(&inlines), "{text}");
                let doc = weavon_latex::inlines_to_doc(
                    &inlines,
                    &WriterOptions::default(),
                    &mut Context::pure(),
                );
                assert_eq!(doc.unwrap().render(None), *text);
            }
        }
        assert!(plain > 10_000, "{plain}");
    }

    #[test]
    fn the_last_entry_with_an_identifier_is_the_parent() {
        let input = "@book{p, publisher = {Old}}\n@book{p, publisher = {New}}\n\
            @inbook{c, crossref = {p}, author = {A \\{ and B and {C and D}}}";
        let items = bib(input, BibFormat::BibLaTeX).unwrap();
        let child = map(&items[2]);
        assert_eq!(child["publisher"], MetaValue::MetaInlines(words("New")));
        let MetaValue::MetaList(authors) = &child["author"] else {
            panic!("the author is a list");
        };
        assert_eq!(authors.len(), 3);
        assert_eq!(
            map(&authors[2])["literal"],
            MetaValue::MetaString("C and D".into())
        );
    }

    #[test]
    fn many_fields_and_strings_keep_the_last_value() {
        let mut input = String::new();
        for number in 0..100 {
            input.push_str(&format!("@string{{s{number} = {{old}}}}\n"));
            input.push_str(&format!("@string{{s{number} = {{v{number}}}}}\n"));
        }
        input.push_str("@book{parent, x40 = {parent}, note = {parent},\n");
        for number in 0..100 {
            input.push_str(&format!("x{number} = {{{number}}},\n"));
        }
        input.push_str("publisher = s99, note = s77}\n@book{child, xdata = {parent}, year = 2001}");
        let items = bib(&input, BibFormat::BibLaTeX).unwrap();
        for item in &items {
            assert_eq!(map(item)["publisher"], MetaValue::MetaInlines(words("v99")));
            assert_eq!(map(item)["note"], MetaValue::MetaInlines(words("v77")));
        }
        assert_eq!(items.len(), 2);
    }
}
