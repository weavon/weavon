use super::{Work, run_in};

/// Regression for the HTML book sidebar and code blocks on a narrow screen.
#[test]
fn book_html_sidebar_collapses_on_narrow_screens() {
    let work = Work::new("book-mobile");
    work.write(
        "book/ch01.md",
        "# One {#one}\n\n```c\nint main(void) { return 0; }\n```\n",
    );
    for (meta, label) in [
        ("", "Contents"),
        ("metadata:\n  lang: de\n", "Inhaltsverzeichnis"),
        (
            "metadata:\n  toc-title: Table of Contents\n",
            "Table of Contents",
        ),
    ] {
        work.write(
            "book/weavon.yaml",
            format!(
                "title: T\nauthor: A\nchapters: [ch01.md]\n\
                 targets:\n  html:\n    search: true\n{meta}"
            ),
        );
        let built = run_in(&work.path("book"), &["build", "--config", "weavon.yaml"]);
        assert_eq!(built.code, 0, "{meta}{}", built.stderr);
        let html = std::fs::read_to_string(work.path("book/dist/index.html")).expect("read html");

        let sidebar = html
            .split_once("<aside class=\"sidebar\">")
            .and_then(|(_, rest)| rest.split_once("</aside>"))
            .map(|(aside, _)| aside)
            .expect("sidebar");
        let details = sidebar
            .trim_start()
            .strip_prefix("<details id=\"book-sidebar\" open>")
            .and_then(|rest| rest.split_once("</details>"))
            .map(|(details, _)| details)
            .expect("sidebar wrapped in <details open>");
        assert!(
            details
                .trim_start()
                .starts_with(&format!("<summary>{label}</summary>")),
            "{meta}{details}"
        );
        for marker in [
            "<p class=\"book-title\">T</p>",
            "<p class=\"book-author\">A</p>",
            "<input id=\"book-search\"",
            "<nav id=\"book-toc\"",
        ] {
            assert!(details.contains(marker), "{meta}missing {marker}");
        }

        assert!(!html.contains("position:static"), "{meta}");
        assert!(
            html.contains("@media(max-width:800px){body{grid-template-columns:minmax(0,1fr)}"),
            "{meta}"
        );
        let wrapper_scrolls = html
            .find("div.sourceCode { overflow: auto; }")
            .expect("highlighting CSS");
        let pre_scrolls = html
            .find("pre.sourceCode{overflow-x:auto}")
            .expect("code block scrolls inside the <pre>");
        assert!(wrapper_scrolls < pre_scrolls, "{meta}");
    }
}
