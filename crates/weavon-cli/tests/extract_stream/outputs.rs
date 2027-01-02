use std::fs;

use serde_json::{Value, json};

use super::Work;
use super::book::{file, pdf};

const NESTED: usize = 80;

const FONTS: &str = "<< /Font << /F1 3 0 R >> >>";

fn two_pages(first: &str, second_resources: &str) -> Vec<u8> {
    let page = |contents: u8, resources: u8| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Contents {contents} 0 R /Resources {resources} 0 R >>"
        )
    };
    let stream = |text: &str| format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len());
    file(&[
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [4 0 R 5 0 R] /Count 2 >>".to_owned(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        page(6, 8),
        page(7, 9),
        stream(first),
        stream("BT /F1 11 Tf 72 700 Td (The second page.) Tj ET"),
        FONTS.to_owned(),
        second_resources.to_owned(),
    ])
}

impl Work {
    fn with(name: &str, bytes: &[u8]) -> Self {
        let work = Self::new();
        fs::write(work.0.join(name), bytes).unwrap();
        work
    }

    fn tree(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(&self.0).unwrap();
                found.push(name.to_str().unwrap().replace('\\', "/"));
                if path.symlink_metadata().unwrap().is_dir() {
                    folders.push(path);
                }
            }
        }
        found.sort();
        found
    }
}

#[test]
fn a_page_that_does_not_decode_leaves_no_new_file_and_no_new_folder() {
    let nested = format!("<< /X {}{} >>", "[".repeat(NESTED), "]".repeat(NESTED));
    let text = "BT /F1 11 Tf 72 700 Td (The first page.) Tj ET";
    let work = Work::with("book.pdf", &two_pages(text, &nested));
    fs::create_dir(work.0.join("mine")).unwrap();
    fs::write(work.0.join("old.ndjson"), "kept").unwrap();
    let before = work.tree();
    for outputs in [
        &["--overlay", "boxes"][..],
        &["--overlay", "new/deep/boxes"],
        &["--overlay", "mine"],
        &["--overlay", "out.svg"],
        &["--stream", "-o", "out.ndjson"],
        &["--stream", "-o", "new/out.ndjson"],
        &["--stream", "-o", "old.ndjson"],
        &["--stream", "-o", "new/out.ndjson", "--overlay", "new/boxes"],
        &["--stream", "--overlay", "boxes"],
    ] {
        let output = work.extract(&[&["book.pdf"], outputs].concat());
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(64), "{outputs:?}: {message}");
        assert!(message.contains("64 levels"), "{outputs:?}: {message}");
        assert_eq!(work.tree(), before, "{outputs:?}");
    }
    assert_eq!(fs::read(work.0.join("old.ndjson")).unwrap(), b"kept");

    let first = work.extract(&["book.pdf", "--pages", "1", "--overlay", "boxes"]);
    assert!(first.status.success(), "{first:?}");
    assert!(work.0.join("boxes/page-1.svg").is_file());
}

#[cfg(unix)]
#[test]
fn a_file_name_that_no_locator_can_hold_is_refused_before_the_first_page() {
    let work = Work::with("b1\n.pdf", &two_pages("", FONTS));
    for outputs in [
        &["--overlay", "boxes"][..],
        &["--overlay", "out.svg"],
        &["--stream", "-o", "new/out.ndjson"],
        &["--stream", "-o", "out.ndjson", "--overlay", "boxes"],
    ] {
        let message = work.refused(&[&["b1\n.pdf"], outputs].concat());
        assert!(message.contains("locator"), "{message}");
        assert_eq!(work.tree(), ["b1\n.pdf"], "{outputs:?}");
    }
}

#[test]
fn a_new_output_file_replaces_the_old_one_after_the_last_page() {
    let work = Work::with("book.pdf", &pdf(2));
    fs::write(work.0.join("out.ndjson"), "old").unwrap();
    let output = work.extract(&["book.pdf", "--stream", "-o", "out.ndjson"]);
    assert!(output.status.success(), "{output:?}");
    let shown = work.extract(&["book.pdf", "--stream"]).stdout;
    assert_eq!(fs::read(work.0.join("out.ndjson")).unwrap(), shown);
    assert_eq!(work.tree(), ["book.pdf", "out.ndjson"]);
}

#[test]
fn the_records_never_replace_a_drawing_of_the_same_run() {
    let work = Work::with("book.pdf", &pdf(2));
    for (output, overlay) in [
        ("boxes/page-2.svg", "boxes"),
        ("./out-2.svg", "out.svg"),
        ("new/../new/out.svg", "new/out.svg"),
    ] {
        work.refused(&["book.pdf", "--stream", "-o", output, "--overlay", overlay]);
        assert_eq!(work.tree(), ["book.pdf"], "{output}");
    }
}

