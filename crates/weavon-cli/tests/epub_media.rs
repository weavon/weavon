//! An EPUB file holds each local resource of the book. In compat mode the
//! media files take <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> numbers, names and tags.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fs;
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x04\0\0\0\x02\x08\x02\0\0\0";

const BOOK: &str = r#"---
title: T ![](a.png)
---

# One

<video poster="b.png" src="c.png"></video>

<embed src="d.png">

# Two

Text ![](noext) note[^1] <img src='e.png' alt=x&y> <img data-src="a.png" src=""> ![](b.png){poster=e.png} $1.png$ ![](a.yaml)

[^1]: ![](d.png)
"#;

fn epub(mode: &str) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("weavon-epub-media-{mode}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for name in [
        "a.png", "b.png", "c.png", "d.png", "e.png", "noext", "w1.png", "a.yaml",
    ] {
        fs::write(dir.join(name), PNG).unwrap();
    }
    fs::write(dir.join("in.md"), BOOK).unwrap();
    let out = Command::new(WEAVON)
        .args([mode, "in.md", "--webtex=w", "-o", "out.epub"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(dir.join("out.epub")).unwrap();
    let _ = fs::remove_dir_all(&dir);
    bytes
}

fn text(book: &[u8], name: &str) -> String {
    let mut archive = Archive::open(book, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(name).unwrap().unwrap()).unwrap()
}

#[test]
fn compat_media_take_pandoc_numbers_names_and_tags() {
    let book = epub("--compat=pandoc-3.14");
    let title = text(&book, "EPUB/text/title_page.xhtml");
    assert!(
        title.contains(r#"T <img src="../media/file0.png" alt="" />"#),
        "{title}"
    );
    let one = text(&book, "EPUB/text/ch001.xhtml");
    for tag in [
        r#"<video src="../media/file7.png" poster="../media/file4.png">"#,
        r#"<embed src="d.png">"#,
    ] {
        assert!(one.contains(tag), "{tag}\n{one}");
    }
    let two = text(&book, "EPUB/text/ch002.xhtml");
    for tag in [
        r#"Text <img src="../media/file1" alt="" />"#,
        r#"<img alt="x&amp;y" src="../media/file3.png">"#,
        r#"<img data-src="a.png">"#,
        r#"<img src="../media/file4.png" poster="e.png" alt="" />"#,
        r#"<span class="math inline"><img src="../media/file5.png" alt="1.png" /></span>"#,
        r#"<img src="../media/file6.yaml" alt="" />"#,
        r#"<p><img src="../media/file2.png" alt="" /></p>"#,
    ] {
        assert!(two.contains(tag), "{tag}\n{two}");
    }
    let package = text(&book, "EPUB/content.opf");
    for item in [
        r#"<item id="file0_png" href="media/file0.png" media-type="image/png" />"#,
        r#"<item id="file1" href="media/file1" media-type="application/octet-stream" />"#,
        r#"<item id="file6_yaml" href="media/file6.yaml" media-type="application/octet-stream" />"#,
        r#"<item id="file7_png" href="media/file7.png" media-type="image/png" />"#,
    ] {
        assert!(package.contains(item), "{item}\n{package}");
    }
}

#[test]
fn a_native_epub_holds_each_local_resource() {
    let book = epub("--from=markdown");
    let title = text(&book, "EPUB/text/title_page.xhtml");
    assert!(title.contains(r#"src="../media/file0.png""#), "{title}");
    let one = text(&book, "EPUB/text/ch001.xhtml");
    assert!(
        one.contains(r#"<video src="../media/file7.png" poster="../media/file4.png">"#)
            && !one.contains(r#""d.png""#),
        "{one}"
    );
    let two = text(&book, "EPUB/text/ch002.xhtml");
    assert!(
        two.contains(r#"<img src="../media/file1.png" alt="" />"#),
        "{two}"
    );
}

#[test]
fn a_native_epub_keeps_the_poster_of_a_video_only() {
    let two = text(&epub("--to=epub3"), "EPUB/text/ch002.xhtml");
    assert!(
        two.contains(r#"<img src="../media/file4.png" alt="" />"#) && !two.contains("poster"),
        "{two}"
    );
}

fn chapter_item(mode: &str) -> String {
    let dir =
        std::env::temp_dir().join(format!("weavon-epub-script-{mode}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("in.md"), "a\n\n<script>x()</script>\n").unwrap();
    let out = Command::new(WEAVON)
        .args([mode, "in.md", "-o", "out.epub"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let package = text(&fs::read(dir.join("out.epub")).unwrap(), "EPUB/content.opf");
    let _ = fs::remove_dir_all(&dir);
    package
        .lines()
        .find(|line| line.contains(r#"id="ch001_xhtml""#))
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn only_a_native_chapter_with_a_script_is_scripted() {
    assert_eq!(
        chapter_item("--compat=pandoc-3.14"),
        r#"<item id="ch001_xhtml" href="text/ch001.xhtml" media-type="application/xhtml+xml" />"#
    );
    assert!(chapter_item("--from=markdown").contains(r#"properties="scripted""#));
}
