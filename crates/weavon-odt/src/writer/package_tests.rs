use std::time::{Duration, Instant};

use weavon_archive::media::{base64_decode, base64_encode};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_ast::{Attr, Block, Inline, MathType, MetaValue, Pandoc, Target};
use weavon_core::{
    CancelToken, Context, Error, LogMessage, MediaItem, PureHost, ReaderOptions, Result, Sources,
    WriterOptions,
};
use weavon_templates::Template;

use super::package::{
    MANIFEST_FILE, MIME, Resources, write_fodt, write_odt, write_package, zip_error,
};
use crate::ns::{self, OFFICE, STYLE};

#[test]
fn keeps_lone_percent_literal_in_flat_documents() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Math(
            MathType::DisplayMath,
            "%".into(),
        )])],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    let xml = write_fodt(&doc, &WriterOptions::default(), &mut context)?;
    assert!(xml.contains(">$$%$$</text:p>"));
    assert!(!xml.contains("<annotation"));
    assert!(context.log().is_empty());
    Ok(())
}

#[test]
fn flat_documents_declare_the_math_namespace_before_the_attributes() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Math(
            MathType::InlineMath,
            "a".into(),
        )])],
        ..Pandoc::default()
    };
    let xml = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    assert!(
        xml.contains(
            r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline"><semantics>"#
        ),
        "{xml}"
    );
    Ok(())
}

#[test]
fn reports_svg_image_size_failures() -> Result<()> {
    let mut context = Context::pure();
    let mut blocks = Vec::new();
    for (name, contents) in [
        ("viewbox.svg", r#"<svg viewBox="-0.5 0 40 20"/>"#),
        ("minimal.svg", r#"<svg viewBox="-.5 0 40 20"/>"#),
        ("corrupt.svg", "This file has no SVG element."),
    ] {
        context.media.insert(
            name,
            MediaItem {
                contents: contents.as_bytes().to_vec(),
                mime_type: "image/svg+xml".into(),
            },
        );
        blocks.push(Block::Para(vec![Inline::image(
            Attr::default(),
            Vec::new(),
            Target::new(name, ""),
        )]));
    }
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let xml = write_fodt(&doc, &WriterOptions::default(), &mut context)?;
    assert!(xml.contains(r#"svg:width="30.0pt" svg:height="15.0pt""#));
    assert_eq!(
        xml.matches(r#"svg:width="100.0pt" svg:height="100.0pt""#)
            .count(),
        2
    );
    assert_eq!(
        context.log(),
        &[
            LogMessage::CouldNotDetermineImageSize(
                "minimal.svg".into(),
                "could not determine SVG size".into()
            ),
            LogMessage::CouldNotDetermineImageSize(
                "corrupt.svg".into(),
                "could not determine image type".into()
            ),
        ]
    );
    Ok(())
}

#[test]
fn packaged_formula_and_image_round_trip() -> Result<()> {
    let mut host = PureHost::default();
    host.environment
        .insert("SOURCE_DATE_EPOCH".into(), "1700000000".into());
    let mut context = Context::new(Box::new(host));
    let gif = base64_decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
        .ok_or_else(|| Error::App("The test image is invalid.".into()))?;
    context.media.insert(
        "image.gif",
        MediaItem {
            contents: gif.clone(),
            mime_type: "image/gif".into(),
        },
    );
    let doc = Pandoc {
        blocks: vec![
            Block::Para(vec![Inline::Math(MathType::InlineMath, "x^2".into())]),
            Block::Para(vec![Inline::image(
                Attr::default(),
                Vec::new(),
                Target::new("image.gif", ""),
            )]),
        ],
        ..Pandoc::default()
    };
    let options = WriterOptions::default();
    let odt = write_odt(&doc, &options, &mut context)?;
    assert_eq!(odt.get(8..10), Some(&[0u8, 0][..]));
    assert_eq!(odt.get(28..38), Some(&b"\0\0mimetype"[..]));
    assert_eq!(write_odt(&doc, &options, &mut context)?, odt);
    let mut zip =
        Archive::open(&odt, ArchiveLimits::from_limits(&context.limits)).map_err(zip_error)?;
    assert_eq!(
        zip.entry_names(),
        [
            "mimetype",
            "meta.xml",
            MANIFEST_FILE,
            "content.xml",
            "Pictures/2.gif",
            "Formula-0/settings.xml",
            "Formula-0/content.xml",
            "manifest.rdf",
            "styles.xml",
        ]
    );
    assert_eq!(
        zip.read("mimetype").map_err(zip_error)?.as_deref(),
        Some(MIME.as_bytes())
    );
    assert_eq!(
        zip.read("Pictures/2.gif").map_err(zip_error)?,
        Some(gif.clone())
    );
    assert!(zip.contains("Formula-0/content.xml") && zip.contains("Formula-0/settings.xml"));
    let metadata = zip.read("meta.xml").map_err(zip_error)?.unwrap_or_default();
    assert!(String::from_utf8_lossy(&metadata).contains("2023-11-14T22:13:20Z"));

    let fodt = write_fodt(&doc, &options, &mut context)?;
    assert!(fodt.contains("office:binary-data"));
    let reader_options = ReaderOptions::default();
    let odt = crate::reader::read_package(
        crate::reader::Body::Text,
        &odt,
        &reader_options,
        &mut context,
    )?;
    let fodt = crate::reader::read_flat(
        crate::reader::Body::Text,
        &Sources::from_text(fodt),
        &reader_options,
        &mut context,
    )?;
    for (doc, path) in [(odt, "Pictures/2.gif"), (fodt, "Pictures/image1.gif")] {
        assert_eq!(
            doc.blocks,
            vec![
                Block::Para(vec![Inline::Math(MathType::DisplayMath, "x^{2}".into())]),
                Block::Para(vec![Inline::image(
                    Attr::new(
                        "",
                        Vec::new(),
                        vec![
                            ("width".into(), "1.0pt".into()),
                            ("height".into(), "1.0pt".into())
                        ]
                    ),
                    Vec::new(),
                    Target::new(path, ""),
                )]),
            ]
        );
        assert_eq!(
            context.media.get(path).map(|item| &item.contents),
            Some(&gif)
        );
    }
    Ok(())
}
fn xml_part(archive: &mut Archive<'_>, name: &str) -> Result<String> {
    let bytes = archive
        .read(name)
        .map_err(zip_error)?
        .ok_or_else(|| Error::App(format!("Missing {name}").into()))?;
    String::from_utf8(bytes).map_err(|error| Error::App(error.to_string().into()))
}

#[test]
fn odt_prefixes_relative_links_at_every_output_path() -> Result<()> {
    let links = [
        ("file.txt", "../file.txt"),
        ("a[b].html", "a[b].html"),
        ("a%5Bb%5D.html", "../a%5Bb%5D.html"),
        ("a.html?x=[b]", "a.html?x=[b]"),
        ("//[::1]/a.html", "//[::1]..//a.html"),
        ("./file.txt", ".././file.txt"),
        ("../file.txt", "../../file.txt"),
        ("/file.txt", "..//file.txt"),
        ("https://example.org/file", "https://example.org/file"),
        ("#section", "#section"),
        ("?query", "?query"),
    ];
    let doc = Pandoc {
        blocks: vec![Block::Para(
            links
                .iter()
                .map(|(href, _)| {
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str("link".into())],
                        Target::new(*href, ""),
                    )
                })
                .collect(),
        )],
        ..Pandoc::default()
    };
    for output in [None, Some("out.odt"), Some("a/b/out.odt")] {
        let mut context = Context::pure();
        context.state.output_file = output.map(weavon_ast::Text::new);
        let odt = write_odt(&doc, &WriterOptions::default(), &mut context)?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        let content = xml_part(&mut zip, "content.xml")?;
        for (_, expected) in links {
            assert!(
                content.contains(&format!("xlink:href=\"{expected}\"")),
                "{content}"
            );
        }
    }
    let fodt = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    for (expected, _) in links {
        assert!(
            fodt.contains(&format!("xlink:href=\"{expected}\"")),
            "{fodt}"
        );
    }
    Ok(())
}

#[test]
fn data_uri_images_use_intrinsic_size_without_description() -> Result<()> {
    // A 20-by-10 PNG header with no density chunk.
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x14\0\0\0\x0a";
    let data = format!(
        "data:image/png;base64,{}",
        base64_encode(png).replace('/', "%2F")
    );
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("Alt text".into())],
            Target::new(data, ""),
        )])],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.dpi = 300;
    let mut context = Context::pure();
    let odt = write_odt(&doc, &options, &mut context)?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    assert_eq!(
        zip.read("Pictures/0.png").map_err(zip_error)?.as_deref(),
        Some(png.as_slice())
    );
    let content = xml_part(&mut zip, "content.xml")?;
    let fodt = write_fodt(&doc, &options, &mut context)?;
    assert!(content.contains("xlink:href=\"Pictures/0.png\""));
    assert!(fodt.contains("<office:binary-data>"));
    for xml in [content.as_str(), fodt.as_str()] {
        assert!(xml.contains("svg:width=\"20.0pt\" svg:height=\"10.0pt\""));
        assert!(!xml.contains("<svg:desc"));
    }
    Ok(())
}

