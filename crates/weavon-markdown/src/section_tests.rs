//! A document that more than one thread reads has the result of one thread.

use std::time::{Duration, Instant};

use weavon_ast::Pandoc;
use weavon_core::{
    CancelToken, Context, Error, Extension, LogMessage, ReaderOptions, Result, Source, Sources,
    default_extensions,
};
use weavon_markdown_core::block::sections::{counts, force_depth, force_threads};

/// The number of threads and the fewest bytes of a section.
const THREADS: [(usize, usize); 6] = [(2, 1), (8, 1), (4, 32), (3, 40), (8, 200), (4, 2000)];

/// Blocks that change the result of blocks before or after them.
const BLOCKS: &[&str] = &[
    "# Same",
    "# Same",
    "## Same {.c}",
    "# Same {#same-1}",
    "Set\n===",
    "### [r] and `code`",
    "[Same] and [same][] and [text][SAME]",
    "[r], [r][], [text][r], ![image][r] and [later]",
    "[r]: /first \"title\"",
    "[r]: /second",
    "[later]:\n  <a b>\n  'c'\n  {.d k=v}",
    "One[^1] and [^n] and ^[inline [^1]] and [@key, p. 3].",
    "@key says [see @a; -@b], @key [p. 2] and [^unknown].",
    "[^1]: A note.\n\n    More [r].\n\n    - [^n]",
    "[^1]: A copy of the note.",
    "[^n]: Last with [@key].",
    "# Heading with a note[^h]",
    "[^h]: # Heading in a note",
    "[@key]: /no-definition",
    "(@) First.\n(@good) Second.",
    "(@) Third, and (@good) and @good.",
    "(@later) Fourth.\n\nBefore (@) text.",
    "# Label\n\n[[r]@key]: /label\n\n[[r]@key]",
    "1. one\n2. two\n\n   more",
    "- a\n\n- b\n    - c\n\n      d",
    "- loose\n\n\n- [ ] task",
    "> quote [r]\nlazy\n\n> next",
    "Term\n\n:   Definition [^1].\n\n    More.",
    "```\n# No heading\n\n[r]: /no\n```",
    "~~~~ {.rust #same}\ncode\n\n# No heading\n~~~~",
    "```\nopen",
    "    code\n\n    more",
    "<div class=\"x\">\n\n# Same\n\n</div>",
    "<div>",
    "</div>",
    "::: note\n\nIn [r].\n\n:::",
    "::: open",
    "> ::: open in a quote",
    "- <div>\n\n  open in a list",
    "<!-- a comment\n\n# No heading\n\n-->",
    "<!--",
    "-->",
    "<table>\n\n<tr><td>*a*</td></tr>\n\n</table>",
    "<pre>\n\n# No heading\n\n</pre> after",
    "<script>\n\n[r]: /no\n\n</script>",
    "\\newcommand{\\foo}[1]{<#1>}",
    "\\renewcommand{\\foo}{y}",
    "$\\foo{x}$ and $$\\foo$$ and \\foo{z}.",
    "\\begin{equation}\n\\foo{a}\n\n# No heading\n\\end{equation}",
    "\\begin{equation}",
    "\\graphicspath{{sub/}}",
    "\\newcommand{\\folder}{\\graphicspath{{macro/}}}",
    "# Folder\n\n\\folder",
    "$a_{b}$, $\\text{a $b$ c}$, $\\{$, $}$, $a%b$ c$, $x\\$ y$, $5 and $6, $a $ and $b{$",
    "| a | [r] |\n|---|:-:|\n| $x$ | [^1] |\n\n: Caption [@key]",
    "  a    b\n ---  ---\n  c    [r]\n\nTable: Caption",
    "-----------\n a    b\n---- -----\n c    d\n\n e    f\n-----------",
    "+---+---+\n| a | b |\n+===+===+\n| # Same | - [r] |\n+---+---+",
    "| line [r]\n|   block",
    "---\ntitle: A [r]\nabstract: |\n  # Same\n---",
    "---\nauthor: [a, '[^1]']\ntitle: Later\n...",
    "---\ntitle: [not\n---",
    "% Title\n% Author",
    "*open and **nested _emphasis_ text*",
    "[open [brackets](u) and ![image](v \"t\"){.c}",
    "H~2~O, x^2^, ~~gone~~, \"quoted 'text'\" ... -- a@b.c <http://a.b>",
    "Mr. Smith, e.g. this and \\* and &copy; and `a``b`",
    "漢字 é 😀 \u{130}stanbul [漢字] \u{a0}x",
    "# 漢字",
    "# *Same* [link](u) 漢字 {.unnumbered}",
    "text  \nbreak\\\nend\\",
    "***",
    "\ttab\n\n\ttab",
    "text\n# Same\ntext",
    "text\n\u{c}\n# Same\n\u{c}\ntext",
];

