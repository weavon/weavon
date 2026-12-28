use super::{Work, run_in};

/// Regression: an HTML book that the user did not trust kept its image
/// links but left the images out of `dist`.
#[test]
fn an_html_book_copies_its_project_images_into_the_output_folder() {
    let work = Work::new("book-assets");
    work.write("outside.gif", b"GIF89a outside");
    work.write("book/img/pic.gif", b"GIF89a inside");
    work.write(
        "book/logo.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(work.path("outside.gif"), work.path("book/link.gif"))
        .expect("make a link");
    let link = if cfg!(unix) { " ![d](link.gif)" } else { "" };
    work.write(
        "book/ch01.md",
        format!(
            "---\nlang: \"en--GB\"\n---\n# One\n\n\
             ![a](img/pic.gif) ![b](logo.svg) ![c](../outside.gif){link}\n"
        ),
    );
    work.write(
        "book/weavon.yaml",
        "title: T\nchapters: [ch01.md]\ntargets: [html]\n",
    );
    let book = work.path("book");
    let built = run_in(&book, &["build"]);
    assert_eq!(built.code, 0, "{}", built.stderr);

    let read = |rel: &str| std::fs::read(book.join("dist").join(rel)).ok();
    assert_eq!(read("img/pic.gif").as_deref(), Some(&b"GIF89a inside"[..]));
    assert!(read("logo.svg").is_some());
    assert!(read("link.gif").is_none());
    assert!(!work.path("dist/outside.gif").exists());
    assert!(!work.path("book/outside.gif").exists());

    let html = std::fs::read_to_string(book.join("dist/index.html")).expect("read html");
    assert!(html.contains(r#"<html lang="en--GB""#), "{html}");
    assert!(
        html.contains("main svg,main img{max-width:100%;height:auto}"),
        "{html}"
    );
}

fn files_holding(dir: &std::path::Path, needle: &[u8]) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if std::fs::read(&path)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|part| part == needle))
            {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn an_html_build_copies_only_media_files_of_the_input() {
    let work = Work::new("media-only");
    work.write("parent_secret.txt", b"PARENT_SECRET_7731");
    work.write("parent.png", b"\x89PNG PARENT_SECRET_7731");
    let page = "# Doc\n\n![x](../parent_secret.txt) ![p](../parent.png) ![n](secret.txt) \
                ![Chart](img/pic.png) ![s](logo.svg) ![a](img/photo.AVIF)";
    for folder in ["untrusted", "book"] {
        work.write(&format!("{folder}/img/pic.png"), b"\x89PNG inside");
        work.write(&format!("{folder}/img/photo.AVIF"), b"AVIF inside");
        work.write(&format!("{folder}/secret.txt"), b"BOOK_SECRET_5520");
        work.write(
            &format!("{folder}/logo.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            "../parent_secret.txt",
            work.path(&format!("{folder}/innocent.png")),
        )
        .expect("make a link");
        let link = if cfg!(unix) {
            " ![l](innocent.png)"
        } else {
            ""
        };
        work.write(&format!("{folder}/doc.md"), format!("{page}{link}\n"));
    }
    work.write(
        "book/weavon.yaml",
        "title: T\nchapters: [doc.md]\ntargets: [html]\n",
    );

    let built = run_in(
        &work.path(""),
        &["build", "untrusted", "--output-dir", "out", "-t", "html"],
    );
    assert_eq!(built.code, 0, "{}", built.stderr);
    let book = work.path("book");
    let built = run_in(&book, &["build"]);
    assert_eq!(built.code, 0, "{}", built.stderr);

    for out in [work.path("out"), book.join("dist")] {
        for secret in [&b"PARENT_SECRET_7731"[..], b"BOOK_SECRET_5520"] {
            let leaked = files_holding(&out, secret);
            assert!(leaked.is_empty(), "{leaked:?}");
        }
        assert_eq!(files_holding(&out, b"\x89PNG inside").len(), 1, "{out:?}");
        assert!(out.join("logo.svg").is_file(), "{out:?}");
        assert!(out.join("img/photo.AVIF").is_file(), "{out:?}");
    }
}

#[test]
fn a_folder_build_from_the_parent_folder_embeds_only_files_of_the_folder() {
    let work = Work::new("folder-embed-parent");
    let secrets: [(&str, &[u8]); 3] = [
        ("parent_secret.txt", b"parent secret"),
        ("parent.png", b"GIF89a parent"),
        ("parent_upper.PNG", b"GIF89a upper"),
    ];
    for (name, bytes) in secrets {
        work.write(name, bytes);
    }
    work.write("proj/inside.gif", b"GIF89a inside");
    work.write("proj/inside.css", "p { color: teal; }\n");
    work.write(
        "proj/doc.md",
        concat!(
            "---\nheader-includes: |\n  <style>@import \"inside.css\";</style>\n---\n\n",
            "![x](../parent_secret.txt) ![p](../parent.png) ![u](../parent_upper.PNG)\n\n",
            "![i](innocent.png) ![o](outside_img.png) ![s](bad_svg.svg) ![b](inside.gif)\n\n",
            "<img src=\"../parent_secret.txt\" />\n",
        ),
    );
    #[cfg(unix)]
    for (link, target) in [
        ("innocent.png", "../parent_secret.txt"),
        ("outside_img.png", "../parent.png"),
        ("bad_svg.svg", "../parent_secret.txt"),
    ] {
        std::os::unix::fs::symlink(target, work.path("proj").join(link)).expect("make a link");
    }
    let encode = weavon_archive::media::base64_encode;
    for (out, args) in [
        ("out_embed", &["build", "--embed-resources"][..]),
        ("out_standalone", &["build", "-s", "--embed-resources"]),
        ("out_selfcont", &["build", "--self-contained"]),
        ("out_plain", &["-s", "--embed-resources"]),
    ] {
        let fixed = ["proj", "--output-dir", out, "-t", "html", "--no-cache"];
        let run = run_in(&work.0, &[args, &fixed[..]].concat());
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        let html =
            std::fs::read_to_string(work.path(&format!("{out}/doc.html"))).expect("read the page");
        let standalone = out != "out_embed";
        assert_eq!(html.contains("color: teal"), standalone, "{args:?}");
        assert!(html.contains(&encode(b"GIF89a inside")), "{args:?}");
        for (name, bytes) in secrets {
            assert!(!html.contains(&encode(bytes)), "{args:?} embeds {name}");
        }
    }
}