#[test]
fn native_images_keep_their_alternate_text() -> Result<()> {
    use weavon_core::CompatMode;

    let image = |alt: Vec<Inline>| {
        Block::Para(vec![Inline::image(
            Attr::default(),
            alt,
            Target::new("data:image/gif;base64,R0lGODlhAQABAA==", ""),
        )])
    };
    let alt = vec![
        Inline::Str("Costs".into()),
        Inline::Space,
        Inline::Emph(vec![Inline::Str("<&>".into())]),
    ];
    let doc = Pandoc {
        blocks: vec![
            image(alt),
            image(Vec::new()),
            image(vec![Inline::Space, Inline::Str("\t\n ".into())]),
        ],
        ..Pandoc::default()
    };
    let options = WriterOptions::default();
    for (mode, descriptions) in [
        (
            CompatMode::Native,
            &["</draw:image><svg:desc>Costs &lt;&amp;&gt;</svg:desc></draw:frame>"][..],
        ),
        (CompatMode::Pandoc3_14, &[]),
    ] {
        let mut context = Context::pure().with_compat(mode);
        let fodt = write_fodt(&doc, &options, &mut context)?;
        assert_eq!(fodt.matches("<svg:desc").count(), descriptions.len());
        for description in descriptions {
            assert!(fodt.contains(description), "{fodt}");
        }
        let odt = write_odt(&doc, &options, &mut context)?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        let content = xml_part(&mut zip, "content.xml")?;
        assert_eq!(content.matches("<svg:desc").count(), descriptions.len());
    }
    Ok(())
}

#[test]
fn native_images_with_invisible_alternate_text_get_no_description() -> Result<()> {
    let image = |alt: &str| {
        Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str(alt.into())],
            Target::new("data:image/gif;base64,R0lGODlhAQABAA==", ""),
        )])
    };
    let mut blocks: Vec<Block> = crate::INVISIBLE_TEXTS.into_iter().map(image).collect();
    blocks.push(image("\u{7}"));
    blocks.push(image("a\u{200b}"));
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let mut context = Context::pure().with_compat(weavon_core::CompatMode::Native);
    let fodt = write_fodt(&doc, &WriterOptions::default(), &mut context)?;
    assert_eq!(fodt.matches("<svg:desc").count(), 1);
    assert!(fodt.contains("<svg:desc>a\u{200b}</svg:desc>"));
    Ok(())
}