struct Case {
    format: &'static str,
    extensions: &'static [Extension],
    configure: fn(&mut Context, &mut ReaderOptions),
}

const PLAIN: Case = Case {
    format: "markdown",
    extensions: &[],
    configure: |_, _| {},
};

type Outcome = (Result<Pandoc>, Vec<LogMessage>, Vec<String>);

fn read(text: &str, case: &Case, (threads, bytes): (usize, usize)) -> Outcome {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(case.format);
    for extension in case.extensions {
        options.extensions.enable(*extension);
    }
    let mut context = Context::pure();
    (case.configure)(&mut context, &mut options);
    force_threads(threads, bytes);
    let doc = crate::read_markdown(text, "file.md", &options, &mut context);
    force_threads(1, 0);
    let folders = context.state.resource_path.iter().map(ToString::to_string);
    (doc, context.log().to_vec(), folders.collect())
}

fn assert_same(text: &str, case: &Case) {
    assert_same_with(text, case, &THREADS);
}

fn assert_same_with(text: &str, case: &Case, threads: &[(usize, usize)]) {
    let (doc, log, folders) = read(text, case, (1, 0));
    for &threads in threads {
        let (other, other_log, other_folders) = read(text, case, threads);
        let place = || format!("{threads:?} in {}: {text:?}", case.format);
        match (&doc, &other) {
            (Ok(doc), Ok(other)) => assert_eq!(doc, other, "{}", place()),
            (Err(error), Err(other)) => {
                assert_eq!(format!("{error:?}"), format!("{other:?}"), "{}", place());
            }
            _ => panic!("{doc:?} and {other:?}: {}", place()),
        }
        assert_eq!(log, other_log, "{}", place());
        assert_eq!(folders, other_folders, "{}", place());
    }
}

fn document(seed: usize, n: usize) -> String {
    let mut state = seed as u64 * 2 + 1;
    let mut out = String::new();
    for _ in 0..n {
        state = state.wrapping_mul(6_364_136_223_846_793_005) ^ (state >> 29);
        let pick = (state >> 33) as usize;
        out.push_str(BLOCKS[pick % BLOCKS.len()]);
        out.push_str(if pick.is_multiple_of(7) { "\n" } else { "\n\n" });
    }
    if seed.is_multiple_of(5) {
        out = out.replace('\n', "\r\n");
    }
    out
}

/// Numbered headings with a paragraph each, so that every section counts.
fn chapters(n: usize) -> String {
    (0..n)
        .map(|k| format!("# Chapter {k}\n\nText [chapter 0], [r] and [^n].\n\n"))
        .chain(["[r]: /u\n\n[^n]: Note.\n".to_owned()])
        .collect()
}

#[test]
fn each_pair_of_blocks_has_the_result_of_one_thread() {
    for first in BLOCKS {
        for second in BLOCKS {
            let text = format!("{first}\n\n{second}\n\n# Same\n\nend [r]\n");
            assert_same_with(&text, &PLAIN, &[(2, 1), (2, 32)]);
        }
    }
}

#[test]
fn long_mixes_of_blocks_have_the_result_of_one_thread() {
    let formats = [
        "markdown",
        "markdown_mmd",
        "markdown_phpextra",
        "markdown_strict",
        "markdown_github",
    ];
    for seed in 0..600 {
        let case = Case {
            format: formats[seed % formats.len()],
            ..PLAIN
        };
        assert_same(&document(seed, 3 + seed % 40), &case);
    }
}

#[test]
fn the_options_of_the_caller_apply_in_each_thread() {
    let cases = [
        Case {
            extensions: &[
                Extension::RebaseRelativePaths,
                Extension::HardLineBreaks,
                Extension::LatexMacros,
            ],
            ..PLAIN
        },
        Case {
            extensions: &[
                Extension::MmdLinkAttributes,
                Extension::ListsWithoutPrecedingBlankline,
                Extension::EastAsianLineBreaks,
            ],
            ..PLAIN
        },
        Case {
            configure: |_, options| options.strip_comments = true,
            ..PLAIN
        },
        Case {
            configure: |context, _| context.set_track_source_spans(true),
            ..PLAIN
        },
    ];
    for seed in 0..200 {
        assert_same(&document(seed, 12), &cases[seed % cases.len()]);
    }
}

