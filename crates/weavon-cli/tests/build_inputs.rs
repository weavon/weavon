//! `weavon build INPUT... -o FILE` joins inputs of different formats into one
//! document.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use weavon_archive::zip::ArchiveWriter;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#;

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-join-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let work = Self(dir);
        work.write("notes.md", "# Notes\n\nHello *there*.\n");
        work.write("data.csv", "City,People\nOslo,700\n");
        work
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn write_slides(&self, name: &str, image: &str) {
        let content = r#"<office:document-content
            xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
            xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
            xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:presentation>
            <draw:page><draw:frame><draw:image xlink:href="./Pictures/img.svg"/></draw:frame>
            <draw:frame><draw:text-box><text:p><text:a xlink:href="./Pictures/img.svg">file</text:a></text:p></draw:text-box></draw:frame></draw:page>
            </office:presentation></office:body></office:document-content>"#;
        let mut zip = ArchiveWriter::new();
        zip.write_stored("content.xml", content.as_bytes()).unwrap();
        zip.write_stored("Pictures/img.svg", image.as_bytes())
            .unwrap();
        fs::write(self.0.join(name), zip.finish().unwrap()).unwrap();
    }

    fn images(&self, html: &str) -> Vec<String> {
        image_paths(html)
            .iter()
            .map(|path| fs::read_to_string(self.0.join(path)).unwrap())
            .collect()
    }

    fn output(&self, args: &[&str]) -> (i32, String, String) {
        let run = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env("XDG_STATE_HOME", self.0.join(".state"))
            .env("LOCALAPPDATA", self.0.join(".state"))
            .args(args)
            .output()
            .unwrap();
        (
            run.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&run.stdout).into_owned(),
            String::from_utf8_lossy(&run.stderr).into_owned(),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.output(args);
        assert_eq!(code, 0, "{args:?} {stderr}");
        assert!(!stderr.contains("WARNING"), "{args:?} {stderr}");
        assert!(!stderr.contains("warning"), "{args:?} {stderr}");
        stdout
    }

    fn html(&self, args: &[&str]) -> String {
        let mut all = vec!["build"];
        all.extend(args);
        all.extend(["-t", "html", "--wrap=none", "-o", "-"]);
        self.run(&all).replace("\r\n", "\n")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn image_paths(html: &str) -> Vec<String> {
    html.split("src=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect()
}

fn assert_in_order(text: &str, parts: &[&str]) {
    let mut rest = text;
    for part in parts {
        let at = rest.find(part);
        assert!(at.is_some(), "{part:?} is not in its place in {text}");
        rest = &rest[at.unwrap() + part.len()..];
    }
}

#[test]
fn a_build_joins_markdown_and_csv_in_each_output_format() {
    let work = Work::new("formats");
    for extension in ["docx", "pptx", "epub", "odt", "pdf"] {
        let file = format!("report.{extension}");
        work.run(&["build", "notes.md", "data.csv", "-o", &file]);
        let text = work.run(&[&file, "-t", "plain"]);
        assert_in_order(&text, &["Notes", "Hello", "City", "People", "Oslo", "700"]);
    }
    work.run(&[
        "build",
        "notes.md",
        "data.csv",
        "-o",
        "report.html",
        "-o",
        "report.md",
    ]);
    for (file, table) in [("report.html", "<th>City</th>"), ("report.md", "City")] {
        let text = fs::read_to_string(work.0.join(file)).unwrap();
        assert_in_order(&text, &["Notes", "Hello", table, "Oslo"]);
    }
}

#[test]
fn a_build_reads_the_inputs_one_time_for_two_outputs() {
    let work = Work::new("one-read");
    work.write("twice.md", "x\n\n[a]: b\n[a]: c\n");
    let (code, _, stderr) = work.output(&[
        "build", "twice.md", "data.csv", "-o", "a.html", "-o", "a.docx",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        stderr.matches("Duplicate link reference").count(),
        1,
        "{stderr}"
    );
}

#[test]
fn a_build_reads_html_word_and_images_in_their_own_formats() {
    let work = Work::new("kinds");
    work.write("page.html", "<p>Page <b>bold</b></p>");
    work.write("chart.svg", SVG);
    work.run(&["notes.md", "-o", "word.docx"]);
    assert_eq!(
        work.html(&["page.html", "word.docx", "chart.svg"]),
        "<p>Page <strong>bold</strong></p>\n\
         <h1 id=\"notes\">Notes</h1>\n\
         <p>Hello <em>there</em>.</p>\n\
         <p><img src=\"chart.svg\" alt=\"chart\" /></p>\n"
    );
}

#[test]
fn a_build_finds_the_images_in_the_folder_of_each_input() {
    let work = Work::new("folders");
    work.write("a/a.md", "![one](i.svg)\n");
    work.write("a/i.svg", SVG);
    work.write("b/b.md", "![two](i.svg)\n");
    work.write("b/i.svg", &SVG.replace("red", "blue"));
    work.write("a/a/i.svg", SVG);
    let html = work.html(&["a/a.md", "b/b.md", "a/i.svg"]);
    assert_in_order(
        &html,
        &["src=\"a/i.svg\"", "src=\"b/i.svg\"", "src=\"a/i.svg\""],
    );

    work.run(&["build", "a/a.md", "-o", "one.docx"]);
    let html = work.run(&["one.docx", "-t", "html", "--extract-media", "one"]);
    assert!(html.contains("one/media/"), "{html}");
}

#[test]
fn a_build_keeps_different_images_that_have_one_path() {
    let work = Work::new("media");
    for (name, colour) in [("a", "red"), ("b", "blue")] {
        work.write("i.svg", &SVG.replace("red", colour));
        work.write("i.md", "![i](i.svg)\n");
        work.run(&["i.md", "-o", &format!("{name}.docx")]);
    }
    let html = work.html(&["a.docx", "b.docx", "--extract-media", "out"]);
    assert_eq!(
        work.images(&html),
        [SVG.to_owned(), SVG.replace("red", "blue")]
    );
}

#[test]
fn a_build_keeps_the_images_of_presentations_that_have_one_path() {
    let work = Work::new("slides");
    let images = ["red", "blue", "lime"].map(|colour| SVG.replace("red", colour));
    for (name, image) in ["a.odp", "b.odp", "c.odp"].iter().zip(&images) {
        work.write_slides(name, image);
    }
    let html = work.html(&["a.odp", "b.odp", "c.odp", "--extract-media", "out"]);
    assert_eq!(
        image_paths(&html),
        [
            "out/Pictures/img.svg",
            "out/Pictures/img-1.svg",
            "out/Pictures/img-2.svg"
        ]
    );
    assert_eq!(work.images(&html), images);
    for link in [
        "./Pictures/img.svg",
        "Pictures/img-1.svg",
        "Pictures/img-2.svg",
    ] {
        assert!(html.contains(&format!("href=\"{link}\"")), "{html}");
    }

    work.run(&["build", "a.odp", "b.odp", "c.odp", "-o", "all.docx"]);
    let html = work.run(&["all.docx", "-t", "html", "--extract-media", "docx"]);
    assert_eq!(work.images(&html), images);
}

#[test]
fn a_build_keeps_an_image_file_whose_path_a_word_file_also_has() {
    let work = Work::new("local-media");
    work.write("i.svg", SVG);
    work.write("i.md", "![i](i.svg)\n");
    work.run(&["i.md", "-o", "a.docx"]);
    let url = image_paths(&work.run(&["a.docx", "-t", "html"])).remove(0);
    let blue = SVG.replace("red", "blue");
    work.write(&url, &blue);
    work.write("local.md", &format!("![local]({url})\n"));
    work.write("dot.md", &format!("![local](./{url})\n"));
    for local in ["local.md", "dot.md", &url, &format!("./{url}")] {
        let html = work.html(&["a.docx", local, "--extract-media", "first"]);
        assert_eq!(work.images(&html), [SVG, &blue], "{local} {html}");
        let html = work.html(&[local, "a.docx", "--extract-media", "last"]);
        assert_eq!(work.images(&html), [&blue, SVG], "{local} {html}");
    }
}

#[test]
fn an_image_path_with_escapes_stays_in_the_folder_of_its_input() {
    let work = Work::new("escapes");
    work.write("pics/a.md", "![a](my%20pic.svg)\n");
    work.write("pics/b.md", "![b](my%20other.svg)\n");
    work.write("pics/my%20pic.svg", SVG);
    work.write("pics/my other.svg", SVG);
    work.write("root.svg", SVG);
    work.write(
        "pics/c.md",
        "![c](root.svg)\n![d](https://example.org/i.svg)\n",
    );
    assert_eq!(
        image_paths(&work.html(&["pics/a.md", "pics/b.md", "pics/c.md"])),
        [
            "pics/my%20pic.svg",
            "pics/my%20other.svg",
            "root.svg",
            "https://example.org/i.svg"
        ]
    );
}

#[test]
fn a_build_embeds_an_image_file_that_the_sandbox_does_not_read_again() {
    let work = Work::new("embed");
    work.write("chart.svg", SVG);
    work.write("a/i.svg", SVG);
    for inputs in [["notes.md", "chart.svg"], ["./chart.svg", "a/i.svg"]] {
        let options = ["--sandbox", "--embed-resources"];
        let html = work.html(&[&inputs[..], &options].concat());
        let images = inputs.iter().filter(|input| input.ends_with("svg")).count();
        assert_eq!(
            html.matches("src=\"data:image/svg+xml;").count(),
            images,
            "{html}"
        );
    }
}

#[test]
fn a_sandboxed_build_does_not_tell_if_a_file_exists() {
    let work = Work::new("oracle");
    work.write("secret_target.txt", "secret");
    work.write("sub/i.svg", SVG);
    let run = |target: &str, options: &[&str]| {
        work.write("sub/a.md", &format!("![x]({target})\n"));
        let args = [
            "build",
            "sub/a.md",
            "notes.md",
            "--sandbox",
            "-o",
            "-",
            "-t",
        ];
        let (code, stdout, stderr) = work.output(&[&args, options].concat());
        assert_eq!(code, 0, "{stderr}");
        (stdout + &stderr).replace(target, "TARGET")
    };
    for options in [
        &["html"][..],
        &["html", "--embed-resources"],
        &["markdown"],
        &["json"],
    ] {
        for missing in ["../no_such_file.txt", "no_such_file.txt"] {
            assert_eq!(run("../secret_target.txt", options), run(missing, options));
        }
        assert_eq!(run("i.svg", options), run("no.svg", options));
    }
    let html = run("i.svg", &["html"]);
    assert!(html.contains("src=\"sub/TARGET\""), "{html}");
    let html = run("https://example.org/i.svg", &["html"]);
    assert!(html.contains("src=\"TARGET\""), "{html}");
}

#[test]
fn a_build_gives_a_repeated_identifier_a_new_name() {
    let work = Work::new("ids");
    work.write("a.md", "# Intro\n\n[a](#intro)\n");
    work.write("b.md", "# Intro\n\n[b](#intro)\n");
    assert_in_order(
        &work.html(&["a.md", "b.md"]),
        &[
            "id=\"intro\"",
            "href=\"#intro\"",
            "id=\"intro-1\"",
            "href=\"#intro-1\"",
        ],
    );
}

#[test]
fn a_cross_reference_stays_with_the_figure_of_its_input() {
    let work = Work::new("crossref");
    for name in ["a", "b"] {
        work.write(
            &format!("{name}.md"),
            "![P](p.svg){#fig:p}\n\nSee @Fig:p.\n",
        );
    }
    let html = work.html(&["-f", "markdown+x_crossref", "a.md", "b.md"]);
    assert_in_order(
        &html,
        &[
            "id=\"fig:p\"",
            "href=\"#fig:p\"",
            "id=\"fig:p-1\"",
            "href=\"#fig:p-1\"",
        ],
    );
}

#[test]
fn file_scope_puts_the_file_name_before_each_identifier() {
    let work = Work::new("scope");
    work.write("a.md", "# Intro\n\n[b](b.md#intro)\n");
    work.write("b.md", "# Intro\n");
    let html = work.html(&["--file-scope", "a.md", "b.md"]);
    assert_in_order(
        &html,
        &[
            "id=\"a.md__intro\"",
            "href=\"#b.md__intro\"",
            "id=\"b.md__intro\"",
        ],
    );
    work.write("i.svg", SVG);
    work.write("c.md", "![c](i.svg)\n");
    let html = work.html(&["--file-scope", "c.md", "i.svg"]);
    assert_eq!(image_paths(&html), ["i.svg", "i.svg"]);
}

#[test]
fn a_build_keeps_the_first_title_and_all_references() {
    let work = Work::new("meta");
    for (name, title) in [("a", "Alpha"), ("b", "Beta")] {
        work.write(
            &format!("{name}.md"),
            &format!(
                "---\ntitle: {title}\nreferences:\n- id: {name}\n  type: book\n  title: Book {title}\n---\n\n[@{name}]\n"
            ),
        );
    }
    let html = work.html(&["a.md", "b.md", "--citeproc", "-s"]);
    assert!(html.contains("<title>Alpha</title>"), "{html}");
    assert_in_order(
        &html,
        &["id=\"ref-a\"", "Book Alpha", "id=\"ref-b\"", "Book Beta"],
    );
}

#[test]
fn a_build_takes_an_include_from_the_folder_of_its_input() {
    let work = Work::new("include");
    for name in ["a", "b"] {
        work.write(&format!("{name}/{name}.md"), "!include part.md\n");
        work.write(&format!("{name}/part.md"), &format!("Part {name}\n"));
    }
    let html = work.html(&["-f", "markdown+x_include", "a/a.md", "b/b.md"]);
    assert_eq!(html, "<p>Part a</p>\n<p>Part b</p>\n");
}

#[test]
fn an_include_line_in_an_input_without_includes_stays_text() {
    let work = Work::new("no-include");
    work.write("weavon.yaml", "from: markdown+x_include\n");
    work.write("inc_a/a.md", "!include part.md\n");
    work.write("inc_a/part.md", "Part a\n");
    work.write("inc_a/secret.md", "LEAKED_SECRET_FROM_INC_A\n");
    work.write("inc_b/b.html", "<p>!include secret.md</p>");
    for options in [&[][..], &["--sandbox"]] {
        let inputs = ["inc_a/a.md", "inc_b/b.html"];
        let html = work.html(&[&inputs[..], options].concat());
        assert!(!html.contains("LEAKED_SECRET_FROM_INC_A"), "{html}");
        assert!(html.contains("<p>!include secret.md</p>"), "{html}");
        assert_eq!(html.contains("Part a"), options.is_empty(), "{html}");
    }
}

#[test]
fn a_build_takes_chart_data_from_the_folder_of_each_input() {
    let work = Work::new("charts");
    work.write("weavon.yaml", "from: markdown+x_charts\n");
    work.write("a/s.csv", "X,AlphaSeries\n1,10\n");
    work.write("b/s.csv", "X,BetaSeries\n1,20\n");
    work.write(
        "a/a.md",
        "# A\n\n```chart\ntype: bar\ntitle: ChartA\nsource: s.csv\n```\n",
    );
    work.write(
        "b/b.md",
        "# B\n\n```chart\ntype: bar\ntitle: ChartB\nsource: s.csv\n```\n",
    );
    work.write(
        "b/b.html",
        "<pre class=\"chart\"><code>type: bar\ntitle: FromHtml\nsource: s.csv\n</code></pre>\n",
    );
    work.run(&["trust"]);

    let html_no_leak = work.html(&["a/a.md", "b/b.html"]);
    assert!(html_no_leak.contains("ChartA"), "{html_no_leak}");
    assert!(
        !html_no_leak.contains("aria-label=\"FromHtml\""),
        "{html_no_leak}"
    );
    assert!(html_no_leak.contains("FromHtml"), "{html_no_leak}");

    let html_both = work.html(&["a/a.md", "b/b.md"]);
    assert_eq!(
        html_both
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{html_both}"
    );
    assert!(html_both.contains("ChartA"), "{html_both}");
    assert!(html_both.contains("ChartB"), "{html_both}");
    assert!(html_both.contains("10"), "{html_both}");
    assert!(html_both.contains("20"), "{html_both}");

    work.run(&[
        "build", "a/a.md", "b/b.md", "-o", "out.html", "-o", "out.tex",
    ]);
    let out_html = fs::read_to_string(work.0.join("out.html")).unwrap();
    let out_tex = fs::read_to_string(work.0.join("out.tex")).unwrap();
    assert_eq!(
        out_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{out_html}"
    );
    assert_eq!(out_tex.matches("\\includegraphics").count(), 2, "{out_tex}");
}

#[test]
fn a_joined_build_with_x_charts_keeps_each_inputs_own_format_across_outputs() {
    use std::io::Write as _;
    use std::process::Stdio;

    let work = Work::new("charts-multi-format");
    work.write("weavon.yaml", "from: markdown+x_charts\n");
    work.write("a/s.csv", "X,AlphaSeries\n1,10\n");
    work.write("b/s.csv", "X,BetaSeries\n1,20\n");
    let chart_a = "# A\n\n```chart\ntype: bar\ntitle: ChartA\nsource: s.csv\n```\n";
    work.write("a/a.md", chart_a);
    work.write(
        "b/b.md",
        "# B\n\n```chart\ntype: bar\ntitle: ChartB\nsource: s.csv\n```\n",
    );
    work.write("b/b.html", "<h2>Html heading</h2><p>Hello <b>bold</b></p>");
    work.write("b/src.md", "Hello *emph*.\n");
    work.write("b/img.svg", SVG);
    work.run(&["trust"]);
    work.run(&["b/src.md", "-o", "b/d.docx"]);

    work.run(&[
        "build",
        "a/a.md",
        "b/b.html",
        "-o",
        "html.html",
        "-o",
        "html.tex",
    ]);
    let out_html = fs::read_to_string(work.0.join("html.html")).unwrap();
    let out_tex = fs::read_to_string(work.0.join("html.tex")).unwrap();
    assert!(out_html.contains("html-heading"), "{out_html}");
    assert!(out_html.contains("<strong>bold</strong>"), "{out_html}");
    assert_eq!(
        out_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        1,
        "{out_html}"
    );
    assert!(out_tex.contains("\\subsection{Html heading}"), "{out_tex}");
    assert!(out_tex.contains("\\textbf{bold}"), "{out_tex}");
    assert_eq!(out_tex.matches("\\includegraphics").count(), 1, "{out_tex}");

    work.run(&[
        "build",
        "a/a.md",
        "b/d.docx",
        "-o",
        "docx.html",
        "-o",
        "docx.tex",
    ]);
    let docx_html = fs::read_to_string(work.0.join("docx.html")).unwrap();
    let docx_tex = fs::read_to_string(work.0.join("docx.tex")).unwrap();
    assert!(docx_html.contains("<em>emph</em>"), "{docx_html}");
    assert!(docx_tex.contains("\\emph{emph}"), "{docx_tex}");
    assert_eq!(
        docx_tex.matches("\\includegraphics").count(),
        1,
        "{docx_tex}"
    );

    work.run(&[
        "build",
        "a/a.md",
        "b/img.svg",
        "-o",
        "img.html",
        "-o",
        "img.tex",
    ]);
    let img_html = fs::read_to_string(work.0.join("img.html")).unwrap();
    let img_tex = fs::read_to_string(work.0.join("img.tex")).unwrap();
    assert!(img_html.contains("b/img.svg"), "{img_html}");
    assert!(img_tex.contains("b/img.png"), "{img_tex}");

    let stdin_chart = "# S\n\n```chart\ntype: bar\ntitle: StdinChart\nlabels: [x]\nseries:\n  - name: S\n    data: [1]\n```\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .env_remove("WEAVON_COMPAT")
        .env("XDG_STATE_HOME", work.0.join(".state"))
        .env("LOCALAPPDATA", work.0.join(".state"))
        .args([
            "build",
            "-",
            "b/b.md",
            "--from=markdown+x_charts",
            "-o",
            "stdin.html",
            "-o",
            "stdin.tex",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_chart.as_bytes())
        .unwrap();
    let stdin_run = child.wait_with_output().unwrap();
    assert_eq!(
        stdin_run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&stdin_run.stderr)
    );
    let stdin_html = fs::read_to_string(work.0.join("stdin.html")).unwrap();
    let stdin_tex = fs::read_to_string(work.0.join("stdin.tex")).unwrap();
    assert_eq!(
        stdin_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{stdin_html}"
    );
    assert_eq!(
        stdin_tex.matches("\\includegraphics").count(),
        2,
        "{stdin_tex}"
    );
}

#[test]
fn a_joined_build_with_url_and_x_charts_reads_once_across_outputs() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::process::Stdio;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;

    let dup_body = b"URL intro.\n\n[u]: /a\n[u]: /b\n".to_vec();
    let chart_body = b"# Remote\n\n```chart\ntype: bar\ntitle: RemoteChart\nlabels: [x]\nseries:\n  - name: R\n    data: [1]\n```\n".to_vec();
    let html_body = b"<h2>Remote heading</h2><p>Hello <b>world</b></p>".to_vec();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_server = Arc::clone(&hits);
    let server = thread::spawn(move || {
        for incoming in listener.incoming() {
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = incoming else {
                break;
            };
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("");
            hits_server.fetch_add(1, Ordering::AcqRel);
            let (content_type, body): (&str, &[u8]) = match path {
                "/dup.md" => ("text/markdown; charset=utf-8", &dup_body),
                "/chart.md" => ("text/markdown; charset=utf-8", &chart_body),
                "/page.html" => ("text/html; charset=utf-8", &html_body),
                _ => ("text/plain", b"not found"),
            };
            let status = if matches!(path, "/dup.md" | "/chart.md" | "/page.html") {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    struct StopServer(
        std::net::SocketAddr,
        Arc<AtomicBool>,
        Option<thread::JoinHandle<()>>,
    );
    impl Drop for StopServer {
        fn drop(&mut self) {
            self.1.store(true, Ordering::Release);
            let _ = TcpStream::connect(self.0);
            if let Some(handle) = self.2.take() {
                let _ = handle.join();
            }
        }
    }
    let _guard = StopServer(addr, stop, Some(server));
    let base = format!("http://{addr}");

    let work = Work::new("url-charts-shared");
    work.write("dup.md", "Local intro.\n\n[l]: /a\n[l]: /b\n");
    work.write("b/s.csv", "X,BetaSeries\n1,20\n");
    work.write(
        "b/b.md",
        "# B\n\n```chart\ntype: bar\ntitle: ChartB\nsource: s.csv\n```\n",
    );

    let dup_url = format!("{base}/dup.md");
    hits.store(0, Ordering::Release);
    let (code, _, stderr) = work.output(&[
        "build",
        &dup_url,
        "dup.md",
        "--from=markdown+x_charts",
        "-o",
        "url_dup.html",
        "-o",
        "url_dup.tex",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    assert_eq!(
        stderr.matches("Duplicate link reference").count(),
        2,
        "{stderr}"
    );
    let url_dup_html = fs::read_to_string(work.0.join("url_dup.html")).unwrap();
    let url_dup_tex = fs::read_to_string(work.0.join("url_dup.tex")).unwrap();
    assert_in_order(&url_dup_html, &["URL intro.", "Local intro."]);
    assert_in_order(&url_dup_tex, &["URL intro.", "Local intro."]);

    let chart_url = format!("{base}/chart.md");
    hits.store(0, Ordering::Release);
    work.run(&[
        "build",
        &chart_url,
        "b/b.md",
        "--from=markdown+x_charts",
        "-o",
        "url_chart.html",
        "-o",
        "url_chart.tex",
    ]);
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    let url_chart_html = fs::read_to_string(work.0.join("url_chart.html")).unwrap();
    let url_chart_tex = fs::read_to_string(work.0.join("url_chart.tex")).unwrap();
    assert_eq!(
        url_chart_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{url_chart_html}"
    );
    assert!(url_chart_html.contains("RemoteChart"), "{url_chart_html}");
    assert!(url_chart_html.contains("ChartB"), "{url_chart_html}");
    assert_eq!(
        url_chart_tex.matches("\\includegraphics").count(),
        2,
        "{url_chart_tex}"
    );

    let stdin_chart = "# S\n\n```chart\ntype: bar\ntitle: StdinChart\nlabels: [x]\nseries:\n  - name: S\n    data: [1]\n```\n";
    hits.store(0, Ordering::Release);
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .env_remove("WEAVON_COMPAT")
        .env("XDG_STATE_HOME", work.0.join(".state"))
        .env("LOCALAPPDATA", work.0.join(".state"))
        .args([
            "build",
            "-",
            &chart_url,
            "--from=markdown+x_charts",
            "-o",
            "stdin_url.html",
            "-o",
            "stdin_url.tex",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_chart.as_bytes())
        .unwrap();
    let stdin_run = child.wait_with_output().unwrap();
    assert_eq!(
        stdin_run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&stdin_run.stderr)
    );
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    let stdin_url_html = fs::read_to_string(work.0.join("stdin_url.html")).unwrap();
    let stdin_url_tex = fs::read_to_string(work.0.join("stdin_url.tex")).unwrap();
    assert_eq!(
        stdin_url_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{stdin_url_html}"
    );
    assert_eq!(
        stdin_url_tex.matches("\\includegraphics").count(),
        2,
        "{stdin_url_tex}"
    );

    work.write("weavon.yaml", "from: markdown+x_charts\n");
    work.run(&["trust"]);
    let page_url = format!("{base}/page.html");
    hits.store(0, Ordering::Release);
    work.run(&[
        "build",
        &page_url,
        "b/b.md",
        "-o",
        "yaml_url.html",
        "-o",
        "yaml_url.tex",
    ]);
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    let yaml_html = fs::read_to_string(work.0.join("yaml_url.html")).unwrap();
    let yaml_tex = fs::read_to_string(work.0.join("yaml_url.tex")).unwrap();
    assert!(yaml_html.contains("remote-heading"), "{yaml_html}");
    assert!(yaml_html.contains("<strong>world</strong>"), "{yaml_html}");
    assert_eq!(
        yaml_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        1,
        "{yaml_html}"
    );
    assert!(
        yaml_tex.contains("\\subsection{Remote heading}"),
        "{yaml_tex}"
    );
    assert!(yaml_tex.contains("\\textbf{world}"), "{yaml_tex}");
    assert_eq!(
        yaml_tex.matches("\\includegraphics").count(),
        1,
        "{yaml_tex}"
    );
}

#[test]
fn a_joined_file_build_with_x_charts_warns_once_across_outputs() {
    use std::io::Write as _;
    use std::process::Stdio;

    let work = Work::new("charts-warn-once");
    work.write("dup.md", "text\n\n[dup]: /x\n[dup]: /y\n");
    work.write("b/s.csv", "X,BetaSeries\n1,20\n");
    work.write(
        "b/b.md",
        "# B\n\n```chart\ntype: bar\ntitle: ChartB\nsource: s.csv\n```\n",
    );

    let (code, _, stderr) = work.output(&[
        "build",
        "dup.md",
        "b/b.md",
        "--from=markdown+x_charts",
        "-o",
        "out.html",
        "-o",
        "out.tex",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        stderr.matches("Duplicate link reference").count(),
        1,
        "{stderr}"
    );
    let out_html = fs::read_to_string(work.0.join("out.html")).unwrap();
    let out_tex = fs::read_to_string(work.0.join("out.tex")).unwrap();
    assert_eq!(
        out_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        1,
        "{out_html}"
    );
    assert_eq!(out_tex.matches("\\includegraphics").count(), 1, "{out_tex}");

    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .env_remove("WEAVON_COMPAT")
        .env("XDG_STATE_HOME", work.0.join(".state"))
        .env("LOCALAPPDATA", work.0.join(".state"))
        .args([
            "build",
            "-",
            "b/b.md",
            "--from=markdown+x_charts",
            "-o",
            "latin1.html",
            "-o",
            "latin1.tex",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"h\xe9llo *w*\n")
        .unwrap();
    let latin1_run = child.wait_with_output().unwrap();
    let latin1_stderr = String::from_utf8_lossy(&latin1_run.stderr);
    assert_eq!(latin1_run.status.code(), Some(0), "{latin1_stderr}");
    assert_eq!(
        latin1_stderr.matches("W_NOT_UTF8_ENCODED").count(),
        1,
        "{latin1_stderr}"
    );
    let latin1_html = fs::read_to_string(work.0.join("latin1.html")).unwrap();
    let latin1_tex = fs::read_to_string(work.0.join("latin1.tex")).unwrap();
    assert!(latin1_html.contains("<em>w</em>"), "{latin1_html}");
    assert!(latin1_tex.contains("\\emph{w}"), "{latin1_tex}");
    assert_eq!(
        latin1_html
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        1,
        "{latin1_html}"
    );
    assert_eq!(
        latin1_tex.matches("\\includegraphics").count(),
        1,
        "{latin1_tex}"
    );
}

#[test]
fn a_joined_build_with_project_rst_or_ipynb_reuses_run_format_parts_across_outputs() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;

    let rst_body = b"Remote\n======\n\nRemote *rst* body.\n".to_vec();
    let nb_body = br#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["Remote notebook"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#.to_vec();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_server = Arc::clone(&hits);
    let server = thread::spawn(move || {
        for incoming in listener.incoming() {
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = incoming else {
                break;
            };
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("");
            hits_server.fetch_add(1, Ordering::AcqRel);
            let (status, content_type, body): (&str, &str, &[u8]) = match path {
                "/a.md" => ("200 OK", "text/plain; charset=utf-8", &rst_body),
                "/nb.md" => ("200 OK", "application/json; charset=utf-8", &nb_body),
                _ => ("404 Not Found", "text/plain", b"not found"),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    struct StopServer(
        std::net::SocketAddr,
        Arc<AtomicBool>,
        Option<thread::JoinHandle<()>>,
    );
    impl Drop for StopServer {
        fn drop(&mut self) {
            self.1.store(true, Ordering::Release);
            let _ = TcpStream::connect(self.0);
            if let Some(handle) = self.2.take() {
                let _ = handle.join();
            }
        }
    }
    let _guard = StopServer(addr, stop, Some(server));
    let base = format!("http://{addr}");

    let rst_work = Work::new("project-rst-url");
    rst_work.write("weavon.yaml", "from: rst\n");
    rst_work.run(&["trust"]);
    rst_work.write("b.md", "Local\n=====\n\nLocal *rst* body.\n");
    let rst_url = format!("{base}/a.md");
    hits.store(0, Ordering::Release);
    let (code, _, stderr) =
        rst_work.output(&["build", &rst_url, "b.md", "-o", "o.html", "-o", "o.tex"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    let rst_html = fs::read_to_string(rst_work.0.join("o.html")).unwrap();
    let rst_tex = fs::read_to_string(rst_work.0.join("o.tex")).unwrap();
    assert_in_order(&rst_html, &["Remote", "<em>rst</em>", "Local"]);
    assert_in_order(&rst_tex, &["Remote", "\\emph{rst}", "Local"]);

    fs::write(rst_work.0.join("latin1.md"), b"h\xe9llo *rst*\n").unwrap();
    let (warn_code, _, warn_stderr) = rst_work.output(&[
        "build",
        "latin1.md",
        "b.md",
        "-o",
        "warn.html",
        "-o",
        "warn.tex",
    ]);
    assert_eq!(warn_code, 0, "{warn_stderr}");
    assert_eq!(
        warn_stderr.matches("W_NOT_UTF8_ENCODED").count(),
        1,
        "{warn_stderr}"
    );
    let warn_html = fs::read_to_string(rst_work.0.join("warn.html")).unwrap();
    let warn_tex = fs::read_to_string(rst_work.0.join("warn.tex")).unwrap();
    assert!(warn_html.contains("<em>rst</em>"), "{warn_html}");
    assert!(warn_tex.contains("\\emph{rst}"), "{warn_tex}");

    let nb_work = Work::new("project-ipynb-url");
    nb_work.write("weavon.yaml", "from: ipynb\n");
    nb_work.run(&["trust"]);
    nb_work.write(
        "local.md",
        r#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["Local notebook"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    );
    let nb_url = format!("{base}/nb.md");
    hits.store(0, Ordering::Release);
    let (nb_code, _, nb_stderr) = nb_work.output(&[
        "build", &nb_url, "local.md", "-o", "nb1.html", "-o", "nb2.html",
    ]);
    assert_eq!(nb_code, 0, "{nb_stderr}");
    assert_eq!(hits.load(Ordering::Acquire), 1, "URL must be fetched once");
    let nb1_html = fs::read_to_string(nb_work.0.join("nb1.html")).unwrap();
    let nb2_html = fs::read_to_string(nb_work.0.join("nb2.html")).unwrap();
    assert_in_order(&nb1_html, &["Remote notebook", "Local notebook"]);
    assert_in_order(&nb2_html, &["Remote notebook", "Local notebook"]);

    let (diff_code, _, diff_stderr) = nb_work.output(&[
        "build",
        &nb_url,
        "local.md",
        "-o",
        "nb_diff.html",
        "-o",
        "nb_diff.tex",
    ]);
    assert_eq!(diff_code, 6, "{diff_stderr}");
}

#[test]
fn a_given_format_reads_each_input_and_a_project_format_reads_markdown() {
    let work = Work::new("from");
    work.write("plain.txt", "x,y\n1,2\n");
    let html = work.html(&["-f", "csv", "data.csv", "plain.txt"]);
    assert_in_order(&html, &["<th>City</th>", "<table>", "<th>x</th>"]);

    work.write("weavon.yaml", "from: markdown-superscript\n");
    work.write("notes.md", "a\n");
    work.write("more.md", "b^c^\n");
    let html = work.html(&["notes.md", "more.md", "data.csv"]);
    assert_in_order(&html, &["<p>a</p>", "<p>b^c^</p>", "<th>City</th>"]);
}

#[test]
fn a_build_with_a_missing_input_writes_no_output() {
    let work = Work::new("missing");
    let (code, _, stderr) = work.output(&["build", "notes.md", "no.csv", "-o", "out.html"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("no.csv"), "{stderr}");
    assert!(!work.0.join("out.html").exists());
}

#[test]
fn a_plain_conversion_still_reads_all_inputs_in_one_format() {
    let work = Work::new("plain");
    work.run(&["notes.md", "-o", "word.docx"]);
    for mode in [&[][..], &["--compat=pandoc"][..]] {
        for (inputs, expected) in [
            (["notes.md", "word.docx"], 95),
            (["word.docx", "notes.md"], 63),
        ] {
            let (code, _, stderr) = work.output(&[mode, &inputs, &["-o", "out.html"]].concat());
            assert_eq!(code, expected, "{mode:?} {inputs:?} {stderr}");
            assert!(!work.0.join("out.html").exists());
        }
    }
}