#[test]
fn pdf_data_uri_has_a_pdf_entry() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("PDF".into())],
            Target::new("data:application/pdf;base64,JVBERg==", ""),
        )])],
        ..Pandoc::default()
    };
    let odt = write_odt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    assert_eq!(
        zip.read("Pictures/0.pdf").map_err(zip_error)?.as_deref(),
        Some(&b"%PDF"[..])
    );
    assert!(xml_part(&mut zip, "content.xml")?.contains(r#"xlink:href="Pictures/0.pdf""#));
    Ok(())
}

#[test]
fn language_without_a_region_adds_an_empty_country_to_default_styles() -> Result<()> {
    let mut doc = Pandoc::default();
    doc.meta
        .0
        .insert("lang".into(), MetaValue::MetaString("de".into()));
    let odt = write_odt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    let styles = xml_part(&mut zip, "styles.xml")?;
    assert!(styles.contains(concat!(
        r#"<style:default-style style:family="paragraph">"#,
        r#"<style:text-properties fo:language="de" fo:country="" />"#
    )));
    Ok(())
}

#[test]
fn reference_document_file_uri_reads_the_absolute_path() -> Result<()> {
    let reference_styles = format!(
        r#"<office:document-styles xmlns:office="{OFFICE}" xmlns:style="{STYLE}"><office:styles><style:style style:name="ReferenceStyle" style:family="paragraph"/></office:styles></office:document-styles>"#
    );
    let mut zip = ArchiveWriter::new();
    zip.write_stored("styles.xml", reference_styles.as_bytes())
        .map_err(zip_error)?;
    let mut host = PureHost::default();
    let reference = zip.finish().map_err(zip_error)?;
    host.files.insert("/refs/ref.odt".into(), reference.clone());
    host.files.insert("/refs/ref doc.odt".into(), reference);
    let mut context = Context::new(Box::new(host));
    let mut options = WriterOptions::default();
    for uri in [
        "file:///refs/ref.odt",
        "file://localhost/refs/ref%20doc.odt",
    ] {
        options.reference_doc = Some(uri.into());
        let odt = write_odt(&Pandoc::default(), &options, &mut context)?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        assert!(xml_part(&mut zip, "styles.xml")?.contains(r#"style:name="ReferenceStyle""#));
    }
    Ok(())
}

#[test]
fn manifest_uses_application_xml_and_styles_use_document_language() -> Result<()> {
    let mut doc = Pandoc::default();
    doc.meta
        .0
        .insert("lang".into(), MetaValue::MetaString("de-DE".into()));
    let mut context = Context::pure();
    let odt = write_odt(&doc, &WriterOptions::default(), &mut context)?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    let manifest = xml_part(&mut zip, MANIFEST_FILE)?;
    for part in ["styles.xml", "content.xml", "meta.xml"] {
        assert!(manifest.contains(&format!(
            r#"manifest:media-type="application/xml" manifest:full-path="{part}""#
        )));
    }
    let styles = xml_part(&mut zip, "styles.xml")?;
    let fodt = write_fodt(&doc, &WriterOptions::default(), &mut context)?;
    for xml in [styles.as_str(), fodt.as_str()] {
        assert!(xml.contains(r#"fo:language="de" fo:country="DE""#));
    }
    Ok(())
}

#[test]
fn reference_documents_use_resource_lookup_and_size_limit() -> Result<()> {
    let doc = Pandoc::default();
    let mut options = WriterOptions::default();
    options.reference_doc = Some("reference.odt".into());
    let err = write_odt(&doc, &options, &mut Context::pure()).map_err(Error::from);
    assert!(matches!(err, Err(Error::ResourceNotFound(name)) if name == "reference.odt"));

    let styles = format!(
        r#"<office:document-styles xmlns:office="{OFFICE}" xmlns:style="{STYLE}" xmlns:fo="{}"><office:styles><style:default-style style:family="paragraph"><style:text-properties fo:language="fr" fo:country="CA" /></style:default-style></office:styles></office:document-styles>"#,
        ns::FO
    );
    let mut zip = ArchiveWriter::new();
    zip.write_stored("styles.xml", styles.as_bytes())
        .map_err(zip_error)?;
    let reference = zip.finish().map_err(zip_error)?;
    let size = reference.len() as u64;
    let mut host = PureHost::default();
    host.files
        .insert("resources/reference.odt".into(), reference);
    let mut context = Context::new(Box::new(host));
    context.state.resource_path = vec!["resources".into()];
    context.limits.max_input_size = 1;
    let mut doc = doc;
    doc.meta
        .0
        .insert("lang".into(), MetaValue::MetaString("de-DE".into()));
    let odt = write_odt(&doc, &options, &mut context)?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    assert!(xml_part(&mut zip, "styles.xml")?.contains(r#"fo:language="de" fo:country="DE""#));
    context.limits.max_input_size = size;
    context.limits.max_resource_size = size - 1;
    assert!(matches!(
        write_odt(&doc, &options, &mut context).map_err(Error::from),
        Err(Error::Io(_))
    ));
    Ok(())
}

#[test]
fn flat_document_sorts_root_attributes_and_merges_font_faces() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::code(Attr::default(), "x".into())])],
        ..Pandoc::default()
    };
    let fodt = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    assert!(fodt.starts_with(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document ",
        "office:mimetype=\"application/vnd.oasis.opendocument.text\" ",
        "office:version=\"1.3\" xmlns:chart="
    )));
    assert!(fodt.contains("xmlns:grddl="), "{fodt}");
    let face = r#"<style:font-face style:name="Courier New""#;
    assert_eq!(fodt.matches(face).count(), 1, "{fodt}");
    assert!(
        fodt.contains("</office:meta><office:font-face-decls>"),
        "{fodt}"
    );
    Ok(())
}

fn font_faces(names: impl IntoIterator<Item = String>) -> String {
    let faces: String = names
        .into_iter()
        .map(|name| format!(r#"<style:font-face style:name="{name}"/>"#))
        .collect();
    format!("<office:font-face-decls>{faces}</office:font-face-decls>")
}

fn flat_document_with_sections(generated: &str, inherited: &str) -> Result<String> {
    let mut options = WriterOptions::default();
    let template = format!(
        r#"<office:document-content xmlns:office="{OFFICE}" xmlns:style="{STYLE}">{generated}</office:document-content>"#
    );
    options.template = Some(
        Template::compile("unit", &template, 128, &mut |path| {
            Err(Error::App(
                format!("Missing test template partial {path}.").into(),
            ))
        })
        .map_err(|error| Error::App(error.to_string().into()))?,
    );
    options.reference_doc = Some("reference.odt".into());
    let mut context = context_with_reference_styles(inherited)?;
    Ok(write_fodt(&Pandoc::default(), &options, &mut context)?.to_string())
}

#[test]
fn flat_document_keeps_only_the_new_font_faces_of_the_reference() -> Result<()> {
    let names = |list: &[&str]| font_faces(list.iter().map(|name| (*name).to_owned()));
    let unnamed = r#"<style:font-face style:font-pitch="fixed"/>"#;
    let end = "</office:font-face-decls>";
    let generated = names(&["Zeta", "Alpha", "Mid", "Alpha"]);
    let inherited = names(&["New", "Alpha", "Zeta", "alpha", "Mid", "New"])
        .replace(end, &[unnamed, end].concat());
    let fodt = flat_document_with_sections(&generated, &inherited)?;
    let merged = names(&["Zeta", "Alpha", "Mid", "Alpha", "New", "alpha", "New"])
        .replace(end, &[unnamed, end].concat());
    let spaceless = fodt.replace(" />", "/>");
    assert!(spaceless.contains(&merged), "{fodt}");

    let styles = r#"<office:styles><style:style style:name="Same"/></office:styles>"#;
    let fodt = flat_document_with_sections(styles, styles)?;
    assert_eq!(fodt.matches(r#"style:name="Same""#).count(), 2, "{fodt}");
    Ok(())
}

#[test]
fn many_font_faces_take_linear_time() -> Result<()> {
    let faces = |count: usize| font_faces((0..count).map(|index| format!("Font {index}")));
    let count = |fodt: &str| fodt.matches("<style:font-face ").count();
    let (small, large) = (faces(2_000), faces(8_000));
    let started = Instant::now();
    let few = flat_document_with_sections(&small, &small)?;
    let small_time = started.elapsed();
    let started = Instant::now();
    let many = flat_document_with_sections(&large, &large)?;
    let large_time = started.elapsed();
    assert_eq!((count(&few), count(&many)), (2_000, 8_000));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            large_time < small_time * 8 + Duration::from_millis(20),
            "2,000 font faces took {small_time:?} and 8,000 took {large_time:?}"
        );
    }
    Ok(())
}

#[test]
fn languages_and_formats_style_each_run_of_words() -> Result<()> {
    let attr = |lang: &str| {
        Attr::new(
            String::new(),
            Vec::new(),
            vec![("lang".into(), lang.into())],
        )
    };
    let word = |text: &str| Inline::Str(text.into());
    let doc = Pandoc {
        blocks: vec![Block::div(
            attr("fr-CA"),
            vec![Block::Para(vec![
                Inline::span(Attr::new("s", Vec::new(), Vec::new()), vec![word("a")]),
                Inline::Emph(vec![word("b"), Inline::code(Attr::default(), "c".into())]),
                Inline::Note(vec![Block::Para(vec![word("n")])]),
            ])],
        )],
        ..Pandoc::default()
    };
    let fodt = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    assert!(fodt.contains(concat!(
        "<text:bookmark-start text:name=\"s\" /><text:span text:style-name=\"T1\">a</text:span>",
        "<text:bookmark-end text:name=\"s\" /><text:span text:style-name=\"T2\">b</text:span>",
        "<text:span text:style-name=\"Source_20_Text\">c</text:span>"
    )), "{fodt}");
    assert!(
        fodt.contains("<text:p text:style-name=\"Footnote\">n</text:p>"),
        "{fodt}"
    );
    assert!(
        fodt.contains(concat!(
            "<style:style style:name=\"T2\" style:family=\"text\"><style:text-properties ",
            "fo:country=\"CA\" fo:font-style=\"italic\" fo:language=\"fr\" ",
            "style:font-style-asian=\"italic\" style:font-style-complex=\"italic\" /></style:style>"
        )),
        "{fodt}"
    );
    Ok(())
}

#[test]
fn a_final_line_break_in_code_adds_no_paragraph() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::code_block(Attr::default(), "a\n\nb\n".into())],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.highlight_style = None;
    let fodt = write_fodt(&doc, &options, &mut Context::pure())?;
    assert_eq!(
        fodt.matches("<text:p text:style-name=\"Preformatted_20_Text\"")
            .count(),
        3,
        "{fodt}"
    );
    Ok(())
}

fn clock_context(mode: weavon_core::CompatMode, seconds: i64, epoch: Option<&str>) -> Context {
    let mut environment = std::collections::BTreeMap::new();
    if let Some(epoch) = epoch {
        environment.insert("SOURCE_DATE_EPOCH".into(), epoch.into());
    }
    let host = PureHost {
        time: weavon_core::Timestamp {
            unix_seconds: seconds,
            ..weavon_core::Timestamp::default()
        },
        environment,
        ..PureHost::default()
    };
    Context::new(Box::new(host)).with_compat(mode)
}

#[test]
fn source_date_epoch_gives_byte_identical_archives() -> Result<()> {
    use weavon_core::CompatMode;

    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("Same bytes".into())])],
        ..Pandoc::default()
    };
    let options = WriterOptions::default();
    let mut first = clock_context(CompatMode::Native, 1_000, None);
    first.set_source_date_epoch(Some(1_700_000_000));
    let mut second = clock_context(CompatMode::Native, 2_000_000, None);
    second.set_source_date_epoch(Some(1_700_000_000));
    let odt = write_odt(&doc, &options, &mut first)?;
    assert_eq!(write_odt(&doc, &options, &mut second)?, odt);
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    let meta = xml_part(&mut zip, "meta.xml")?;
    assert!(meta.contains("<meta:creation-date>2023-11-14T22:13:20Z</meta:creation-date>"));
    assert!(meta.contains("<dc:date>2023-11-14T22:13:20Z</dc:date>"));
    assert_eq!(
        write_fodt(&doc, &options, &mut first)?,
        write_fodt(&doc, &options, &mut second)?
    );

    // In native mode the host variable gives the same fixed time.
    let native = |seconds| {
        let mut context = clock_context(CompatMode::Native, seconds, Some("1700000000"));
        write_odt(&doc, &options, &mut context)
    };
    assert_eq!(native(5)?, odt);
    assert_eq!(native(86_400 * 900)?, odt);

    // The fixed time of the context comes before the host variable.
    let mut pinned = clock_context(CompatMode::Native, 5, Some("1700000000"));
    pinned.set_source_date_epoch(Some(0));
    let pinned = write_odt(&doc, &options, &mut pinned)?;
    let mut zip = Archive::open(&pinned, ArchiveLimits::default()).map_err(zip_error)?;
    assert!(xml_part(&mut zip, "meta.xml")?.contains("1970-01-01T00:00:00Z"));

    // With no fixed time, the host clock gives the time.
    let unpinned = |seconds| {
        let mut context = clock_context(CompatMode::Native, seconds, None);
        write_odt(&doc, &options, &mut context)
    };
    assert_ne!(unpinned(0)?, unpinned(86_400 * 400)?);
    Ok(())
}

