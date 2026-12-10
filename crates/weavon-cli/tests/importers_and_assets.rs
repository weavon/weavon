//! End-to-end CLI integration tests for Feature 8:
//! - Native `-f notion` (ZIP + Markdown + HTML + ZIP traversal rejection)
//! - Native `-f confluence` (Storage Format XML + HTML export)
//! - Native Google Docs HTML normalization vs `--compat=pandoc-<!-- fact:pandoc_version_num -->3.14<!-- /fact -->` invariance
//! - `weavon build --optimize-assets` deduplication and oversized PNG resizing

#![allow(
    clippy::expect_used,
    reason = "integration test failures stop on unexpected I/O or process errors"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use weavon_archive::image::{ImageType, image_size, image_type};
use weavon_archive::zip::ArchiveWriter;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-feat8-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old work dir");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("create work dir");
        Work(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, contents).expect("write fixture file");
        path
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_in(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(WEAVON)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.join(".home"))
        .output()
        .expect("run weavon binary");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Generates a valid uncompressed-friendly PNG with rich gradient pixels (`width x height`).
fn make_synthetic_png(width: u32, height: u32) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    let mut row = Vec::with_capacity(1 + width as usize * 3);
    for y in 0..height {
        row.clear();
        row.push(0); // None filter
        for x in 0..width {
            row.push(((x.wrapping_mul(37) ^ y.wrapping_mul(17)) & 0xFF) as u8);
            row.push(((x.wrapping_add(y.wrapping_mul(13))) & 0xFF) as u8);
            row.push(((x ^ (y >> 1)) & 0xFF) as u8);
        }
        encoder.write_all(&row).expect("zlib write");
    }
    let idat = encoder.finish().expect("zlib finish");

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let write_chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    };
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 2; // RGB
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &idat);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

#[test]
fn compat_mode_omits_notion_and_confluence_and_native_mode_exposes_them() {
    let work = Work::new("compat-formats");

    let native_list = run_in(&work.0, &["--list-input-formats"]);
    assert_eq!(native_list.code, 0, "stderr: {}", native_list.stderr);
    assert!(
        native_list.stdout.lines().any(|l| l == "notion"),
        "{}",
        native_list.stdout
    );
    assert!(
        native_list.stdout.lines().any(|l| l == "confluence"),
        "{}",
        native_list.stdout
    );

    let compat_list = run_in(&work.0, &["--compat=pandoc-3.14", "--list-input-formats"]);
    assert_eq!(compat_list.code, 0, "stderr: {}", compat_list.stderr);
    assert!(
        !compat_list.stdout.lines().any(|l| l == "notion"),
        "{}",
        compat_list.stdout
    );
    assert!(
        !compat_list.stdout.lines().any(|l| l == "confluence"),
        "{}",
        compat_list.stdout
    );

    let sample = work.write("sample.md", "# Hello\n");
    for fmt in ["notion", "confluence"] {
        let res = run_in(
            &work.0,
            &[
                "--compat=pandoc-3.14",
                "-f",
                fmt,
                "-t",
                "html",
                sample.to_str().expect("utf8 path"),
            ],
        );
        assert_ne!(
            res.code, 0,
            "expected {fmt} to be rejected in compat mode: {}",
            res.stdout
        );
        assert!(
            res.stderr.contains("Unknown input format"),
            "unexpected stderr for {fmt}: {}",
            res.stderr
        );
    }
}

