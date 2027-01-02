use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::{Context, Extension, ReaderOptions, Sources, WrapOption, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

mod attrs_compat;

fn read(source: &str, context: &mut Context) -> weavon_core::Result<Pandoc> {
    super::reader::read(
        &Sources::from_text(source),
        &ReaderOptions::default(),
        context,
    )
    .map_err(Into::into)
}

fn write(doc: &Pandoc, context: &mut Context) -> weavon_core::Result<String> {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapNone;
    super::unboxed(super::writer::write(doc, &options, context))
}

fn written(blocks: Vec<Block>) -> String {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    write(&doc, &mut Context::pure()).unwrap()
}

#[test]
fn section_ids_follow_postorder() {
    let doc = read("# Same\n\n## Same\n\n# Same\n", &mut Context::pure()).unwrap();
    let [Block::Div(first_b), Block::Div(last_b)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    let (first, children) = &**first_b;
    let (last, _) = &**last_b;
    assert_eq!(first.id, "Same-1");
    assert_eq!(last.id, "Same-2");
    let [Block::Header(hdr_b), Block::Div(child_b)] = children.as_slice() else {
        unreachable!()
    };
    assert_eq!(hdr_b.0, 1);
    assert!(hdr_b.1.is_empty());
    assert_eq!(child_b.0.id, "Same");
}

#[test]
fn writer_alternates_bullet_markers_like_pandoc() {
    let item = |text: &str| vec![Block::Plain(vec![plain(text)])];
    let list = |text: &str| Block::BulletList(vec![item(text)]);
    let cell = |blocks| weavon_ast::Cell {
        content: blocks,
        ..Default::default()
    };
    let table = |cells: Vec<Vec<Block>>| {
        Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![Default::default(); cells.len()].into(),
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: cells.into_iter().map(cell).collect(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))
    };
    for (blocks, expected) in rows! {
        vec![list("a"), list("b"), list("c")] => "- a\n\n+ b\n\n+ c\n";
        // Lists in consecutive items switch the marker.
        ast! { BulletList[[list("a")] [list("b")]] } => "- - a\n- + b\n";
        // A list inside a div follows the list before the div.
        ast! { list("a") Div[list("b")] } => "- a\n\n:::\n+ b\n\n:::\n";
        // Another block resets the marker.
        ast! { list("a") Div[Para["p"]] list("b") } => "- a\n\n:::\np\n\n:::\n\n- b\n";
        // A table written as lists takes part in the alternation.
        vec![table(vec![item("x"), vec![list("a")]]), list("b")]
            => "{.table}\n- \n\n- + x\n\n  + - a\n\n+ b\n";
        ast! { BulletList[[list("a")]] list("b") } => "- - a\n\n- b\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_keeps_spans_without_attributes_like_pandoc() {
    for (nodes, expected) in rows! {
        ast! { Span["x"] } => "[x]{}\n";
        ast! { "a" Span["x"] "z" } => "a[x]{}z\n";
        ast! { Span[] } => "[]{}\n";
        ast! { Emph[Span["x"]] } => "_[x]{}_\n";
        ast! { Span {"i"} ["x"] } => "[x]{#i}\n";
    } {
        assert_eq!(written(vec![Block::Para(nodes)]), expected);
    }
}

#[test]
fn writer_braces_delimiters_like_pandoc() {
    let para = |nodes: Vec<Inline>| {
        let mut all = vec![plain("a")];
        all.extend(nodes);
        all.push(plain("z"));
        Block::Para(all)
    };
    for (block, expected) in rows! {
        para(ast! { Emph[] }) => "a{__}z\n";
        para(ast! { Strong[_] }) => "a{* *}z\n";
        para(ast! { Superscript[_ "x"] }) => "a{^ x^}z\n";
        para(ast! { Subscript["x" SoftBreak] }) => "a{~x ~}z\n";
        para(ast! { Quoted DoubleQuote["x "] }) => "a{\"x \"}z\n";
        para(ast! { Emph["x" Emph["y"]] }) => "a_x{_y_}_z\n";
        para(ast! { Strong[Emph[Strong["x"]]] }) => "a*_{*x*}_*z\n";
        para(ast! { Emph["x"] }) => "a_x_z\n";
    } {
        assert_eq!(written(vec![block]), expected);
    }
}

#[test]
fn writer_always_writes_the_figure_caption_div() {
    let figure = |blocks| {
        Block::Figure(Box::new((
            Attr::default(),
            weavon_ast::Caption::default(),
            blocks,
        )))
    };
    for (blocks, expected) in rows! {
        vec![figure(ast! { Plain["a"] })] => "::::\na\n\n{.caption}\n:::\n:::\n\n::::\n";
        vec![figure(vec![])] => "::::\n{.caption}\n:::\n:::\n\n::::\n";
        ast! { Div[figure(ast! { Plain["a"] })] }
            => ":::::\n::::\na\n\n{.caption}\n:::\n:::\n\n::::\n\n:::::\n";
        // A caption that holds an empty block is not an empty caption.
        vec![Block::Figure(Box::new((Attr::default(),
            weavon_ast::Caption { short: None, long: ast! { Para[] }, }, ast! { Plain["a"] })))]
            => "::::\na\n\n{.caption}\n:::\n\n:::\n\n::::\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_leaves_no_trailing_space_on_empty_blocks() {
    let para = || Block::Para(vec![plain("a")]);
    for (blocks, expected) in rows! {
        ast! { BulletList[[]] } => "-\n";
        ast! { BulletList[[] [Plain["a"]]] } => "-\n- a\n";
        ast! { OrderedList[[]] } => "1.\n";
        ast! { BlockQuote[] para() } => ">\n\na\n";
        ast! { BlockQuote[BlockQuote[]] } => "> >\n";
        ast! { Div[] } => ":::\n:::\n";
        ast! { Div[Div[]] } => "::::\n:::\n:::\n\n::::\n";
        ast! { BulletList[[Div[]]] } => "- :::\n  :::\n";
        ast! { BulletList[[Plain[]]] } => "-\n";
        // Blocks that write nothing are not an empty block list.
        ast! { BulletList[[Para[]]] } => "- \n";
        ast! { BulletList[[LineBlock[]]] } => "- \n";
        ast! { para() BlockQuote[Para[]] para() } => "a\n\na\n";
        ast! { para() BlockQuote[Plain[]] para() } => "a\n\na\n";
        ast! { para() BlockQuote[LineBlock[]] para() } => "a\n\na\n";
        ast! { Div[Para[]] } => ":::\n\n:::\n";
        ast! { Div[Plain[]] } => ":::\n\n:::\n";
        ast! { Div[LineBlock[]] } => ":::\n\n:::\n";
        // The marker keeps its space when a block quote follows plain text,
        // or when anything follows a nested list.
        ast! { BulletList[[Plain[] BlockQuote[Para[]]]] } => "- \n";
        ast! { BulletList[[Plain[""] BlockQuote[Para[]]]] } => "- \n";
        ast! { BulletList[[Plain[] BlockQuote[Plain[]]]] } => "- \n";
        ast! { BulletList[[BulletList[] Para[]]] } => "- \n";
        ast! { BulletList[[BulletList[] LineBlock[]]] } => "- \n";
        ast! { OrderedList[[Plain[] BlockQuote[Para[]]]] } => "1. \n";
        ast! { BulletList[[Plain[] Para[]]] } => "-\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_keeps_marker_space_for_loose_list_and_wrapped_quote() {
    let wrapper = |child| {
        Block::Div(Box::new((
            Attr::new("", vec![], vec![("wrapper".into(), "1".into())]),
            vec![child],
        )))
    };
    for (blocks, expected) in rows! {
        ast! { BulletList[[Plain[] wrapper(Block::BlockQuote(ast! { Para[] }))]] } => "- \n";
        ast! { BulletList[[Plain[""] wrapper(wrapper(Block::BlockQuote(ast! { Para[] })))]] }
            => "- \n";
        ast! { BulletList[[Plain[]] [BulletList[] Para[]]] } => "- \n\n- \n";
        ast! { BulletList[[BulletList[] Para[]] [BulletList[]]] } => "- \n\n- \n";
        ast! { BulletList[[Plain[] Para[]] [BulletList[[Para["a"]]]]] } => "- \n\n- - a\n";
        ast! { OrderedList[[Plain[] Para[]] [BulletList[[Para["a"]]]]] } => "1. \n\n2. - a\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_omits_trailing_space_on_empty_headings() {
    for (blocks, expected) in rows! {
        ast! { Header 1 [] } => "#\n";
        ast! { Header 2 [] } => "##\n";
        ast! { Header 1 [""] } => "#\n";
        ast! { Header 1 ["a"] } => "# a\n";
        ast! { Header 1 {"hid"} [] } => "{#hid}\n#\n";
        ast! { BlockQuote[Header 1 []] } => "> #\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_matches_pandoc_list_tightness() {
    for (blocks, expected) in rows! {
        // An item starting with a block quote, div, or loose nested list makes the list loose.
        ast! { BulletList[[BlockQuote[Plain["a"]]] [Plain["b"]]] } => "- a\n\n- b\n";
        ast! { BulletList[[Div[]] [Plain["b"]]] } => "- :::\n  :::\n\n- b\n";
        ast! { BulletList[[BulletList[[Para["a"]]]] [Plain["b"]]] } => "- - a\n\n- b\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] Plain["b"]] [Plain["c"]]] }
            => "- - a\n\n  b\n\n- c\n";
        // Plain followed by Para, or a lone tight nested list, stays tight.
        ast! { BulletList[[Plain["a"] Para["b"]] [Plain["c"]]] } => "- a\n\n  b\n- c\n";
        ast! { BulletList[[BulletList[[Plain["a"]]]] [Plain["b"]]] } => "- - a\n- b\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_isolates_div_fence_width_inside_quotes_and_lists() {
    for (blocks, expected) in rows! {
        ast! { Div[BlockQuote[Div[]]] } => ":::\n> :::\n> :::\n\n:::\n";
        ast! { Div[BulletList[[Div[]]]] } => ":::\n- :::\n  :::\n\n:::\n";
        ast! { Div[BlockQuote[Div[Div[]]]] } => ":::\n> ::::\n> :::\n> :::\n>\n> ::::\n\n:::\n";
        ast! { Div[DefinitionList[["t"] ([Div[]])]] } => ":::\n: t\n\n  :::\n  :::\n\n:::\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_unwraps_heading_divs_without_section_class() {
    for (blocks, expected) in rows! {
        ast! { Div[Header 2 []] } => "##\n";
        ast! { Div {"k" "c"} [Header 2 []] } => "{#k .c}\n##\n";
        ast! { Div {"d" "c", "k" = "v"} [Header 2 {"h" "hc"} ["t"]] }
            => "{#d .hc .c k=\"v\"}\n## t\n";
        ast! { Div[Header 1 ["h1"] Header 1 ["h2"]] } => ":::\n# h1\n\n# h2\n\n:::\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_writes_raw_djot_blocks_verbatim() {
    let raw = |fmt: &str, text: &str| {
        Block::RawBlock(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    for (blocks, expected) in [
        (vec![raw("djot", "*x*")], "*x*\n"),
        (vec![raw("djot", "*x*\n\n")], "*x*\n"),
        (vec![raw("djot", "a\nb\n")], "a\nb\n"),
        (vec![raw("DJOT", "a")], "```=DJOT\na\n```\n"),
        (ast! { BulletList[[raw("djot", "")]] }, "- \n"),
    ] {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_keeps_the_extra_blank_lines_of_raw_djot_like_pandoc() {
    let raw =
        |text: &str| Block::RawBlock(Box::new((weavon_ast::Format("djot".into()), text.into())));
    let z = || Block::Para(vec![Inline::Str("z".into())]);
    for (blocks, expected) in rows! {
        vec![raw("x\n\n\n")] => "x\n\n";
        vec![raw("x\n\n\n\n"), z()] => "x\n\n\nz\n";
        vec![raw("x\n\n\n"), z()] => "x\n\nz\n";
        vec![raw("x\n\ny\n\n\n")] => "x\n\ny\n\n";
        ast! { BlockQuote[raw("x\n\n\n\n")] } => "> x\n>\n>\n";
        ast! { BulletList[[raw("x\n\n\n")]] } => "- x\n\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_that_starts_a_line_like_pandoc() {
    for (inlines, expected) in [
        (ast! { Emph["x" "\n "] }, "{_x\n{} _}\n"),
        (ast! { Emph["x\n y"] }, "_x\n{} y_\n"),
        (ast! { "a\n b" "\n c" }, "a\n{} b\n{} c\n"),
        (ast! { "a\n" _ "b" }, "a\n{} b\n"),
        (ast! { "a" LineBreak " b" }, "a\\\n{} b\n"),
        (ast! { "a\n\tb" }, "a\n\tb\n"),
    ] {
        assert_eq!(written(vec![Block::Para(inlines)]), expected);
    }
}

#[test]
fn writer_drops_a_lone_space_at_the_end_of_a_line_like_pandoc() {
    let cell = |inlines| {
        let cell = weavon_ast::Cell {
            content: vec![Block::Plain(inlines)],
            ..weavon_ast::Cell::default()
        };
        let row = weavon_ast::Row {
            cells: vec![cell],
            ..weavon_ast::Row::default()
        };
        table! { [AlignDefault], body: vec![row] }
    };
    let para = |inlines| vec![Block::Para(inlines)];
    for (blocks, expected) in rows! {
        para(ast! { "a \nb" }) => "a\nb\n";
        para(ast! { "a\t \nb" }) => "a\t\nb\n";
        para(ast! { "a " }) => "a\n";
        para(ast! { "a " SoftBreak "b" }) => "a b\n";
        para(ast! { "a " LineBreak "b" }) => "a\\\nb\n";
        para(ast! { "a \t" LineBreak "b" }) => "a\\\nb\n";
        para(ast! { "a \n" _ "b" }) => "a\n{} b\n";
        vec![Block::BlockQuote(para(ast! { "a \nb" }))] => "> a\n> b\n";
        ast! { Header 1 ["a \nb"] } => "# a\nb\n";
        para(ast! { "a  \nb" }) => "a  \nb\n";
        para(ast! { "a" _ " \nb" }) => "a  \nb\n";
        para(ast! { "a " " " LineBreak "b" }) => "a \\\nb\n";
        vec![cell(ast! { "a \nb" })] => "| a  |\n| b  |\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_that_starts_a_paragraph_like_pandoc() {
    let para = |inlines| Block::Para(inlines);
    for (blocks, expected) in rows! {
        vec![para(ast! { " a" })] => "{} a\n";
        vec![para(ast! { _ "a" })] => "{} a\n";
        vec![para(ast! { "" "  a" })] => "{}  a\n";
        vec![para(ast! { " " })] => "{}\n";
        vec![para(ast! { " \nb" })] => "{}\nb\n";
        vec![para(ast! { "x" }), para(ast! { " a" })] => "x\n\n{} a\n";
        ast! { BlockQuote[para(ast! { " a" })] } => "> {} a\n";
        ast! { BulletList[[para(ast! { "x" }) para(ast! { " a" })]] } => "- x\n\n  {} a\n";
        vec![para(ast! { "" _ "a" })] => "{} a\n";
        vec![para(ast! { "" "" _ "a" })] => "{} a\n";
        // Pandoc writes no braces where the space does not start a line.
        ast! { BulletList[[para(ast! { " a" })]] } => "-  a\n";
        ast! { Header 1 [" a"] } => "#  a\n";
        vec![para(ast! { Emph[" a"] })] => "{_ a_}\n";
        vec![para(ast! { "\ta" })] => "\ta\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_after_a_preserved_soft_break() {
    let cases = rows! {
        ast! { "a" SoftBreak " b" } => "a\n{} b\n";
        ast! { "a" SoftBreak "" " b" } => "a\n{} b\n";
        ast! { "a" SoftBreak _ "b" } => "a\n{} b\n";
        ast! { "a" SoftBreak " b" SoftBreak " c" } => "a\n{} b\n{} c\n";
    };
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    for (inlines, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(inlines)],
            ..Pandoc::default()
        };
        let out = super::writer::write(&doc, &options, &mut Context::pure()).unwrap();
        assert_eq!(out, expected);
    }
}

#[test]
fn writer_puts_the_spaces_of_headings_and_line_blocks_like_pandoc() {
    // Each output is from <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let (space, soft) = (Inline::Space, Inline::SoftBreak);
    let heading = |inlines| vec![Block::Header(Box::new((1, Attr::default(), inlines)))];
    let lines = |lines| vec![Block::LineBlock(lines)];
    assert_rows! { written:
        heading(ast! { (soft.clone()) "x" }) => "# x\n";
        heading(ast! { (soft.clone()) (soft.clone()) "x" }) => "# x\n";
        heading(ast! { (soft.clone()) (space.clone()) "x" }) => "#  x\n";
        heading(ast! { (space.clone()) (soft.clone()) "x" }) => "#  x\n";
        heading(vec![soft.clone()]) => "#\n";
        heading(ast! { "x" (space.clone()) (soft.clone()) "y" }) => "# x y\n";
        heading(ast! { "x" (soft.clone()) (space.clone()) "y" }) => "# x  y\n";
        heading(ast! { "x" (soft.clone()) (soft.clone()) "y" }) => "# x y\n";
        heading(ast! { Emph["x" (space.clone()) (soft.clone()) "y"] }) => "# _x y_\n";
        lines(vec![ast! { "x" (space.clone()) }, ast! { "b" }]) => "x\\\nb\n";
        lines(vec![ast! { "x" (space.clone()) (space.clone()) }, ast! { "b" }]) => "x\\\nb\n";
        lines(vec![ast! { "x  " }, ast! { "b" }]) => "x\\\nb\n";
        lines(vec![ast! { "x\t" }, ast! { "b" }]) => "x\\\nb\n";
        lines(vec![ast! { "x" (space.clone()) "" }, ast! { "b" }]) => "x\\\nb\n";
        lines(vec![ast! { "x" (soft.clone()) (space.clone()) }, ast! { "b" }]) => "x \\\nb\n";
        lines(vec![ast! { "x" (space.clone()) }, vec![], ast! { "b" }]) => "x\\\n\\\nb\n";
        lines(vec![ast! { "x$" }, ast! { "b" }]) => "x\\$\\\nb\n";
        ast! { Para["x$" LineBreak "b"] } => "x\\$\\\nb\n";
        ast! { Para["x$" (soft.clone()) "b"] } => "x\\$ b\n";
        ast! { Para["x$" (space.clone()) "b"] } => "x$ b\n";
    }
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    for (inlines, expected) in rows! {
        ast! { (soft.clone()) "x" } => "#\nx\n";
        ast! { "x" (space.clone()) (soft.clone()) "y" } => "# x\ny\n";
    } {
        let doc = Pandoc {
            blocks: heading(inlines),
            ..Pandoc::default()
        };
        let out = super::writer::write(&doc, &options, &mut Context::pure()).unwrap();
        assert_eq!(out, expected);
    }
}

#[test]
fn writer_matches_pandoc_block_blank_lines_and_chomp() {
    let figure = |blocks| {
        Block::Figure(Box::new((
            Attr::default(),
            weavon_ast::Caption::default(),
            blocks,
        )))
    };
    for (blocks, expected) in rows! {
        ast! { BulletList[[Plain[] Para["a"]]] } => "- \n\n  a\n";
        ast! { BulletList[[Plain[] BulletList[[]]]] } => "- \n\n  -\n";
        ast! { Div[Plain[] Para["a"]] } => ":::\n\na\n\n:::\n";
        ast! { Div[BlockQuote[Plain[] BlockQuote[Para[]]]] } => ":::\n>\n:::\n";
        vec![figure(ast! { Para[] })] => "::::\n\n{.caption}\n:::\n:::\n\n::::\n";
        ast! { BulletList[[Plain["o"] BulletList[[Para[]]]]] } => "- o\n\n  -\n";
        ast! { BulletList[[Plain["o"] BulletList[[BlockQuote[Para[]] Plain[]]]]] }
            => "- o\n\n  -\n";
        ast! { BulletList[[Plain["o"] BulletList[[Plain[] BlockQuote[Para[]]]]]] }
            => "- o\n\n  - \n";
        ast! { DefinitionList[["t"] ([BlockQuote[Para[]]])] } => ": t\n\n";
        ast! { DefinitionList[["t"] ([Para[]])] } => ": t\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_handles_spaces_and_soft_breaks_around_hard_line_breaks() {
    for (blocks, expected) in rows! {
        ast! { Para["p" _ LineBreak] } => "p\\\n";
        ast! { Para["p" _ _ LineBreak] } => "p \\\n";
        ast! { Para["p" LineBreak _] } => "p\\\n{}\n";
        ast! { Para["p" LineBreak _ "a"] } => "p\\\n{} a\n";
        ast! { Para["p" LineBreak SoftBreak "a"] } => "p\\\na\n";
        ast! { Header 1 ["p" LineBreak _] } => "# p\\\n{}\n";
        ast! { Header 1 ["p" LineBreak SoftBreak] } => "# p\\\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_braces_inline_delimiters_around_spaces_breaks_and_empty() {
    for (blocks, expected) in rows! {
        ast! { Para[Emph[]] } => "{__}\n";
        ast! { Para[Strong[]] } => "{**}\n";
        ast! { Para[Emph["p" LineBreak]] } => "{_p\\\n_}\n";
        ast! { Para[Strong["p" LineBreak]] } => "{*p\\\n*}\n";
        ast! { Para[Superscript["p" LineBreak]] } => "{^p\\\n^}\n";
        ast! { Para[Subscript["p" LineBreak]] } => "{~p\\\n~}\n";
        ast! { Para[Quoted DoubleQuote["p" LineBreak]] } => "{\"p\\\n\"}\n";
        ast! { Para[Emph[_ "p"]] } => "{_ p_}\n";
        ast! { Para[Emph[LineBreak "p"]] } => "_\\\np_\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_writes_empty_tables_like_pandoc() {
    let table = |col_specs| {
        Block::Table(Box::new(weavon_ast::Table {
            col_specs,
            ..Default::default()
        }))
    };
    for (blocks, expected) in rows! {
        vec![table(vec![].into())] => "|--|\n";
        vec![table(vec![Default::default()].into())] => "|--|\n";
        ast! { BulletList[[table(vec![].into())]] } => "- |--|\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_writes_raw_djot_inlines_and_blocks_verbatim() {
    let raw_i = |fmt: &str, text: &str| {
        Inline::RawInline(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    let raw_b = |fmt: &str, text: &str| {
        Block::RawBlock(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    let cell = |nodes: Vec<Inline>| weavon_ast::Cell {
        content: vec![Block::Plain(nodes)],
        ..Default::default()
    };
    let table = |caption: Vec<Block>, cell_nodes: Vec<Inline>| {
        table! { [AlignDefault], caption: caption, body: vec![row![cell(cell_nodes)]] }
    };
    for (blocks, expected) in rows! {
        ast! { Para[raw_i("djot", "ri")] } => "ri\n";
        ast! { Para["a" raw_i("djot", "*r*") "b"] } => "a*r*b\n";
        ast! { Para[raw_i("djot", "a\nb\n") "c"] } => "a\nb\nc\n";
        ast! { Para[raw_i("DJOT", "ri")] } => "`ri`{=DJOT}\n";
        ast! { Para[raw_i("html", "<b>")] } => "`<b>`{=html}\n";
        ast! { Header 1 [raw_i("djot", "ri")] } => "# ri\n";
        ast! { BlockQuote[Para[raw_i("djot", "a\nb")]] } => "> a\n> b\n";
        ast! { BlockQuote[raw_b("djot", "a\n\nb")] } => "> a\n>\n> b\n";
        ast! { BulletList[[raw_b("djot", "a\nb")]] } => "- a\n  b\n";
        vec![table(vec![raw_b("djot", "a\nb")], vec![raw_i("djot", "*r*")])]
            => "| *r* |\n\n^ a\n  b\n";
        vec![table(ast! { Para["x"] raw_b("djot", "raw") }, ast! { "b" })]
            => "| b |\n\n^ x\\\n  raw\n";
        ast! { table!([AlignLeft, AlignRight], head: vec![row![cell(ast! { "h1" }),
            cell(ast! { "h2" })]], body: vec![row![cell(vec![raw_i("djot", "ab\nc")]),
            cell(vec![raw_i("djot", "x\nyz")])]]) }
            => "| h1 | h2 |\n|:---|---:|\n| ab |  x |\n| c  | yz |\n";
    } {
        assert_eq!(written(blocks), expected);
    }
}

#[test]
fn writer_writes_table_captions_as_inline_text() {
    let table = |caption: Vec<Block>| {
        table! {
            [AlignDefault], caption: caption, body: vec![row![cell!(ast!(Plain["a"]))]]
        }
    };
    for (caption, expected) in rows! {
        ast! { BulletList[[]] } => "| a |\n";
        ast! { Div[] } => "| a |\n";
        ast! { HorizontalRule } => "| a |\n";
        ast! { Para["c"] Para["d"] } => "| a |\n\n^ c\\\n  d\n";
        ast! { BulletList[[Plain["c"]] [Plain["d"]]] } => "| a |\n\n^ cd\n";
        ast! { CodeBlock "x y" } => "| a |\n\n^ `x y`\n";
        // A caption that ends with a hard line break ends the document.
        ast! { LineBlock[["c"] []] } => "| a |\n\n^ c\\\n";
        ast! { LineBlock[[] []] } => "| a |\n\n^ \\\n";
        ast! { LineBlock[["c"] ["d"] []] } => "| a |\n\n^ c\\\n  d\\\n";
        ast! { Para["c"] Para[] } => "| a |\n\n^ c\\\n";
        ast! { Plain["c" LineBreak] } => "| a |\n\n^ c\\\n";
    } {
        assert_eq!(written(vec![table(caption)]), expected);
    }
}

#[test]
fn writer_keeps_soft_break_before_line_block_break_in_caption() {
    let table = |caption: Vec<Block>| {
        table! {
            [AlignDefault], caption: caption, body: vec![row![cell!(ast!(Plain["a"]))]]
        }
    };
    for (caption, expected) in rows! {
        ast! { LineBlock[["a" SoftBreak] ["b"]] } => "| a |\n\n^ a \\\n  b\n";
        ast! { LineBlock[["a" SoftBreak] []] } => "| a |\n\n^ a \\\n";
    } {
        assert_eq!(written(vec![table(caption)]), expected);
    }
}

#[test]
fn inline_attributes_and_delimiters() {
    let doc = read(
        "word{.w} [_em_]{.span} **strong** {+new+} `x`{=html}",
        &mut Context::pure(),
    )
    .unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert!(
        matches!(&nodes[0], Inline::Span(b) if b.0.has_class("w") && b.0.get("wrapper") == Some("1") && b.1.len() == 1)
    );
    assert!(
        matches!(&nodes[2], Inline::Span(b) if b.0.has_class("span") && matches!(&b.1[0], Inline::Emph(_)))
    );
    assert!(matches!(&nodes[4], Inline::Strong(nodes) if matches!(&nodes[0], Inline::Strong(_))));
    assert!(matches!(&nodes[6], Inline::Span(b) if b.0.has_class("inserted")));
    assert!(matches!(&nodes[8], Inline::RawInline(b) if b.0.0 == "html" && b.1 == "x"));
}

#[test]
fn source_positions_and_heading_attributes() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Sourcepos);
    let sources = Sources::from_text("# Heading\n\nA *bold* word.\n");
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let [Block::Div(bx)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    let (attr, children) = &**bx;
    assert_eq!(attr.get("data-pos"), Some("1:1-4:0"));
    let [Block::Header(hdr_b), Block::Div(_)] = children.as_slice() else {
        unreachable!()
    };
    assert_eq!(hdr_b.0, 1);
    let (_, attr, title) = &**hdr_b;
    assert_eq!(attr.get("data-pos"), Some("1:1-2:0"));
    assert!(matches!(&title[0], Inline::Span(b) if b.0.get("data-pos") == Some("1:3-1:9")));
}

#[test]
fn repeated_footnotes_use_the_expansion_budget() {
    let source = format!("{}\n\n[^a]: {}\n", "[^a] ".repeat(100), "text ".repeat(100));
    let mut context = Context::pure();
    context.limits.max_input_size = source.len() as u64 + 50;
    assert!(read(&source, &mut context).is_err());
}

#[test]
fn reference_attributes_and_recursion() {
    let source = "[X][key]{.own k=own} and a[^a].\n\n{.ref k=ref}\n[key]: /url\n\n[^a]: self[^a]\n";
    let doc = read(source, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert!(
        matches!(&nodes[0], Inline::Link(b) if b.0.classes == ["own", "ref"] && b.0.get("k") == Some("ref") && b.2.url == "/url")
    );
    assert!(
        matches!(&nodes[nodes.len() - 2], Inline::Note(blocks) if blocks == &[Block::Para(ast! {
            "self"
        })])
    );
}

#[test]
fn table_cell_budget() {
    let mut context = Context::pure();
    context.limits.max_table_cells = 3;
    assert!(read("| a | b |\n| c | d |\n", &mut context).is_err());
}

#[test]
fn reader_on_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 180;
            let headers = (1..=140)
                .map(|n| format!("{} Same\n\n", "#".repeat(n)))
                .collect::<String>();
            assert!(read(&headers, &mut context).is_ok());
            let quotes = format!("{}text", "> ".repeat(132));
            assert!(read(&quotes, &mut context).is_ok());
            let divs = (3..=132)
                .rev()
                .map(|n| format!("{}\n", ":".repeat(n)))
                .collect::<String>();
            assert!(read(&divs, &mut context).is_ok());
            let notes = format!(
                "Note[^0].\n\n{}[^132]: Last.\n",
                (0..132)
                    .map(|n| { format!("[^{n}]: Next[^{}].\n\n", n + 1) })
                    .collect::<String>()
            );
            assert!(read(&notes, &mut context).is_ok());
            let list = format!("{}text", "- ".repeat(132));
            assert!(read(&list, &mut context).is_ok());
            let list = (0..132)
                .map(|n| format!("{}- text\n", "  ".repeat(n)))
                .collect::<String>();
            assert!(read(&list, &mut context).is_ok());
            let brackets = "[".repeat(200);
            assert!(read(&brackets, &mut context).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn writer_on_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 180;
            let mut nodes = vec![Inline::Str("nested".into())];
            for _ in 0..130 {
                nodes = vec![Inline::Emph(nodes)];
            }
            let doc = Pandoc {
                blocks: vec![Block::Plain(nodes)],
                ..Pandoc::default()
            };
            assert!(write(&doc, &mut context).is_ok());
            let mut blocks = vec![Block::Plain(vec![Inline::Str("text".into())])];
            for _ in 0..130 {
                blocks = vec![Block::div(Attr::default(), blocks)];
            }
            let doc = Pandoc {
                blocks,
                ..Pandoc::default()
            };
            assert!(write(&doc, &mut context).is_ok());
            context.limits.max_nesting_depth = 24;
            assert!(write(&doc, &mut context).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

fn paragraph(source: &str) -> Vec<Inline> {
    let doc = read(source, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    nodes.clone()
}

fn plain(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn attributes_after_openers() {
    for (source, literal, id, classes) in [
        ("_{.a}", "_", "", vec!["a".into()]),
        ("*{#y}", "*", "y", vec![]),
    ] {
        let attr = Attr::new(id, classes, vec![("wrapper".into(), "1".into())]);
        assert_eq!(
            paragraph(source),
            [Inline::span(attr, vec![plain(literal)])]
        );
    }
    assert_eq!(paragraph("[{.a}"), [plain("[")]);
    assert_eq!(paragraph("![{.a}"), [plain("![")]);
    assert!(matches!(
        paragraph("[{.a}some](x)").as_slice(),
        [Inline::Link(b)] if b.0.is_empty() && b.1 == [plain("some")] && b.2.url == "x"
    ));
    assert_eq!(paragraph("*{%comment%}bold*"), [plain("*bold*")]);
}

#[test]
fn doubling_footnotes_use_the_default_expansion_budget() {
    let source = format!(
        "[^0]\n\n{}[^40]: x\n",
        (0..40)
            .map(|n| format!("[^{n}]: [^{next}][^{next}]\n\n", next = n + 1))
            .collect::<String>()
    );
    assert_size_error(read(&source, &mut Context::pure()));
}

fn assert_size_error(result: weavon_core::Result<Pandoc>) {
    assert!(matches!(result, Err(error) if error.to_string() == super::size_error().to_string()));
}

#[test]
fn explicit_and_heading_references_use_the_expansion_budget() {
    for definition in ["[r]: u", "# r"] {
        let source = format!("{}\n\n{definition}\n", "[x][r] ".repeat(500));
        let mut context = Context::pure();
        context.limits.max_input_size = source.len() as u64;
        assert_size_error(read(&source, &mut context));
    }
}

#[test]
fn unclosed_verbatim_ends_with_the_paragraph() {
    for (source, expected) in rows! {
        "`abc" => Inline::code(Attr::default(), "abc".into());
        "``abc` d" => Inline::code(Attr::default(), "abc` d".into());
        "` abc\n  line \n" => Inline::code(Attr::default(), " abc\nline".into());
        "`abc \nline \n" => Inline::code(Attr::default(), "abc \nline".into());
        "$`x" => Inline::Math(weavon_ast::MathType::InlineMath, "x".into());
        "$$`x" => Inline::Math(weavon_ast::MathType::DisplayMath, "x".into());
    } {
        assert_eq!(paragraph(source), [expected], "{source:?}");
    }
}

#[test]
fn symbol_names_and_emoji_aliases() {
    let emoji = |alias: &str, glyph: &str| {
        Inline::span(
            Attr::new(
                "",
                vec!["emoji".into()],
                vec![("data-emoji".into(), alias.into())],
            ),
            vec![plain(glyph)],
        )
    };
    let symbol = |name| {
        Inline::span(
            Attr::new("", vec!["symbol".into()], vec![]),
            vec![plain(name)],
        )
    };
    assert_rows! { paragraph:
        ":smile:" => [emoji("smile", "😄")];
        "a:b:c" => [plain("a"), emoji("b", "🅱️"), plain("c")];
        ":smile:{.x data-emoji=z}{.y}"
            => [Inline::span(Attr::new("", vec!["x".into(), "y".into(), "emoji".into()],
                vec![("data-emoji".into(), "smile".into())]), ast! { "😄" })];
        ":+1:" => [emoji("+1", "👍")];
    }
    for name in ["notanemoji", "a-b", "a_b", "a+b", "A", "0"] {
        assert_eq!(paragraph(&format!(":{name}:")), [symbol(name)]);
    }
    for text in [":é:", ":a.b:", "::", ":foo/bar:", r"\:smile:"] {
        assert_eq!(paragraph(text), [plain(text.trim_start_matches('\\'))]);
    }
}

#[test]
fn writer_escapes_inline_text() {
    let code = Inline::code(Attr::default(), "x".into());
    for (nodes, expected) in rows! {
        ast! { r#"a"b'c"# } => r#"a\"b\'c"#;
        ast! { "a$" } => r"a\$";
        ast! { "$" code } => "\\$`x`";
        ast! { "a--b...c" } => r"a\--b\...c";
        ast! { "a---b....c" } => r"a\-\--b\.\...c";
        ast! { "a:b http://z :: ::: ]:" } => r"a\:b http\://z \:: \:\:: \]\:";
        ast! { "a-" "-b" } => r"a\--b";
        ast! { ":s" "mile:" } => r"\:smile:";
        ast! { "a$" _ "b" } => "a$ b";
        ast! { ":smile:" } => r"\:smile:";
        ast! { "‘a’ “b”" } => "‘a' \"b”";
        ast! { "x‘y”z" } => "x‘y”z";
    } {
        let doc = Pandoc {
            blocks: vec![Block::Para(nodes)],
            ..Pandoc::default()
        };
        let actual = write(&doc, &mut Context::pure()).unwrap();
        assert_eq!(actual, format!("{expected}\n"));
        let reparsed = read(&actual, &mut Context::pure()).unwrap();
        let [Block::Para(before)] = doc.blocks.as_slice() else {
            unreachable!()
        };
        let [Block::Para(after)] = reparsed.blocks.as_slice() else {
            unreachable!()
        };
        assert_eq!(
            weavon_core::shared::stringify(before),
            weavon_core::shared::stringify(after)
        );
        if before.iter().any(|node| matches!(node, Inline::Code(..))) {
            assert_eq!(before, after);
        }
    }
}

#[test]
fn writer_omits_only_unsuffixed_heading_ids() {
    for (source, expected) in rows! {
        "# A\n\n# A\n" => "# A\n\n{#A-1}\n# A\n";
        "# Same\n\n## Same\n\n# Same\n" => "{#Same-1}\n# Same\n\n## Same\n\n{#Same-2}\n# Same\n";
    } {
        let mut context = Context::pure();
        let doc = read(source, &mut context).unwrap();
        assert_eq!(write(&doc, &mut context).unwrap(), expected);
    }
}

#[test]
fn link_destinations_keep_spaces() {
    for (source, url) in [
        ("[a](b c)", "b c"),
        ("[a](b\nc d)", "bc d"),
        ("[a](b \n   c d)", "b c d"),
        ("[a](  b c  )", "  b c  "),
        ("[a](b\r\nc d)", "bc d"),
        ("[a](b\\\nc d)", "bc d"),
        ("[a](b\tc)", "b   c"),
    ] {
        assert!(
            matches!(
                paragraph(source).as_slice(),
                [Inline::Link(b)] if b.2.url == url
            ),
            "{source:?}"
        );
    }
}

#[test]
fn long_dash_runs_follow_djot_rules() {
    for (count, text) in [
        (6, "——"),
        (8, "––––"),
        (11, "———–"),
        (13, "———––"),
        (17, "—————–"),
    ] {
        assert_eq!(
            paragraph(&format!("a{}b", "-".repeat(count))),
            [plain(&format!("a{text}b"))]
        );
    }
}

#[test]
fn unmatched_single_quotes_use_a_right_apostrophe() {
    assert_rows! { paragraph:
        "'tis" => [plain("’tis")];
        "{'tis" => [plain("’tis")];
        "'yes'" => [Inline::Quoted(weavon_ast::QuoteType::SingleQuote, ast! { "yes" })];
        "\"yes" => [plain("“yes")];
    }
}

#[test]
fn attributes_and_comments_keep_one_space() {
    for source in ["a {.c} b", "a {% c %} b", "a {% c %} {.c} b", "a {.c}b"] {
        assert_eq!(paragraph(source), [plain("a"), Inline::Space, plain("b")]);
    }
    assert_eq!(
        paragraph("a {% c %}\nb"),
        [plain("a"), Inline::SoftBreak, plain("b")]
    );
}

#[test]
fn east_asian_breaks_only_disappear_between_east_asian_text() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::EastAsianLineBreaks);
    let count = 4096;
    let sources = Sources::from_text(format!("{}日\nword\n本", "日\n".repeat(count)));
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert_eq!(nodes.len(), count + 5);
    assert!(nodes[..count].iter().all(|node| node == &plain("日")));
    assert_eq!(
        &nodes[count..],
        [
            plain("日"),
            Inline::SoftBreak,
            plain("word"),
            Inline::SoftBreak,
            plain("本")
        ]
    );
}

#[test]
fn source_positions_track_unicode_columns_and_lines() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Sourcepos);
    let prefix = "é".repeat(400);
    let sources = Sources::from_text(format!("> {prefix} *é*\n> 日\n"));
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let mut positions = Vec::new();
    weavon_ast::walk::query_inlines(&doc, |node| {
        if let Inline::Span(b) = node
            && let Some(position) = b.0.get("data-pos")
        {
            positions.push(position.to_string());
        }
    });
    assert_eq!(
        positions,
        [
            "1:3-1:403",
            "1:3-1:403",
            "1:404-1:406",
            "1:405-1:405",
            "1:407-2:2",
            "2:3-2:3"
        ]
    );
}

#[test]
fn footnote_expansion_includes_reference_depth() {
    for reference in [
        format!("{}[^a]", "> ".repeat(8)),
        format!("{}[^a]{}", "*".repeat(8), "*".repeat(8)),
    ] {
        let source = format!("{reference}\n\n[^a]: {}text\n", "> ".repeat(8));
        let mut context = Context::pure();
        context.limits.max_nesting_depth = 20;
        assert!(read(&source, &mut context).is_ok());
        context.limits.max_nesting_depth = 12;
        let error = read(&source, &mut context).unwrap_err();
        assert_eq!(error.to_string(), super::depth_error().to_string());
    }
}

#[test]
fn multiline_block_attributes_and_comments_match_pandoc_and_native() {
    let mut compat = Context::pure();
    let mut native = Context::pure();
    native.set_compat_mode(weavon_core::CompatMode::Native);

    for ctx in [&mut compat, &mut native] {
        let doc = read("{.warning\n #intro}\n# Heading\n", ctx).unwrap();
        let [Block::Div(section)] = doc.blocks.as_slice() else {
            panic!("expected section Div, got {:?}", doc.blocks);
        };
        assert_eq!(section.0.id, "intro");
        assert_eq!(section.0.classes, vec!["warning", "section"]);
        assert!(matches!(section.1.as_slice(), [Block::Header(h)] if h.0 == 1));
    }

    for ctx in [&mut compat, &mut native] {
        let doc = read("{% internal note\n   more %}\n\nPublic text\n", ctx).unwrap();
        assert_rows! { doc.blocks => ast! { Para["Public" _ "text"] }; }
    }

    let doc = read("{% a\n b %} y\n", &mut compat).unwrap();
    assert_rows! { doc.blocks => ast! { Para[_ "y"] }; }

    let doc = read("{a\n b\n", &mut compat).unwrap();
    assert_rows! { doc.blocks => ast! { Para["{a" SoftBreak "b"] }; }

    let doc = read("{a\nb\n", &mut compat).unwrap();
    assert_rows! { doc.blocks => ast! { Para["{a"] Para["b"] }; }
    let doc = read("{=x=} a\nb\n", &mut compat).unwrap();
    assert_eq!(doc.blocks.len(), 2);

    let doc = read("{key=\"line1\n line2\"}\npara\n", &mut compat).unwrap();
    let [Block::Div(div)] = doc.blocks.as_slice() else {
        panic!("expected wrapper Div, got {:?}", doc.blocks);
    };
    assert_eq!(div.0.get("key"), Some("line1 line2"));

    let doc = read("- {.a\n   .b}\n  para\n", &mut compat).unwrap();
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::BulletList(items)] if matches!(items[0].as_slice(), [Block::Div(d)] if d.0.classes == vec!["a", "b"])
    ));
}

#[test]
fn writer_keeps_email_autolink_when_uri_class_is_also_present() {
    let mut ctx = Context::pure();
    let doc = read("Write to <a@b.c>{.uri}.\n", &mut ctx).unwrap();
    let output = write(&doc, &mut ctx).unwrap();
    assert_eq!(output, "Write to <a@b.c>{.uri}.\n");
}
