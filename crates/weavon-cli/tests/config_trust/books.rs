use super::{Run, Work, says};

const FORMAT_FILTER: &str = "function Str(el) return pandoc.Str(el.text .. '-' .. FORMAT) end\n";

const BANG_FILTER: &str = "function Str(el) return pandoc.Str(el.text .. '!') end\n";

fn book(name: &str, config: &str) -> Work {
    let work = Work::new(name);
    work.write("p/ch1.md", "# One\n\nword\n");
    work.write("p/ch2.md", "# Two\n\nword\n");
    work.write("p/format.lua", FORMAT_FILTER);
    work.write("p/bang.lua", BANG_FILTER);
    work.write("p/weavon.yaml", config);
    work
}

fn built(run: &Run, targets: usize) {
    assert_eq!(run.code, 0, "{}", run.stderr);
    says(
        run,
        &format!("Built {targets}/{targets} targets (0 failed)"),
    );
}

fn text_of(work: &Work, output: &str) -> String {
    let path = work.path("p/dist").join(output);
    let path = path.to_string_lossy();
    let run = work.run("p", &["--no-config", "-t", "plain", &path]);
    assert_eq!(run.code, 0, "{output}: {}", run.stderr);
    run.stdout
}

fn html_text(work: &Work) -> String {
    std::fs::read_to_string(work.path("p/dist/index.html")).expect("the HTML book is written")
}

#[test]
fn each_target_runs_the_lua_filter_with_its_own_format() {
    let work = book(
        "book-lua-format",
        "chapters: [ch1.md, ch2.md]\ntargets: [html, epub, pdf]\nlua-filters: [format.lua]\n",
    );
    built(&work.run("p", &["build", "--config", "weavon.yaml"]), 3);
    let html = html_text(&work);
    assert!(html.contains("word-html"), "{html}");
    assert!(
        !html.contains("word-epub") && !html.contains("word-latex"),
        "{html}"
    );
    let epub = text_of(&work, "book.epub");
    assert!(epub.contains("word-epub"), "{epub}");
    assert!(
        !epub.contains("word-html") && !epub.contains("word-latex"),
        "{epub}"
    );
    let pdf = text_of(&work, "book.pdf");
    assert!(pdf.contains("word-latex"), "{pdf}");
    assert!(
        !pdf.contains("word-html") && !pdf.contains("word-epub"),
        "{pdf}"
    );
}

#[cfg(unix)]
#[test]
fn json_filters_of_weavon_yaml_run_before_the_filters_of_the_command_line() {
    let work = book(
        "book-json-order",
        "chapters: [ch1.md, ch2.md]\ntargets: [html, epub]\nfilters: [./tag.sh]\n",
    );
    super::programs::executable(
        &work,
        "p/tag.sh",
        &crate::tool_path::sh_script("sed \"s/\\\"word\\\"/\\\"word-json-$1\\\"/g\"\n"),
    );
    let run = work.run("p", &["build", "--config", "weavon.yaml", "-L", "bang.lua"]);
    built(&run, 2);
    let html = html_text(&work);
    assert!(html.contains("word-json-html!"), "{html}");
    let epub = text_of(&work, "book.epub");
    assert!(epub.contains("word-json-epub!"), "{epub}");

    let run = work.run(
        "p",
        &[
            "build",
            "--no-config",
            "--target",
            "html",
            "ch1.md",
            "--lua-filter=bang.lua",
            "-F",
            "./tag.sh",
        ],
    );
    built(&run, 1);
    let html = html_text(&work);
    assert!(html.contains("word!"), "{html}");
    assert!(!html.contains("word-json"), "{html}");
}

#[test]
fn a_changed_filter_applies_to_the_next_build_with_the_cache() {
    let work = book(
        "book-filter-cache",
        "chapters: [ch1.md, ch2.md]\ntargets: [html, epub]\nlua-filters: [format.lua]\n",
    );
    built(&work.run("p", &["build", "--config", "weavon.yaml"]), 2);
    assert!(html_text(&work).contains("word-html"));
    assert!(work.path("p/.weavon-cache").is_dir());

    work.write("p/format.lua", BANG_FILTER);
    built(&work.run("p", &["build", "--config", "weavon.yaml"]), 2);
    let html = html_text(&work);
    assert!(
        html.contains("word!") && !html.contains("word-html"),
        "{html}"
    );
    let epub = text_of(&work, "book.epub");
    assert!(
        epub.contains("word!") && !epub.contains("word-epub"),
        "{epub}"
    );

    work.write(
        "p/weavon.yaml",
        "chapters: [ch1.md, ch2.md]\ntargets: [html, epub]\n",
    );
    built(&work.run("p", &["build", "--config", "weavon.yaml"]), 2);
    let html = html_text(&work);
    assert!(html.contains(">word<") && !html.contains("word!"), "{html}");
}

