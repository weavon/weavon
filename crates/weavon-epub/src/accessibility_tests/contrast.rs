use std::time::{Duration, Instant};

use super::*;

const CONTRAST: &str = "epub-a11y-color-contrast";

fn styled(css: &str, html: &str) -> Files {
    let css = css.replace('&', "&amp;");
    let style = format!("</title><style>{css}</style>");
    epub3().page(html).edit(PAGE, "</title>", &style)
}

fn is_low(css: &str, html: &str) -> bool {
    let ids = styled(css, html).ids();
    assert!(ids.is_empty() || ids == [CONTRAST], "{css} {html}: {ids:?}");
    !ids.is_empty()
}

fn is_low_inline(style: &str) -> bool {
    is_low("", &format!("<p style=\"{style}\">Some words</p>"))
}

#[test]
fn epub_a11y_measures_the_contrast_of_wcag() {
    for (color, size, low) in [
        ("#767676", "16px", false),
        ("#777777", "16px", true),
        ("#949494", "24px", false),
        ("#959595", "24px", true),
        ("#949494", "23.9px", true),
        ("#949494", "18pt", false),
        ("#949494", "1.5em", false),
        ("#949494", "150%", false),
        ("#949494", "1.4rem", true),
        ("#949494", "14pt", true),
        ("#949494", "14pt;font-weight:bold", false),
        ("#949494", "14pt;font-weight:600", true),
        ("#949494", "13pt;font-weight:700", true),
        ("#949494", "calc(1px + 3vw)", false),
        ("#959595", "calc(1px + 3vw)", true),
    ] {
        let style = format!("background-color:#fff;color:{color};font-size:{size}");
        assert_eq!(is_low_inline(&style), low, "{style}");
    }
    let page = "<p style=\"color: #777777; background-color: white\">Some <i>words</i></p>";
    assert_eq!(
        styled("", page).messages(),
        [
            "The text \"Some\" has the contrast 4.47 to 1 (#777777 on #ffffff). The minimum is 4.5 to 1."
        ]
    );
}

#[test]
fn epub_a11y_needs_both_colors_from_the_book() {
    for style in [
        "color:#eee",
        "background-color:#333",
        "color:#eee;background-color:transparent",
        "color:#eee;background-color:inherit",
        "color:#eee;background:none",
        "color:#eee;background:rgba(255,255,255,.5)",
        "color:#eee;background:#fff url(paper.png)",
        "color:#eee;background:linear-gradient(#000,#111)",
        "color:#eee;background-color:#fff;background-image:url(night.png)",
        "color:initial;background-color:#fff",
        "color:CanvasText;background-color:#fff",
        "color:var(--ink);background-color:#fff",
        "color:color-mix(in srgb, red, blue);background-color:#fff",
        "color:#eee;background-color:Canvas",
        "color:#eee;background-color:#fff;opacity:.5",
        "color:#eee;background-color:#fff;display:none",
        "color:#eee;background-color:#fff;visibility:hidden",
        "color:#eee;background-color:#fff;-webkit-text-fill-color:#000",
        "color:#eee;background-color:#fff;all:unset",
    ] {
        assert!(!is_low_inline(style), "{style}");
    }
    for html in [
        "<div style=\"color:#eee;background-color:#fff\"><p><a href=\"#x\">The guide</a></p></div>",
        "<div style=\"color:#eee;background-color:#fff\"><p><mark>Words</mark></p></div>",
        "<div style=\"color:#eee;background-color:#fff\"><p><button>Words</button></p></div>",
        "<div style=\"background-color:#fff\"><p style=\"color:#eee;position:absolute\">Words</p></div>",
        "<p style=\"color:#eee;background-color:#fff\"> *** <img src=\"a.png\" alt=\"A cat\"/></p>",
        "<p><button disabled=\"disabled\" style=\"color:#eee;background-color:#fff\">Go</button></p>",
        "<div style=\"background:url(a.png)\"><p style=\"color:#eee;background:inherit;background-color:#fff\">Words</p></div>",
        "<table bgcolor=\"#000000\" style=\"color:#eee\"><tr><td>Words</td></tr></table>",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" style=\"color:#eee;background:#fff\"><text>Words</text></svg>",
    ] {
        assert!(!is_low("", html), "{html}");
    }
}

