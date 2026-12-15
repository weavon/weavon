//! A downstream crate written against the `weavon::config` API of the
//! 0.3.0 release. Each item of that API is named with its 0.3.0 type, so a
//! change that breaks such a crate stops this test from compiling. The same
//! file compiles against the 0.3.0 release from crates.io.

#![cfg(feature = "format-markdown")]

use std::collections::BTreeMap;

use weavon::config::{
    CONFIG_FILE_NAMES, ConfigOrigin, EMBEDDED_PDF_ENGINE, RAW_TEMPLATE_KEYS, ResolvedConfig,
    TargetConfig, UNSAFE_KEYS, discover_config_path, enables_charts, enables_include,
    format_resolved_config, load_project_config, strip_charts, strip_include,
};
use weavon_core::{Host, PureHost};

const PROJECT: &str = "\
from: markdown
to: html
standalone: true
columns: 72
bibliography: refs.bib
filters:
  - number.lua
  - pandoc-crossref
metadata:
  title: Guide
toc: true
profiles:
  pdf:
    to: pdf
    output-file: book.pdf
";

fn host(files: &[(&str, &str)]) -> PureHost {
    let mut host = PureHost::sandboxed();
    for (path, text) in files {
        host.files.insert((*path).into(), text.as_bytes().to_vec());
    }
    host
}

fn every_field() -> ResolvedConfig {
    ResolvedConfig {
        from: Some("markdown+smart".to_owned()),
        to: Some("html".to_owned()),
        standalone: Some(true),
        output_file: Some("out.html".to_owned()),
        output_dir: Some("site".to_owned()),
        title: Some("Guide".to_owned()),
        author: vec!["Ada".to_owned()],
        chapters: vec!["a.md".to_owned()],
        targets: vec![TargetConfig {
            format: "pdf".to_owned(),
            output_file: Some("book.pdf".to_owned()),
            preset: Some("book".to_owned()),
            standard: Some("a-2u".to_owned()),
            css: vec!["book.css".to_owned()],
            search: Some(false),
            template: Some("book.tex".to_owned()),
            reference_doc: Some("ref.docx".to_owned()),
            toc: Some(true),
            number_sections: Some(true),
            syntax_definitions: vec!["lang.xml".to_owned()],
        }],
        search: Some(true),
        citeproc: Some(true),
        toc: Some(true),
        number_sections: Some(true),
        pdf_engine: Some(EMBEDDED_PDF_ENGINE.to_owned()),
        include_in_header: vec!["head.html".to_owned()],
        css: vec!["site.css".to_owned()],
        template: Some("page.html".to_owned()),
        syntax_definitions: vec!["lang.xml".to_owned()],
        columns: Some(72),
        wrap: Some("none".to_owned()),
        clean: Some(true),
        main_content: Some(true),
        base_url: Some("https://example.com/".to_owned()),
        diagnostics: Some("json".to_owned()),
        filter_api: Some("1.23".to_owned()),
        compat: Some("native".to_owned()),
        jobs: Some(2),
        keep_going: Some(true),
        emit_llms_txt: Some(true),
        optimize_assets: Some(true),
        max_image_width: Some(800),
        csl: Some("style.csl".to_owned()),
        reference_doc: Some("ref.docx".to_owned()),
        bibliography: vec!["refs.bib".to_owned()],
        filters: vec!["crossref".to_owned()],
        lua_filters: vec!["number.lua".to_owned()],
        metadata: BTreeMap::from([("lang".to_owned(), "en".to_owned())]),
        variables: BTreeMap::from([("header-includes".to_owned(), "<x>".to_owned())]),
        origins: BTreeMap::from([("toc".to_owned(), ConfigOrigin::Cli)]),
        config_path: Some("weavon.yaml".to_owned()),
        available_profiles: vec!["pdf".to_owned()],
        unknown_key_warnings: Vec::new(),
    }
}

#[test]
fn each_item_keeps_its_type() {
    let _: &[&str] = CONFIG_FILE_NAMES;
    let _: &[&str] = UNSAFE_KEYS;
    let _: &[&str] = RAW_TEMPLATE_KEYS;
    let _: &str = EMBEDDED_PDF_ENGINE;
    let _: fn(&str) -> bool = enables_include;
    let _: fn(&str) -> String = strip_include;
    let _: fn(&str) -> bool = enables_charts;
    let _: fn(&str) -> String = strip_charts;
    let _: fn(&str, &mut dyn Host) -> Option<String> = discover_config_path;
    let _: fn(&str, Option<&str>, &mut dyn Host) -> weavon_core::Result<ResolvedConfig> =
        load_project_config;
    let _: fn(&ResolvedConfig) -> String = format_resolved_config;
    let _: fn(&ResolvedConfig) -> bool = ResolvedConfig::is_multi_target;
    let _: fn(&ResolvedConfig) -> Vec<&'static str> = ResolvedConfig::unsafe_keys_present;
    let _: fn(&mut ResolvedConfig) = ResolvedConfig::restrict_book_targets;
    let origin = ConfigOrigin::Profile {
        file: "f".to_owned(),
        name: "n".to_owned(),
    };
    let text = match &origin {
        ConfigOrigin::BuiltIn | ConfigOrigin::Cli | ConfigOrigin::ProjectFile(_) => String::new(),
        ConfigOrigin::Profile { file, name } => format!("{name} {file}"),
    };
    assert_eq!(text, "n f");
    assert_eq!(origin.to_string(), "profile n in f");
    let config = every_field();
    assert_eq!(config.clone(), config);
    assert_ne!(config, ResolvedConfig::default());
    assert!(config.is_multi_target());
}

