use weavon_archive::zip::ArchiveWriter;
use weavon_ast::callout::{Callout, CalloutCollapse, CalloutKind};
use weavon_ast::walk::walk_inlines_mut;
use weavon_ast::{Block, Inline, MetaValue, Pandoc};
use weavon_core::shared::{stringify, stringify_meta};
use weavon_core::{CompatMode, Context, Reader, ReaderOptions};

use crate::formats;
use crate::importers::confluence::read_confluence;
use crate::importers::notion::{clean_notion_path, read_notion, strip_notion_uuid};

/// Minimal valid 1x1 red PNG for testing media deduplication and storage.
const SAMPLE_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 8, 215, 99, 248, 207, 192, 0, 0, 3, 1, 1,
    0, 24, 221, 141, 176, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for (name, data) in entries {
        let _ = writer.write_deflated(name, data);
    }
    writer.finish().unwrap_or_default()
}

fn collect_links(doc: &Pandoc) -> Vec<String> {
    let mut urls = Vec::new();
    let mut clone = doc.clone();
    walk_inlines_mut(&mut clone, |inline| {
        if let Inline::Link(b) = inline {
            urls.push(b.2.url.to_string());
        }
    });
    urls
}

fn collect_images(doc: &Pandoc) -> Vec<String> {
    let mut urls = Vec::new();
    let mut clone = doc.clone();
    walk_inlines_mut(&mut clone, |inline| {
        if let Inline::Image(b) = inline {
            urls.push(b.2.url.to_string());
        }
    });
    urls
}

#[test]
fn notion_uuid_stripping_and_path_cleaning() {
    assert_eq!(
        strip_notion_uuid("Project Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9"),
        "Project Spec"
    );
    assert_eq!(strip_notion_uuid("Regular Title"), "Regular Title");
    assert_eq!(
        clean_notion_path("Project%20Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9.md"),
        "project-spec.md"
    );
    assert_eq!(
        clean_notion_path(
            "Workspace%200123456789abcdef0123456789abcdef/Diagram%20a1b2c3d4e5f60718293a4b5c6d7e8f90.png"
        ),
        "workspace/diagram.png"
    );
}

#[test]
fn notion_zip_markdown_export_handles_uuids_callouts_toggles_media_and_tasks() {
    let root_md = concat!(
        "# Project Spec\n",
        "Author: Alice\n",
        "Status: Active\n",
        "Date: 2026-03-01\n\n",
        "See [Sub Page](Sub%20Page%200123456789abcdef0123456789abcdef.md).\n\n",
        "![Hero](Project%20Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Hero%20aaaa1111bbbb2222cccc3333dddd4444.png)\n\n",
        "<aside>\n💡 Use pure Rust for fast builds.\n</aside>\n\n",
        "<details>\n<summary>Architecture Details</summary>\n\nHidden toggle body.\n</details>\n\n",
        "- [x] Ship importer\n",
        "- [ ] Celebrate\n",
    );
    let sub_md = concat!(
        "# Sub Page\n\n",
        "![Duplicate](Sub%20Page%200123456789abcdef0123456789abcdef/Copy%20eeee5555ffff66667777888899990000.png)\n",
    );
    let inner_zip = make_zip(&[
        (
            "Project Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
            root_md.as_bytes(),
        ),
        (
            "Sub Page 0123456789abcdef0123456789abcdef.md",
            sub_md.as_bytes(),
        ),
        (
            "Project Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9/Hero aaaa1111bbbb2222cccc3333dddd4444.png",
            SAMPLE_PNG,
        ),
        (
            "Sub Page 0123456789abcdef0123456789abcdef/Copy eeee5555ffff66667777888899990000.png",
            SAMPLE_PNG,
        ),
    ]);
    // Wrap in an outer Notion Export-*.zip to verify bounded nested ZIP unpacking.
    let outer_zip = make_zip(&[("Export-4a1b2c3d-part-1.zip", &inner_zip)]);

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(&outer_zip, &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();

    // Metadata extracted from Notion properties.
    assert_eq!(
        doc.meta
            .get("title")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("Project Spec")
    );
    assert_eq!(
        doc.meta
            .get("date")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("2026-03-01")
    );
    assert!(matches!(
        doc.meta.get("author"),
        Some(MetaValue::MetaList(_))
    ));

    // Internal link rewritten to clean anchor without UUID.
    let links = collect_links(&doc);
    assert!(links.iter().any(|u| u == "#sub-page"), "{links:?}");
    assert!(links.iter().all(|u| !u.contains("0123456789abcdef")));

    // Two identical images deduplicated into a single clean MediaBag entry.
    assert_eq!(ctx.media.len(), 1);
    let images = collect_images(&doc);
    assert_eq!(images.len(), 2, "{images:?}");
    assert_eq!(images[0], images[1]);
    assert!(images[0].starts_with("media/"), "{images:?}");
    assert!(!images[0].contains("aaaa1111"));

    // Callout, toggle, property table, and checkboxes present.
    let callouts: Vec<Callout> = doc.blocks.iter().filter_map(Callout::from_block).collect();
    assert!(
        callouts.iter().any(|c| c.kind == CalloutKind::Tip),
        "{callouts:?}"
    );
    assert!(
        callouts
            .iter()
            .any(|c| c.collapse == CalloutCollapse::Closed
                && c.title.as_deref() == Some("Architecture Details")),
        "{callouts:?}"
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Table(t) if t.attr.has_class("notion-properties")))
    );
    let full_text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(
        full_text.contains('☒') && full_text.contains('☐'),
        "{full_text}"
    );
}