#[test]
fn epub_a11y_takes_colors_from_the_ancestors() {
    for html in [
        "<div style=\"background:#fff\"><p style=\"color:#eee\">Words</p></div>",
        "<div style=\"color:#eee\"><p style=\"background:#fff\">Words</p></div>",
        "<div style=\"color:#eee;background:#fff\"><p><b>Words</b></p></div>",
        "<div style=\"background:#fff;color:#eee\"><a href=\"#x\" style=\"color:inherit\">The guide</a></div>",
        "<div style=\"background:#fff\"><p style=\"background:rgba(0,0,0,.1);color:#ccc\">Words</p></div>",
        "<div style=\"background:#fff\"><p style=\"color:rgba(0,0,0,.3)\">Words</p></div>",
        "<p aria-hidden=\"true\" style=\"color:#eee;background:#fff\">Words</p>",
    ] {
        assert!(is_low("", html), "{html}");
    }
    let html =
        "<div style=\"color:#eee;background:#fff\"><p style=\"background:#111\">Words</p></div>";
    assert!(!is_low("", html));
    let html = "<div style=\"font-size:2em;color:#888;background:#fff\"><p style=\"font-size:.6em\">Words</p></div>";
    assert!(is_low("", html));
    assert!(!is_low("", &html.replace(".6em", ".9em")));
    assert!(!is_low(
        "h2 { color: #888; background: #fff }",
        "<h2>Words</h2>"
    ));
    assert!(is_low(
        "h2 { color: #999; background: #fff }",
        "<h2>Words</h2>"
    ));
}

#[test]
fn epub_a11y_reads_each_form_of_a_color() {
    for color in [
        "#eee",
        "#EEEEEE",
        "#eeef",
        "#eeeeeeff",
        "rgb(238,238,238)",
        "RGB( 238 238 238 )",
        "rgb(93.3% 93.3% 93.3% / 100%)",
        "rgba(238, 238, 238, 1)",
        "hsl(0, 0%, 93%)",
        "hsl(120deg 0% 93% / 1)",
        "LightYellow",
        "#eee !important",
    ] {
        assert!(
            is_low_inline(&format!("color:{color};background:#fff")),
            "{color}"
        );
        assert!(
            !is_low_inline(&format!("color:{color};background:#000")),
            "{color}"
        );
    }
}

#[test]
fn epub_a11y_ignores_a_value_that_is_not_a_color() {
    for color in ["#ee", "#eeeee", "#ggg", "", "rgb(1,2)", "12px"] {
        let style = format!("color:#000;background:#fff;color:{color}");
        assert!(!is_low_inline(&style), "{color}");
        let style = format!("color:#eee;background:#fff;color:{color}");
        assert!(is_low_inline(&style), "{color}");
    }
}

