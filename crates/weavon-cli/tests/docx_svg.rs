//! The DOCX writer keeps each SVG image as an SVG part with a PNG copy for
//! readers that cannot draw SVG. Compat mode makes the copy with
//! `rsvg-convert`, as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits};

mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
const FAKE_RSVG: &str = r#"echo "$@" >> "$ARGS"
input=$(cat)
case "$input" in
*'<svg'*) printf '\211PNG\r\n\032\nfake' ;;
*) echo "Error reading SVG stdin: not an SVG" >&2; exit 1 ;;
esac
"#;

struct Run {
    stderr: String,
    document: String,
    rels: String,
    media: Vec<String>,
    args: String,
}

fn run(label: &str, mode: &str, with_rsvg: bool, markdown: &str) -> Run {
    let dir = std::env::temp_dir().join(format!("weavon-docx-svg-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    if with_rsvg {
        let rsvg = tools.join("rsvg-convert");
        fs::write(&rsvg, tool_path::sh_script(FAKE_RSVG)).unwrap();
        fs::set_permissions(&rsvg, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for name in ["a.svg", "z.svg"] {
        fs::write(dir.join(name), SVG).unwrap();
    }
    fs::write(dir.join("bad.svg"), "not svg").unwrap();
    fs::write(dir.join("in.md"), markdown).unwrap();
    let out = Command::new(WEAVON)
        .args([mode, "in.md", "-o", "out.docx"])
        .current_dir(&dir)
        .env("PATH", tool_path::with_tools(&tools, &["cat"]))
        .env("ARGS", dir.join("args.txt"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(dir.join("out.docx")).unwrap();
    let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let mut part = |name: &str| String::from_utf8(archive.read(name).unwrap().unwrap()).unwrap();
    let document = part("word/document.xml");
    let rels = part("word/_rels/document.xml.rels");
    let media = archive
        .entry_names()
        .into_iter()
        .filter(|name| name.starts_with("word/media/"))
        .map(str::to_owned)
        .collect();
    let args = fs::read_to_string(dir.join("args.txt")).unwrap_or_default();
    let run = Run {
        stderr: String::from_utf8(out.stderr).unwrap(),
        document,
        rels,
        media,
        args,
    };
    let _ = fs::remove_dir_all(Path::new(&dir));
    run
}

fn blip(png: Option<u32>, svg: u32) -> String {
    let embed = png
        .map(|id| format!(r#" r:embed="rId{id}""#))
        .unwrap_or_default();
    format!(
        r#"<a:blip{embed}><a:extLst><a:ext uri="{{28A0092B-C50C-407E-A947-70E740481C1C}}"><a14:useLocalDpi xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" val="0" /></a:ext><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rId{svg}" /></a:ext></a:extLst></a:blip>"#
    )
}

const BOOK: &str = "![](z.svg)\n\n![](bad.svg)\n\n![](missing.png)\n\n![](a.svg)\n\n![](z.svg)\n";

#[test]
fn compat_writes_a_png_copy_of_each_svg_with_rsvg_convert() {
    let run = run("compat", "--compat=pandoc-3.14", true, BOOK);
    assert_eq!(
        run.stderr,
        concat!(
            "[WARNING] Could not fetch resource missing.png: replacing image with description\n",
            "Error reading SVG stdin: not an SVG\n",
            "[WARNING] Could not convert image bad.svg: \"conversion from SVG failed\"\n",
        )
    );
    assert_eq!(run.args, "-f png -a --dpi-x 96 --dpi-y 96\n".repeat(3));
    for (png, svg) in [(Some(12), 9), (None, 13), (Some(19), 16), (Some(22), 9)] {
        assert!(
            run.document.contains(&blip(png, svg)),
            "{png:?} {svg}\n{}",
            run.document
        );
    }
    assert!(
        run.rels.contains(r#"Id="rId12" Target="media/rId12.png""#),
        "{}",
        run.rels
    );
    assert_eq!(
        run.media,
        [
            "word/media/rId16.svg",
            "word/media/rId13.svg",
            "word/media/rId12.png",
            "word/media/rId19.png",
            "word/media/rId22.png",
            "word/media/rId9.svg",
        ]
    );
}

#[test]
fn compat_warns_in_path_order_without_rsvg_convert() {
    let run = run("norsvg", "--compat=pandoc-3.14", false, BOOK);
    let missing = r#"\"check that rsvg-convert is in path.\nrsvg-convert: createProcess: posix_spawnp: does not exist (No such file or directory)\""#;
    let missing = missing.replace(r#"\""#, "\"");
    assert_eq!(
        run.stderr,
        format!(
            "[WARNING] Could not fetch resource missing.png: replacing image with description\n\
             [WARNING] Could not convert image a.svg: {missing}\n\
             [WARNING] Could not convert image bad.svg: {missing}\n\
             [WARNING] Could not convert image z.svg: {missing}\n"
        )
    );
    assert!(run.document.contains(&blip(None, 9)), "{}", run.document);
}

#[test]
fn native_keeps_the_svg_and_adds_one_png_copy() {
    let run = run("native", "--from=markdown", false, BOOK);
    assert_eq!(
        run.media
            .iter()
            .filter(|name| name.ends_with(".svg"))
            .count(),
        3
    );
    assert_eq!(
        run.media
            .iter()
            .filter(|name| name.ends_with(".png"))
            .count(),
        2
    );
    assert!(
        run.document.contains(r#"<asvg:svgBlip"#),
        "{}",
        run.document
    );
    assert!(
        !run.document.contains("<a:blip r:embed=\"rId9\" />"),
        "{}",
        run.document
    );
    assert!(
        run.stderr
            .contains("[WARNING] Could not convert image bad.svg: "),
        "{}",
        run.stderr
    );
}