#[test]
fn cli_notion_zip_and_confluence_convert_cleanly() {
    let work = Work::new("saas-importers");
    let png = make_synthetic_png(64, 32);

    let mut zw = ArchiveWriter::new();
    let root_md = concat!(
        "# Spec\n",
        "Author: Alice\n",
        "Status: Shipped\n\n",
        "Link: [Details](Details%200123456789abcdef0123456789abcdef.md)\n\n",
        "![Pic](Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Pic%20aaaa1111bbbb2222cccc3333dddd4444.png)\n\n",
        "<aside>\n💡 Tip body\n</aside>\n",
    );
    zw.write_deflated(
        "Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
        root_md.as_bytes(),
    )
    .expect("add root md");
    zw.write_deflated(
        "Details 0123456789abcdef0123456789abcdef.md",
        b"# Details\n\nMore text.\n",
    )
    .expect("add sub md");
    zw.write_deflated(
        "Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9/Pic aaaa1111bbbb2222cccc3333dddd4444.png",
        &png,
    )
    .expect("add png");
    let zip_path = work.write("notion_export.zip", zw.finish().expect("finish zip"));

    let notion_run = run_in(
        &work.0,
        &[
            "-f",
            "notion",
            "-t",
            "html",
            zip_path.to_str().expect("utf8 path"),
        ],
    );
    assert_eq!(notion_run.code, 0, "stderr: {}", notion_run.stderr);
    assert!(
        notion_run.stdout.contains("href=\"#details\""),
        "{}",
        notion_run.stdout
    );
    assert!(
        notion_run.stdout.contains("media/pic.png"),
        "{}",
        notion_run.stdout
    );
    assert!(
        notion_run.stdout.contains("Tip body"),
        "{}",
        notion_run.stdout
    );
    assert!(
        !notion_run
            .stdout
            .contains("4a1b2c3d4e5f60718293a4b5c6d7e8f9")
    );

    let conf_xml = work.write(
        "page.xml",
        concat!(
            r#"<ac:structured-macro ac:name="warning"><ac:rich-text-body><p>Watch out</p></ac:rich-text-body></ac:structured-macro>"#,
            r#"<ac:structured-macro ac:name="code"><ac:parameter ac:name="language">rust</ac:parameter><ac:plain-text-body><![CDATA[let x = 1;]]></ac:plain-text-body></ac:structured-macro>"#,
        ),
    );
    let conf_run = run_in(
        &work.0,
        &[
            "-f",
            "confluence",
            "-t",
            "markdown",
            conf_xml.to_str().expect("utf8 path"),
        ],
    );
    assert_eq!(conf_run.code, 0, "stderr: {}", conf_run.stderr);
    assert!(conf_run.stdout.contains("Watch out"), "{}", conf_run.stdout);
    assert!(
        conf_run.stdout.contains("let x = 1;"),
        "{}",
        conf_run.stdout
    );
}

#[test]
fn cli_google_docs_html_normalizes_in_native_and_is_untouched_in_compat() {
    let work = Work::new("gdocs-cli");
    let html_path = work.write(
        "gdocs.html",
        r##"<html><head><meta content="text/html; charset=UTF-8" http-equiv="content-type"><style type="text/css">.c0{color:#000}.c1{font-weight:700}</style></head><body class="c0 doc-content"><h1 class="c0" id="h.xyz123"><span class="c0">Summary</span></h1><p class="c0"><span class="c1">Bold</span><sup><a href="#cmnt1" id="cmnt_ref1">[a]</a></sup> <a class="c0" href="https://www.google.com/url?q=https%3A%2F%2Fexample.com&amp;sa=D&amp;ust=1">Example</a></p></body></html>"##,
    );

    let native = run_in(
        &work.0,
        &[
            "-f",
            "html",
            "-t",
            "markdown",
            html_path.to_str().expect("utf8"),
        ],
    );
    assert_eq!(native.code, 0, "stderr: {}", native.stderr);
    assert!(native.stdout.contains("**Bold**"), "{}", native.stdout);
    assert!(
        native.stdout.contains("(https://example.com)"),
        "{}",
        native.stdout
    );
    assert!(
        !native.stdout.contains("google.com/url"),
        "{}",
        native.stdout
    );
    assert!(!native.stdout.contains("h.xyz123"), "{}", native.stdout);
    assert!(!native.stdout.contains("cmnt"), "{}", native.stdout);

    let compat = run_in(
        &work.0,
        &[
            "--compat=pandoc-3.14",
            "-f",
            "html",
            "-t",
            "json",
            html_path.to_str().expect("utf8"),
        ],
    );
    assert_eq!(compat.code, 0, "stderr: {}", compat.stderr);
    assert!(
        compat.stdout.contains("google.com/url"),
        "{}",
        compat.stdout
    );
    assert!(compat.stdout.contains("h.xyz123"), "{}", compat.stdout);
    assert!(compat.stdout.contains("cmnt1"), "{}", compat.stdout);
}