#[test]
fn epub_a11y_applies_the_cascade() {
    let low = "color: #eee; background-color: #fff";
    let good = "color: #000; background-color: #fff";
    let html = "<div class=\"box wide\" id=\"d\"><p class=\"note\">Some words</p></div>";
    for (css, expected) in [
        (format!("p {{ {low} }}"), true),
        (format!(".note {{ {low} }}"), true),
        (format!("p.note {{ {low} }}"), true),
        (format!("#d {{ {low} }}"), true),
        (format!("* {{ {low} }}"), true),
        (format!("body {{ {low} }}"), true),
        (format!(":root {{ {low} }}"), true),
        (format!("div p {{ {low} }}"), true),
        (format!("div > .note {{ {low} }}"), true),
        (format!("body .wide.box p {{ {low} }}"), true),
        (format!("h1, .note {{ {low} }}"), true),
        (format!("body > p {{ {low} }}"), false),
        (format!("section p {{ {low} }}"), false),
        (format!(".note.box {{ {low} }}"), false),
        (format!("P {{ {low} }}"), false),
        (format!("p {{ {low} }} p {{ {good} }}"), false),
        (format!("p {{ {good} }} p {{ {low} }}"), true),
        (format!(".note {{ {good} }} p {{ {low} }}"), false),
        (
            format!("#d p {{ {good} }} body div p.note {{ {low} }}"),
            false,
        ),
        (
            format!("p {{ color: #eee !important }} .note {{ {good} }}"),
            true,
        ),
        (format!("p {{ {low} }} /* p {{ {good} }} */"), true),
        (format!("p {{ content: '}}'; {low} }}"), true),
        (
            format!("@charset 'utf-8'; @page {{ margin: 1em }} p {{ {low} }}"),
            true,
        ),
        (
            format!("@font-face {{ src: url(a;b.ttf) }} p {{ {low} }}"),
            true,
        ),
        (format!("@media screen {{ p {{ {low} }} }}"), true),
        (format!("@media print {{ p {{ {low} }} }}"), false),
        (
            format!("@media (prefers-color-scheme: dark) {{ p {{ {low} }} }}"),
            false,
        ),
        (
            format!("p {{ {low} }} @media print {{ p {{ {good} }} }}"),
            true,
        ),
    ] {
        assert_eq!(is_low(&css, html), expected, "{css}");
    }
    let css = format!(".note {{ {low} }}");
    let inline = html.replace(
        "class=\"note\"",
        &format!("class=\"note\" style=\"{good}\""),
    );
    assert!(!is_low(&css, &inline));
    assert!(is_low(&css.replace("#eee", "#eee !important"), &inline));
}

#[test]
fn epub_a11y_does_not_guess_the_colors_of_a_rule() {
    let html = "<div class=\"box\"><p class=\"note\">Some words</p></div>";
    // A program ignores the rule, because the first selector is not correct.
    let css = "p::before b, .note { color: #eee; background: #fff }";
    assert!(!is_low(css, html));
    let low = "p { color: #eee; background-color: #fff }";
    for css in [
        "p:first-child { color: #000 }",
        "h1 + p { color: #000 }",
        "h1 ~ p { color: #000 }",
        "[class] { color: #000 }",
        "p:not(.x) { color: #000 }",
        ":is(p, h1) { background: #000 }",
        ".n\\6fte { color: #000 }",
        "@media (min-width: 1em) { p { color: #000 } }",
        "@supports (color: red) { p { color: #000 } }",
        "@layer a { p { color: #000 } }",
        "@import 'other.css';",
        "div { p { color: #000 } }",
        ".box { & p { color: #000 } }",
        "p, h1:unknown { color: #000 }",
    ] {
        assert!(!is_low(&format!("{css} {low} {css}"), html), "{css}");
    }
    for css in [
        "p:hover { color: #000 }",
        "p::before { color: #000 }",
        "p::first-line { color: #000 }",
        "h1:first-child { color: #000 }",
        "p.x[class] { color: #000 }",
        "p:first-child { margin: 0 }",
        "a:hover b, .x::before { color: #000 }",
    ] {
        assert!(is_low(&format!("{low} {css}"), html), "{css}");
    }
}

#[test]
fn epub_a11y_reads_the_style_files_of_the_book() {
    let book = |css: &str, link: &str| {
        let mut book = epub3().edit(PAGE, "</title>", &format!("</title>{link}"));
        book.0.push(("OPS/styles/a.css", css.into()));
        book
    };
    let low = "p { color: #eee; background: #fff }";
    let link = "<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/a.css\"/>";
    assert_eq!(book(low, link).ids(), [CONTRAST]);
    assert_eq!(book("p { margin: 0 }", link).findings(), []);
    let print = link.replace("rel=", "media=\"print\" rel=");
    assert_eq!(book(low, &print).findings(), []);
    let alternate = link.replace("\"stylesheet", "\"alternate stylesheet");
    assert_eq!(book(low, &alternate).findings(), []);
    let style = "<style>p { color: #000 }</style>";
    assert_eq!(book(low, &format!("{link}{style}")).findings(), []);
    assert_eq!(book(low, &format!("{style}{link}")).ids(), [CONTRAST]);
    for href in ["../styles/b.css", "https://example.com/a.css"] {
        let gone = link.replace("../styles/a.css", href);
        assert_eq!(book(low, &format!("{link}{gone}")).findings(), [], "{href}");
    }
}