#[test]
fn notion_zip_rejects_path_traversal() {
    let mut evil_zip = make_zip(&[("xx/escape.md", b"# Evil\n")]);
    let mut at = 0;
    while let Some(found) = evil_zip[at..]
        .windows(12)
        .position(|window| window == b"xx/escape.md")
    {
        evil_zip[at + found..at + found + 3].copy_from_slice(b"../");
        at += found + 12;
    }
    let archive = weavon_archive::zip::Archive::open(&evil_zip, Default::default()).unwrap();
    assert!(archive.contains("../escape.md"));
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let err = read_notion(&evil_zip, &ReaderOptions::default(), &mut ctx);
    assert!(err.is_err(), "expected traversal error");
}

#[test]
fn notion_html_export_converts_callouts_toggles_todos_and_links() {
    let html = concat!(
        r#"<html><head><title>Design Doc</title><style>.page{color:black}</style></head><body>"#,
        r#"<article class="page"><header><div class="page-header-icon">📘</div>"#,
        r#"<h1 class="page-title">Design Doc</h1>"#,
        r#"<table class="properties"><tr><th>Author</th><td>Bob</td></tr></table></header>"#,
        r#"<div class="page-body">"#,
        r#"<figure class="callout"><div class="icon">⚠️</div><div>Watch out!</div></figure>"#,
        r#"<details><summary>More Info</summary><p>Expanded text.</p></details>"#,
        r#"<ul class="to-do-list"><li><div class="checkbox checkbox-on"></div><span>Done task</span></li>"#,
        r#"<li><div class="checkbox checkbox-off"></div><span>Open task</span></li></ul>"#,
        r#"<p><a href="Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9.html">Linked Spec</a></p>"#,
        r#"</div></article></body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(html.as_bytes(), &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();

    let callouts: Vec<Callout> = doc.blocks.iter().filter_map(Callout::from_block).collect();
    assert!(
        callouts.iter().any(|c| c.kind == CalloutKind::Warning),
        "{callouts:?}"
    );
    assert!(
        callouts
            .iter()
            .any(|c| c.collapse == CalloutCollapse::Closed
                && c.title.as_deref() == Some("More Info")),
        "{callouts:?}"
    );
    let links = collect_links(&doc);
    assert!(
        links
            .iter()
            .any(|u| u == "Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9.html"),
        "{links:?}"
    );
    let text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(text.contains('☒') && text.contains('☐'), "{text}");
}

#[test]
fn confluence_storage_xml_converts_macros_tasks_links_and_images() {
    let xml = concat!(
        r#"<h1>Release Notes</h1>"#,
        r#"<ac:structured-macro ac:name="toc"><ac:parameter ac:name="maxLevel">3</ac:parameter></ac:structured-macro>"#,
        r#"<ac:structured-macro ac:name="info"><ac:parameter ac:name="title">Heads Up</ac:parameter><ac:rich-text-body><p>Info body.</p></ac:rich-text-body></ac:structured-macro>"#,
        r#"<ac:structured-macro ac:name="warning"><ac:rich-text-body><p>Breaking change.</p></ac:rich-text-body></ac:structured-macro>"#,
        r#"<ac:structured-macro ac:name="code"><ac:parameter ac:name="language">rust</ac:parameter><ac:plain-text-body><![CDATA[fn main() { println!("hi"); }]]></ac:plain-text-body></ac:structured-macro>"#,
        r#"<ac:structured-macro ac:name="expand"><ac:parameter ac:name="title">Migration Steps</ac:parameter><ac:rich-text-body><p>Step one.</p></ac:rich-text-body></ac:structured-macro>"#,
        r#"<ac:task-list>"#,
        r#"<ac:task><ac:task-status>complete</ac:task-status><ac:task-body>Update Cargo.toml</ac:task-body></ac:task>"#,
        r#"<ac:task><ac:task-status>incomplete</ac:task-status><ac:task-body>Publish release</ac:task-body></ac:task>"#,
        r#"</ac:task-list>"#,
        r#"<p>Read <ac:link><ri:page ri:content-title="Architecture Guide"/><ac:plain-text-link-body><![CDATA[Arch Guide]]></ac:plain-text-link-body></ac:link> and <ac:link><ri:attachment ri:filename="report.pdf"/></ac:link>.</p>"#,
        r#"<p><ac:image ac:alt="System Diagram"><ri:attachment ri:filename="arch.png"/></ac:image></p>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_confluence(xml.as_bytes(), &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();

    let callouts: Vec<Callout> = doc.blocks.iter().filter_map(Callout::from_block).collect();
    assert!(
        callouts
            .iter()
            .any(|c| c.kind == CalloutKind::Info && c.title.as_deref() == Some("Heads Up")),
        "{callouts:?}"
    );
    assert!(
        callouts.iter().any(|c| c.kind == CalloutKind::Warning),
        "{callouts:?}"
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Div(d) if d.0.has_class("callout-warning")))
    );

    // Fenced code block with `rust` class.
    assert!(doc.blocks.iter().any(|b| matches!(
        b,
        Block::CodeBlock(cb) if cb.0.has_class("rust") && cb.1.contains("println!")
    )));

    // Expand titled Div.
    assert!(doc.blocks.iter().any(|b| matches!(
        b,
        Block::Div(d) if d.0.has_class("expand") && d.0.get("title") == Some("Migration Steps")
    )));

    // Task list markers.
    let text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(text.contains('☒') && text.contains('☐'), "{text}");

    // Links & image.
    let links = collect_links(&doc);
    assert!(
        links.iter().any(|u| u == "architecture-guide.html"),
        "{links:?}"
    );
    assert!(
        links.iter().any(|u| u == "attachments/report.pdf"),
        "{links:?}"
    );
    let images = collect_images(&doc);
    assert!(
        images.iter().any(|u| u == "attachments/arch.png"),
        "{images:?}"
    );
}