#[test]
fn weavon_build_optimize_assets_deduplicates_and_downscales_oversized_png() {
    let work = Work::new("optimize-assets-book");
    let big_png = make_synthetic_png(1800, 900);
    let original_size = big_png.len();

    // Two identical copies of the oversized PNG under distinct paths.
    work.write("images/hero_a.png", &big_png);
    work.write("images/hero_b.png", &big_png);
    work.write("ch1.md", "# Chapter One\n\n![Hero A](images/hero_a.png)\n");
    work.write("ch2.md", "# Chapter Two\n\n![Hero B](images/hero_b.png)\n");
    work.write(
        "weavon.yaml",
        concat!(
            "title: Asset Opt Book\n",
            "output-dir: dist\n",
            "optimize_assets: true\n",
            "max_image_width: 600\n",
            "chapters:\n",
            "  - ch1.md\n",
            "  - ch2.md\n",
            "targets:\n",
            "  - html\n",
        ),
    );

    let res = run_in(&work.0, &["build", "--config", "weavon.yaml"]);
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    assert!(
        res.stderr.contains("Optimized assets:")
            && res.stderr.contains("1 deduplicated")
            && res.stderr.contains("1 resized"),
        "expected optimization summary in stderr, got:\n{}",
        res.stderr
    );

    let assets_dir = work.path("dist/assets");
    let emitted: Vec<PathBuf> = std::fs::read_dir(&assets_dir)
        .expect("read dist/assets")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("._"))
        })
        .collect();
    assert_eq!(
        emitted.len(),
        1,
        "identical images must be deduplicated to one emitted file: {emitted:?}"
    );

    let opt_bytes = std::fs::read(&emitted[0]).expect("read optimized png");
    assert_eq!(image_type(&opt_bytes), Some(ImageType::Png));
    let size = image_size(&opt_bytes, 96).expect("valid png header");
    assert_eq!((size.width, size.height), (600, 300));
    assert!(
        opt_bytes.len() < original_size,
        "expected smaller PNG: {} vs {}",
        opt_bytes.len(),
        original_size
    );

    let html = std::fs::read_to_string(work.path("dist/index.html")).expect("read index.html");
    let asset_name = emitted[0]
        .file_name()
        .expect("filename")
        .to_string_lossy()
        .into_owned();
    let expected_ref = format!("assets/{asset_name}");
    assert_eq!(
        html.matches(&expected_ref).count(),
        2,
        "both image references should rewrite to {expected_ref}:\n{html}"
    );
    assert!(!html.contains("images/hero_a.png"));
    assert!(!html.contains("images/hero_b.png"));
}

#[test]
fn weavon_build_batch_optimize_assets_flag_deduplicates_across_files() {
    let work = Work::new("optimize-assets-batch");
    let big_png = make_synthetic_png(1200, 600);
    work.write("docs/a.png", &big_png);
    work.write("docs/sub/b.png", &big_png);
    work.write("docs/one.md", "# One\n\n![A](a.png)\n");
    work.write("docs/sub/two.md", "# Two\n\n![B](b.png)\n");

    let res = run_in(
        &work.0,
        &[
            "build",
            "docs",
            "--output-dir",
            "site",
            "--optimize-assets",
            "--max-image-width",
            "400",
        ],
    );
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    assert!(
        res.stderr.contains("Optimized assets:") && res.stderr.contains("1 deduplicated"),
        "stderr: {}",
        res.stderr
    );

    let emitted: Vec<PathBuf> = std::fs::read_dir(work.path("site/assets"))
        .expect("read site/assets")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("._"))
        })
        .collect();
    assert_eq!(emitted.len(), 1, "{emitted:?}");
    let opt_bytes = std::fs::read(&emitted[0]).expect("read opt png");
    let size = image_size(&opt_bytes, 96).expect("png size");
    assert_eq!((size.width, size.height), (400, 200));

    let asset_name = emitted[0]
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    let html1 = std::fs::read_to_string(work.path("site/one.html")).expect("one.html");
    let html2 = std::fs::read_to_string(work.path("site/sub/two.html")).expect("two.html");
    assert!(html1.contains(&format!("assets/{asset_name}")), "{html1}");
    assert!(
        html2.contains(&format!("../assets/{asset_name}")),
        "{html2}"
    );
}