#[test]
fn epub_a11y_reports_each_pair_of_colors_once_on_a_page() {
    let css = "p { color: #eee; background: #fff } .b { color: #ddd } h2 { color: #ccc; background: #fff }";
    let html = "<p>One</p><p>Two</p><p class=\"b\">Three</p><p>Four</p><h2>Five</h2>";
    let messages = styled(css, html).messages();
    let texts: Vec<_> = messages
        .iter()
        .map(|m| m.split('"').nth(1).unwrap())
        .collect();
    assert_eq!(texts, ["One", "Three", "Five"]);
    assert!(
        messages[2].ends_with("The minimum is 3 to 1."),
        "{messages:?}"
    );
}

#[test]
fn epub_a11y_reads_incorrect_styles() {
    let html = "<p class=\"a\">Some words</p>";
    for css in [
        "p",
        "p {",
        "p { color",
        "p { color:",
        "}",
        "}}} p { color: #000 }",
        "{}",
        "@",
        "@media",
        "@media {",
        "/*",
        "'",
        "\\",
        "p { color: 'a",
        "p { color: rgb(",
        "p { color: rgb(((((",
        ",,,{color:red}",
        "> p { color: red }",
        "p > { color: red }",
        ". { color: red }",
        "# { color: red }",
        "p..a { color: red }",
        "p { color: #\u{e9}\u{e9}\u{e9} }",
        "p { font-size: 1e999px; color: rgb(1e999 nan inf) }",
        "p { font-size: -4px }",
        "p { : ; ; : }",
        "\u{0} { \u{fffd} }",
        "a{b{c{d{e{",
    ] {
        assert!(!is_low(&css.replace('\u{0}', ""), html), "{css}");
    }
}

#[test]
fn epub_a11y_reads_the_rule_after_an_incorrect_rule() {
    let html = "<p class=\"a\">Some words</p>";
    let low = "p { color: #eee; background: #fff }";
    for css in [
        "-->",
        "p { color }",
        ", { }",
        "p, 1p { color: #000 }",
        "p, .1p { color: #000 }",
        "p { color: #000 #111; background: #000 #111 }",
        "@x;",
        "@x { a { b } }",
        "p { ; : ; }",
    ] {
        assert!(is_low(&format!("{css} {low}"), html), "{css}");
    }
}

const LOW: &str = "p { color: #ccc; background: #fff; }";
const WORDS: &str = "<p>Words</p>";

#[test]
fn epub_a11y_reads_namespaces_in_selectors() {
    let xhtml = "@namespace xhtml 'http://www.w3.org/1999/xhtml';";
    for selector in [
        "*|p",
        "xhtml|p",
        "|p",
        "*|*",
        "xhtml|*",
        "body *|p",
        "*|body p",
        "xhtml|body > p",
    ] {
        let css = format!("{xhtml} {LOW} {selector} {{ color: #000 !important; }}");
        assert!(!is_low(&css, WORDS), "{css}");
    }
    assert!(is_low("*|p { color: #ccc; background: #fff }", WORDS));
    for css in [
        "*|h1 { color: #000 }",
        "xhtml|h1 { color: #000 }",
        "p| { color: #000 }",
    ] {
        assert!(is_low(&format!("{xhtml} {LOW} {css}"), WORDS), "{css}");
    }
    let default = |name: &str| format!("@namespace '{name}'; {LOW}");
    assert!(is_low(&default("http://www.w3.org/1999/xhtml"), WORDS));
    assert!(!is_low(&default("http://www.w3.org/2000/svg"), WORDS));
}

