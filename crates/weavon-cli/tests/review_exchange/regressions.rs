use super::{Work, rewrite_docx_parts, xml_escape};
use std::fs;
use std::process::Command;

fn one_pixel_png(rgb: [u8; 3]) -> Vec<u8> {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[4..]);
        out.extend_from_slice(&crc.to_be_bytes());
        out
    }
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&[0, rgb[0], rgb[1], rgb[2]]).unwrap();
    let idat = enc.finish().unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&chunk(b"IDAT", &idat));
    png.extend_from_slice(&chunk(b"IEND", &[]));
    png
}

fn move_first_paragraph(xml: &str, tracked: bool) -> String {
    let start = xml.find("<w:p").unwrap();
    let end = xml[start..].find("</w:p>").unwrap() + start + "</w:p>".len();
    let para = &xml[start..end];
    let insert_at = xml
        .rfind("<w:sectPr")
        .unwrap_or_else(|| xml.rfind("</w:body>").unwrap());
    if !tracked {
        let mut out = String::with_capacity(xml.len());
        out.push_str(&xml[..start]);
        out.push_str(&xml[end..insert_at]);
        out.push_str(para);
        out.push_str(&xml[insert_at..]);
        return out;
    }
    let open_end = para.find('>').unwrap() + 1;
    let body_start = if para[open_end..].starts_with("<w:pPr>") {
        para[open_end..].find("</w:pPr>").unwrap() + open_end + "</w:pPr>".len()
    } else {
        open_end
    };
    let close_start = para.len() - "</w:p>".len();
    let head = &para[..body_start];
    let inner = &para[body_start..close_start];
    let moved_from =
        format!(r#"{head}<w:moveFrom w:id="10" w:author="Rev">{inner}</w:moveFrom></w:p>"#);
    let moved_to = format!(r#"{head}<w:moveTo w:id="11" w:author="Rev">{inner}</w:moveTo></w:p>"#);
    let mut out = String::with_capacity(xml.len() + 128);
    out.push_str(&xml[..start]);
    out.push_str(&moved_from);
    out.push_str(&xml[end..insert_at]);
    out.push_str(&moved_to);
    out.push_str(&xml[insert_at..]);
    out
}

#[test]
fn review_pull_preserves_formatting_on_moved_blocks_and_refuses_edited_moves() {
    let cases = [
        ("bold", "Alpha **bold** a."),
        ("italic", "Alpha *italic* a."),
        ("strike", "Alpha ~~strike~~ a."),
        ("sub", "Alpha H~2~O a."),
        ("sup", "Alpha x^2^ a."),
        ("code", "Alpha `code` a."),
        ("link", "Alpha [x](https://e.example/) a."),
        ("autolink", "Alpha <https://e.example/> a."),
        ("inline-image", "Alpha ![pic](p.png) a."),
        ("hardbreak", "Alpha  \nline2."),
        ("rawhtml", "Alpha <span>raw</span> a."),
        ("underline", "Alpha [under]{.underline} a."),
    ];
    let png = one_pixel_png([1, 2, 3]);
    for (name, first) in cases {
        let src = format!("{first}\n\nBravo b.\n\nCharlie c.\n");
        let expected = format!("Bravo b.\n\nCharlie c.\n\n{first}\n");
        for tracked in [false, true] {
            let tag = if tracked { "tracked" } else { "ordinary" };
            let work = Work::new(&format!("move-{name}-{tag}"));
            fs::write(work.0.join("a.md"), &src).unwrap();
            fs::write(work.0.join("p.png"), &png).unwrap();
            work.send();
            let sent = fs::read(work.0.join("return.docx")).unwrap();
            let moved = rewrite_docx_parts(
                &sent,
                |part, data| {
                    if part == "word/document.xml" {
                        move_first_paragraph(&String::from_utf8(data).unwrap(), tracked)
                            .into_bytes()
                    } else {
                        data
                    }
                },
                &[],
            );
            fs::write(work.0.join("moved.docx"), &moved).unwrap();
            let pulled = String::from_utf8(work.ok(&["review", "pull", "moved.docx"])).unwrap();
            assert_eq!(pulled, expected, "move {name}/{tag}");
        }
    }

    let fn_work = Work::new("move-footnotes");
    let fn_src =
        "Alpha[^1] a.\n\nBravo[^2] b.\n\nCharlie c.\n\n[^1]: First note.\n\n[^2]: Second note.\n";
    fs::write(fn_work.0.join("a.md"), fn_src).unwrap();
    fn_work.send();
    let fn_sent = fs::read(fn_work.0.join("return.docx")).unwrap();
    let fn_moved = rewrite_docx_parts(
        &fn_sent,
        |part, data| {
            if part == "word/document.xml" {
                move_first_paragraph(&String::from_utf8(data).unwrap(), false).into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(fn_work.0.join("moved.docx"), &fn_moved).unwrap();
    let fn_pulled = String::from_utf8(fn_work.ok(&["review", "pull", "moved.docx"])).unwrap();
    assert!(
        fn_pulled.contains("Alpha[^1] a.")
            && fn_pulled.contains("[^1]: First note.")
            && fn_pulled.contains("[^2]: Second note.")
            && fn_pulled.find("Bravo[^2] b.") < fn_pulled.find("Alpha[^1] a."),
        "{fn_pulled:?}"
    );

    let bad_work = Work::new("move-edited-bold");
    fs::write(
        bad_work.0.join("a.md"),
        "Alpha **bold** a.\n\nBravo b.\n\nCharlie c.\n",
    )
    .unwrap();
    bad_work.send();
    let bad_sent = fs::read(bad_work.0.join("return.docx")).unwrap();
    let bad_moved = rewrite_docx_parts(
        &bad_sent,
        |part, data| {
            if part == "word/document.xml" {
                move_first_paragraph(&String::from_utf8(data).unwrap(), false)
                    .replace("bold", "changed")
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(bad_work.0.join("moved.docx"), &bad_moved).unwrap();
    let refused = bad_work.run(&["review", "pull", "moved.docx", "-o", "out.md"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(!bad_work.0.join("out.md").exists());

    let plain_work = Work::new("move-edited-plain");
    fs::write(
        plain_work.0.join("a.md"),
        "Alpha a.\n\nBravo b.\n\nCharlie c.\n",
    )
    .unwrap();
    plain_work.send();
    let plain_sent = fs::read(plain_work.0.join("return.docx")).unwrap();
    let plain_moved = rewrite_docx_parts(
        &plain_sent,
        |part, data| {
            if part == "word/document.xml" {
                move_first_paragraph(&String::from_utf8(data).unwrap(), false)
                    .replace("Alpha a.", "Alpha edited.")
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(plain_work.0.join("moved.docx"), &plain_moved).unwrap();
    let plain_pulled = String::from_utf8(plain_work.ok(&["review", "pull", "moved.docx"])).unwrap();
    assert_eq!(plain_pulled, "Bravo b.\n\nCharlie c.\n\nAlpha edited.\n");
}

#[test]
fn review_pull_accepts_word_image_table_and_bookmark_roundtrips_and_refuses_edits() {
    let png1 = one_pixel_png([1, 2, 3]);
    let png2 = one_pixel_png([9, 8, 7]);
    let img_src = "![pic](p.png)\n\nEnd.\n";

    let work = Work::new("img-other-dir-and-deleted");
    fs::write(work.0.join("a.md"), img_src).unwrap();
    fs::write(work.0.join("p.png"), &png1).unwrap();
    fs::create_dir_all(work.0.join("Downloads")).unwrap();
    work.send();

    let other_dir = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(work.0.join("Downloads"))
        .env_remove("WEAVON_COMPAT")
        .env("WEAVON_REVIEW_HOME", work.0.join("private"))
        .args([
            "review",
            "pull",
            work.0.join("return.docx").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        other_dir.status.success(),
        "{}",
        String::from_utf8_lossy(&other_dir.stderr)
    );
    assert_eq!(other_dir.stdout, img_src.as_bytes());

    fs::remove_file(work.0.join("p.png")).unwrap();
    assert_eq!(
        work.ok(&["review", "pull", "return.docx"]),
        img_src.as_bytes()
    );

    let sent = fs::read(work.0.join("return.docx")).unwrap();
    let mut arc =
        weavon_archive::zip::Archive::open(&sent, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let names: Vec<_> = arc.entry_names().into_iter().map(str::to_owned).collect();
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    for (idx, name) in names.iter().enumerate() {
        let mut data = arc.read_index(idx).unwrap();
        if name == "word/document.xml" {
            data = String::from_utf8(data)
                .unwrap()
                .replace("End.", "Fin.")
                .into_bytes();
        } else if name.ends_with(".rels") {
            data = String::from_utf8(data)
                .unwrap()
                .replace("rId9.png", "image1.png")
                .into_bytes();
        }
        writer
            .write_deflated(&name.replace("rId9.png", "image1.png"), &data)
            .unwrap();
    }
    fs::write(work.0.join("word-saved.docx"), writer.finish().unwrap()).unwrap();
    assert_eq!(
        String::from_utf8(work.ok(&["review", "pull", "word-saved.docx"])).unwrap(),
        "![pic](p.png)\n\nFin.\n"
    );

    let replaced_img = rewrite_docx_parts(
        &sent,
        |part, data| {
            if part.starts_with("word/media/") {
                png2.clone()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(work.0.join("replaced-img.docx"), &replaced_img).unwrap();
    let rep_out = work.run(&["review", "pull", "replaced-img.docx", "-o", "out.md"]);
    assert_eq!(rep_out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rep_out.stderr)
            .to_ascii_lowercase()
            .contains("image")
    );
    assert!(!work.0.join("out.md").exists());

    let alt_changed = rewrite_docx_parts(
        &sent,
        |part, data| {
            if part == "word/document.xml" {
                String::from_utf8(data)
                    .unwrap()
                    .replace(r#"descr="pic""#, r#"descr="new""#)
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(work.0.join("alt-changed.docx"), &alt_changed).unwrap();
    let alt_out = work.run(&["review", "pull", "alt-changed.docx", "-o", "out.md"]);
    assert_eq!(alt_out.status.code(), Some(2));
    assert!(!work.0.join("out.md").exists());

    let tbl_work = Work::new("table-widths-and-hlk");
    let tbl_src = "| A | B |\n|---|---|\n| 1 | 2 |\n\nEnd.\n";
    fs::write(tbl_work.0.join("a.md"), tbl_src).unwrap();
    tbl_work.send();
    let tbl_sent = fs::read(tbl_work.0.join("return.docx")).unwrap();
    let tbl_widths = rewrite_docx_parts(
        &tbl_sent,
        |part, data| {
            if part == "word/document.xml" {
                String::from_utf8(data)
                    .unwrap()
                    .replace(r#"w:w="3960""#, r#"w:w="4675""#)
                    .replace("End.", "Fin.")
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(tbl_work.0.join("widths.docx"), &tbl_widths).unwrap();
    assert_eq!(
        String::from_utf8(tbl_work.ok(&["review", "pull", "widths.docx"])).unwrap(),
        "| A | B |\n|---|---|\n| 1 | 2 |\n\nFin.\n"
    );

    let tbl_cell = rewrite_docx_parts(
        &tbl_sent,
        |part, data| {
            if part == "word/document.xml" {
                String::from_utf8(data)
                    .unwrap()
                    .replace(">1<", ">9<")
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(tbl_work.0.join("cell.docx"), &tbl_cell).unwrap();
    let cell_out = tbl_work.run(&["review", "pull", "cell.docx", "-o", "out.md"]);
    assert_eq!(cell_out.status.code(), Some(2));
    assert!(!tbl_work.0.join("out.md").exists());

    let hlk_work = Work::new("word-hlk-bookmark");
    fs::write(hlk_work.0.join("a.md"), "One.\n\nEnd.\n").unwrap();
    hlk_work.send();
    let hlk_sent = fs::read(hlk_work.0.join("return.docx")).unwrap();
    let hlk_edited = rewrite_docx_parts(
        &hlk_sent,
        |part, data| {
            if part == "word/document.xml" {
                String::from_utf8(data)
                    .unwrap()
                    .replace(
                        "One.",
                        r#"One.</w:t></w:r><w:bookmarkStart w:id="99" w:name="_Hlk12345"/><w:bookmarkEnd w:id="99"/><w:r><w:t>"#,
                    )
                    .replace(
                        "End.",
                        r#"Fin</w:t></w:r><w:bookmarkStart w:id="100" w:name="_Hlk67890"/><w:bookmarkEnd w:id="100"/><w:r><w:t>."#,
                    )
                    .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(hlk_work.0.join("hlk.docx"), &hlk_edited).unwrap();
    assert_eq!(
        String::from_utf8(hlk_work.ok(&["review", "pull", "hlk.docx"])).unwrap(),
        "One.\n\nFin.\n"
    );
}

#[test]
fn review_pull_accepts_abbreviations_and_four_dots_in_all_positions() {
    let typed_cases = [
        "Mr. Jones signs.",
        "Ms. Lee",
        "Dr. Smith",
        "Prof. X",
        "St. Paul",
        "Inc. today",
        "No. 5",
        "Jan. 1",
        "See p. 10.",
        "A vs. B.",
        "e.g. foo",
        "i.e. bar",
        "Wait....",
        "Wait.....",
        "....",
        "Mr. Jones....",
        "He said \u{201C}Mr. Jones\u{201D} left.",
    ];
    let work = Work::new("abbrev-and-dots");
    fs::write(work.0.join("a.md"), "First.\n\nMiddle.\n\nLast.\n").unwrap();
    work.send();
    for (pos_idx, target) in ["First.", "Middle.", "Last."].into_iter().enumerate() {
        for typed in typed_cases {
            work.rewrite(target, &xml_escape(typed));
            let res = work.run(&["review", "pull", "changed.docx", "-o", "out.md"]);
            assert_eq!(
                res.status.code(),
                Some(0),
                "{target}/{typed}: {}",
                String::from_utf8_lossy(&res.stderr)
            );
            let plain = String::from_utf8(work.ok(&["out.md", "-t", "plain"])).unwrap();
            let got = plain.trim().split("\n\n").nth(pos_idx).unwrap();
            assert_eq!(got.replace(".\u{00a0}", ". "), typed, "{target}/{typed}");
        }
    }

    let round = Work::new("abbrev-second-roundtrip");
    fs::write(round.0.join("a.md"), "One.\n\nEnd.\n").unwrap();
    round.send();
    round.rewrite("End.", "Mr. Jones signs.");
    let first_pull = String::from_utf8(round.ok(&["review", "pull", "changed.docx"])).unwrap();
    assert_eq!(first_pull, "One.\n\nMr. Jones signs.\n");
    let round2 = Work::new("abbrev-second-roundtrip-2");
    fs::write(round2.0.join("a.md"), &first_pull).unwrap();
    round2.send();
    round2.rewrite("signs.", "signed.");
    let second_pull = String::from_utf8(round2.ok(&["review", "pull", "changed.docx"])).unwrap();
    assert!(second_pull.contains("signed."), "{second_pull:?}");
}