#[test]
fn compat_mode_reads_source_date_epoch_as_before() -> Result<()> {
    use weavon_core::CompatMode;

    let doc = Pandoc::default();
    let options = WriterOptions::default();
    let mut first = clock_context(CompatMode::Pandoc3_14, 1, Some("86400"));
    let mut second = clock_context(CompatMode::Pandoc3_14, 2, Some("86400"));
    let odt = write_odt(&doc, &options, &mut first)?;
    assert_eq!(write_odt(&doc, &options, &mut second)?, odt);
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    assert!(xml_part(&mut zip, "meta.xml")?.contains("<dc:date>1970-01-02T00:00:00Z</dc:date>"));
    Ok(())
}

/// `pandoc -f json -t odt` writes the text of `MetaInlines` and `MetaBlocks`
/// keywords in a list, an empty place for each other list item, and an empty
/// keyword for a value that is not a list.
#[test]
fn keywords_keep_only_inline_and_block_list_items() -> Result<()> {
    let inlines = || MetaValue::MetaInlines(vec![Inline::Str("i".into())]);
    let blocks = || MetaValue::MetaBlocks(vec![Block::Para(vec![Inline::Str("b".into())])]);
    let string = |s: &str| MetaValue::MetaString(s.into());
    let k = |s: &str| MetaValue::MetaInlines(vec![Inline::Str(s.into())]);
    for (value, expected) in [
        (MetaValue::MetaList(vec![string("k1"), string("k2")]), ", "),
        (string("s"), ""),
        (MetaValue::MetaBool(true), ""),
        (inlines(), ""),
        (blocks(), ""),
        (
            MetaValue::MetaList(vec![
                string("s"),
                inlines(),
                MetaValue::MetaBool(true),
                blocks(),
                MetaValue::MetaMap(Default::default()),
            ]),
            ", i, , b, ",
        ),
        (MetaValue::MetaList(vec![k("k1"), k("k2")]), "k1, k2"),
    ] {
        let mut doc = Pandoc::default();
        doc.meta.0.insert("keywords".into(), value.clone());
        let odt = write_odt(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        let meta = xml_part(&mut zip, "meta.xml")?;
        let tag = format!("<meta:keyword>{expected}</meta:keyword>");
        assert!(meta.contains(&tag), "{value:?}: {meta}");
    }
    Ok(())
}

/// Returns the start of a PNG file: the IHDR chunk and an optional pHYs chunk in dots per metre. The CRC fields are zero.
fn png_header(width: u32, height: u32, dots_per_metre: Option<(u32, u32)>) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(width.to_be_bytes());
    png.extend(height.to_be_bytes());
    png.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
    if let Some((x, y)) = dots_per_metre {
        png.extend(b"\0\0\0\x09pHYs");
        png.extend(x.to_be_bytes());
        png.extend(y.to_be_bytes());
        png.extend([1, 0, 0, 0, 0]);
    }
    png
}