#[test]
fn epub_a11y_does_not_guess_the_color_of_a_background() {
    let html = "<div><p>Words</p></div>";
    for value in [
        "var(--dark)",
        "oklch(0.2 0 0)",
        "light-dark(#000, #fff)",
        "color-mix(in srgb, #000, #111)",
        "lab(10 0 0)",
        "lch(10 0 0)",
        "color(srgb 0 0 0)",
        "#fff var(--dark)",
        "rgb(var(--dark))",
        "no-repeat oklch(0.2 0 0)",
        "\\23 000",
    ] {
        let css = format!(
            "div {{ background: #fff; color: #eee; }} p {{ background: {value}; background-image: none; }}"
        );
        assert!(!is_low(&css, html), "{css}");
    }
    for value in ["var(--dark)", "#eee var(--dark)", "\\23 000", "bl\\61 ck"] {
        let css = format!("{LOW} p {{ color: {value}; }}");
        assert!(!is_low(&css, WORDS), "{css}");
    }
}

#[test]
fn epub_a11y_reads_a_background_without_spaces() {
    let css =
        |value: &str| format!("p {{ color: #eee; background: #fff; }} p {{ background:{value}; }}");
    for value in [
        "rgb(0,0,0)no-repeat",
        "no-repeat#000",
        "0 0#000",
        "0 0/auto#000",
        "calc(1px + 1px)0 rgb(0,0,0)",
        "#000 url(night.png)",
        "url(night.png)#000",
    ] {
        assert!(!is_low(&css(value), WORDS), "{value}");
    }
    for value in [
        "rgb(255,255,255)no-repeat",
        "no-repeat#fff",
        "calc(1px + 1px)0#fff",
    ] {
        assert!(is_low(&css(value), WORDS), "{value}");
    }
}

#[test]
fn epub_a11y_reads_strings_addresses_and_comments_of_css() {
    for css in [
        "p { color: #eee; background-color: #fff; background-image: url(\"bg!dark.png\"); }",
        "p { color: #eee; background-color: #fff; background-image: url(bg!dark.png); }",
        "p { color: #ccc; background: #fff; } div[title=\"/*\"] p { color: #000; }",
        "p { color: #ccc; background: #fff; } p { content: \"/*\"; color: #000; }",
        "p { color: #ccc; background: #fff; } p { cursor: url(a/*b.png), auto; color: #000; }",
        "p { color: #ccc; background: #fff; } p/**/.a { color: #000; }",
        "p { color: #ccc; background: #fff; } @media/**/screen { p { color: #000; } }",
        "p { color: #ccc; background: #fff; } p { color: #000 ! important; }",
    ] {
        let html = "<div title=\"/*\"><p class=\"a\">Words</p></div>";
        assert!(!is_low(css, html), "{css}");
    }
    for css in [
        "p { color: #000 !ie; }",
        "p { content: \"!important\"; }",
        "p /* { color: #000; } */ { margin: 0 }",
        "p/**/.b { color: #000; }",
        "p { margin/**/: 0; background: /**/#fff/**/no-repeat }",
        "h1 { background: URL( \"a.png\" ) } h1 { color: #000 }",
    ] {
        assert!(
            is_low(&format!("{LOW} {css}"), "<p class=\"a\">Words</p>"),
            "{css}"
        );
    }
}

#[test]
fn epub_a11y_reads_a_string_with_a_line_end_of_windows() {
    let css =
        "p { background: #fff; color: #ccc; }\r\np { content: \"a\\\r\nb\"; color: #000; }\r\n";
    let link = "</title><link rel=\"stylesheet\" href=\"../styles/a.css\"/>";
    let mut book = epub3().page(WORDS).edit(PAGE, "</title>", link);
    book.0.push(("OPS/styles/a.css", css.into()));
    assert_eq!(book.messages(), [""; 0]);
}

