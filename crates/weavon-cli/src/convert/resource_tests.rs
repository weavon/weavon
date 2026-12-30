use std::collections::VecDeque;

use weavon::ast::{Block, Inline, Meta, MetaValue, Pandoc};
use weavon::error::io_error;
use weavon::{CompatMode, Context, Error, LogMessage, ReaderOptions, Text};

use super::metadata::{
    Phase, add_citation_metadata, load_translations, metadata_language, read_metadata_file,
    run_citeproc,
};
use super::resources::{
    SandboxHost, check_highlight_style, data_file, data_path, extract_media, print_highlight_style,
    read_sandbox_named_files, read_syntax_definitions, resource_candidates,
};
use super::tests::{EMPTY, convert_files, out_path};
use super::{Captures, convert};
use crate::settings::Settings;
use crate::template::{TemplateFiles, find_template};

use weavon::PureHost;

#[test]
fn missing_translation_warns_on_use_in_each_phase() {
    let files = [("in.tex", "\\figurename X\n\n\\figurename Y\n")];
    let (result, context) = convert_files(&files, &["in.tex"], |s| {
        s.from = Some("latex".into());
        s.to = Some("html".into());
        s.standalone = true;
        s.metadata
            .push(("lang".into(), MetaValue::MetaString("XX_latn_zz".into())));
    });
    let html = result.unwrap();
    assert!(html.contains("<p>X</p>\n<p>Y</p>"));
    let missing =
        || LogMessage::CouldNotLoadTranslations("xx-Latn-ZZ".into(), "translations/xx.yaml".into());
    let warnings: Vec<_> = context
        .log()
        .iter()
        .filter(|message| {
            matches!(
                message,
                LogMessage::CouldNotLoadTranslations(..) | LogMessage::NoTranslation(_)
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        warnings,
        [
            missing(),
            LogMessage::NoTranslation("Figure".into()),
            LogMessage::NoTranslation("Figure".into()),
            missing(),
            LogMessage::NoTranslation("Abstract".into()),
        ]
    );

    let (plain, context) = convert_files(&[("in.md", "Sample\n")], &["in.md"], |s| {
        s.from = Some("markdown".into());
        s.to = Some("plain".into());
        s.metadata
            .push(("lang".into(), MetaValue::MetaString("xx-ZZ".into())));
    });
    assert_eq!(plain.unwrap(), "Sample\n");
    assert!(context.log().is_empty());
}

#[test]
fn metadata_fallback_cannot_go_above_the_metadata_folder() {
    let mut host = PureHost::default();
    for path in [
        "/u/metadata/x/../y.yaml",
        "/u/metadata/x/../../y.yaml",
        "../direct.yaml",
    ] {
        host.files.insert(path.into(), b"title: Sample".to_vec());
    }
    let mut context = Context::new(Box::new(host));
    let options = ReaderOptions::default();
    for path in ["x/../y.yaml", "../direct.yaml"] {
        assert!(read_metadata_file(path, "/u", &options, &mut context).is_ok());
    }
    for path in ["x/../../y.yaml", "/missing.yaml"] {
        let error = read_metadata_file(path, "/u", &options, &mut context).unwrap_err();
        assert_eq!(error.exit_code(), 98);
        assert_eq!(
            error.to_string(),
            format!("Could not find metadata file '{path}'")
        );
    }
}

#[test]
fn loads_document_translations_and_warns_for_missing_labels() {
    use weavon::{LogMessage, Term};

    let files = [
        ("in.md", "---\nlang: zz-XY\n---\n\nSample\n"),
        (
            "/u/translations/zz.yaml",
            "Abstract: Sample abstract label\nTable: false\n",
        ),
        (
            "/u/translations/ZZ-aB.yaml",
            "Abstract: Regional abstract label\n",
        ),
    ];
    let (result, mut context) = convert_files(&files, &["in.md"], |settings| {
        settings.from = Some("markdown".to_owned());
    });
    result.unwrap();
    assert_eq!(context.term(Term::Abstract), "Sample abstract label");
    assert!(context.term(Term::Figure).is_empty());
    assert!(context.term(Term::Figure).is_empty());
    assert!(context.term(Term::Table).is_empty());
    assert_eq!(
        context
            .log()
            .iter()
            .filter(|message| matches!(message, LogMessage::NoTranslation(_)))
            .collect::<Vec<_>>(),
        [
            &LogMessage::NoTranslation("Figure".into()),
            &LogMessage::NoTranslation("Figure".into()),
            &LogMessage::NoTranslation("Table".into())
        ],
    );

    let (result, mut context) = convert_files(&files, &["in.md"], |settings| {
        settings.from = Some("markdown".to_owned());
        settings.variables.push((
            "lang".to_owned(),
            crate::settings::VarValue::Text("zz-AB".to_owned()),
        ));
    });
    result.unwrap();
    assert_eq!(context.term(Term::Abstract), "Sample abstract label");

    let (result, mut context) = convert_files(&files, &["in.md"], |settings| {
        settings.from = Some("markdown".into());
        settings
            .metadata
            .push(("lang".into(), MetaValue::MetaString("ZZ-ab".into())));
    });
    result.unwrap();
    assert_eq!(context.term(Term::Abstract), "Regional abstract label");
}

fn figure_label(files: &[(&str, &str)], lang: &str) -> (Text, Vec<LogMessage>) {
    let mut host = PureHost::default();
    for (name, text) in files {
        host.files.insert((*name).into(), text.as_bytes().to_vec());
    }
    let mut context = Context::new(Box::new(host));
    load_translations(Some(lang), Phase::Reader, "/u", &mut context);
    let label = context.term(weavon::Term::Figure);
    (label, context.log().to_vec())
}

#[test]
fn translation_lookup_tries_the_tag_then_the_script_then_the_language() {
    assert_eq!(figure_label(&[], "zh-Hant-TW").0, "圖");
    assert_eq!(figure_label(&[], "sr-Latn-RS").0, "Slika");
    assert_eq!(figure_label(&[], "sr-RS").0, "Слика");

    let full = "/u/translations/qq-Hant-TW.yaml";
    let script = "/u/translations/qq-Hant.yaml";
    let region = "/u/translations/qq-TW.yaml";
    let both = [(full, "Figure: full\n"), (script, "Figure: script\n")];
    assert_eq!(figure_label(&both, "qq-Hant-TW").0, "full");
    let no_full = [(region, "Figure: region\n"), (script, "Figure: script\n")];
    assert_eq!(figure_label(&no_full, "qq-Hant-TW").0, "script");

    let user = [("/u/translations/sr.yaml", "Figure: user\n")];
    assert_eq!(figure_label(&user, "sr-Latn-RS").0, "user");
}

/// A host with memory files that counts each file access.
struct CountingHost {
    files: PureHost,
    accesses: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl CountingHost {
    fn count(&self) {
        self.accesses
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl weavon::Host for CountingHost {
    fn file_exists(&mut self, path: &str) -> bool {
        self.count();
        self.files.file_exists(path)
    }
    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.count();
        self.files.read_file_limited(path, max_bytes)
    }
    fn list_directory(&mut self, path: &str) -> std::io::Result<Vec<Text>> {
        self.count();
        self.files.list_directory(path)
    }
}

#[test]
fn translations_load_at_the_first_label_lookup() {
    use std::sync::atomic::Ordering;
    let accesses = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut files = PureHost::default();
    files
        .files
        .insert("/u/translations/de.yaml".into(), b"Figure: Bild\n".to_vec());
    let mut context = Context::new(Box::new(CountingHost {
        files,
        accesses: std::sync::Arc::clone(&accesses),
    }));
    load_translations(Some("de-DE"), Phase::Writer, "/u", &mut context);
    // A conversion that uses no label reads no translation file.
    assert_eq!(accesses.load(Ordering::SeqCst), 0);
    assert!(context.has_pending_translations());
    assert_eq!(context.term(weavon::Term::Figure), "Bild");
    assert!(accesses.load(Ordering::SeqCst) > 0);
    assert_eq!(
        context
            .translations_loaded()
            .and_then(|table| table.get("Figure"))
            .map(Text::as_str),
        Some("Bild")
    );
    // A new phase replaces the table of the last phase.
    load_translations(Some("fr"), Phase::Writer, "/u", &mut context);
    assert_eq!(
        context
            .translations_loaded()
            .and_then(|table| table.get("Figure"))
            .map(Text::as_str),
        Some("Figure")
    );
}

#[test]
fn invalid_lang_reports_once_and_gives_empty_labels() {
    let (label, log) = figure_label(&[], "@@");
    assert_eq!(label, "");
    assert_eq!(
        log,
        [
            LogMessage::InvalidLang("@@".into()),
            LogMessage::NoTranslation("Figure".into()),
        ]
    );
    assert_eq!(figure_label(&[], ""), ("Figure".into(), Vec::new()));

    let mut context = Context::new(Box::new(PureHost::default()));
    load_translations(Some("@@"), Phase::Writer, "/u", &mut context);
    assert!(context.log().is_empty());
    assert_eq!(context.term(weavon::Term::Figure), "");
}

#[test]
fn boolean_lang_is_text() {
    assert_eq!(
        metadata_language(&MetaValue::MetaBool(true)).as_deref(),
        Some("true")
    );
    assert_eq!(
        metadata_language(&MetaValue::MetaBool(false)).as_deref(),
        Some("false")
    );
    let (label, log) = figure_label(&[], "true");
    assert_eq!(label, "");
    assert_eq!(
        log[0],
        LogMessage::CouldNotLoadTranslations("true".into(), "translations/true.yaml".into())
    );
}

#[test]
fn latex_setdefaultlanguage_survives_to_writer_unless_overridden_by_lang_metadata() {
    let run = |files: &[(&str, &str)], compat: CompatMode, lang_override: Option<&str>| {
        let mut host = PureHost::default();
        for (name, text) in files {
            host.files.insert((*name).into(), text.as_bytes().to_vec());
        }
        let mut context = Context::new(Box::new(host));
        context.set_compat_mode(compat);
        let mut settings = Settings {
            from: Some("latex".to_owned()),
            to: Some("html".to_owned()),
            template: Some("tpl.html".to_owned()),
            ..Settings::default()
        };
        if let Some(lang) = lang_override {
            settings
                .metadata
                .push(("lang".to_owned(), MetaValue::MetaString(lang.into())));
        }
        let converted = convert(
            &settings,
            &["doc.tex".to_owned()],
            "/u",
            &mut context,
            Captures::default(),
            None,
            false,
            false,
        )
        .unwrap();
        String::from_utf8(converted.into_bytes()).unwrap()
    };

    let files_with_user_en = [
        ("doc.tex", r"\setdefaultlanguage{german}\figurename."),
        ("tpl.html", "$abstract-title$ $body$"),
        ("/u/translations/en.yaml", "Abstract: CustomEnAbstract\n"),
    ];
    let files_default = [
        ("doc.tex", r"\setdefaultlanguage{german}\figurename."),
        ("tpl.html", "$abstract-title$ $body$"),
    ];

    for compat in [CompatMode::Pandoc, CompatMode::Native] {
        assert_eq!(
            run(&files_with_user_en, compat, None),
            "Zusammenfassung <p>Abbildung.</p>",
            "compat={compat:?}"
        );
        assert_eq!(
            run(&files_with_user_en, compat, Some("en")),
            "CustomEnAbstract <p>Abbildung.</p>",
            "override user en compat={compat:?}"
        );
        assert_eq!(
            run(&files_default, compat, Some("en")),
            "Abstract <p>Abbildung.</p>",
            "override default en compat={compat:?}"
        );
    }
}

#[test]
fn the_sandbox_read_skips_a_folder() {
    let folder = out_path("named-folder");
    std::fs::create_dir_all(&folder).unwrap();
    let settings = Settings {
        sandbox: true,
        syntax_definitions: VecDeque::from([folder.clone()]),
        bibliography: vec![folder.clone()],
        ..Settings::default()
    };
    let mut context = Context::new(Box::new(weavon::NativeHost));
    assert!(read_sandbox_named_files(&settings, &mut context).is_ok());
    let message = format!("{folder}: withBinaryFile: inappropriate type (is a directory)");
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        context.set_compat_mode(mode);
        let error = read_syntax_definitions(&settings, &mut context).unwrap_err();
        assert_eq!(error.exit_code(), 1);
        assert_eq!(error.to_string(), message);
    }
}

#[test]
fn the_sandbox_reads_the_cover_after_the_reference_document() {
    let mut settings = Settings {
        sandbox: true,
        reference_doc: Some("ref".into()),
        epub_cover_image: Some("cover".into()),
        csl: Some("style".into()),
        ..Settings::default()
    };
    let error = |settings: &Settings| {
        let mut context = Context::new(Box::new(PureHost::default()));
        let error = read_sandbox_named_files(settings, &mut context).unwrap_err();
        error.to_string().split(':').next().map(str::to_owned)
    };
    assert_eq!(error(&settings).as_deref(), Some("ref"));
    settings.reference_doc = None;
    assert_eq!(error(&settings).as_deref(), Some("cover"));
    settings.epub_cover_image = None;
    assert_eq!(error(&settings).as_deref(), Some("style"));
}

#[test]
fn a_template_outside_the_data_folder_gives_a_log_record() {
    let mut host = PureHost::default();
    host.files.insert("t.json".into(), b"t".to_vec());
    host.files
        .insert("/u/templates/d.json".into(), b"d".to_vec());
    let mut context = Context::new(Box::new(host));
    let settings = Settings::default();
    let files = TemplateFiles::new(&settings, "/u");
    assert_eq!(
        find_template("t.json", "json", &files, &mut context)
            .unwrap()
            .0
            .render(&Default::default())
            .render(None),
        "t"
    );
    assert!(matches!(
        context.log(),
        [LogMessage::LoadedResource(name, path)] if name == "t.json" && path == "t.json"
    ));
    assert_eq!(
        find_template("d.json", "json", &files, &mut context)
            .unwrap()
            .0
            .render(&Default::default())
            .render(None),
        "d"
    );
    assert_eq!(context.log().len(), 1);
}

#[test]
fn the_citation_filter_reads_its_files_under_the_sandbox() {
    let dir = out_path("citeproc-sandbox");
    let data = format!("{dir}/DATA");
    std::fs::create_dir_all(format!("{data}/csl/locales")).unwrap();
    let locale = include_str!("../../../weavon-citeproc/tests/replay/document-locale.xml");
    std::fs::write(format!("{data}/csl/locales/locales-en-US.xml"), locale).unwrap();
    let style = "<style xmlns=\"http://purl.org/net/xbiblio/csl\" class=\"in-text\" version=\"1.0\">\
            <citation><layout prefix=\"(\" suffix=\")\"><names variable=\"author\"><name form=\"short\"/></names>\
            </layout></citation><bibliography><layout><text variable=\"title\"/></layout></bibliography></style>";
    let csl = format!("{dir}/test.csl");
    std::fs::write(&csl, style).unwrap();
    std::fs::write(format!("{data}/default.csl"), style).unwrap();
    let refs = format!("{dir}/refs.json");
    std::fs::write(
        &refs,
        r#"[{"id":"a","type":"book","author":[{"family":"Doe"}],"title":"Alpha"}]"#,
    )
    .unwrap();
    let other = format!("{dir}/other.txt");
    std::fs::write(&other, "o").unwrap();
    for csl in [Some(csl.clone()), None] {
        let settings = Settings {
            sandbox: true,
            csl,
            bibliography: vec![refs.clone()],
            ..Settings::default()
        };
        let mut context = Context::new(Box::new(SandboxHost::new(&settings, &[], &data)));
        context.state.user_data_dir = Some(data.as_str().into());
        let citation = weavon::ast::Citation {
            id: "a".into(),
            prefix: Vec::new(),
            suffix: Vec::new(),
            mode: weavon::ast::CitationMode::NormalCitation,
            note_num: 1,
            hash: 0,
        };
        let mut doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::cite(vec![citation], Vec::new())])],
        };
        add_citation_metadata(&mut doc, &settings);
        run_citeproc(
            &mut doc,
            &settings,
            &ReaderOptions::default(),
            "markdown",
            None,
            &mut context,
        )
        .unwrap();
        let json = weavon::ast::json::to_json(&doc);
        assert!(json.contains("(Doe)") && json.contains("Alpha"), "{json}");
        assert!(context.host().read_file(&other).is_err());
    }
}