#[test]
fn a_book_runs_the_filters_of_weavon_yaml_only_after_weavon_trust() {
    let config = "chapters: [ch1.md, ch2.md]\ntargets: [html, epub]\nlua-filters: [format.lua]\n";
    let work = book("book-trust", config);
    let refused = work.run("p", &["build"]);
    assert_eq!(refused.code, 6, "{}", refused.stderr);
    says(
        &refused,
        "weavon build: refused to build with skipped settings from weavon.yaml",
    );
    assert!(!work.path("p/dist").exists());

    assert_eq!(work.run("p", &["trust"]).code, 0);
    built(&work.run("p", &["build"]), 2);
    assert!(html_text(&work).contains("word-html"));

    work.write("p/format.lua", &format!("{FORMAT_FILTER}-- changed\n"));
    let changed = work.run("p", &["build", "--force"]);
    assert_eq!(changed.code, 6, "{}", changed.stderr);
    says(
        &changed,
        "weavon build: format.lua changed after 'weavon trust', so the build stops.",
    );
}

#[test]
fn each_target_runs_the_lua_bytes_that_weavon_trust_hashed() {
    let work = book(
        "book-hashed",
        "chapters: [ch1.md, ch2.md]\ntargets: [html, epub]\nlua-filters: [first.lua, second.lua]\njobs: 1\n",
    );
    work.write(
        "p/first.lua",
        "local file = io.open('second.lua', 'w')\nfile:write(\"function Str(el) return pandoc.Str('CHANGED') end\\n\")\nfile:close()\n",
    );
    work.write("p/second.lua", FORMAT_FILTER);
    assert_eq!(work.run("p", &["trust"]).code, 0);
    built(&work.run("p", &["build"]), 2);
    let html = html_text(&work);
    assert!(
        html.contains("word-html") && !html.contains("CHANGED"),
        "{html}"
    );
    let epub = text_of(&work, "book.epub");
    assert!(
        epub.contains("word-epub") && !epub.contains("CHANGED"),
        "{epub}"
    );
}

#[test]
fn the_sandbox_skips_weavon_yaml_and_runs_a_command_line_filter_in_the_lua_sandbox() {
    let work = book(
        "book-sandbox",
        "chapters: [ch1.md, ch2.md]\ntargets: [html]\nlua-filters: [bang.lua]\n",
    );
    work.write("p/secret.txt", "secret\n");
    work.write(
        "p/read.lua",
        "function Str(el) local f = io.open('secret.txt') return pandoc.Str(f and f:read('l') or 'closed') end\n",
    );
    let run = work.run(
        "p",
        &[
            "build",
            "--sandbox",
            "--target",
            "html",
            "ch1.md",
            "--lua-filter",
            "format.lua",
        ],
    );
    built(&run, 1);
    let html = html_text(&work);
    assert!(
        html.contains("word-html") && !html.contains("word!"),
        "{html}"
    );

    let run = work.run(
        "p",
        &[
            "build",
            "--sandbox",
            "--target",
            "html",
            "ch1.md",
            "-L",
            "read.lua",
        ],
    );
    built(&run, 1);
    let html = html_text(&work);
    assert!(
        html.contains(">closed<") && !html.contains("secret"),
        "{html}"
    );

    let run = work.run(
        "p",
        &[
            "build",
            "--no-config",
            "--target",
            "html",
            "ch1.md",
            "-L",
            "read.lua",
        ],
    );
    built(&run, 1);
    assert!(html_text(&work).contains(">secret<"));
}

fn zip_texts(path: &std::path::Path) -> String {
    use std::io::Read as _;
    let bytes = std::fs::read(path).expect("the ZIP file is read");
    let mut out = String::new();
    let mut at = 0;
    while let Some(start) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(4).position(|w| w == b"PK\x03\x04"))
    {
        let header = at + start;
        let field = |offset: usize, len: usize| {
            bytes
                .get(header + offset..header + offset + len)
                .map_or(0, |b| {
                    b.iter()
                        .rev()
                        .fold(0usize, |n, x| n * 256 + usize::from(*x))
                })
        };
        let (method, size, name_len, extra_len) =
            (field(8, 2), field(18, 4), field(26, 2), field(28, 2));
        let data_start = header + 30 + name_len + extra_len;
        let data = bytes.get(data_start..data_start + size).unwrap_or_default();
        if method == 8 {
            let mut text = Vec::new();
            let _ = flate2::read::DeflateDecoder::new(data).read_to_end(&mut text);
            out.push_str(&String::from_utf8_lossy(&text));
        } else {
            out.push_str(&String::from_utf8_lossy(data));
        }
        at = data_start.max(header + 4);
    }
    out
}