#[test]
fn epub_a11y_ranks_a_style_attribute_and_an_id_above_classes() {
    let low = "color: #eee; background: #fff;";
    let good = "color: #000; background: #fff;";
    let first = "p { margin: 0; }";
    for (css, attributes, expected) in [
        (
            format!("{first} p:not(.a):not(.b) {{ color: #000; }}"),
            format!("style=\"{low}\""),
            true,
        ),
        (
            format!("{first} {} {{ {low} }}", "#a".repeat(4096)),
            format!("id=\"a\" style=\"{good}\""),
            false,
        ),
        (
            format!("#good {{ {good} }} {} {{ {low} }}", ".a".repeat(1024)),
            "id=\"good\" class=\"a\"".into(),
            false,
        ),
        (
            format!(".a {{ {good} }} body p {{ {low} }}"),
            "class=\"a\"".into(),
            false,
        ),
        (
            format!("{first} #a {{ color: #000 !important; }}"),
            format!("id=\"a\" style=\"{low}\""),
            false,
        ),
        (
            format!("{first} #a {{ color: #000 !important; }}"),
            "id=\"a\" style=\"color: #eee !important; background: #fff;\"".into(),
            true,
        ),
    ] {
        let html = format!("<p {attributes}>Words</p>");
        assert_eq!(is_low(&css, &html), expected, "{css:.80} {html}");
    }
}

#[test]
fn epub_a11y_ranks_important_values_of_layers_first() {
    let late = "p { color: #ccc !important; background: #fff; }";
    let id = "#a { color: #ccc !important; background: #fff; }";
    for css in [
        format!("@layer base {{ p {{ color: #000 !important; }} }} {late}"),
        format!("@layer base {{ p {{ color: #000 !important; }} }} {id}"),
        format!("@media screen {{ @layer base {{ p {{ color: #000 !important; }} }} }} {id}"),
        format!("@layer base {{ @media screen {{ p {{ color: #000 !important; }} }} }} {id}"),
        "@layer a { p { color: #000 !important; } } @layer b { p { color: #ccc !important; } } \
         p { background: #fff; }"
            .into(),
        format!("@scope (body) {{ p {{ color: #000; }} }} {LOW}"),
    ] {
        assert!(!is_low(&css, "<p id=\"a\">Words</p>"), "{css}");
    }
    let layer = "@layer base { p { color: #000 !important; } }";
    let inline = "<p style=\"color: #ccc !important; background: #fff\">Words</p>";
    assert!(is_low(layer, inline));
}

#[test]
fn epub_a11y_ignores_the_styles_of_a_template() {
    let page = |name: &str| format!("<{name}><style>{LOW}</style></{name}><p>Words</p>");
    assert!(is_low("", &page("div")));
    for name in ["template", "noscript"] {
        assert!(!is_low("", &page(name)), "{name}");
    }
    let good = "<noscript><style>p { color: #000 }</style></noscript><p>Words</p>";
    assert!(!is_low(LOW, good));
    assert!(is_low(LOW, &good.replace("noscript", "template")));
}

#[test]
fn epub_a11y_does_not_measure_text_without_a_size() {
    let low = "color: #eee; background: #fff;";
    for size in ["0", "0px", "0em", "0%"] {
        assert!(
            !is_low_inline(&format!("{low} font-size: {size}")),
            "{size}"
        );
    }
    assert!(is_low_inline(&format!("{low} font-size: 1px")));
    let html = "<div style=\"font-size: 1e200em\"><div style=\"font-size: 1e200em\">\
                <p style=\"font-size: 0em\">Words</p></div></div>";
    assert!(!is_low("p { color: #eee; background: #fff; }", html));
}