#[cfg(unix)]
#[test]
fn an_output_that_is_not_a_regular_file_is_refused_at_once() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let work = Work::with("book.pdf", &pdf(1));
    let fifo = work.0.join("fifo.ndjson");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    fs::write(work.0.join("target"), "kept").unwrap();
    symlink("target", work.0.join("live.ndjson")).unwrap();
    symlink("elsewhere", work.0.join("dangling.ndjson")).unwrap();
    fs::create_dir(work.0.join("folder")).unwrap();
    fs::write(work.0.join("locked"), "kept").unwrap();
    fs::set_permissions(work.0.join("locked"), fs::Permissions::from_mode(0o444)).unwrap();
    let before = work.tree();
    for output in [
        "fifo.ndjson",
        "live.ndjson",
        "dangling.ndjson",
        "folder",
        "folder/",
        "new/",
        "/dev/null",
    ] {
        let message = work.refused_in_time(&["book.pdf", "--stream", "-o", output]);
        assert!(message.contains(output), "{message}");
        assert_eq!(work.tree(), before, "{output}");
    }
    let locked = work.extract(&["book.pdf", "--stream", "-o", "locked"]);
    assert_eq!(locked.status.code(), Some(1), "{locked:?}");
    for name in ["target", "locked"] {
        assert_eq!(fs::read(work.0.join(name)).unwrap(), b"kept", "{name}");
    }
}

#[cfg(unix)]
#[test]
fn an_output_file_keeps_its_access_rights() {
    use std::os::unix::fs::PermissionsExt as _;

    let work = Work::with("book.pdf", &pdf(1));
    let saved = work.0.join("out.ndjson");
    fs::write(&saved, "old").unwrap();
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o640)).unwrap();
    let output = work.extract(&["book.pdf", "--stream", "-o", "out.ndjson"]);
    assert!(output.status.success(), "{output:?}");
    let mode = saved.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
}

#[cfg(unix)]
#[test]
fn a_drawing_does_not_go_through_a_linked_folder() {
    use std::os::unix::fs::symlink;

    let work = Work::with("book.pdf", &pdf(1));
    fs::create_dir_all(work.0.join("outside/inner")).unwrap();
    fs::create_dir(work.0.join("real")).unwrap();
    symlink("outside", work.0.join("link")).unwrap();
    symlink("../outside", work.0.join("real/link")).unwrap();
    symlink("nowhere", work.0.join("dangling")).unwrap();
    let before = work.tree();
    let full = work.0.join("link/sub.svg");
    for overlay in [
        "link",
        "link/",
        "link/sub.svg",
        "link/new",
        "link/inner",
        "link/../boxes",
        "real/link/sub.svg",
        "dangling",
        "dangling/sub.svg",
        full.to_str().unwrap(),
    ] {
        let message = work.refused(&["book.pdf", "--overlay", overlay]);
        assert!(message.contains("link"), "{overlay}: {message}");
        assert_eq!(work.tree(), before, "{overlay}");
    }

    for overlay in ["real", "real/new/out.svg"] {
        let full = work.0.join(overlay);
        let output = work.extract(&["book.pdf", "--overlay", full.to_str().unwrap()]);
        assert!(output.status.success(), "{output:?}");
    }
    assert!(work.0.join("real/page-1.svg").is_file());
    assert!(work.0.join("real/new/out.svg").is_file());
}

