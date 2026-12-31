//! `weavon diff` keeps the images of both inputs in a redline, and a text
//! diff keeps the image paths of the inputs.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fs;
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

fn one_pixel_gif(rgb: [u8; 3]) -> Vec<u8> {
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
    bytes.extend_from_slice(&rgb);
    bytes.extend_from_slice(b"\x00\x00\x00");
    bytes.extend_from_slice(b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b");
    bytes
}

fn drawing(rel: &str, id: usize) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="image{id}.gif"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel}"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

fn docx(text: &str, images: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let mut rels = String::new();
    for (index, (name, _)) in images.iter().enumerate() {
        let rel = format!("rIdImg{index}");
        body.push_str(&format!("<w:p>{}</w:p>", drawing(&rel, index + 1)));
        rels.push_str(&format!(
            r#"<Relationship Id="{rel}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/{name}"/>"#
        ));
    }
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body}</w:body></w:document>"#
    );
    let mut zip = ArchiveWriter::new();
    let parts = [
        (
            "[Content_Types].xml".to_owned(),
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="gif" ContentType="image/gif"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.as_bytes().to_vec(),
        ),
        (
            "_rels/.rels".to_owned(),
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.as_bytes().to_vec(),
        ),
        ("word/document.xml".to_owned(), document.into_bytes()),
        (
            "word/_rels/document.xml.rels".to_owned(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            )
            .into_bytes(),
        ),
    ];
    for (name, bytes) in parts {
        zip.write_deflated(&name, &bytes).expect("write part");
    }
    for (name, bytes) in images {
        zip.write_stored(&format!("word/media/{name}"), bytes)
            .expect("write image");
    }
    zip.finish().expect("finish package")
}

struct Redline {
    parts: Vec<(String, Vec<u8>)>,
    document: String,
    rels: String,
}