/// Writes one ODT package with one image for each case and returns the `draw:frame` start tags.
fn frames(cases: &[(&str, &[(&str, &str)])], dpi: i64) -> Result<Vec<String>> {
    let mut options = WriterOptions::default();
    options.dpi = dpi;
    frames_in(Context::pure(), cases, &options)
}

/// The size attributes of the image frames, with the test images in the
/// media of `context`.
fn frames_in(
    mut context: Context,
    cases: &[(&str, &[(&str, &str)])],
    options: &WriterOptions,
) -> Result<Vec<String>> {
    for (name, contents) in [
        (
            "px.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"/>"#,
        ),
        (
            "in.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1in" height="0.5in"/>"#,
        ),
    ] {
        context.media.insert(
            name,
            MediaItem {
                contents: contents.as_bytes().to_vec(),
                mime_type: "image/svg+xml".into(),
            },
        );
    }
    for (name, dots) in [
        ("a.png", None),
        ("b.png", Some((3780, 3780))),
        ("c.png", Some((5000, 5000))),
        ("d.png", Some((3770, 3770))),
        ("e.png", Some((3780, 7560))),
        ("f.png", Some((2834, 2834))),
        ("g.png", Some((3937, 3937))),
        ("h.png", Some((2500, 7500))),
    ] {
        context.media.insert(
            name,
            MediaItem {
                contents: png_header(100, 50, dots),
                mime_type: "image/png".into(),
            },
        );
    }
    let blocks = cases
        .iter()
        .map(|(name, attributes)| {
            let attributes = attributes
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect();
            Block::Para(vec![Inline::image(
                Attr::new("", Vec::new(), attributes),
                Vec::new(),
                Target::new(*name, ""),
            )])
        })
        .collect();
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let odt = write_odt(&doc, options, &mut context)?;
    let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
    let content = xml_part(&mut zip, "content.xml")?;
    Ok(content
        .match_indices("<draw:frame ")
        .filter_map(|(start, _)| {
            let rest = content.get(start..)?;
            let end = rest.find('>')?;
            let tag = rest.get(..end)?;
            // Remove the frame name and anchor: only the size attributes differ.
            Some(tag.split_once("as-char\"")?.1.trim().to_owned())
        })
        .collect())
}