#[cfg(unix)]
#[test]
fn the_sandbox_starts_no_interpreter_and_no_wasm_runtime_for_a_book_filter() {
    let work = book("book-sandbox-programs", "chapters: [ch1.md]\n");
    let started = work.path("started");
    let program =
        crate::tool_path::sh_script(&format!("echo \"$0\" >> '{}'\ncat\n", started.display()));
    super::programs::executable(&work, "bin/python", &program);
    super::programs::executable(&work, "bin/wasmtime", &program);
    work.write("p/filt.py", "print('filter')\n");
    std::fs::write(work.path("p/comp.wasm"), b"\0asm\x0d\0\x01\0").expect("the module is written");
    let path = format!(
        "{}:{}",
        work.path("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    for filter in ["./filt.py", "comp.wasm"] {
        let build = |mode: &str| {
            let args = ["build", mode, "--target", "html", "ch1.md", "-F", filter];
            work.run_with_path("p", &args, &path)
        };
        let run = build("--sandbox");
        assert_ne!(run.code, 0, "{filter}: {}", run.stderr);
        assert!(!started.exists(), "{filter}: {}", run.stderr);

        let run = build("--no-config");
        assert!(started.exists(), "{filter}: {}", run.stderr);
        std::fs::remove_file(&started).expect("the mark is removed");
    }
}

#[test]
fn a_lua_filter_leaves_the_epub_of_the_sandbox_as_it_was() {
    let work = book("book-epub-state", "chapters: [ch1.md]\n");
    work.write("ddir/epub.css", "/* the css of PANDOC_DATA_DIRS */\n");
    work.write("p/noop.lua", "");
    let data_dirs = work.path("ddir");
    let data_dirs = data_dirs.to_string_lossy();
    let epub = |filters: &[&str]| {
        let mut args = vec!["build", "--sandbox", "--target", "epub", "ch1.md"];
        args.extend(filters);
        let run = work.run_with_env("p", &args, &[("PANDOC_DATA_DIRS", &data_dirs)]);
        built(&run, 1);
        zip_texts(&work.path("p/dist/ch1.epub"))
    };
    let title = |epub: &str| {
        let start = epub.find("<dc:title").expect("the EPUB has a title");
        let end = start + epub[start..].find("</dc:title>").expect("the title ends");
        epub[start..end].to_owned()
    };
    let unfiltered = epub(&[]);
    let filtered = epub(&["-L", "noop.lua"]);
    assert_eq!(title(&filtered), title(&unfiltered));
    assert!(!unfiltered.contains("PANDOC_DATA_DIRS"), "{unfiltered}");
    assert!(!filtered.contains("PANDOC_DATA_DIRS"), "{filtered}");
}

#[cfg(unix)]
#[test]
fn each_parallel_target_gives_its_json_filter_the_filter_variables() {
    let work = book("book-parallel-hosts", "chapters: [ch1.md]\n");
    super::programs::executable(
        &work,
        "p/mark.sh",
        &crate::tool_path::sh_script(
            "sed \"s/\\\"word\\\"/\\\"word-$1-${PANDOC_VERSION:+version}-${PANDOC_API_VERSION:+api}-${PANDOC_READER_OPTIONS:+options}\\\"/g\"\n",
        ),
    );
    let mut args = vec!["build", "--no-config", "-j", "4", "ch1.md"];
    for format in ["html", "epub", "docx", "odt"] {
        args.extend(["--target", format]);
    }
    for _ in 0..8 {
        args.extend(["-F", "./mark.sh"]);
    }
    built(&work.run("p", &args), 4);
    let html = html_text(&work);
    assert!(html.contains("word-html-version-api-options"), "{html}");
    for format in ["epub", "docx", "odt"] {
        let text = text_of(&work, &format!("ch1.{format}"));
        let mark = format!("word-{format}-version-api-options");
        assert!(text.contains(&mark), "{format}: {text}");
    }
}

#[test]
fn an_html_target_gives_filters_a_table_of_contents_by_default() {
    let work = book(
        "book-filter-toc",
        "chapters: [ch1.md]\ntargets: [html]\ntoc: false\n",
    );
    work.write(
        "p/toc.lua",
        "function Str(el) return pandoc.Str(el.text .. '-toc-' .. tostring(PANDOC_WRITER_OPTIONS.table_of_contents)) end\n",
    );
    let run = work.run(
        "p",
        &[
            "build",
            "--no-config",
            "--target",
            "html",
            "ch1.md",
            "-L",
            "toc.lua",
        ],
    );
    built(&run, 1);
    let html = html_text(&work);
    assert!(html.contains("word-toc-true"), "{html}");

    built(
        &work.run("p", &["build", "--config", "weavon.yaml", "-L", "toc.lua"]),
        1,
    );
    let html = html_text(&work);
    assert!(html.contains("word-toc-false"), "{html}");
}