#[test]
fn the_sandbox_reads_only_named_regular_files() {
    use weavon::Host;
    let named = out_path("named.txt");
    let other = out_path("other.txt");
    std::fs::write(&named, "n").unwrap();
    std::fs::write(&other, "o").unwrap();
    let settings = Settings {
        css: vec![named.clone()],
        ..Settings::default()
    };
    let dir = std::env::temp_dir().to_string_lossy().into_owned();
    let mut host = SandboxHost::new(&settings, std::slice::from_ref(&dir), "/u");
    assert_eq!(host.read_file(&named).unwrap(), b"n");
    assert!(host.file_exists(&named));
    assert!(host.read_file(&other).is_err());
    assert!(!host.file_exists(&dir));
    let error = host.read_file(&dir).unwrap_err();
    assert_eq!(
        io_error(&dir, "withBinaryFile", &error).to_string(),
        format!("{dir}: withBinaryFile: inappropriate type (is a directory)")
    );
    let template = Settings {
        template: Some(named.clone()),
        ..Settings::default()
    };
    let mut host = SandboxHost::new(&template, &[], "/u");
    assert!(host.read_file(&named).is_err());
    assert!(host.read_file_limited(&named, 10).is_err());
    let mut host = SandboxHost::new(&settings, &[], "/u");
    assert_eq!(host.read_file_limited(&named, 1).unwrap(), b"n");
    assert_eq!(
        host.read_file_limited(&named, 0).unwrap_err().kind(),
        std::io::ErrorKind::FileTooLarge
    );
}