#[test]
fn confluence_html_export_strips_chrome_extracts_meta_and_maps_macros() {
    let html = concat!(
        r#"<html><head><title>Space : Runbook</title></head><body>"#,
        r#"<div id="page"><div id="main">"#,
        r#"<div id="breadcrumb-section"><ol id="breadcrumbs"><li>Space</li><li>Docs</li></ol></div>"#,
        r#"<h1 id="title-heading"><span id="title-text">Incident Runbook</span></h1>"#,
        r#"<div class="page-metadata">Created by Ada Lovelace, last modified by Grace Hopper on Mar 10, 2026</div>"#,
        r#"<div id="main-content">"#,
        r#"<div class="confluence-information-macro confluence-information-macro-tip">"#,
        r#"<span class="aui-icon aui-icon-small aui-iconfont-approve"></span>"#,
        r#"<div class="confluence-information-macro-body"><p>Check dashboards first.</p></div></div>"#,
        r#"<div class="code panel pdl"><div class="codeContent panelContent pdl">"#,
        r#"<pre class="syntaxhighlighter-pre" data-syntaxhighlighter-params="brush: python; gutter: false">print("ok")</pre>"#,
        r#"</div></div>"#,
        r#"<table class="confluenceTable"><tr><th class="confluenceTh">Service</th><th class="confluenceTh">Owner</th></tr>"#,
        r#"<tr><td class="confluenceTd">API</td><td class="confluenceTd">Core</td></tr></table>"#,
        r#"<p><span class="confluence-embedded-file-wrapper"><img class="confluence-embedded-image" src="attachments/flow.png" alt="Flow"/></span></p>"#,
        r#"</div>"#,
        r#"<div id="footer"><section class="footer-body"><p>Generated by Confluence</p></section></div>"#,
        r#"</div></div></body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_confluence(html.as_bytes(), &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();

    // Author & date populated in Meta, chrome stripped from body.
    assert_eq!(
        doc.meta
            .get("author")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("Ada Lovelace")
    );
    assert_eq!(
        doc.meta
            .get("date")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("Mar 10, 2026")
    );
    let text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(!text.contains("Generated by Confluence"), "{text}");
    assert!(!text.contains("Created by Ada Lovelace"), "{text}");

    // Tip callout Div, python CodeBlock, Table, and unwrapped Image.
    let callouts: Vec<Callout> = doc.blocks.iter().filter_map(Callout::from_block).collect();
    assert!(
        callouts.iter().any(|c| c.kind == CalloutKind::Tip),
        "{callouts:?}"
    );
    assert!(doc.blocks.iter().any(|b| matches!(
        b,
        Block::CodeBlock(cb) if cb.0.has_class("python") && cb.1.contains("print")
    )));
    assert!(doc.blocks.iter().any(|b| matches!(b, Block::Table(_))));
    let images = collect_images(&doc);
    assert!(
        images.iter().any(|u| u == "attachments/flow.png"),
        "{images:?}"
    );
    let _ = stringify(&[]);
}

#[test]
fn notion_and_confluence_are_native_only_formats() {
    for name in ["notion", "confluence"] {
        assert!(formats::native_reader_names().contains(&name));
        assert!(formats::is_native_only_format(name));
        assert!(formats::reader(name).is_none());
        assert!(formats::reader_with_mode(name, CompatMode::Pandoc3_14).is_none());
        assert!(matches!(
            formats::reader_with_mode(name, CompatMode::Native),
            Some(Reader::Binary(_))
        ));
    }
}

#[test]
fn zip_escaping_relative_image_urls_are_neutralized_with_warning() {
    let notion_zip = make_zip(&[(
        "Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
        b"# Spec\n\n![Leak](../secret.png)\n",
    )]);
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(&notion_zip, &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();
    let images = collect_images(&doc);
    assert_eq!(images, vec![""], "escaping image URL must be cleared");
    assert!(
        ctx.diagnostics()
            .iter()
            .any(|d| d.code == "unsafe-archive-image-path"),
        "expected warning diagnostic: {:?}",
        ctx.diagnostics()
    );

    let conf_zip = make_zip(&[(
        "index.html",
        br#"<html><body><h1>Home</h1><p><img src="../../etc/secret.png" alt="Leak"/></p></body></html>"#,
    )]);
    let mut conf_ctx = Context::pure().with_compat(CompatMode::Native);
    let conf_doc = read_confluence(&conf_zip, &ReaderOptions::default(), &mut conf_ctx)
        .ok()
        .unwrap_or_default();
    let conf_images = collect_images(&conf_doc);
    assert_eq!(conf_images, vec![""], "escaping image URL must be cleared");
    assert!(
        conf_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "unsafe-archive-image-path"),
        "expected warning diagnostic: {:?}",
        conf_ctx.diagnostics()
    );
}

#[test]
fn multi_archive_import_does_not_overwrite_colliding_media_keys() {
    let mut png_two = SAMPLE_PNG.to_vec();
    png_two.extend_from_slice(b"extra");

    let zip1 = make_zip(&[
        ("One.md", b"# One\n\n![Hero](hero.png)\n"),
        ("hero.png", SAMPLE_PNG),
    ]);
    let zip2 = make_zip(&[
        ("Two.md", b"# Two\n\n![Hero](hero.png)\n"),
        ("hero.png", &png_two),
    ]);

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc1 = read_notion(&zip1, &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();
    let doc2 = read_notion(&zip2, &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();

    assert_eq!(
        ctx.media.len(),
        2,
        "both distinct hero.png assets must exist"
    );
    let img1 = collect_images(&doc1);
    let img2 = collect_images(&doc2);
    assert_eq!(img1.len(), 1);
    assert_eq!(img2.len(), 1);
    assert_ne!(img1[0], img2[0], "second archive must get distinct key");
    assert_eq!(
        ctx.media
            .get(img1[0].as_str())
            .map(|m| m.contents.as_slice()),
        Some(SAMPLE_PNG)
    );
    assert_eq!(
        ctx.media
            .get(img2[0].as_str())
            .map(|m| m.contents.as_slice()),
        Some(png_two.as_slice())
    );
}

#[test]
fn notion_preserves_link_fragments_and_standalone_attachment_paths() {
    let zip = make_zip(&[
        (
            "Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
            b"# Spec\n\nSee [Setup](Guide%200123456789abcdef0123456789abcdef.md#Quick%20Start).\n",
        ),
        (
            "Guide 0123456789abcdef0123456789abcdef.md",
            b"# Guide\n\n## Quick Start\n\nBody.\n",
        ),
    ]);
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(&zip, &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();
    let links = collect_links(&doc);
    assert!(
        links.iter().any(|u| u == "#quick-start"),
        "expected fragment preserved: {links:?}"
    );

    // Standalone (non-ZIP) markdown must leave local attachment/image paths intact.
    let standalone_md = concat!(
        "# Standalone\n\n",
        "![Hero](Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Hero%20aaaa1111bbbb2222cccc3333dddd4444.png)\n\n",
        "[PDF](Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Report%20aaaa1111bbbb2222cccc3333dddd4444.pdf)\n\n",
        "[Other](Other%200123456789abcdef0123456789abcdef.md)\n",
    );
    let mut standalone_ctx = Context::pure().with_compat(CompatMode::Native);
    let standalone_doc = read_notion(
        standalone_md.as_bytes(),
        &ReaderOptions::default(),
        &mut standalone_ctx,
    )
    .ok()
    .unwrap_or_default();
    let imgs = collect_images(&standalone_doc);
    assert_eq!(
        imgs,
        vec!["Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Hero%20aaaa1111bbbb2222cccc3333dddd4444.png"]
    );
    let slinks = collect_links(&standalone_doc);
    assert!(
        slinks.iter().any(|u| u
            == "Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Report%20aaaa1111bbbb2222cccc3333dddd4444.pdf"),
        "standalone attachment link must stay intact: {slinks:?}"
    );
    assert!(
        slinks
            .iter()
            .any(|u| u == "Other%200123456789abcdef0123456789abcdef.md"),
        "standalone page link must preserve relative filename: {slinks:?}"
    );
}

#[test]
fn confluence_author_without_comma_and_zip_intra_page_links() {
    let html = concat!(
        r#"<html><body><div id="page"><div id="main">"#,
        r#"<h1 id="title-heading"><span id="title-text">Single Author</span></h1>"#,
        r#"<div class="page-metadata">Created by Alice on Mar 10, 2026</div>"#,
        r#"<div id="main-content"><p>Body.</p></div>"#,
        r#"</div></div></body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_confluence(html.as_bytes(), &ReaderOptions::default(), &mut ctx)
        .ok()
        .unwrap_or_default();
    assert_eq!(
        doc.meta
            .get("author")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("Alice")
    );
    assert_eq!(
        doc.meta
            .get("date")
            .map(|v| stringify_meta(v).into_string())
            .as_deref(),
        Some("Mar 10, 2026")
    );

    // Confluence ZIP intra-page HTML links rewrite to `#<page-slug>` anchors.
    let conf_zip = make_zip(&[
        (
            "index.html",
            br#"<html><body><h1>Space Home</h1><p>Read <a href="Architecture_12345.html">Architecture</a>.</p></body></html>"#,
        ),
        (
            "Architecture_12345.html",
            br#"<html><body><h1>Architecture Guide</h1><p>Details.</p></body></html>"#,
        ),
    ]);
    let mut zip_ctx = Context::pure().with_compat(CompatMode::Native);
    let zip_doc = read_confluence(&conf_zip, &ReaderOptions::default(), &mut zip_ctx)
        .ok()
        .unwrap_or_default();
    let links = collect_links(&zip_doc);
    assert!(
        links.iter().any(|u| u == "#architecture-guide"),
        "expected bundled page link rewritten to #architecture-guide: {links:?}"
    );
    assert!(
        zip_doc
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Header(h) if h.1.id == "architecture-guide")),
        "expected target page heading to carry matching anchor id"
    );
}

#[test]
fn confluence_html_wrapped_storage_macros_and_status_badge() {
    let html_with_macros = concat!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Macros</title></head><body>"#,
        r#"<p>Release state: <ac:structured-macro ac:name="status">"#,
        r#"<ac:parameter ac:name="colour">Green</ac:parameter>"#,
        r#"<ac:parameter ac:name="title">READY</ac:parameter>"#,
        r#"</ac:structured-macro></p>"#,
        r#"<ac:structured-macro ac:name="code">"#,
        r#"<ac:parameter ac:name="language">python</ac:parameter>"#,
        r#"<ac:plain-text-body><![CDATA[print("hi")]]></ac:plain-text-body>"#,
        r#"</ac:structured-macro>"#,
        r#"<br><p>After break.</p>"#,
        r#"</body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_confluence(
        html_with_macros.as_bytes(),
        &ReaderOptions::default(),
        &mut ctx,
    )
    .expect("read confluence");

    let code_block = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::CodeBlock(cb) => Some(cb),
            _ => None,
        })
        .expect("expected CodeBlock for python macro");
    assert!(code_block.0.has_class("python"), "{:?}", code_block.0);
    assert_eq!(code_block.1.as_str(), r#"print("hi")"#);

    let full_text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(!full_text.contains(r#"pythonprint("hi")"#), "{full_text}");
    assert!(full_text.contains("READY"), "{full_text}");

    let mut found_status_span = false;
    let mut check = doc.clone();
    walk_inlines_mut(&mut check, |inline| {
        if let Inline::Span(s) = inline
            && s.0.has_class("status")
            && s.0.has_class("status-green")
            && stringify(&s.1).as_str() == "READY"
        {
            found_status_span = true;
        }
    });
    assert!(found_status_span, "expected status badge span in {doc:?}");
}

#[test]
fn notion_html_strips_empty_callout_divs_and_todo_children_wrappers() {
    let html = concat!(
        r#"<!DOCTYPE html><html><body><article class="page"><div class="page-body">"#,
        r#"<figure class="callout"><div style="font-size:1.5em"><span class="icon">💡</span></div>"#,
        r#"<div style="width:100%"><p>Keep it simple.</p></div></figure>"#,
        r#"<ul class="to-do-list">"#,
        r#"<li><div class="checkbox checkbox-on"></div><span class="to-do-children-checked">Done item</span><div class="to-do-children-unchecked"></div></li>"#,
        r#"<li><div class="checkbox checkbox-off"></div><span class="to-do-children-unchecked">Open item</span></li>"#,
        r#"</ul>"#,
        r#"<p><a href="Second%20page%200123456789abcdef0123456789abcdef.md">Second page</a></p>"#,
        r#"</div></article></body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(html.as_bytes(), &ReaderOptions::default(), &mut ctx).expect("read");

    let callout = doc
        .blocks
        .iter()
        .find_map(Callout::from_block)
        .expect("expected callout");
    assert_eq!(callout.kind, CalloutKind::Tip);
    assert!(
        !callout
            .body
            .iter()
            .any(|b| matches!(b, Block::Div(d) if d.0.id.is_empty() && d.0.classes.is_empty())),
        "callout must not contain empty/plain wrapper divs: {:?}",
        callout.body
    );

    let mut has_todo_span = false;
    let mut check = doc.clone();
    walk_inlines_mut(&mut check, |inline| {
        if let Inline::Span(s) = inline
            && (s.0.has_class("to-do-children-checked")
                || s.0.has_class("to-do-children-unchecked"))
        {
            has_todo_span = true;
        }
    });
    assert!(
        !has_todo_span,
        "to-do-children-* span wrappers must be unwrapped"
    );

    let links = collect_links(&doc);
    assert_eq!(
        links,
        vec!["Second%20page%200123456789abcdef0123456789abcdef.md"]
    );
}

#[test]
fn confluence_unclosed_angle_brackets_stay_linear_time() {
    let mut input = String::with_capacity(100_032);
    input.push_str("<p>");
    for _ in 0..50_000 {
        input.push_str("<a");
    }
    let start = std::time::Instant::now();
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let _ = read_confluence(input.as_bytes(), &ReaderOptions::default(), &mut ctx);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            start.elapsed().as_secs() < 5,
            "50,000 unclosed `<` tags took too long: {:?}",
            start.elapsed()
        );
    }

    // Thousands of unclosed `<a` tokens followed by a quoted `>` must also stay linear time.
    let mut quoted_gt_input = String::with_capacity(100_064);
    quoted_gt_input.push_str("<p>");
    for _ in 0..50_000 {
        quoted_gt_input.push_str("<a");
    }
    quoted_gt_input.push_str(" title=\">");
    let start_quoted = std::time::Instant::now();
    let mut ctx_quoted = Context::pure().with_compat(CompatMode::Native);
    let _ = read_confluence(
        quoted_gt_input.as_bytes(),
        &ReaderOptions::default(),
        &mut ctx_quoted,
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            start_quoted.elapsed().as_secs() < 5,
            "50,000 unclosed `<` tags before a quoted `>` took too long: {:?}",
            start_quoted.elapsed()
        );
    }
}

#[test]
fn confluence_tagsoup_fallback_preserves_status_macro_title() {
    let html = concat!(
        r#"<input disabled>"#,
        r#"<p>Release: <ac:structured-macro ac:name="status">"#,
        r#"<ac:parameter ac:name="colour">Green</ac:parameter>"#,
        r#"<ac:parameter ac:name="title">Approved</ac:parameter>"#,
        r#"</ac:structured-macro></p>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_confluence(html.as_bytes(), &ReaderOptions::default(), &mut ctx).expect("read");
    let text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(text.contains("Approved"), "lost status title: {text}");
    let mut found_status_span = false;
    let mut check = doc.clone();
    walk_inlines_mut(&mut check, |inline| {
        if let Inline::Span(s) = inline
            && s.0.has_class("status")
            && s.0.has_class("status-green")
            && weavon_core::shared::stringify(&s.1).as_str() == "Approved"
        {
            found_status_span = true;
        }
    });
    assert!(found_status_span, "expected status badge span in {doc:?}");
}

#[test]
fn notion_html_cleans_callout_wrapper_divs_inside_table_cells() {
    let html = concat!(
        r#"<!DOCTYPE html><html><body><article class="page"><div class="page-body">"#,
        r#"<table><tbody><tr><td>"#,
        r#"<figure class="callout"><div style="font-size:1.5em"><span class="icon">💡</span></div>"#,
        r#"<div style="width:100%"><p>Inside cell.</p></div></figure>"#,
        r#"</td></tr></tbody></table>"#,
        r#"</div></article></body></html>"#,
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let doc = read_notion(html.as_bytes(), &ReaderOptions::default(), &mut ctx).expect("read");
    let table = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .expect("expected table");
    let cell_blocks = &table.bodies[0].body[0].cells[0].content;
    let callout = cell_blocks
        .iter()
        .find_map(Callout::from_block)
        .expect("expected callout in table cell");
    assert_eq!(callout.kind, CalloutKind::Tip);
    assert!(
        !callout
            .body
            .iter()
            .any(|b| matches!(b, Block::Div(d) if d.0.id.is_empty() && d.0.classes.is_empty())),
        "callout inside table cell must not contain plain wrapper divs: {:?}",
        callout.body
    );
}