#[test]
fn a_limit_stops_the_threads_with_the_same_error_or_text() {
    let cases = [
        Case {
            configure: |context, _| context.limits.max_nesting_depth = 3,
            ..PLAIN
        },
        Case {
            configure: |context, _| context.limits.max_output_size = 60,
            ..PLAIN
        },
        Case {
            configure: |context, _| context.limits.max_table_cells = 3,
            ..PLAIN
        },
        Case {
            configure: |context, _| context.limits.max_macro_expansions = 4,
            ..PLAIN
        },
    ];
    for seed in 0..400 {
        assert_same(&document(seed, 20), &cases[seed % cases.len()]);
    }
}

/// Each text spends a limit on repeated work in one section or in the
/// sections together.
#[test]
fn a_spent_budget_gives_the_same_text() {
    let label = "[@".repeat(300);
    let texts = [
        format!("# a\n\n{label}\n\n# b\n\n{label}: x\n\n").repeat(12),
        format!("# a\n\n{}\n\n", "[@a ".repeat(200)).repeat(12),
        format!("# a\n\n{}\n\n", "(x [@k; ".repeat(100)).repeat(20),
        format!("# a\n\n{}\n\n", "<b><div ".repeat(100)).repeat(20),
        "a <div>x</div> ".repeat(200) + "\n\nb <div>y</div>\n\n# c\n",
        "# a\n\n[^n] [^n]\n\n".repeat(200) + "[^n]: " + &"note [^n] ".repeat(300) + "\n",
    ];
    for text in texts {
        assert_same(&text, &PLAIN);
    }
}

#[test]
fn threads_read_the_sections_of_a_document() {
    let text = chapters(100);
    let before = counts();
    let (doc, ..) = read(&text, &PLAIN, (4, 100));
    assert_eq!(doc.expect("valid input").blocks.len(), 200);
    let [tried, counted, sections, parts] = std::array::from_fn(|k| counts()[k] - before[k]);
    assert_eq!((tried, counted), (1, 1));
    assert!(sections > 20 && parts > 20, "{sections} {parts}");
}

#[test]
fn each_section_has_the_folder_of_its_file() {
    let image = "# a\n\n![](i.png)\n\n".repeat(20);
    let files = ["a/x.md", "b/y.md"].map(|name| Source {
        name: name.into(),
        text: image.as_str().into(),
    });
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.extensions.enable(Extension::RebaseRelativePaths);
    let read = |(threads, bytes)| {
        force_threads(threads, bytes);
        let doc = crate::read_sources(&Sources(files.to_vec()), &options, &mut Context::pure());
        force_threads(1, 0);
        doc.expect("valid input")
    };
    let doc = read((1, 0));
    assert_eq!(format!("{doc:?}").matches("b/i.png").count(), 20);
    for threads in THREADS {
        assert_eq!(doc, read(threads), "{threads:?}");
    }
}

#[test]
fn an_open_element_keeps_the_sections_before_it() {
    let text = chapters(50) + "\n<div>\n\n" + &chapters(50);
    let before = counts();
    assert_same(&text, &PLAIN);
    let [tried, counted, sections, _] = std::array::from_fn(|k| counts()[k] - before[k]);
    assert_eq!(tried, counted);
    assert!(sections > THREADS.len() * 2, "{sections}");
}

#[test]
fn threads_read_the_sections_with_raw_tex() {
    let text = "# T\n\n\\begin{a}\nx {y}\n\\end{a}\n\nText.\n\n".repeat(100);
    let before = counts();
    assert_same_with(&text, &PLAIN, &[(4, 100)]);
    let sections = counts()[2] - before[2];
    assert!(sections > 20, "{sections}");
}

/// Returns how many texts more than one thread read during `f`, and how many
/// of these reads gave the result.
fn thread_reads(f: impl FnOnce()) -> (usize, usize) {
    let before = counts();
    f();
    let [tried, counted, _, _] = std::array::from_fn(|k| counts()[k] - before[k]);
    (tried, counted)
}

#[test]
fn a_cancelled_read_starts_no_thread() {
    let case = Case {
        configure: |context, _| {
            let token = CancelToken::new();
            token.cancel();
            context.set_cancel_token(Some(token));
        },
        ..PLAIN
    };
    let text = chapters(200);
    let reads = thread_reads(|| {
        let (doc, log, _) = read(&text, &case, (8, 100));
        assert!(matches!(doc, Err(Error::Cancelled)), "{doc:?}");
        assert_eq!(log, []);
    });
    assert_eq!(reads, (0, 0));
}