#[test]
fn epub_a11y_contrast_check_has_bounds() {
    let words = |count: usize| "<p class=\"a b\">x</p>".repeat(count);
    let deep =
        |count: usize| "<div class=\"a\">".repeat(100) + &words(count) + &"</div>".repeat(100);
    let numbered = |count: usize, rule: &str| -> String {
        (0..count)
            .map(|n| rule.replace('N', &n.to_string()))
            .collect()
    };
    let count = 20_000;
    let cases = [
        (numbered(count, ".a.cN { color: #eee }"), words(count)),
        (numbered(count, ".cN .a { color: #eee }"), deep(count)),
        (
            numbered(count, ".cN > .a > .a .a { color: #eee }"),
            deep(count),
        ),
        ("(".repeat(200_000), words(1)),
        ("a{".repeat(200_000), words(1)),
        ("@media x {".repeat(100_000), words(1)),
        (
            format!("{} {{ color: red }}", "a,".repeat(200_000)),
            words(1),
        ),
        (
            format!("{} {{ color: red }}", "a ".repeat(200_000)),
            words(1),
        ),
        ("/*".repeat(200_000), words(1)),
        ("p { color: rgb(1,2,3".repeat(50_000), words(1)),
        (
            format!("p {{ {} }}", "color: #eee;".repeat(100_000)),
            words(1),
        ),
        (
            String::new(),
            format!("<p class=\"{}\">x</p>", "a ".repeat(200_000)).repeat(4),
        ),
    ];
    for (css, html) in cases {
        let book = styled(&css, &html).zip();
        let mut context = Context::pure();
        context.set_deadline(Some(Instant::now() + Duration::from_secs(20)));
        let result = check(&book, &mut context);
        assert!(result.is_ok(), "{:.60}: {result:?}", css);
    }
}

#[test]
fn epub_a11y_contrast_check_stops_at_the_deadline() {
    let css = ".a { color: #eee; background: #fff }".repeat(1000);
    let book = styled(&css, &"<p class=\"a\">x</p>".repeat(1000)).zip();
    let mut context = Context::pure();
    context.set_deadline(Some(Instant::now()));
    let error = check(&book, &mut context).unwrap_err();
    assert!(matches!(error, weavon_core::Error::Timeout), "{error}");
}

/// Checks a book whose deadline is over before the check of the colors ends.
fn error_after_deadline(book: &Files) -> weavon_core::Error {
    let mut context = Context::pure();
    context.set_deadline(Some(Instant::now() + Duration::from_millis(5)));
    check(&book.zip(), &mut context).unwrap_err()
}

#[test]
fn epub_a11y_contrast_check_reports_the_deadline_in_long_styles() {
    let long_attribute = "margin:0;".repeat(600_000);
    for (css, html) in [
        (
            format!("{}* {{ color: #000 }}", "*,".repeat(500_000)),
            WORDS.repeat(200),
        ),
        (
            format!("{}a {{ color: #000 }}", "a,".repeat(1_900_000)),
            WORDS.into(),
        ),
        (
            format!("p {{ {} }}", "color:#000;".repeat(350_000)),
            WORDS.into(),
        ),
        (
            String::new(),
            format!("<p style=\"{long_attribute}\">Words</p>"),
        ),
        (
            String::new(),
            format!("<p style=\"{}\">Words</p>", &long_attribute[..1_000_000]).repeat(3),
        ),
    ] {
        let error = error_after_deadline(&styled(&css, &html));
        assert!(
            matches!(error, weavon_core::Error::Timeout),
            "{css:.40}: {error}"
        );
    }
}

#[test]
fn epub_a11y_contrast_check_ends_at_its_limits_without_a_finding() {
    let good = "p { color: #000 }";
    let long_attribute = format!("{}color:#000", "margin:0;".repeat(600_000));
    for (css, html) in [
        (
            format!(
                "{LOW} {} * {{ margin: 0; color: #ccc }} {good}",
                "*,".repeat(1_900_000)
            ),
            WORDS.repeat(200),
        ),
        (
            format!("{LOW} {} p {{ color: #ccc }} {good}", "p,".repeat(10_000)),
            WORDS.repeat(10_000),
        ),
        (
            LOW.into(),
            format!("<p style=\"{long_attribute}\">Words</p>").repeat(2),
        ),
    ] {
        let findings = styled(&css, &html).findings();
        assert_eq!(findings, [], "{css:.60}");
    }
}