#[cfg(unix)]
#[test]
fn an_output_does_not_go_up_from_a_missing_folder() {
    use std::os::unix::fs::symlink;

    let work = Work::with("book.pdf", &pdf(1));
    fs::create_dir(work.0.join("real")).unwrap();
    symlink("real", work.0.join("link")).unwrap();
    let before = work.tree();
    for outputs in [
        &["--overlay", "newdir/../link"][..],
        &["--overlay", "newdir/../link/sub.svg"],
        &["--overlay", "real/missing/../../link/"],
        &["--stream", "-o", "newdir/../link/out.ndjson"],
        &["--stream", "-o", "real/missing/../../link/out.ndjson"],
    ] {
        let message = work.refused(&[&["book.pdf"], outputs].concat());
        assert!(message.contains("'..'"), "{outputs:?}: {message}");
        assert_eq!(work.tree(), before, "{outputs:?}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_drawing_can_go_below_a_link_of_the_system() {
    let work = Work::with("book.pdf", &pdf(1));
    let folder = std::path::Path::new("/tmp").join(work.0.file_name().unwrap());
    assert!(fs::symlink_metadata("/tmp").unwrap().is_symlink());
    let output = work.extract(&["book.pdf", "--overlay", folder.to_str().unwrap()]);
    let drawn = folder.join("page-1.svg").is_file();
    let _ = fs::remove_dir_all(&folder);
    assert!(output.status.success() && drawn, "{output:?}");
}

#[test]
fn the_json_option_lists_the_drawings() {
    let work = Work::with("book.pdf", &pdf(3));
    for (args, files) in [
        (
            &["--overlay", "out.svg", "--pages", "3,1"][..],
            ["out.svg", "out-1.svg"],
        ),
        (
            &["--overlay", "boxes", "--pages", "1-2"],
            ["boxes/page-1.svg", "boxes/page-2.svg"],
        ),
    ] {
        let output = work.extract(&[&["--json", "book.pdf"], args].concat());
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        assert!(output.stdout.ends_with(b"}\n"), "{output:?}");
        let mut found: Value = serde_json::from_slice(&output.stdout).expect("one JSON object");
        for file in found["files"].as_array_mut().unwrap() {
            *file = json!(file.as_str().unwrap().replace('\\', "/"));
        }
        assert_eq!(
            found,
            json!({
                "schema": "weavon.extract.overlay",
                "schema_version": "1.0",
                "pages": 2,
                "files": files,
            })
        );
        for file in files {
            assert!(work.0.join(file).is_file(), "{file}");
        }
    }
    let both = work.extract(&["--json", "book.pdf", "--stream", "--overlay", "both"]);
    let records = work.extract(&["book.pdf", "--stream"]);
    assert!(both.status.success(), "{both:?}");
    assert_eq!(both.stdout, records.stdout);
}

#[test]
fn an_overlay_path_that_is_neither_a_new_svg_file_nor_a_folder_is_refused() {
    let work = Work::with("book.pdf", &pdf(1));
    fs::create_dir(work.0.join("out.svg")).unwrap();
    fs::write(work.0.join("noext"), "mine").unwrap();
    let before = work.tree();
    for overlay in [
        ".svg",
        ".svg/",
        ".SVG",
        "new/.svg",
        "new.svg/",
        "out.svg",
        "out.svg/",
        "noext",
        "noext/",
        "noext/new",
        "noext/out.svg",
        "book.pdf/",
        "book.pdf/foo",
        "book.pdf/foo/out.svg",
    ] {
        work.refused(&["book.pdf", "--overlay", overlay]);
        assert_eq!(work.tree(), before, "{overlay}");
    }
    let output = work.extract(&["book.pdf", "--overlay", "v1.2/"]);
    assert!(output.status.success(), "{output:?}");
    assert!(work.0.join("v1.2/page-1.svg").is_file());
}

#[test]
fn a_file_without_pages_is_an_input_error() {
    let empty = file(&[
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [] /Count 0 >>".to_owned(),
    ]);
    let work = Work::with("empty.pdf", &empty);
    for outputs in [
        &["--stream", "-o", "out.ndjson"][..],
        &["--overlay", "boxes"],
    ] {
        let output = work.extract(&[&["empty.pdf"], outputs].concat());
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(64), "{message}");
        assert!(message.contains("no pages"), "{message}");
        assert!(!message.contains("Error producing PDF"), "{message}");
        assert_eq!(work.tree(), ["empty.pdf"]);
    }
}

#[test]
fn the_input_format_can_carry_extensions() {
    let work = Work::with("book.pdf", &pdf(1));
    let plain = work.extract(&["book.pdf", "--stream"]).stdout;
    for format in ["pdf+smart", "pdf-smart", "pdf"] {
        let output = work.extract(&["-f", format, "book.pdf", "--stream"]);
        assert!(output.status.success(), "{format}: {output:?}");
        assert_eq!(output.stdout, plain, "{format}");
    }
    work.refused(&["-f", "markdown+smart", "book.pdf", "--stream"]);
}

#[cfg(unix)]
#[test]
fn the_records_do_not_go_through_a_linked_folder_or_a_dot_name() {
    use std::os::unix::fs::symlink;

    let work = Work::with("book.pdf", &pdf(1));
    fs::create_dir(work.0.join("real")).unwrap();
    symlink("real", work.0.join("link")).unwrap();
    let before = work.tree();
    for output in [
        "link/out.ndjson",
        "link/new/out.ndjson",
        "newdot/.",
        "newdot2/..",
    ] {
        let message = work.refused_in_time(&["book.pdf", "--stream", "-o", output]);
        assert!(message.contains("-o takes"), "{output}: {message}");
        assert_eq!(work.tree(), before, "{output}");
    }
}