#[test]
fn an_error_ends_the_read_of_the_threads() {
    let output = Case {
        configure: |context, _| context.limits.max_output_size = 60,
        ..PLAIN
    };
    for (text, case) in [
        (chapters(20) + TABLE + &chapters(100), FEW_CELLS),
        (chapters(100), output),
    ] {
        let (doc, log, _) = read(&text, &case, (1, 0));
        let error = format!("{:?}", doc.expect_err("the limit stops the read"));
        let reads = thread_reads(|| {
            let (other, other_log, _) = read(&text, &case, (8, 100));
            assert_eq!(format!("{:?}", other.expect_err("a limit")), error);
            assert_eq!(other_log, log);
        });
        assert_eq!(reads, (1, 1), "{error}");
    }
}

const TABLE: &str = "\n+---+---+\n| a | b |\n+---+---+\n| c | d |\n+---+---+\n\n";
const FEW_CELLS: Case = Case {
    configure: |context, _| context.limits.max_table_cells = 3,
    ..PLAIN
};

/// No line starts with `#` or a letter, so the reader does not divide the text.
fn one_section(n: usize) -> String {
    "<p>*text*</p>\n\n".repeat(n)
}

#[test]
fn an_error_in_the_first_section_is_the_result() {
    let labels = "[r]: /a\n[r]: /b\n\n[^n]: A.\n\n[^n]: B.\n\n";
    let text = one_section(1000) + labels + TABLE + &chapters(1000);
    let steps = |threads| {
        crate::STEPS.set(0);
        let (doc, log, _) = read(&text, &FEW_CELLS, threads);
        assert!(matches!(doc, Err(Error::App(_))), "{doc:?}");
        assert_eq!(log.len(), 2, "{log:?}");
        crate::STEPS.get()
    };
    let (one, more) = (steps((1, 0)), steps((8, 100)));
    assert!(more <= one, "{more} steps, and {one} steps with one thread");
    assert_same(&text, &FEW_CELLS);
}

#[test]
fn an_error_in_a_later_section_is_the_result() {
    let text = "# A\n\n".to_owned() + &one_section(1000) + TABLE + &one_section(9) + &chapters(100);
    let text = chapters(3) + "\n" + &text;
    let before = counts();
    assert_same_with(&text, &FEW_CELLS, &[(8, 100)]);
    let [tried, counted, sections, _] = std::array::from_fn(|k| counts()[k] - before[k]);
    assert_eq!((tried, counted, sections), (1, 1, 2));
}

#[test]
fn a_limit_error_in_the_text_of_a_raw_block_does_not_count() {
    let blocks = format!("# H\n{TABLE}{}\n\n", "[r] ".repeat(200)).repeat(10);
    for (open, close) in [
        ("```", "```"),
        ("~~~~", "~~~~"),
        ("<!--", "-->"),
        ("<script>", "</script>"),
        ("<pre>", "</pre>"),
        ("\\begin{equation}", "\\end{equation}"),
    ] {
        let start = format!("{}\n{open}\n\n{blocks}", chapters(5));
        let closed = format!("{start}{close}\n\n{}", chapters(5));
        OUTPUT.set(500);
        for case in [FEW_CELLS, OUTPUT_LIMIT] {
            assert!(read(&closed, &case, (8, 100)).0.is_ok(), "{open}");
            assert_same(&closed, &case);
            assert_same(&start, &case);
        }
    }
}

