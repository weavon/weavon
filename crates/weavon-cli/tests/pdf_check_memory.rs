//! The peak memory of `weavon check` and of a conversion for PDF files that
//! hold much more data than their size shows.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output};

use nix::sys::resource::{UsageWho, getrusage};

const LIMIT: u64 = 256 << 20;

/// The test writes large data in parts, because on Linux the peak memory of
/// a child is at least the peak memory of the test process.
fn flate(dict: &str, write: impl FnOnce(&mut dyn std::io::Write)) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    write(&mut encoder);
    stream(
        &format!("{dict} /Filter /FlateDecode"),
        &encoder.finish().unwrap(),
    )
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// Numbers `objects` from 1, then one object stream for each item of `packed`,
/// then the items.
fn pdf(objects: &[Vec<u8>], packed: &[&[u8]]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut rows = vec![0_u8; 7];
    let mut add = |object: &[u8]| {
        let at = u32::try_from(out.len()).unwrap();
        rows.push(1);
        rows.extend_from_slice(&at.to_be_bytes());
        rows.extend_from_slice(&[0, 0]);
        let number = rows.len() / 7 - 1;
        writeln!(out, "{number} 0 obj").unwrap();
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    };
    for object in objects {
        add(object);
    }
    let first = objects.len() + 1;
    for (index, object) in packed.iter().enumerate() {
        let head = format!("{} 0 ", first + packed.len() + index);
        let dict = format!("/Type /ObjStm /N 1 /First {}", head.len());
        add(&flate(&dict, |out| {
            out.write_all(head.as_bytes()).unwrap();
            out.write_all(object).unwrap();
        }));
    }
    for index in 0..packed.len() {
        rows.push(2);
        rows.extend_from_slice(&u32::try_from(first + index).unwrap().to_be_bytes());
        rows.extend_from_slice(&[0, 0]);
    }
    let size = rows.len() / 7;
    let dict = format!("/Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R");
    let at = out.len();
    writeln!(out, "{size} 0 obj").unwrap();
    out.extend_from_slice(&stream(&dict, &rows));
    write!(out, "\nendobj\nstartxref\n{at}\n%%EOF\n").unwrap();
    out
}

fn references(first: usize, count: usize) -> String {
    (first..first + count).fold(String::new(), |mut out, number| {
        write!(out, "{number} 0 R ").unwrap();
        out
    })
}

fn one_page(entries: &str, content: &[u8], more: &[Vec<u8>], packed: &[&[u8]]) -> Vec<u8> {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R {entries} >>"
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        page.into_bytes(),
        stream("", content),
    ];
    objects.extend_from_slice(more);
    pdf(&objects, packed)
}

fn spaces(out: &mut dyn std::io::Write, count: usize) {
    let part = [b' '; 1 << 16];
    for _ in 0..count / part.len() {
        out.write_all(&part).unwrap();
    }
}

fn forms(content: &[u8], count: usize, form: impl Fn(usize, &mut dyn std::io::Write)) -> Vec<u8> {
    let names = (0..count).fold(String::new(), |mut out, index| {
        write!(out, "/X{index} {} 0 R ", index + 5).unwrap();
        out
    });
    let resources = format!("/Resources << /XObject << {names} >> >>");
    let dict = format!("/Type /XObject /Subtype /Form /BBox [0 0 612 792] {resources}");
    let forms: Vec<Vec<u8>> = (0..count)
        .map(|index| flate(&dict, |out| form(index, out)))
        .collect();
    one_page(&resources, content, &forms, &[])
}

fn nested_forms() -> Vec<u8> {
    forms(b"/X0 Do", 40, |index, out| {
        spaces(out, 8 << 20);
        let next = index + 1;
        write!(out, "/X{next} Do /X{next} Do").unwrap();
    })
}

fn repeated_forms() -> Vec<u8> {
    forms(&b"/X0 Do /X1 Do /X2 Do ".repeat(300), 3, |_, out| {
        spaces(out, 20 << 20);
    })
}

fn array() -> String {
    format!("[{}]", "() ".repeat(1 << 18))
}

fn large_annotations() -> Vec<u8> {
    let array = array();
    let packed = vec![array.as_bytes(); 80];
    let entries = format!("/Annots [{}]", references(5 + packed.len(), packed.len()));
    one_page(&entries, b"", &[], &packed)
}

fn large_pages() -> Vec<u8> {
    let page = format!("<< /Type /Page /Parent 2 0 R /Junk {} >>", array());
    let pages = vec![page.as_bytes(); 80];
    let kids = references(3 + pages.len(), pages.len());
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes(),
    ];
    pdf(&objects, &pages)
}

fn large_output_intents() -> Vec<u8> {
    let array = array();
    let packed = vec![array.as_bytes(); 80];
    let intents = references(4 + packed.len(), packed.len());
    let objects = [
        format!("<< /Type /Catalog /Pages 2 0 R /OutputIntents [{intents}] >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
    ];
    pdf(&objects, &packed)
}

fn peak(who: UsageWho) -> u64 {
    let max_rss = getrusage(who).expect("resource usage").max_rss();
    let max_rss = u64::try_from(max_rss).unwrap_or(u64::MAX);
    if cfg!(target_vendor = "apple") {
        max_rss
    } else {
        max_rss * 1024
    }
}

/// On Linux, `execve` keeps the peak memory of the process that it replaces.
/// Thus the peak memory of the test process is at least the peak memory of
/// the `cargo` process that started it.
fn run(folder: &Path, args: &[&str]) -> Output {
    let own = peak(UsageWho::RUSAGE_SELF);
    assert!(
        own < LIMIT / 2,
        "the test process has a peak memory of {own} bytes, and on Linux each child reports at least that"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(folder)
        .args(args)
        .output()
        .expect("run weavon");
    let peak = peak(UsageWho::RUSAGE_CHILDREN);
    println!(
        "{args:?}: peak memory so far {} MiB, test process {} MiB",
        peak >> 20,
        own >> 20
    );
    assert!(peak < LIMIT, "{args:?}: peak memory {peak} bytes");
    output
}

#[test]
fn a_small_pdf_with_much_data_stays_in_the_memory_limit_and_is_reported() {
    let folder = std::env::temp_dir().join(format!("weavon-pdf-memory-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for (name, build, checked) in [
        (
            "annotations.pdf",
            large_annotations as fn() -> Vec<u8>,
            true,
        ),
        ("pages.pdf", large_pages, true),
        ("intents.pdf", large_output_intents, true),
        ("nested.pdf", nested_forms, false),
        ("repeated.pdf", repeated_forms, false),
    ] {
        std::fs::write(folder.join(name), build()).unwrap();
        let check = run(&folder, &["check", name]);
        if checked {
            let report = String::from_utf8_lossy(&check.stdout);
            assert!(report.contains("W_PDF_CHECK_PDF."), "{name}: {report}");
            assert_eq!(check.status.code(), Some(1), "{name}: {report}");
        }
        let scan = run(&folder, &["check", "--checks", "injection", name]);
        let report = String::from_utf8_lossy(&scan.stdout);
        assert!(report.contains("W_SHIELD_INCOMPLETE"), "{name}: {report}");
        assert_eq!(scan.status.code(), Some(1), "{name}: {report}");
        run(&folder, &[name, "-t", "plain"]);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