#[test]
fn constants_keep_their_values() {
    assert_eq!(CONFIG_FILE_NAMES, ["weavon.yaml", ".weavon.yaml"]);
    assert_eq!(
        RAW_TEMPLATE_KEYS,
        ["header-includes", "include-before", "include-after"]
    );
    assert_eq!(EMBEDDED_PDF_ENGINE, "embedded");
    for key in [
        "filters",
        "lua-filters",
        "output-file",
        "output-dir",
        "reference-doc",
        "csl",
        "bibliography",
        "template",
        "css",
        "include-in-header",
        "syntax-definitions",
    ] {
        assert!(UNSAFE_KEYS.contains(&key), "{key}");
    }
}

#[test]
fn a_project_file_gives_text_values() {
    let mut host = host(&[("/p/weavon.yaml", PROJECT)]);
    let cfg = load_project_config("/p/weavon.yaml", Some("pdf"), &mut host).unwrap();
    assert_eq!(cfg.from.as_deref(), Some("markdown"));
    assert_eq!(cfg.to.as_deref(), Some("pdf"));
    assert_eq!(cfg.output_file.as_deref(), Some("/p/book.pdf"));
    assert_eq!(cfg.bibliography, ["/p/refs.bib"]);
    assert_eq!(cfg.filters, ["pandoc-crossref"]);
    assert_eq!(cfg.lua_filters, ["/p/number.lua"]);
    assert_eq!(cfg.available_profiles, ["pdf"]);
    assert_eq!(
        cfg.origins.get("to"),
        Some(&ConfigOrigin::Profile {
            file: "/p/weavon.yaml".to_owned(),
            name: "pdf".to_owned(),
        })
    );
    assert_eq!(
        cfg.unsafe_keys_present(),
        ["filters", "lua-filters", "output-file", "bibliography"]
    );
    let text = format_resolved_config(&cfg);
    assert!(
        text.contains("from: markdown  # /p/weavon.yaml\n"),
        "{text}"
    );
    assert!(
        text.contains("to: pdf  # profile pdf in /p/weavon.yaml\n"),
        "{text}"
    );
}

#[test]
fn a_pdf_engine_text_selects_the_engine() {
    let mut host = host(&[("/p/weavon.yaml", "pdf-engine: lualatex\n")]);
    let cfg = load_project_config("/p/weavon.yaml", None, &mut host).unwrap();
    assert_eq!(cfg.pdf_engine.as_deref(), Some("lualatex"));
    assert_eq!(cfg.unsafe_keys_present(), ["pdf-engine"]);
    let embedded = ResolvedConfig {
        pdf_engine: Some(EMBEDDED_PDF_ENGINE.to_owned()),
        ..ResolvedConfig::default()
    };
    assert!(embedded.unsafe_keys_present().is_empty());
}

#[test]
fn format_extensions_need_trust() {
    let include = ResolvedConfig {
        from: Some("markdown+smart+x_include".into()),
        ..ResolvedConfig::default()
    };
    assert_eq!(include.unsafe_keys_present(), ["from (x_include)"]);
    let charts = ResolvedConfig {
        from: Some("markdown+x_charts".into()),
        ..ResolvedConfig::default()
    };
    assert_eq!(charts.unsafe_keys_present(), ["from (x_charts)"]);
    assert!(ResolvedConfig::default().unsafe_keys_present().is_empty());
    assert_eq!(strip_include("markdown+x_include+smart"), "markdown+smart");
    assert_eq!(strip_charts("markdown+x_charts+smart"), "markdown+smart");
    assert!(!enables_include("markdown+x_include-x_include"));
    assert!(enables_charts("gfm+x_charts"));
}

#[test]
fn raw_template_variables_need_trust() {
    let cfg = ResolvedConfig {
        variables: BTreeMap::from([("include-before".to_owned(), "<b>".to_owned())]),
        ..ResolvedConfig::default()
    };
    assert!(
        cfg.unsafe_keys_present()
            .contains(&"variables.include-before")
    );
}

#[test]
fn restrict_book_targets_removes_book_files_and_styles() {
    let mut cfg = every_field();
    cfg.origins.insert("css".to_owned(), ConfigOrigin::Cli);
    cfg.restrict_book_targets();
    assert_eq!(cfg.template, None);
    assert!(cfg.css.is_empty());
    assert!(cfg.syntax_definitions.is_empty());
    assert!(!cfg.origins.contains_key("css"));
    assert!(cfg.origins.contains_key("toc"));
    let target = &cfg.targets[0];
    assert_eq!(target.output_file, None);
    assert_eq!(target.template, None);
    assert_eq!(target.reference_doc, None);
    assert!(target.css.is_empty());
    assert!(target.syntax_definitions.is_empty());
    assert_eq!(target.preset.as_deref(), Some("book"));
    assert_eq!(cfg.filters, ["crossref"]);
}

#[test]
fn discovery_gives_the_path() {
    let mut host = host(&[("/r/.git/HEAD", "ref"), ("/r/weavon.yaml", "to: html\n")]);
    assert_eq!(
        discover_config_path("/r/docs", &mut host).as_deref(),
        Some("/r/weavon.yaml")
    );
    let mut empty = self::host(&[("/r/.git/HEAD", "ref")]);
    assert_eq!(discover_config_path("/r/docs", &mut empty), None);
}