thread_local! {
    static OUTPUT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static NESTING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Stops the read after `OUTPUT` bytes of expansions.
const OUTPUT_LIMIT: Case = Case {
    configure: |context, _| context.limits.max_output_size = OUTPUT.get(),
    ..PLAIN
};

#[test]
fn a_block_with_many_expansions_leaves_the_result_of_the_threads() {
    let label = format!("[long]: /{}\n\n", "u".repeat(200));
    let text = chapters(100) + "\n" + &label + &"[long] ".repeat(150) + "\n\n" + &chapters(100);
    OUTPUT.set(4 * text.len() as u64);
    let reads = thread_reads(|| {
        assert_same_with(&text, &OUTPUT_LIMIT, &[(8, 100)]);
        assert!(read(&text, &OUTPUT_LIMIT, (1, 0)).0.is_ok());
    });
    assert_eq!(reads, (1, 1));
}

#[test]
fn an_error_in_the_metadata_ends_the_read_before_the_body() {
    let label = format!("[m]: /{}\n\n[^n]: Note.\n\n", "z".repeat(80));
    let cites = "[@a ".repeat(200);
    let body = format!("{label}# A\n\nText[^n].\n\n{cites}\n\n") + &"# B\n\nText.\n\n".repeat(200);
    OUTPUT.set(200);
    for meta in [
        "title: \"[m] [m] [m] [m]\"",
        "a: \"[m]\"\nb: [\"[m]\", \"[m]\"]\nc: {d: \"[m]\"}",
        "a: |\n  [m]\n\n  - [m] [m]\nb: \"[m]\"",
    ] {
        let text = format!("---\n{meta}\n---\n\n{body}");
        let before = counts();
        let (doc, log, _) = read(&text, &OUTPUT_LIMIT, (8, 100));
        let [tried, counted, _, parts] = std::array::from_fn(|k| counts()[k] - before[k]);
        assert_eq!((tried, counted, parts), (1, 1, 0), "{meta}");
        assert!(matches!(doc, Err(Error::App(_))), "{doc:?}");
        // The body uses the note, but the read ends before the body.
        assert_eq!(log, [], "{meta}");
        assert_same(&text, &OUTPUT_LIMIT);
    }
}

#[test]
fn the_expansion_limit_keeps_an_earlier_error() {
    for error in [Error::Cancelled, Error::Timeout] {
        let expected = format!("{error:?}");
        let mut parser = crate::block::test_parser(&ReaderOptions::default());
        parser.expansion_left = 0;
        parser.fail(error);
        assert!(!parser.charge_expansion(1));
        assert_eq!(
            format!("{:?}", parser.read_error),
            format!("Some({expected})")
        );
    }
}

/// The error has the messages for the notes that one thread did not use
/// before the error, so each thread count must stop at the same place.
#[test]
fn the_expansion_limit_stops_at_the_place_of_one_thread() {
    let part = |k: usize| {
        format!(
            "# Part {k}\n\n[r] and [^{k}] and [see [^{k}] [r], @a; [[r] @b]] and [t [^{k}]](u) \
             and ^[in [r]].\n\n- [r]\n- [^{}]\n\nTerm [r]\n\n:   [^{k}]\n\n| [r]\n| [^{k}]\n\n",
            (k * 7) % 40,
        )
    };
    let notes = (0..45).map(|k| format!("[^{k}]: Note [r] with [^{k}] and\n\n    more [r].\n\n"));
    let text: String = (0..40)
        .map(part)
        .chain(["[r]: /a-long-address-for-the-limit 'title'\n\n".to_owned()])
        .chain(notes)
        .collect();
    let reads = thread_reads(|| {
        for limit in (0..).step_by(97) {
            OUTPUT.set(limit);
            assert_same_with(&text, &OUTPUT_LIMIT, &[(2, 1), (8, 1), (4, 200)]);
            if read(&text, &OUTPUT_LIMIT, (1, 0)).0.is_ok() {
                break;
            }
        }
    });
    assert_eq!(reads.0, reads.1);
}

/// A note that is too deep is not used, and the messages show it.
#[test]
fn the_expansion_limit_and_the_nesting_limit_stop_at_the_place_of_one_thread() {
    const LIMITS: Case = Case {
        configure: |context, _| {
            context.limits.max_nesting_depth = NESTING.get();
            context.limits.max_output_size = OUTPUT.get();
        },
        ..PLAIN
    };
    let text: String = (0..20)
        .map(|k| format!("# Part\n\n> - [r] and *a [b [^{k}]]{{.c}}* [r]\n\n"))
        .chain(["[r]: /a-long-address-for-the-limit 'title'\n\n".to_owned()])
        .chain((0..20).map(|k| format!("[^{k}]: Note.\n\n")))
        .collect();
    for depth in 1..14 {
        NESTING.set(depth);
        for limit in (0..3000).step_by(97) {
            OUTPUT.set(limit);
            assert_same_with(&text, &LIMITS, &[(2, 1), (8, 1)]);
        }
    }
}

#[test]
fn a_text_with_no_work_for_a_second_thread_has_one_thread() {
    let chapters = chapters(100);
    let texts = [
        "<hr />\n\n".repeat(500),
        "# H\n\npara <hr /> end\n\n".repeat(100),
        format!("```\n\n{}", "# H\n\n<hr />\n\n".repeat(100)),
        format!("<div>\n\n{chapters}"),
        format!("::: open\n\n<div>\n\n{chapters}"),
        "- item\n\n".repeat(500),
    ];
    for text in texts {
        let reads = thread_reads(|| assert_same_with(&text, &PLAIN, &[(8, 200)]));
        assert_eq!(reads, (0, 0), "{:?}", text.get(..40));
    }
}

#[test]
fn text_that_is_too_deep_for_a_thread_has_the_result_of_one_thread() {
    for depth in 1..6 {
        force_depth(depth);
        for seed in 0..120 {
            assert_same(&document(seed, 20), &PLAIN);
        }
    }
    force_depth(128);
}

#[test]
fn deep_text_is_safe_on_the_stack_of_a_thread() {
    let case = Case {
        configure: |context, options| {
            context.limits.max_nesting_depth = 16_384;
            options.extensions.enable(Extension::LatexMacros);
        },
        ..PLAIN
    };
    let nest = |open: &str, close: &str, levels: usize| {
        format!("{}x{}", open.repeat(levels), close.repeat(levels))
    };
    let indented = |unit: &str, line: &str| -> String {
        (0..300)
            .map(|k| format!("{}{line}\n", unit.repeat(k)))
            .collect()
    };
    let deep = [
        nest("> ", "", 8000),
        nest("- > ", "", 4000),
        indented("  ", "- a"),
        nest("<div>\n\n", "\n\n</div>", 8000),
        nest("::: a\n\n", "\n\n:::", 2000),
        nest("*a **b ", "** *", 150),
        nest("[", "]{.mark}", 150),
        nest("[", "]{.smallcaps .mark .ul}", 150),
        nest("<span>", "</span>", 150),
        nest("^[", "]", 150),
        nest("\"'", "'\"", 150),
        nest("![", "](u)", 150),
        format!("```{{=tex}}\n{}\n```", nest("\\inteval{", "}", 8000)),
        format!("```{{=tex}}\n{}\n```", nest("\\UseName{", "}", 150)),
        format!("---\n{}...", indented(" ", "a:")),
        format!("---\na: {}\n...", nest("[", "]", 8000)),
    ];
    let test = move || {
        for deep in deep {
            let text = format!("{}{deep}\n\n", chapters(20)).repeat(4);
            assert_same_with(&text, &case, &[(8, 200)]);
        }
    };
    let thread = std::thread::Builder::new().stack_size(512 << 20);
    let thread = thread.spawn(test).expect("the system starts a thread");
    thread.join().expect("each result is equal");
}

#[test]
fn a_cancel_and_a_deadline_stop_the_threads() {
    let text = chapters(2000);
    let stopped = |configure: fn(&mut Context, &mut ReaderOptions)| {
        let case = Case { configure, ..PLAIN };
        read(&text, &case, (8, 100)).0
    };
    let cancelled = stopped(|context, _| {
        let token = CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
    });
    assert!(matches!(cancelled, Err(Error::Cancelled)), "{cancelled:?}");
    let late = stopped(|context, _| {
        context.set_deadline(Some(Instant::now() - Duration::from_millis(1)));
    });
    assert!(matches!(late, Err(Error::Timeout)), "{late:?}");
    let near = thread_reads(|| {
        let _ = stopped(|context, _| {
            context.set_deadline(Some(Instant::now() + Duration::from_millis(1)));
        });
    });
    assert_eq!(near, (0, 0));
    let soon = stopped(|context, _| {
        context.set_deadline(Some(Instant::now() + Duration::from_secs(600)));
    });
    assert!(soon.is_ok());
}

#[test]
fn autolink_bare_uris_with_smart_matches_one_thread() {
    let case = Case {
        format: "markdown",
        extensions: &[Extension::Smart, Extension::AutolinkBareUris],
        configure: |_, _| {},
    };
    let text: String = (0..16)
        .map(|k| {
            format!(
                "# Section {k}\n\nSee e.g. Mr. Smith. Visit https://example.com/{k} e.g. Dr. Jones.\n\n"
            )
        })
        .collect();
    assert_same(&text, &case);
    let (single, ..) = read(&text, &case, (1, 0));
    let (parallel, ..) = read(&text, &case, (8, 1));
    let single = single.expect("valid input");
    let parallel = parallel.expect("valid input");
    assert_eq!(single, parallel);
    let json = weavon_ast::json::to_json(&parallel);
    assert!(json.contains("e.g.\u{00a0}Mr.\u{00a0}Smith."), "{json}");
    assert!(json.contains("e.g.\u{00a0}Dr.\u{00a0}Jones."), "{json}");
}