/// An image name, its attributes and the size attributes of its frame.
type FrameCase = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

#[test]
fn image_frame_sizes_match_pandoc() -> Result<()> {
    // Each expected value is the output of Pandoc for the same input.
    let cases: &[FrameCase] = &[
        ("a.png", &[], r#"svg:width="100.0pt" svg:height="50.0pt""#),
        (
            "a.png",
            &[("width", "50%")],
            r#"style:rel-width="50.0%" style:rel-height="scale" svg:width="100.0pt" svg:height="50.0pt""#,
        ),
        (
            "a.png",
            &[("height", "50%")],
            r#"style:rel-width="scale" style:rel-height="50.0%" svg:width="100.0pt" svg:height="50.0pt""#,
        ),
        (
            "a.png",
            &[("width", "50%"), ("height", "1in")],
            r#"svg:width="3.25in" svg:height="1.625in""#,
        ),
        (
            "a.png",
            &[("width", "1in"), ("height", "50%")],
            r#"svg:width="1in" svg:height="0.5in""#,
        ),
        (
            "a.png",
            &[("width", "10em")],
            r#"svg:width="1.71875in" svg:height="0.859375in""#,
        ),
        (
            "a.png",
            &[("height", "10em")],
            r#"svg:width="3.4375in" svg:height="1.71875in""#,
        ),
        (
            "a.png",
            &[("width", "200px")],
            r#"svg:width="2.08333in" svg:height="1.0416666666666667in""#,
        ),
        (
            "a.png",
            &[("width", "200")],
            r#"svg:width="2.08333in" svg:height="1.0416666666666667in""#,
        ),
        (
            "a.png",
            &[("width", "1.9")],
            r#"svg:width="0.01042in" svg:height="5.208333333333333e-3in""#,
        ),
        (
            "a.png",
            &[("width", "3cm")],
            r#"svg:width="1.1811in" svg:height="0.5905511810999999in""#,
        ),
        (
            "a.png",
            &[("height", "7.5mm")],
            r#"svg:width="0.5905511811in" svg:height="0.29528in""#,
        ),
        (
            "a.png",
            &[("width", "7.5mm"), ("height", "1in")],
            r#"svg:width="0.29528in" svg:height="1in""#,
        ),
        (
            "a.png",
            &[("width", "2.5pc")],
            r#"svg:width="0.41667in" svg:height="0.20833333333333334in""#,
        ),
        (
            "a.png",
            &[("width", "1 inch")],
            r#"svg:width="1in" svg:height="0.5in""#,
        ),
        (
            "a.png",
            &[("width", "abc"), ("height", "1in")],
            r#"svg:width="2.0in" svg:height="1in""#,
        ),
        (
            "a.png",
            &[("width", ".5in")],
            r#"svg:width="100.0pt" svg:height="50.0pt""#,
        ),
        (
            "a.png",
            &[("width", "1e8in")],
            r#"svg:width="100.0pt" svg:height="50.0pt""#,
        ),
        ("b.png", &[], r#"svg:width="75.0pt" svg:height="37.5pt""#),
        (
            "c.png",
            &[],
            r#"svg:width="56.69291338582677pt" svg:height="28.346456692913385pt""#,
        ),
        ("d.png", &[], r#"svg:width="75.0pt" svg:height="37.5pt""#),
        ("e.png", &[], r#"svg:width="75.0pt" svg:height="18.75pt""#),
        ("f.png", &[], r#"svg:width="100.0pt" svg:height="50.0pt""#),
        ("g.png", &[], r#"svg:width="72.0pt" svg:height="36.0pt""#),
        (
            "h.png",
            &[],
            r#"svg:width="112.5pt" svg:height="18.94736842105263pt""#,
        ),
        (
            "e.png",
            &[("width", "1in")],
            r#"svg:width="1in" svg:height="0.25in""#,
        ),
        (
            "c.png",
            &[("width", "50%")],
            r#"style:rel-width="50.0%" style:rel-height="scale" svg:width="56.69291338582677pt" svg:height="28.346456692913385pt""#,
        ),
    ];
    let inputs: Vec<_> = cases
        .iter()
        .map(|(name, attrs, _)| (*name, *attrs))
        .collect();
    let found = frames(&inputs, 96)?;
    assert_eq!(found.len(), cases.len());
    for ((name, attrs, expected), found) in cases.iter().zip(&found) {
        assert_eq!(found, expected, "image {name} with {attrs:?}");
    }
    // The pixel lengths use the writer dots per inch.
    let found = frames(&[("a.png", &[("width", "200px")])], 150)?;
    assert_eq!(
        found,
        [r#"svg:width="1.33333in" svg:height="0.6666666666666666in""#]
    );
    Ok(())
}

#[test]
fn svg_frames_use_the_writer_dots_per_inch() -> Result<()> {
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> measures an SVG image at `--dpi`: a 100px image at 150
    // dots per inch is 48pt wide, and a 1in image stays 72pt wide.
    let cases: &[(&str, &[(&str, &str)])] = &[("px.svg", &[]), ("in.svg", &[])];
    assert_eq!(
        frames(cases, 96)?,
        [
            r#"svg:width="75.0pt" svg:height="37.5pt""#,
            r#"svg:width="72.0pt" svg:height="36.0pt""#,
        ]
    );
    assert_eq!(
        frames(cases, 150)?,
        [
            r#"svg:width="48.0pt" svg:height="24.0pt""#,
            r#"svg:width="72.0pt" svg:height="36.0pt""#,
        ]
    );
    Ok(())
}

fn context_with_reference_styles(styles: &str) -> Result<Context> {
    let styles = format!(
        r#"<office:document-styles xmlns:office="{OFFICE}" xmlns:style="{STYLE}" xmlns:fo="{}">{styles}</office:document-styles>"#,
        ns::FO
    );
    let mut zip = ArchiveWriter::new();
    zip.write_stored("styles.xml", styles.as_bytes())
        .map_err(zip_error)?;
    let mut host = PureHost::default();
    host.files
        .insert("reference.odt".into(), zip.finish().map_err(zip_error)?);
    Ok(Context::new(Box::new(host)))
}

fn context_with_page_layout(layout: &str) -> Result<Context> {
    context_with_reference_styles(&format!(
        r#"<office:automatic-styles><style:page-layout style:name="Mpm1"><style:page-layout-properties {layout} /></style:page-layout></office:automatic-styles>"#
    ))
}

#[test]
fn a_reference_country_goes_away_for_a_language_without_a_region_in_native_mode() -> Result<()> {
    use weavon_core::CompatMode;

    let mut options = WriterOptions::default();
    options.reference_doc = Some("reference.odt".into());
    for (mode, lang, attributes) in [
        (CompatMode::Native, "ja", r#"fo:language="ja" />"#),
        (
            CompatMode::Native,
            "de-DE",
            r#"fo:language="de" fo:country="DE" />"#,
        ),
        (
            CompatMode::Pandoc3_14,
            "ja",
            r#"fo:language="ja" fo:country="" />"#,
        ),
    ] {
        let mut context = context_with_reference_styles(
            r#"<office:styles><style:default-style style:family="paragraph"><style:text-properties fo:language="fr" fo:country="CA" /></style:default-style></office:styles>"#,
        )?;
        context.set_compat_mode(mode);
        let mut doc = Pandoc::default();
        let value = MetaValue::MetaString(lang.into());
        doc.meta.0.insert("lang".into(), value);
        let odt = write_odt(&doc, &options, &mut context)?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        let styles = xml_part(&mut zip, "styles.xml")?;
        assert!(styles.contains(attributes), "{lang}: {styles}");
    }
    Ok(())
}

#[test]
fn percentages_use_the_text_width_of_the_reference() -> Result<()> {
    // Each expected value is the output of Pandoc for the same input.
    let mut options = WriterOptions::default();
    options.reference_doc = Some("reference.odt".into());
    let cases: &[(&str, &[(&str, &str)])] = &[("a.png", &[("width", "50%"), ("height", "1in")])];
    for (layout, expected) in [
        // 12in less 2cm and 1in.
        (
            r#"fo:page-width="12in" fo:margin-left="2cm" fo:margin-right="1in""#,
            r#"svg:width="5.1063in" svg:height="2.55315in""#,
        ),
        // A missing margin counts as 0.
        (
            r#"fo:page-width="12in" fo:margin-right="1in""#,
            r#"svg:width="5.5in" svg:height="2.75in""#,
        ),
        (
            r#"fo:page-width="800pt" fo:margin-left="2cm" fo:margin-right="1in""#,
            r#"svg:width="4.66185in" svg:height="2.33093in""#,
        ),
        // No valid page width: 420pt.
        (
            r#"fo:margin-left="2cm""#,
            r#"svg:width="2.91667in" svg:height="1.45833in""#,
        ),
        (
            r#"fo:page-width="12xx""#,
            r#"svg:width="2.91667in" svg:height="1.45833in""#,
        ),
    ] {
        let found = frames_in(context_with_page_layout(layout)?, cases, &options)?;
        assert_eq!(found, [expected], "{layout}");
    }
    // Without a reference document: 6.5in.
    let found = frames_in(Context::pure(), cases, &WriterOptions::default())?;
    assert_eq!(found, [r#"svg:width="3.25in" svg:height="1.625in""#]);
    Ok(())
}

#[test]
fn image_frames_never_have_an_infinite_length() -> Result<()> {
    let digits = "9".repeat(400);
    let huge_inches = format!("{digits}in");
    let huge_percent = format!("{digits}%");
    let large = format!("1{}in", "0".repeat(308));
    let found = frames(
        &[
            ("a.png", &[("width", &huge_inches)]),
            ("a.png", &[("width", &digits)]),
            ("a.png", &[("width", &huge_percent)]),
            // The width that the aspect ratio gives overflows.
            ("e.png", &[("height", &large)]),
        ],
        96,
    )?;
    for frame in &found {
        assert!(!frame.contains("Infinity"), "{frame}");
    }
    assert_eq!(
        found,
        [
            r#"svg:width="100.0pt" svg:height="50.0pt""#,
            r#"svg:width="100.0pt" svg:height="50.0pt""#,
            r#"svg:width="100.0pt" svg:height="50.0pt""#,
            r#"svg:width="75.0pt" svg:height="18.75pt""#,
        ]
    );
    Ok(())
}

#[test]
fn empty_span_with_an_id_is_a_point_bookmark() -> Result<()> {
    let span = |id: &str, classes: Vec<&str>, inlines: Vec<Inline>| {
        Inline::Span(Box::new((
            Attr::new(
                id,
                classes.into_iter().map(Into::into).collect(),
                Vec::new(),
            ),
            inlines,
        )))
    };
    let doc = Pandoc {
        blocks: vec![
            Block::Para(vec![span("x", Vec::new(), Vec::new())]),
            Block::Para(vec![span("y", vec!["comment-end"], Vec::new())]),
            Block::Para(vec![span("z", Vec::new(), vec![Inline::Str("t".into())])]),
        ],
        ..Pandoc::default()
    };
    let xml = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output.
    assert!(xml.contains(
        r#"<text:p text:style-name="Text_20_body"><text:bookmark text:name="x" /></text:p>"#
    ));
    assert!(xml.contains(r#"<text:bookmark text:name="y" />"#));
    assert!(
        xml.contains(
            r#"<text:bookmark-start text:name="z" />t<text:bookmark-end text:name="z" />"#
        )
    );
    assert!(!xml.contains(r#"<text:bookmark-start text:name="x" />"#));
    Ok(())
}

#[test]
fn a_cancel_stops_the_package_in_the_zip_writer() -> Result<()> {
    let picture: Vec<u8> = (0u32..)
        .flat_map(|n| format!("<p>{n}</p>").into_bytes())
        .take(5 << 19)
        .collect();
    let package = |context: &Context| {
        let mut resources = Resources::default();
        resources.add(
            "Pictures/large.svg".into(),
            "image/svg+xml",
            picture.clone(),
        );
        write_package(resources, "<manifest/>", 0, context).map_err(Error::from)
    };
    let mut expected = ArchiveWriter::new();
    expected
        .write_stored_with_time("mimetype", MIME.as_bytes(), Some(0))
        .map_err(zip_error)?;
    for (name, bytes) in [
        ("meta.xml", &b""[..]),
        (MANIFEST_FILE, b"<manifest/>"),
        ("Pictures/large.svg", &picture),
    ] {
        expected
            .write_deflated_with_time(name, bytes, Some(0))
            .map_err(zip_error)?;
    }
    let mut context = Context::pure();
    let token = CancelToken::new();
    context.set_cancel_token(Some(token.clone()));
    assert!(package(&context)? == expected.finish().map_err(zip_error)?);
    token.cancel();
    assert_eq!(package(&context).err(), Some(Error::Cancelled));
    Ok(())
}

#[test]
fn nested_super_and_subscript_emit_well_formed_odt_and_fodt() -> Result<()> {
    let cases = [
        vec![
            Inline::Str("x".into()),
            Inline::Superscript(vec![
                Inline::Str("a".into()),
                Inline::Subscript(vec![Inline::Str("b".into())]),
            ]),
        ],
        vec![
            Inline::Str("x".into()),
            Inline::Subscript(vec![
                Inline::Str("a".into()),
                Inline::Superscript(vec![Inline::Str("b".into())]),
            ]),
        ],
        vec![Inline::Superscript(vec![
            Inline::Str("a".into()),
            Inline::Subscript(vec![Inline::Emph(vec![Inline::Str("i".into())])]),
        ])],
    ];
    for inlines in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(inlines)],
            ..Pandoc::default()
        };
        let odt = write_odt(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let mut zip = Archive::open(&odt, ArchiveLimits::default()).map_err(zip_error)?;
        let content = xml_part(&mut zip, "content.xml")?;
        assert!(
            content.contains(r#"style:text-position="super 58%""#),
            "{content}"
        );
        assert!(
            !content.contains(r#"style:text-position="super 58%" style:text-position="sub 58%""#),
            "{content}"
        );
        let parsed = crate::reader::read_package(
            crate::reader::Body::Text,
            &odt,
            &weavon_core::ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        assert_eq!(parsed.blocks.len(), 1);

        let fodt = write_fodt(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let flat = crate::reader::read_flat(
            crate::reader::Body::Text,
            &weavon_core::Sources::from_text(fodt),
            &weavon_core::ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        assert_eq!(flat.blocks.len(), 1);
    }
    Ok(())
}