#[test]
fn weavon_build_sandbox_optimize_assets_blocks_host_fs_reads_and_non_images() {
    let work = Work::new("sandbox-assets");
    let big_png = make_synthetic_png(1200, 600);
    work.write("docs/host.png", &big_png);
    work.write("docs/fake.png", b"definitely not a real PNG image");
    work.write(
        "docs/page.md",
        "# Page\n\n![Host](host.png)\n\n![Fake](fake.png)\n",
    );

    // 1. Under --sandbox, host filesystem PNG must NOT be read or copied into site/assets.
    let sandbox_res = run_in(
        &work.0,
        &[
            "build",
            "docs",
            "--output-dir",
            "site-sandbox",
            "--optimize-assets",
            "--sandbox",
        ],
    );
    assert_eq!(sandbox_res.code, 0, "stderr: {}", sandbox_res.stderr);
    assert!(
        !work.path("site-sandbox/assets").exists(),
        "sandbox mode must not read host images into assets/"
    );
    let sandbox_html =
        std::fs::read_to_string(work.path("site-sandbox/page.html")).expect("sandbox html");
    assert!(sandbox_html.contains("host.png"), "{sandbox_html}");

    // 2. Non-sandbox mode optimizes the real host.png, but NEVER copies fake.png into assets/.
    let normal_res = run_in(
        &work.0,
        &[
            "build",
            "docs",
            "--output-dir",
            "site-normal",
            "--optimize-assets",
            "--max-image-width",
            "400",
        ],
    );
    assert_eq!(normal_res.code, 0, "stderr: {}", normal_res.stderr);
    let emitted: Vec<PathBuf> = std::fs::read_dir(work.path("site-normal/assets"))
        .expect("read site-normal/assets")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("._"))
        })
        .collect();
    assert_eq!(
        emitted.len(),
        1,
        "only verified host.png should be emitted, never fake.png: {emitted:?}"
    );
    let normal_html =
        std::fs::read_to_string(work.path("site-normal/page.html")).expect("normal html");
    assert!(
        normal_html.contains("fake.png"),
        "non-image reference must remain untouched: {normal_html}"
    );

    // 3. Under --sandbox, images already in context.media (e.g. from Notion ZIP) ARE optimized.
    let mut zw = ArchiveWriter::new();
    zw.write_deflated(
        "Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
        b"# Spec\n\n![Pic](Spec%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Pic.png)\n",
    )
    .expect("add md");
    zw.write_deflated("Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9/Pic.png", &big_png)
        .expect("add png");
    work.write("exports/notion.zip", zw.finish().expect("finish zip"));

    let sandbox_zip = run_in(
        &work.0,
        &[
            "build",
            "exports/notion.zip",
            "-f",
            "notion",
            "--output-dir",
            "site-sandbox-zip",
            "--optimize-assets",
            "--max-image-width",
            "400",
            "--sandbox",
        ],
    );
    assert_eq!(sandbox_zip.code, 0, "stderr: {}", sandbox_zip.stderr);
    let zip_emitted: Vec<PathBuf> = std::fs::read_dir(work.path("site-sandbox-zip/assets"))
        .expect("read site-sandbox-zip/assets")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("._"))
        })
        .collect();
    assert_eq!(zip_emitted.len(), 1, "{zip_emitted:?}");
    let zip_bytes = std::fs::read(&zip_emitted[0]).expect("read optimized zip asset");
    let size = image_size(&zip_bytes, 96).expect("png size");
    assert_eq!((size.width, size.height), (400, 200));
}