impl Redline {
    fn part(&self, name: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(part, _)| part == name)
            .map(|(_, bytes)| bytes.as_slice())
    }

    fn media_with(&self, bytes: &[u8]) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|(name, contents)| name.starts_with("word/media/") && contents == bytes)
            .map(|(name, _)| name.as_str())
            .collect()
    }

    fn rel_of(&self, part: &str) -> String {
        let target = part.strip_prefix("word/").unwrap();
        let at = self
            .rels
            .find(&format!(r#"Target="{target}""#))
            .expect("a relationship to the image part");
        let start = self.rels[..at].rfind(r#"Id=""#).unwrap() + 4;
        let end = start + self.rels[start..].find('"').unwrap();
        self.rels[start..end].to_owned()
    }

    fn innermost_revision_around(&self, rel: &str) -> Option<&'static str> {
        let at = self.document.find(&format!(r#"r:embed="{rel}""#))?;
        let before = &self.document[..at];
        let open = |tag: &str| before.rfind(&format!("<w:{tag} "));
        let close = |tag: &str| before.rfind(&format!("</w:{tag}>"));
        ["ins", "del"]
            .into_iter()
            .filter(|tag| open(tag) > close(tag))
            .max_by_key(|tag| open(tag))
    }
}

fn diff(label: &str, old: &[u8], new: &[u8], options: &[&str], output: &str) -> (Vec<u8>, String) {
    let dir =
        std::env::temp_dir().join(format!("weavon-diff-media-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("old.docx"), old).unwrap();
    fs::write(dir.join("new.docx"), new).unwrap();
    let out = Command::new(WEAVON)
        .args(["diff", "old.docx", "new.docx"])
        .args(options)
        .current_dir(&dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.join("home"))
        .stdin(Stdio::null())
        .output()
        .expect("run weavon diff");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!stderr.contains("Could not fetch resource"), "{stderr}");
    let bytes = if output.is_empty() {
        out.stdout
    } else {
        fs::read(dir.join(output)).unwrap()
    };
    let _ = fs::remove_dir_all(&dir);
    (bytes, stderr)
}

fn criticmarkup(label: &str, old: &[u8], new: &[u8]) -> String {
    let (bytes, _) = diff(label, old, new, &["-t", "criticmarkup"], "");
    String::from_utf8(bytes).unwrap()
}

fn redline(label: &str, old: &[u8], new: &[u8]) -> Redline {
    let (bytes, _) = diff(label, old, new, &["-o", "redline.docx"], "redline.docx");
    let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let parts: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .map(|name| {
            let contents = archive.read(&name).unwrap().unwrap();
            (name, contents)
        })
        .collect();
    let text = |name: &str, parts: &[(String, Vec<u8>)]| {
        let bytes = parts.iter().find(|(part, _)| part == name).unwrap();
        String::from_utf8(bytes.1.clone()).unwrap()
    };
    Redline {
        document: text("word/document.xml", &parts),
        rels: text("word/_rels/document.xml.rels", &parts),
        parts,
    }
}

#[test]
fn a_docx_redline_keeps_the_images_of_both_inputs() {
    let shared = one_pixel_gif([10, 20, 30]);
    let old_only = one_pixel_gif([200, 0, 0]);
    let new_only = one_pixel_gif([0, 200, 0]);
    let same_name_old = one_pixel_gif([1, 1, 1]);
    let same_name_new = one_pixel_gif([2, 2, 2]);
    let old = docx(
        "The copper lantern marks the harbor.",
        &[
            ("image1.gif", &shared),
            ("image2.gif", &old_only),
            ("image9.gif", &same_name_old),
        ],
    );
    let new = docx(
        "The copper lantern marks the harbor.",
        &[
            ("image7.gif", &shared),
            ("image9.gif", &same_name_new),
            ("image3.gif", &new_only),
        ],
    );
    let redline = redline("both", &old, &new);
    let expected = [
        (&shared, None),
        (&old_only, Some("del")),
        (&same_name_old, Some("del")),
        (&same_name_new, Some("ins")),
        (&new_only, Some("ins")),
    ];
    for (bytes, revision) in expected {
        let parts = redline.media_with(bytes);
        assert_eq!(parts.len(), 1, "{bytes:?} in {parts:?}");
        let rel = redline.rel_of(parts[0]);
        assert_eq!(
            redline.innermost_revision_around(&rel),
            revision,
            "{}",
            parts[0]
        );
    }
}

#[test]
fn each_relationship_and_content_type_of_a_redline_names_a_part() {
    let old = docx("Old text.", &[("image1.gif", &one_pixel_gif([5, 5, 5]))]);
    let new = docx("New text.", &[("image1.gif", &one_pixel_gif([6, 6, 6]))]);
    let redline = redline("parts", &old, &new);
    for (name, bytes) in &redline.parts {
        if !name.ends_with(".rels") {
            continue;
        }
        let rels = String::from_utf8(bytes.clone()).unwrap();
        let source = name.replace("_rels/", "").replace(".rels", "");
        for relationship in rels.split("<Relationship ").skip(1) {
            if relationship.contains(r#"TargetMode="External""#) {
                continue;
            }
            let target = relationship.split(r#"Target=""#).nth(1).unwrap();
            let target = &target[..target.find('"').unwrap()];
            let part = weavon_archive::opc::resolve_target(&source, target).unwrap();
            assert!(redline.part(&part).is_some(), "{name}: {target}");
        }
    }
    let types = String::from_utf8(redline.part("[Content_Types].xml").unwrap().to_vec()).unwrap();
    for part in types.split(r#"PartName="/"#).skip(1) {
        let part = &part[..part.find('"').unwrap()];
        assert!(redline.part(part).is_some(), "content type for {part}");
    }
}

#[test]
fn a_text_diff_keeps_the_image_paths_of_the_inputs() {
    let image = one_pixel_gif([7, 7, 7]);
    let old = docx("Old text.", &[("photo.gif", &image)]);
    let new = docx("New text.", &[("photo.gif", &image)]);
    let text = criticmarkup("paths", &old, &new);
    assert!(text.contains("![](media/photo.gif)"), "{text}");
    assert!(!text.contains("{~~![]"), "{text}");
}

#[test]
fn equal_image_bytes_under_two_names_are_one_image() {
    let image = one_pixel_gif([8, 8, 8]);
    let old = docx("Old text.", &[("a.gif", &image)]);
    let new = docx("New text.", &[("b.png", &image)]);
    let text = criticmarkup("equal", &old, &new);
    assert!(text.contains("![](media/a.gif)"), "{text}");
    assert!(!text.contains("b.png"), "{text}");
    assert!(!text.contains("{~~![]"), "{text}");

    let redline = redline("equal", &old, &new);
    let parts = redline.media_with(&image);
    assert_eq!(parts.len(), 1, "{parts:?}");
    let rel = redline.rel_of(parts[0]);
    assert_eq!(redline.innermost_revision_around(&rel), None);
}

#[test]
fn a_text_diff_renames_only_the_second_of_two_images_with_one_name() {
    let first = one_pixel_gif([3, 3, 3]);
    let second = one_pixel_gif([4, 4, 4]);
    let old = docx("Same.", &[("image9.gif", &first)]);
    let new = docx("Same.", &[("image9.gif", &second)]);
    let text = criticmarkup("collide", &old, &new);
    let renamed = format!("![]({}.gif)", weavon_archive::media::sha1_hex(&second));
    let change = format!("{{~~![](media/image9.gif)~>{renamed}~~}}");
    assert!(text.contains(&change), "{text}");
}

#[test]
fn a_pdf_redline_draws_the_images_of_both_inputs() {
    let old = docx("Old text.", &[("a.gif", &one_pixel_gif([9, 0, 0]))]);
    let new = docx("New text.", &[("a.gif", &one_pixel_gif([0, 9, 0]))]);
    let (pdf, _) = diff("pdf", &old, &new, &["-o", "redline.pdf"], "redline.pdf");
    let images = pdf
        .windows(b"/Subtype /Image".len())
        .filter(|window| *window == b"/Subtype /Image")
        .count();
    assert_eq!(images, 2);
}

fn finish_docx(mut zip: ArchiveWriter, runs: &str) -> Vec<u8> {
    zip.write_deflated("_rels/.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#).unwrap();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Body</w:t></w:r>{runs}</w:p></w:body></w:document>"#
    );
    zip.write_deflated("word/document.xml", xml.as_bytes())
        .unwrap();
    zip.finish().unwrap()
}

#[test]
fn diff_counts_a_word_text_box_once() {
    for kind in [
        "alternate",
        "anchor",
        "inline",
        "pict",
        "object",
        "choice",
        "group",
        "drawing-text",
    ] {
        let make = |word: &str| {
            let content = format!(
                "<w:txbxContent><w:p><w:r><w:t>{word} box</w:t></w:r></w:p></w:txbxContent>"
            );
            let container = if kind == "inline" { "inline" } else { "anchor" };
            let drawing = format!(
                "<w:drawing><wp:{container}><wps:txbx>{content}</wps:txbx></wp:{container}></w:drawing>"
            );
            let pict =
                format!("<w:pict><v:shape><v:textbox>{content}</v:textbox></v:shape></w:pict>");
            let run = match kind {
                "alternate" => format!(
                    r#"<mc:AlternateContent><mc:Choice Requires="wps">{drawing}</mc:Choice><mc:Fallback>{pict}</mc:Fallback></mc:AlternateContent>"#
                ),
                "choice" => format!(
                    r#"<mc:AlternateContent><mc:Choice Requires="wps">{drawing}</mc:Choice></mc:AlternateContent>"#
                ),
                "group" => drawing.replace("<wp:anchor>", "<wp:anchor><wps:txbx><w:txbxContent><w:p><w:r><w:t>Fixed</w:t></w:r></w:p></w:txbxContent></wps:txbx>"),
                "drawing-text" => drawing.replace(
                    &content,
                    &format!(r#"<a:t xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{word} box</a:t>"#),
                ),
                "pict" => pict,
                "object" => pict.replace("w:pict", "w:object"),
                _ => drawing,
            };
            let xml = format!(
                r#"<w:r xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml">{run}</w:r>"#
            );
            finish_docx(ArchiveWriter::new(), &xml)
        };
        let (bytes, stats) = diff(
            kind,
            &make("Earlier"),
            &make("Later"),
            &["--stats", "-t", "criticmarkup"],
            "",
        );
        assert!(
            stats.contains("1 modified. Words: 1 added, 1 removed."),
            "{kind}: {stats}"
        );
        let markup = String::from_utf8(bytes).unwrap();
        assert_eq!(
            markup.matches("{~~Earlier~>Later~~} box").count(),
            1,
            "{markup}"
        );
    }
}

#[test]
fn diff_separates_drawingml_paragraphs_and_line_breaks() {
    let make = |word: &str| {
        let run = format!(
            r#"<w:r><w:drawing><wps:txbx xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
                <a:p><a:r><a:t>First</a:t></a:r></a:p>
                <a:p><a:r><a:t>{word}</a:t></a:r><a:br/><a:r><a:t>Last</a:t></a:r></a:p>
            </wps:txbx></w:drawing></w:r>"#
        );
        finish_docx(ArchiveWriter::new(), &run)
    };
    let markup = criticmarkup("drawing-lines", &make("Earlier"), &make("Later"));
    assert!(markup.contains("{~~Earlier~>Later~~}"), "{markup}");
}

#[test]
fn diff_marks_only_the_changed_word_in_a_multiline_header() {
    let make = |word: &str| {
        let mut zip = ArchiveWriter::new();
        let header = format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>First</w:t></w:r></w:p><w:p><w:r><w:t>{word}</w:t><w:tab/><w:t>last</w:t></w:r></w:p></w:hdr>"#
        );
        zip.write_deflated("word/header1.xml", header.as_bytes())
            .unwrap();
        finish_docx(zip, "")
    };
    let (bytes, stats) = diff(
        "header",
        &make("Earlier"),
        &make("Later"),
        &["--stats", "-o", "redline.docx"],
        "redline.docx",
    );
    assert!(stats.contains("Words: 1 added, 1 removed."), "{stats}");
    let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let header_xml = String::from_utf8(archive.read("word/header1.xml").unwrap().unwrap()).unwrap();
    assert_eq!(header_xml.matches("<w:delText").count(), 1, "{header_xml}");
    assert!(header_xml.contains(">Earlier</w:delText>"), "{header_xml}");
    assert!(header_xml.contains(">Later</w:t>"), "{header_xml}");
    let doc_xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(!doc_xml.contains("<w:delText"), "{doc_xml}");
}

#[test]
fn diff_shows_changes_outside_the_document_body() {
    let dir = std::env::temp_dir().join(format!("weavon-diff-parts-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let compare = |old, new, label: &str| {
        for format in ["criticmarkup", "json"] {
            let output = Command::new(WEAVON)
                .current_dir(&dir)
                .args(["diff", old, new, "--exit-code", "--stats", "-t", format])
                .output()
                .unwrap();
            let stats = String::from_utf8(output.stderr).unwrap();
            let text = String::from_utf8(output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(1), "{label}: {stats} {text}");
            assert!(stats.contains(label), "{stats}");
            assert!(stats.contains("1 added, 1 removed"), "{stats}");
            if format == "json" && label == "text box" {
                let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
                let inlines = &doc["blocks"].as_array().unwrap().last().unwrap()["c"];
                assert_eq!(inlines[0]["c"], "word/document.xml");
                assert_eq!(inlines[1]["t"], "Space");
                assert_eq!(inlines[2]["c"], "text");
                assert_eq!(inlines[3]["t"], "Space");
                assert_eq!(inlines[4]["c"], "box");
            } else {
                assert!(text.contains(label), "{text}");
            }
            for expected in ["Earlier", "Later"] {
                assert!(text.contains(expected), "{text}");
            }
        }
    };
    let namespace = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    for (part, root) in [
        ("word/headerQA.xml", "hdr"),
        ("word/footer1.xml", "ftr"),
        ("word/comments.xml", "comments"),
        ("word/document.xml", "document"),
    ] {
        for (name, text) in [("old.docx", "Earlier"), ("new.docx", "Later")] {
            let para = format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
            let mut zip = ArchiveWriter::new();
            let mut body = String::new();
            if root == "document" {
                body = format!(
                    r#"<w:r><w:drawing><wps:txbx xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:txbxContent>{para}</w:txbxContent></wps:txbx></w:drawing></w:r>"#
                );
            } else {
                let content = if root == "comments" {
                    format!(r#"<w:comment w:id="0">{para}</w:comment>"#)
                } else {
                    para
                };
                zip.write_deflated(
                    part,
                    format!(r#"<w:{root} xmlns:w="{namespace}">{content}</w:{root}>"#).as_bytes(),
                )
                .unwrap();
            }
            fs::write(dir.join(name), finish_docx(zip, &body)).unwrap();
        }
        compare(
            "old.docx",
            "new.docx",
            if root == "document" { "text box" } else { part },
        );
    }
    for title in ["Earlier", "Later"] {
        fs::write(
            dir.join(format!("{title}.md")),
            format!("---\ntitle: My {title} report\n---\n\nBody\n"),
        )
        .unwrap();
    }
    compare("Earlier.md", "Later.md", "title");
    fs::remove_dir_all(dir).unwrap();
}