/// A font file that the caller names reads only through the font loader
/// (`read_font`): an image or an include that names it stays blocked.
#[test]
fn the_sandbox_reads_caller_fonts_only_as_fonts() {
    use weavon::Host;
    let dir = std::env::temp_dir().join(format!("weavon-sandbox-font-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let font = dir.join("font.ttf").to_string_lossy().into_owned();
    std::fs::write(&font, b"font").unwrap();
    let mut settings = Settings::default();
    settings.variables.push((
        "mainfont".into(),
        crate::settings::VarValue::Text(font.clone()),
    ));
    let mut host = SandboxHost::new(&settings, &[], "/u");
    assert_eq!(host.read_font(&font, 10).unwrap(), b"font");
    assert_eq!(
        host.read_font(&font, 1).unwrap_err().kind(),
        std::io::ErrorKind::FileTooLarge
    );
    assert!(host.read_file(&font).is_err());
    assert!(host.read_file_limited(&font, 10).is_err());
    assert!(!host.file_exists(&font));
    assert!(host.path_kind(&font, true).is_err());
    let other = dir.join("other.ttf").to_string_lossy().into_owned();
    std::fs::write(&other, b"other").unwrap();
    assert!(host.read_font(&other, 10).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A font pack reads only when it stays in the font pack folder after all
/// links: a link to a file in another folder gives "not found".
#[cfg(unix)]
#[test]
fn the_sandbox_confines_font_packs_to_the_font_pack_folder() {
    use weavon::Host;
    let dir = std::env::temp_dir().join(format!("weavon-sandbox-pack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let fonts = dir.join("data").join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::write(dir.join("outside.ttf"), b"outside").unwrap();
    std::fs::write(fonts.join("inside.ttf"), b"inside").unwrap();
    let data = dir.join("data").to_string_lossy().into_owned();
    let packs = weavon_pdf::embedded_font_pack_paths(&data);
    std::os::unix::fs::symlink(dir.join("outside.ttf"), &packs[0]).unwrap();
    std::os::unix::fs::symlink(fonts.join("inside.ttf"), &packs[1]).unwrap();
    let mut host = SandboxHost::new(&Settings::default(), &[], &data);
    assert_eq!(
        host.read_font(&packs[0], 100).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(host.read_font(&packs[1], 100).unwrap(), b"inside");
    assert!(host.read_file(&packs[1]).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with `--sandbox`: `SOURCE_DATE_EPOCH` gives no
/// `pdf-trailer-id`.
/// The filter search keeps `PATH`.
#[test]
fn the_sandbox_hides_the_environment_but_not_from_the_filters() {
    use weavon::Host;
    let mut host = SandboxHost::new(&Settings::default(), &[], "/u");
    assert_eq!(host.environment_variable("SOURCE_DATE_EPOCH"), None);
    assert_eq!(host.environment_variable("HOME"), None);
    assert_eq!(
        host.environment_variable("PATH"),
        weavon::NativeHost.environment_variable("PATH")
    );
}

/// Each `--syntax-definition` file is read one time, so `/dev/stdin`
/// works; the writers get the bytes. A byte that is not UTF-8 stops the run
/// with its position.
#[test]
fn syntax_definitions_are_read_one_time() {
    struct Counting(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
    impl weavon::Host for Counting {
        fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
            self.0.lock().unwrap().push(path.to_owned());
            Ok(match path {
                "bad.xml" => b"<!-- \xff -->".to_vec(),
                _ => br#"<language name="Tiny" extensions="*.tiny"><highlighting>
<contexts><context name="Normal" attribute="Normal Text"/></contexts>
<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
</highlighting></language>"#
                    .to_vec(),
            })
        }
    }
    let reads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let settings = Settings {
        syntax_definitions: VecDeque::from(["/dev/stdin".to_owned()]),
        ..Settings::default()
    };
    let mut context = Context::new(Box::new(Counting(reads.clone())));
    let files = read_syntax_definitions(&settings, &mut context).unwrap();
    assert_eq!(*reads.lock().unwrap(), ["/dev/stdin"]);
    assert_eq!(files.len(), 1);
    assert!(files[0].bytes.starts_with(b"<language"));
    let bad = Settings {
        syntax_definitions: VecDeque::from(["bad.xml".to_owned()]),
        ..Settings::default()
    };
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        context.set_compat_mode(mode);
        let error = read_syntax_definitions(&bad, &mut context).unwrap_err();
        assert_eq!(error.exit_code(), 67);
        assert_eq!(error.to_string(), "1:6: invalid UTF-8 byte sequence");
    }
}

#[test]
fn include_files_lose_the_byte_order_mark_and_carriage_returns() {
    for (text, expected) in [
        ("\u{feff}x", "x"),
        ("a\rb", "ab"),
        ("a\r\nb", "a\nb"),
        ("x\u{feff}y", "x\u{feff}y"),
        ("\u{feff}\u{feff}z", "\u{feff}z"),
    ] {
        let files = [
            ("in.json", EMPTY),
            (
                "t.html",
                "$header-includes$|$include-before$|$include-after$",
            ),
            ("h", text),
        ];
        let (result, _) = convert_files(&files, &["in.json"], |s| {
            s.to = Some("html".to_owned());
            s.template = Some("t.html".to_owned());
            s.include_in_header = vec!["h".to_owned()];
            s.include_before_body = vec!["h".to_owned()];
            s.include_after_body = vec!["h".to_owned()];
        });
        assert_eq!(
            result.unwrap(),
            format!("{expected}|{expected}|{expected}"),
            "{text:?}"
        );
    }
}

#[test]
fn metadata_file_errors_follow_pandoc() {
    let error = |text: &str| {
        convert_files(&[("in.json", EMPTY), ("m.yaml", text)], &["in.json"], |s| {
            s.metadata_files = vec!["m.yaml".to_owned()];
        })
        .0
    };
    assert_eq!(
        error("- a\n").unwrap_err().to_string(),
        "Error at \"m.yaml\" (line 1, column 1):\nexpected YAML object"
    );
    assert!(
        error("a: [b\n")
            .unwrap_err()
            .to_string()
            .starts_with("Error parsing YAML metadata at \"m.yaml\"")
    );
    assert!(error("").is_ok());
    assert!(error("~\n").is_ok());
    assert!(
        error("a: ~\nb: {c: false}\n")
            .unwrap()
            .contains(r#""a":{"t":"MetaString","c":""}"#)
    );
}

#[test]
fn a_resource_folder_and_a_name_join_as_in_the_matrix_of_pandoc() {
    // Each row is a `from` value of `tests/data/resources.json`.
    for (folder, name, joined) in [
        ("r1", "inc.txt", "r1/inc.txt"),
        ("r1/", "./inc.txt", "r1/./inc.txt"),
        ("r1//", "./inc.txt", "r1//./inc.txt"),
        ("r1/.", "inc.txt", "r1/./inc.txt"),
        (".//r1", "inc.txt", "r1/inc.txt"),
        ("././r1", "inc.txt", "./r1/inc.txt"),
        ("./.", "./inc.txt", "././inc.txt"),
        (".//", "sub/inc.txt", "sub/inc.txt"),
        (".", "./inc.txt", "./inc.txt"),
        ("", "./inc.txt", "inc.txt"),
        ("/abs//r1", "inc.txt", "/abs//r1/inc.txt"),
    ] {
        assert_eq!(
            resource_candidates(name, &VecDeque::from([folder.to_owned()])),
            [joined],
            "{folder} and {name}"
        );
    }
    assert_eq!(
        resource_candidates(
            "/x/inc.txt",
            &VecDeque::from(["r1".to_owned(), ".".to_owned()])
        ),
        ["/x/inc.txt"]
    );
}

#[test]
fn a_later_resource_path_is_searched_first_and_the_working_folder_stays_last() {
    let mut settings = Settings::default();
    settings.add_resource_path(vec!["r1".to_owned(), "r2".to_owned()]);
    settings.add_resource_path(vec!["r3".to_owned()]);
    assert_eq!(settings.resource_path, ["r3", "r1", "r2", "."]);
}

#[test]
fn highlight_styles_and_theme_files_are_checked() {
    assert!(check_highlight_style("Kate", |_| Ok(Vec::new())).is_ok());
    assert_eq!(
        check_highlight_style("x", |_| Ok(Vec::new()))
            .unwrap_err()
            .to_string(),
        "Unknown highlight-style x"
    );
    // Each result is the answer of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for `--syntax-highlighting=a.theme`.
    let theme =
        |text: &str| check_highlight_style("a.theme", |_| Ok(text.as_bytes().to_vec())).is_ok();
    assert!(theme(r#"{"text-styles":{}}"#));
    assert!(theme(
        r##"{"text-color":"#ff0000","text-color":null,"text-styles":{"Keyword":{"bold":true},"Nosuch":{}},"x":1}"##
    ));
    assert!(!theme("{}"));
    assert!(!theme(r#"{"text-styles":[]}"#));
    assert!(!theme(r#"{"text-color":3,"text-styles":{}}"#));
    assert!(!theme(r#"{"background-color":[],"text-styles":{}}"#));
    assert!(!theme(r#"{"text-styles":{"Keyword":{"bold":"x"}}}"#));
    assert!(!theme(r#"{"text-styles":{"Keyword":3}}"#));
    assert!(!theme(
        r#"{"text-styles":{"Keyword":{"text-color":"red"}}}"#
    ));
    assert!(!theme(
        r##"{"text-styles":{"Keyword":{"text-color":"#fff"}}}"##
    ));
    // The check and the writers read a theme in one way: <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->
    // refuses `editor-colors: 1` also for `-t plain`, and it ignores
    // the alpha digits of `#zz123456`.
    assert!(!theme(r#"{"text-styles":{},"editor-colors":1}"#));
    assert!(theme(r##"{"text-styles":{},"text-color":"#zz123456"}"##));
    let printed = print_highlight_style("a.theme", |_| {
        Ok(br##"{"text-styles":{},"text-color":"#zz123456"}"##.to_vec())
    })
    .unwrap_or_default();
    assert!(String::from_utf8_lossy(&printed).contains("\"text-color\": \"#123456\""));
    assert_eq!(
        check_highlight_style("a.theme", |_| Ok(b"[]".to_vec()))
            .unwrap_err()
            .to_string(),
        "Could not read highlighting theme a.theme"
    );
    let missing = check_highlight_style("a.theme", |_| {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    });
    assert_eq!(
        missing.unwrap_err().to_string(),
        "a.theme: openBinaryFile: does not exist (No such file or directory)"
    );
    let error = io_error(
        "d",
        "withFile",
        &std::io::Error::from(std::io::ErrorKind::IsADirectory),
    );
    assert_eq!(
        error.to_string(),
        "d: withFile: inappropriate type (is a directory)"
    );
    let error = io_error(
        "p",
        "withBinaryFile",
        &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Permission denied"),
    );
    assert_eq!(
        error.to_string(),
        "p: withBinaryFile: permission denied (Permission denied)"
    );
    let error = io_error(
        "r",
        "withFile",
        &std::io::Error::new(
            std::io::ErrorKind::ReadOnlyFilesystem,
            "Read-only file system",
        ),
    );
    assert_eq!(
        error.to_string(),
        "r: withFile: permission denied (Read-only file system)"
    );
}

// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with `-f markdown+east_asian_line_breaks`: `中\n中`, `*中*\n中`
// and `中\n`中`` lose the soft break; `中\na`, `ｱ\n中` and `$x$\n中` keep it.
#[test]
fn extract_media_writes_files_rewrites_urls_and_sanitizes_traversal() {
    use weavon::ast::{Attr, Target};
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde";
    let make_doc = |urls: &[&str]| Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(
            urls.iter()
                .map(|u| Inline::image(Attr::default(), vec![], Target::new(*u, "")))
                .collect(),
        )],
    };

    let settings = Settings::default();
    // 1. Standard dir, `./dir`, trailing slash, and `.` match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> AST & log rules.
    for (dir, expected_ast, expected_log) in [
        ("out", "out/media/image1.png", "out/media/image1.png"),
        ("./out2", "./out2/media/image1.png", "out2/media/image1.png"),
        (
            "with-trailing-slash/",
            "with-trailing-slash/media/image1.png",
            "with-trailing-slash/media/image1.png",
        ),
        (".", "./media/image1.png", "media/image1.png"),
    ] {
        let mut ctx = Context::new(Box::new(PureHost::default()));
        ctx.media.insert(
            "media/image1.png".to_owned(),
            weavon::MediaItem {
                mime_type: "image/png".into(),
                contents: png.to_vec(),
            },
        );
        let mut doc = make_doc(&["media/image1.png"]);
        extract_media(dir, &mut doc, &settings, None, &mut ctx).unwrap();

        let Block::Para(inlines) = &doc.blocks[0] else {
            panic!("expected Para");
        };
        let Inline::Image(b) = &inlines[0] else {
            panic!("expected Image");
        };
        let (_, _, target) = &**b;
        assert_eq!(target.url, expected_ast, "dir={dir}");
        assert_eq!(
            ctx.log(),
            &[LogMessage::Extracting(expected_log.into())],
            "dir={dir}"
        );
        assert_eq!(ctx.host().read_file(expected_ast).unwrap(), png);
    }

    // 2. Zip-slip media keys are sanitized to hashed safe paths inside `dir`.
    let mut ctx = Context::new(Box::new(PureHost::default()));
    ctx.media.insert(
        "../evil/../../secret.png".to_owned(),
        weavon::MediaItem {
            mime_type: "image/png".into(),
            contents: png.to_vec(),
        },
    );
    let mut doc = make_doc(&["../evil/../../secret.png"]);
    extract_media("safe_dir", &mut doc, &settings, None, &mut ctx).unwrap();
    let Block::Para(inlines) = &doc.blocks[0] else {
        panic!("expected Para");
    };
    let Inline::Image(bx) = &inlines[0] else {
        panic!("expected Image");
    };
    let (_, _, target) = &**bx;
    assert!(target.url.starts_with("safe_dir/"));
    assert!(!target.url.contains(".."));
    assert!(target.url.ends_with(".png"));
    assert_eq!(ctx.host().read_file(&target.url).unwrap(), png);

    // 3. Ordinary local image references in Markdown are fetched and extracted; missing ones become placeholders.
    let mut host = PureHost::default();
    weavon::Host::write_file(&mut host, "photo.png", png).unwrap();
    let mut ctx = Context::new(Box::new(host));
    let mut doc = make_doc(&["photo.png", "missing.png"]);
    extract_media("md_out", &mut doc, &settings, None, &mut ctx).unwrap();
    let Block::Para(inlines) = &doc.blocks[0] else {
        panic!("expected Para");
    };
    assert!(matches!(
        &inlines[0],
        Inline::Image(b) if b.2.url == "md_out/photo.png"
    ));
    assert!(matches!(
        &inlines[1],
        Inline::Span(b) if b.0.classes == vec!["image", "placeholder"]
    ));
    assert_eq!(ctx.host().read_file("md_out/photo.png").unwrap(), png);

    for (target, file, expected) in [
        (
            "a%20b.PNG",
            "a b.PNG",
            "11f6ad8ec52a2984abaafd7c3b516503785c2072.png",
        ),
        (
            "%C3%BC%2Epng",
            "ü.png",
            "11f6ad8ec52a2984abaafd7c3b516503785c2072.png",
        ),
        (
            "a%25b.jpeg",
            "a%b.jpeg",
            "11f6ad8ec52a2984abaafd7c3b516503785c2072.jpg",
        ),
        ("ü.png", "ü.png", "ü.png"),
    ] {
        let mut host = PureHost::default();
        host.files.insert(file.into(), b"x".to_vec());
        let mut ctx = Context::new(Box::new(host));
        let mut doc = make_doc(&[target]);
        extract_media("out", &mut doc, &settings, None, &mut ctx).unwrap();
        assert_eq!(doc, make_doc(&[&format!("out/{expected}")]));
        assert_eq!(
            ctx.host().read_file(&format!("out/{expected}")).unwrap(),
            b"x"
        );
    }

    let mut host = PureHost::default();
    host.files.insert("a b.tif".into(), png.to_vec());
    let mut ctx = Context::new(Box::new(host));
    let mut doc = make_doc(&["a%20b.tif"]);
    extract_media("out", &mut doc, &settings, None, &mut ctx).unwrap();
    let hash = weavon_archive::media::sha1_hex(png);
    assert_eq!(doc, make_doc(&[&format!("out/{hash}.tiff")]));

    // 4. Under --sandbox, local Markdown images are NOT fetched from disk, while embedded media IS extracted.
    let tmp = std::env::temp_dir().join(format!("weavon-extract-sandbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let out_dir = tmp.join("out");
    let out_dir_str = out_dir.to_string_lossy().into_owned();
    let sb_settings = Settings {
        sandbox: true,
        extract_media: Some(out_dir_str.clone()),
        ..Default::default()
    };
    let host = SandboxHost::new(&sb_settings, &[], "");
    let mut ctx = Context::new(Box::new(host));
    let data_url = "data:image/png;base64,eA==";
    let mut doc = make_doc(&[data_url]);
    extract_media(&out_dir_str, &mut doc, &sb_settings, None, &mut ctx).unwrap();
    assert_eq!(doc, make_doc(&[data_url]));
    assert!(!out_dir.exists());
    ctx.media.insert(
        "media/embedded.png".to_owned(),
        weavon::MediaItem {
            mime_type: "image/png".into(),
            contents: png.to_vec(),
        },
    );
    let mut doc = make_doc(&["media/embedded.png", "local_only.png"]);
    extract_media(&out_dir_str, &mut doc, &sb_settings, None, &mut ctx).unwrap();
    let Block::Para(inlines) = &doc.blocks[0] else {
        panic!("expected Para");
    };
    assert!(matches!(
        &inlines[0],
        Inline::Image(b) if b.2.url == format!("{out_dir_str}/media/embedded.png")
    ));
    assert!(matches!(
        &inlines[1],
        Inline::Image(b) if b.2.url == "local_only.png"
    ));
    assert_eq!(
        std::fs::read(out_dir.join("media/embedded.png")).unwrap(),
        png
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn extract_media_refuses_symlinks_under_output_dir() {
    use std::os::unix::fs::symlink;
    let tmp = std::env::temp_dir().join(format!("weavon-extract-symlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let out_dir = tmp.join("out");
    let outside = tmp.join("outside");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Symlinked subdirectory inside output dir must be rejected.
    symlink(&outside, out_dir.join("media")).unwrap();
    let err = weavon::write_real_media_file(&out_dir.to_string_lossy(), "media/pwn.png", b"data")
        .unwrap_err();
    assert!(
        !outside.join("pwn.png").exists(),
        "wrote through dir symlink: {err}"
    );

    // Symlinked target file inside output dir must be rejected.
    let victim = outside.join("victim.txt");
    std::fs::write(&victim, b"original").unwrap();
    symlink(&victim, out_dir.join("img.png")).unwrap();
    let err = weavon::write_real_media_file(&out_dir.to_string_lossy(), "img.png", b"overwritten")
        .unwrap_err();
    assert_eq!(
        std::fs::read(&victim).unwrap(),
        b"original",
        "wrote through file symlink: {err}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn syntax_definitions_check_count_and_cumulative_bytes_before_buffering() {
    // Too many syntax definitions fail before reading any file.
    struct NeverReadHost;
    impl weavon::Host for NeverReadHost {
        fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
            panic!("should not read {path} when count exceeds limit");
        }
        fn read_file_limited(&mut self, path: &str, _max: usize) -> std::io::Result<Vec<u8>> {
            panic!("should not read {path} when count exceeds limit");
        }
    }
    let settings = Settings {
        syntax_definitions: (0..=weavon_highlight::MAX_DEFINITION_FILES)
            .map(|i| format!("s{i}.xml"))
            .collect(),
        ..Default::default()
    };
    let mut ctx = Context::new(Box::new(NeverReadHost));
    let err = read_syntax_definitions(&settings, &mut ctx).unwrap_err();
    assert!(matches!(*err, Error::SyntaxMap(_)), "got {err:?}");

    // Cumulative byte budget stops buffering across multiple files.
    struct ChunkHost(usize);
    impl weavon::Host for ChunkHost {
        fn read_file_limited(&mut self, _path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
            if self.0 > max_bytes {
                Err(std::io::Error::new(
                    std::io::ErrorKind::FileTooLarge,
                    "too large",
                ))
            } else {
                Ok(vec![b' '; self.0])
            }
        }
    }
    let settings = Settings {
        syntax_definitions: (0..6).map(|i| format!("f{i}.xml")).collect(),
        ..Default::default()
    };
    let mut ctx = Context::new(Box::new(ChunkHost(14 * 1024 * 1024)));
    let err = read_syntax_definitions(&settings, &mut ctx).unwrap_err();
    assert!(
        matches!(*err, Error::SyntaxMap(ref msg) if msg.contains("exceed")),
        "got {err:?}"
    );
}

#[test]
fn theme_file_is_read_only_once_across_validation_and_html_write() {
    let theme_json = weavon_highlight::Style::builtin("pygments")
        .unwrap()
        .to_json()
        .into_bytes();
    struct OneShotThemeHost {
        theme: Option<Vec<u8>>,
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl weavon::Host for OneShotThemeHost {
        fn read_file_limited(&mut self, path: &str, _max: usize) -> std::io::Result<Vec<u8>> {
            if path == "stdin.theme" {
                self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.theme.take().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "stream already consumed",
                    )
                })
            } else if path == "in.md" {
                Ok(b"```rust\nfn main() {}\n```\n".to_vec())
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        }
        fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
            self.read_file_limited(path, usize::MAX)
        }
    }
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let host = OneShotThemeHost {
        theme: Some(theme_json),
        reads: std::sync::Arc::clone(&reads),
    };
    let settings = Settings {
        standalone: true,
        to: Some("html".to_owned()),
        from: Some("markdown".to_owned()),
        syntax_highlighting: "stdin.theme".to_owned(),
        ..Default::default()
    };
    let mut ctx = Context::new(Box::new(host));
    let out = convert(
        &settings,
        &["in.md".to_owned()],
        "",
        &mut ctx,
        Captures::default(),
        None,
        false,
        false,
    )
    .unwrap()
    .into_bytes();
    let html = String::from_utf8(out).unwrap();
    assert!(html.contains("sourceCode rust"));
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// The folder check of the named files goes through the sandbox host, which
/// reports the kind of a named file only.
#[test]
fn the_sandbox_host_checks_folders_of_named_files_only() {
    let folder = out_path("sandbox-named-folder");
    std::fs::create_dir_all(&folder).unwrap();
    let settings = Settings {
        sandbox: true,
        bibliography: vec![folder.clone()],
        ..Settings::default()
    };
    let mut context = Context::new(Box::new(SandboxHost::new(&settings, &[], "/u")));
    assert!(read_sandbox_named_files(&settings, &mut context).is_ok());
    assert_eq!(
        context.host().path_kind(&folder, true).unwrap(),
        weavon::PathKind::Directory
    );
    let other = std::env::temp_dir().to_string_lossy().into_owned();
    assert_eq!(
        context.host().path_kind(&other, true).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

/// A filter run with output limits works under the sandbox, just as a run
/// without them does.
#[cfg(unix)]
#[test]
fn the_sandbox_host_runs_a_filter_with_output_limits() {
    use weavon::Host;
    let mut host = SandboxHost::new(&Settings::default(), &[], "/u");
    let arguments = ["-c".into(), "printf abc".into()];
    let output = host
        .run_process_with(&weavon::ProcessRequest {
            program: "sh",
            arguments: &arguments,
            input: b"",
            working_directory: None,
            environment: &[],
            max_stdout_bytes: Some(16),
            max_stderr_bytes: Some(16),
        })
        .unwrap();
    assert_eq!(output.exit_code, 0);
    assert_eq!(output.stdout, b"abc");
}

/// Joining the data folder and relative names keeps one separator at the end
/// of the folder, and preserves absolute names unchanged.
#[test]
fn data_paths_keep_one_separator_and_absolute_names() {
    assert_eq!(data_path("/u", "x.lua"), "/u/x.lua");
    assert_eq!(data_path("/u/", "x.lua"), "/u/x.lua");
    assert_eq!(data_path("", "x.lua"), "x.lua");
    assert_eq!(data_file("/u", "filters", "x.lua"), "/u/filters/x.lua");
    assert_eq!(data_file("/u", "filters", "/abs/x.lua"), "/abs/x.lua");
    if cfg!(windows) {
        assert_eq!(data_path(r"C:\u\", "x.lua"), r"C:\u\x.lua");
        assert_eq!(data_file(r"C:\u", "filters", r"D:\x.lua"), r"D:\x.lua");
        assert_eq!(data_file(r"C:\u", "filters", "D:/x.lua"), "D:/x.lua");
        assert_eq!(data_file(r"C:\u", "filters", "D:x.lua"), "D:x.lua");
        assert_eq!(
            resource_candidates(r"C:\x.txt", &VecDeque::from([r"r1\".to_owned()])),
            [r"C:\x.txt"]
        );
        assert_eq!(
            resource_candidates("x.txt", &VecDeque::from([r"r1\".to_owned()])),
            [r"r1\x.txt"]
        );
    } else {
        assert_eq!(data_path(r"u\", "x.lua"), r"u\/x.lua");
        assert_eq!(
            data_file("/u", "filters", r"C:\x.lua"),
            r"/u/filters/C:\x.lua"
        );
    }
}

#[cfg(unix)]
#[test]
fn sandbox_host_read_regular_file_rejects_symlinks_and_fifos_and_bounds_size() {
    use weavon::Host;

    let dir = out_path("sandbox-regular-file");
    std::fs::create_dir_all(&dir).unwrap();
    let real_css = format!("{dir}/real.css");
    let sym_css = format!("{dir}/sym.css");
    let fifo_css = format!("{dir}/pipe.css");
    std::fs::write(&real_css, "body { color: #123456; }\n").unwrap();
    let _ = std::fs::remove_file(&sym_css);
    let _ = std::fs::remove_file(&fifo_css);
    std::os::unix::fs::symlink(&real_css, &sym_css).unwrap();
    nix::unistd::mkfifo(
        std::path::Path::new(&fifo_css),
        nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
    )
    .unwrap();

    let settings = Settings {
        sandbox: true,
        css: vec![real_css.clone(), sym_css.clone(), fifo_css.clone()],
        ..Settings::default()
    };
    let mut host = SandboxHost::new(&settings, &[], "/u");

    // Regular permitted file succeeds within limit and rejects over-limit reads.
    assert_eq!(
        host.read_regular_file(&real_css, Some(1024)).unwrap(),
        b"body { color: #123456; }\n"
    );
    assert_eq!(
        host.read_regular_file(&real_css, Some(4))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::FileTooLarge
    );

    // Symlink is rejected on open (O_NOFOLLOW).
    assert!(
        host.read_regular_file(&sym_css, Some(1024)).is_err(),
        "SandboxHost::read_regular_file must reject symlinks"
    );

    // FIFO is rejected immediately without blocking (O_NONBLOCK + !is_file).
    assert!(
        host.read_regular_file(&fifo_css, Some(1024)).is_err(),
        "SandboxHost::read_regular_file must reject FIFOs"
    );
}

#[cfg(unix)]
#[test]
fn sandbox_host_forwards_run_process_until_cancellation() {
    use weavon::Host;

    let mut host = SandboxHost::new(&Settings::default(), &[], "/u");
    let cancel = weavon::CancelToken::new();
    cancel.cancel();
    let arguments = ["-c".into(), "printf should_not_run".into()];
    let err = host
        .run_process_until(
            &weavon::ProcessRequest {
                program: "sh",
                arguments: &arguments,
                input: b"",
                working_directory: None,
                environment: &[],
                max_stdout_bytes: Some(16),
                max_stderr_bytes: Some(16),
            },
            None,
            Some(&cancel),
        )
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
}

#[test]
fn the_sandbox_host_writes_the_standard_streams_of_the_program() {
    const CHILD: &str = "WEAVON_TEST_SANDBOX_STREAMS";
    if std::env::var_os(CHILD).is_some() {
        let mut host = SandboxHost::new(&Settings::default(), &[], "");
        weavon::Host::write_standard_stream(&mut host, weavon::StandardStream::Output, b"<out>");
        weavon::Host::write_standard_stream(&mut host, weavon::StandardStream::Error, b"<err\x1b>");
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "convert::resource_tests::the_sandbox_host_writes_the_standard_streams_of_the_program",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let has = |bytes: &[u8], part: &[u8]| bytes.windows(part.len()).any(|w| w == part);
    assert!(has(&output.stdout, b"<out>"));
    assert!(has(&output.stderr, "<err\u{241b}>".as_bytes()));
}

#[test]
fn the_sandbox_host_gives_the_processor_time_of_the_native_host() {
    let mut host = SandboxHost::new(&Settings::default(), &[], "");
    let native = weavon::Host::processor_time(&mut weavon::NativeHost);
    let sandbox = weavon::Host::processor_time(&mut host);
    assert_eq!(sandbox.is_ok(), native.is_ok());
    assert!(sandbox.is_err() || sandbox.is_ok_and(|time| time > std::time::Duration::ZERO));
}

#[cfg(unix)]
#[test]
fn a_sandbox_host_keeps_its_filter_environment_to_itself() {
    use weavon::Host;
    const NAME: &str = "WEAVON_SANDBOX_HOST_ENVIRONMENT_TEST";
    let mut first = SandboxHost::new(&Settings::default(), &[], "/u");
    let mut second = SandboxHost::new(&Settings::default(), &[], "/u");
    first.set_environment_variable(NAME, Some("first")).unwrap();
    first
        .set_environment_variable("PANDOC_VERSION", Some("first"))
        .unwrap();
    let echo = |host: &mut SandboxHost| {
        let script = format!("printf %s \"${NAME}\"");
        host.run_process("sh", &["-c".into(), script.into()], b"")
            .unwrap()
            .stdout
    };
    assert_eq!(echo(&mut first), b"first");
    assert_eq!(echo(&mut second), b"");
    assert_eq!(
        first.environment_variable("PANDOC_VERSION").as_deref(),
        Some("first")
    );
    assert_eq!(weavon::NativeHost.environment_variable(NAME), None);
}