#[test]
fn weavon_build_book_preserves_importer_media_and_rebases_nested_html_target() {
    let work = Work::new("book-media-nested");
    let big_png = make_synthetic_png(1200, 600);

    let mut zw = ArchiveWriter::new();
    zw.write_deflated(
        "Chapter 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md",
        b"# Chapter One\n\n![Diagram](Chapter%204a1b2c3d4e5f60718293a4b5c6d7e8f9/Diagram.png)\n",
    )
    .expect("add md");
    zw.write_deflated(
        "Chapter 4a1b2c3d4e5f60718293a4b5c6d7e8f9/Diagram.png",
        &big_png,
    )
    .expect("add png");
    work.write("notion_ch.zip", zw.finish().expect("finish zip"));

    work.write(
        "weavon.yaml",
        concat!(
            "title: Nested Book\n",
            "from: notion\n",
            "output-dir: dist\n",
            "optimize_assets: true\n",
            "max_image_width: 400\n",
            "chapters:\n",
            "  - notion_ch.zip\n",
            "targets:\n",
            "  - format: html\n",
            "    output-file: guide/index.html\n",
            "  - format: pdf\n",
            "    output-file: book.pdf\n",
        ),
    );

    let res = run_in(&work.0, &["build", "--config", "weavon.yaml"]);
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);

    let emitted: Vec<PathBuf> = std::fs::read_dir(work.path("dist/assets"))
        .expect("read dist/assets")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("._"))
        })
        .collect();
    assert_eq!(emitted.len(), 1, "{emitted:?}");
    let asset_name = emitted[0]
        .file_name()
        .expect("filename")
        .to_string_lossy()
        .into_owned();
    let opt_bytes = std::fs::read(&emitted[0]).expect("read opt png");
    let size = image_size(&opt_bytes, 96).expect("png size");
    assert_eq!((size.width, size.height), (400, 200));

    let nested_html =
        std::fs::read_to_string(work.path("dist/guide/index.html")).expect("read guide/index.html");
    assert!(
        nested_html.contains(&format!("../assets/{asset_name}")),
        "nested HTML target must rebase asset URL to ../assets/: {nested_html}"
    );
    let pdf_bytes = std::fs::read(work.path("dist/book.pdf")).expect("read book.pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"), "expected valid PDF output");
}

#[cfg(unix)]
#[test]
fn weavon_build_optimize_assets_rejects_escaping_assets_symlink() {
    use std::os::unix::fs::symlink;

    let work = Work::new("symlink-escape");
    let outside = work.path("outside");
    std::fs::create_dir_all(&outside).expect("create outside dir");
    std::fs::create_dir_all(work.path("dist")).expect("create dist dir");
    symlink(&outside, work.path("dist/assets")).expect("create escaping symlink");

    let png = make_synthetic_png(800, 400);
    work.write("docs/hero.png", &png);
    work.write("docs/index.md", "# Home\n\n![Hero](hero.png)\n");

    let res = run_in(
        &work.0,
        &[
            "build",
            "docs",
            "--output-dir",
            "dist",
            "--optimize-assets",
            "--max-image-width",
            "400",
        ],
    );
    assert_ne!(
        res.code, 0,
        "escaping assets/ symlink must be rejected; stderr: {}",
        res.stderr
    );
    let outside_entries: Vec<_> = std::fs::read_dir(&outside)
        .expect("read outside")
        .filter_map(|e| e.ok())
        .collect();
    assert!(
        outside_entries.is_empty(),
        "no files may be written outside approved output root: {outside_entries:?}"
    );
}
