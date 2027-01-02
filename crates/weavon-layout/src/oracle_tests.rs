//! Compares the crate with the oracle results in `tests/vectors.txt`.
//! `tests/vectors.lua` makes that file with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use super::operations::to_isize;
use super::*;

const VECTORS: &str = include_str!("../tests/vectors.txt");

#[derive(Debug, Clone)]
enum Expr {
    Str(String),
    Atom(String),
    List(Vec<Expr>),
}

fn unquote(src: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = src.char_indices();
    assert_eq!(chars.next().map(|(_, c)| c), Some('"'));
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &src[i + 1..]),
            '\\' => match chars.next() {
                Some((_, 'u')) => {
                    let rest = &src[i + 3..];
                    let close = rest.find('}').unwrap_or(0);
                    let code = u32::from_str_radix(&rest[..close], 16).unwrap_or(0);
                    out.push(std::char::from_u32(code).unwrap_or('?'));
                    for _ in 0..close + 2 {
                        chars.next();
                    }
                }
                Some((_, other)) => out.push(other),
                None => break,
            },
            other => out.push(other),
        }
    }
    (out, "")
}

fn parse(src: &str) -> (Expr, &str) {
    let src = src.trim_start();
    if let Some(mut rest) = src.strip_prefix('(') {
        let mut items = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(')') {
                return (Expr::List(items), after);
            }
            let (item, after) = parse(rest);
            items.push(item);
            rest = after;
        }
    }
    if src.starts_with('"') {
        let (text, rest) = unquote(src);
        return (Expr::Str(text), rest);
    }
    let end = src
        .find(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .unwrap_or(src.len());
    (Expr::Atom(src[..end].to_owned()), &src[end..])
}

fn string(e: &Expr) -> String {
    match e {
        Expr::Str(s) | Expr::Atom(s) => s.clone(),
        Expr::List(_) => panic!("expected a string: {e:?}"),
    }
}

fn number(e: &Expr) -> usize {
    string(e).parse().unwrap_or(0)
}

fn color(e: &Expr) -> Color {
    match string(e).as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        _ => Color::White,
    }
}

fn build(e: &Expr) -> Doc {
    let items = match e {
        Expr::Str(s) => return literal(s.as_str()),
        Expr::Atom(a) => {
            return match a.as_str() {
                "space" => space(),
                "cr" => cr(),
                "blankline" => blankline(),
                "empty" => empty(),
                _ => panic!("unknown atom {a}"),
            };
        }
        Expr::List(items) => items,
    };
    let name = string(&items[0]);
    let arg = |i: usize| build(&items[i]);
    let rest = |from: usize| items[from..].iter().map(build).collect::<Vec<_>>();
    match name.as_str() {
        "cat" => hcat(rest(1)),
        "sp" => arg(1).spaced(arg(2)),
        "above" => arg(1).above(arg(2)),
        "above_blank" => arg(1).above_blank(arg(2)),
        "hsep" => hsep(rest(1)),
        "vcat" => vcat(rest(1)),
        "vsep" => vsep(rest(1)),
        "blanklines" => blanklines(number(&items[1])),
        "nest" => nest(number(&items[1]), arg(2)),
        "hang" => hang(number(&items[1]), arg(2), arg(3)),
        "prefixed" => prefixed(&string(&items[1]), arg(2)),
        "inside" => inside(arg(1), arg(2), arg(3)),
        "after_break" => after_break(&string(&items[1])),
        "vfill" => vfill(&string(&items[1])),
        "fg" => fg(color(&items[1]), arg(2)),
        "bg" => bg(color(&items[1]), arg(2)),
        "lblock" => lblock(number(&items[1]), arg(2)),
        "cblock" => cblock(number(&items[1]), arg(2)),
        "rblock" => rblock(number(&items[1]), arg(2)),
        "flush" => flush(arg(1)),
        "nowrap" => nowrap(arg(1)),
        "chomp" => chomp(arg(1)),
        "nestle" => nestle(arg(1)),
        "braces" => braces(arg(1)),
        "brackets" => brackets(arg(1)),
        "parens" => parens(arg(1)),
        "quotes" => quotes(arg(1)),
        "double_quotes" => double_quotes(arg(1)),
        "before_non_blank" => before_non_blank(arg(1)),
        "bold" => bold(arg(1)),
        "italic" => italic(arg(1)),
        "underlined" => underlined(arg(1)),
        "strikeout" => strikeout(arg(1)),
        _ => panic!("unknown form {name}"),
    }
}

fn width_arg(label: &str) -> Option<usize> {
    label.parse().ok()
}

#[test]
fn docs_match_oracle() {
    let mut failures = Vec::new();
    let mut count = 0;
    let mut current: Option<(String, Doc)> = None;
    for line in VECTORS.lines() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        match kind {
            "doc" => {
                count += 1;
                current = Some((rest.to_owned(), build(&parse(rest).0)));
            }
            "meta" => {
                let Some((src, doc)) = &current else { continue };
                let got = format!(
                    "{} {} {} {} {} {}",
                    doc.is_empty(),
                    doc.offset(),
                    doc.min_offset(),
                    doc.height(),
                    doc.update_column(0),
                    doc.update_column(5)
                );
                if got != rest {
                    failures.push(format!("{src}\n  meta: want {rest}\n         got {got}"));
                }
            }
            "plain" | "ansi" => {
                let Some((src, doc)) = &current else { continue };
                let (label, quoted) = rest.split_once(' ').unwrap_or((rest, ""));
                let want = unquote(quoted).0;
                let width = width_arg(label);
                let got = if kind == "plain" {
                    doc.render(width)
                } else {
                    doc.render_ansi(width)
                };
                if got != want {
                    failures.push(format!(
                        "{src}\n  {kind} {label}: want {want:?}\n  {:width$}  got  {got:?}",
                        "",
                        width = kind.len() + label.len() + 1
                    ));
                }
            }
            _ => {}
        }
    }
    assert!(count >= 200, "only {count} documents");
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn widths_match_oracle() {
    let mut failures = Vec::new();
    let mut checked = 0u64;
    for line in VECTORS.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields.first() == Some(&"len") {
            let joined = fields[1..fields.len() - 1].join(" ");
            let text = unquote(&joined).0;
            let want: usize = fields[fields.len() - 1].parse().unwrap_or(usize::MAX);
            if real_length(&text) != want {
                failures.push(format!(
                    "len {text:?}: want {want} got {}",
                    real_length(&text)
                ));
            }
            continue;
        }
        if fields.first() != Some(&"width") {
            continue;
        }
        let start = u32::from_str_radix(fields[1], 16).unwrap_or(0);
        let end = u32::from_str_radix(fields[2], 16).unwrap_or(0);
        let want: Vec<isize> = fields[3..]
            .iter()
            .map(|f| f.parse().unwrap_or(-99))
            .collect();
        for cp in start..=end {
            let Some(c) = std::char::from_u32(cp) else {
                continue;
            };
            checked += 1;
            let got = [
                width::chars_length([c]),
                width::chars_length(['a', c]),
                width::chars_length([c, '\u{FE0F}']),
                width::chars_length([c, '\u{1F3FB}']),
                width::chars_length([c, '\u{200D}', 'a']),
            ];
            if got[..] != want[..] {
                failures.push(format!("U+{cp:04X}: want {want:?} got {got:?}"));
            } else if to_isize(char_width(c)) != want[1] - 1 {
                failures.push(format!("char_width U+{cp:04X}: got {}", char_width(c)));
            }
        }
    }
    assert!(checked > 1_000_000, "only {checked} code points");
    let shown: Vec<_> = failures.iter().take(40).cloned().collect();
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        shown.join("\n")
    );
}

/// The render cases of `test/test.hs` in `doclayout` 0.6, with the
/// expected values of that file. The case "lblock with blank line"
/// uses the `Block` constructor directly and has no equivalent here.
const PORTED_RENDERS: &[(&str, Option<usize>, &str)] = &[
    (r#"(lblock 4 "hi there")"#, None, "hi t\nhere"),
    (r#"(lblock 3 "abcdefg")"#, None, "abc\ndef\ng"),
    (r#"(lblock 2 "ab\u{302}cd")"#, None, "ab\u{302}\ncd"),
    (r#"(nest 3 "abcdefghi")"#, Some(10), "   abcdefghi"),
    (
        r#"(vcat (chomp "aaa") (chomp "bbb") (chomp "ccc"))"#,
        Some(10),
        "aaa\nbbb\nccc",
    ),
    (
        r#"(above (chomp "aaa") (above (chomp "bbb") (chomp "ccc")))"#,
        Some(10),
        "aaa\nbbb\nccc",
    ),
    (r#"(sp "hello" "there")"#, Some(4), "hello\nthere"),
    (r#"(cat "hello" cr "there")"#, Some(60), "hello\nthere"),
    (r#"(above "x" cr)"#, None, "x\n"),
    (
        r#"(hsep "hello" "there" "this" "is" "a" "test")"#,
        Some(10),
        "hello\nthere this\nis a test",
    ),
    (
        r#"(cat (lblock 3 "aa") (lblock 3 "bb") (lblock 3 (sp "aa" "bbbb")))"#,
        Some(50),
        "aa bb aa\n      bbb\n      b",
    ),
    (
        r#"(prefixed "> " (cat (sp "foo" "bar") cr "baz" blankline (sp "bim" "bam")))"#,
        Some(80),
        "> foo bar\n> baz\n>\n> bim bam",
    ),
    (r#"(prefixed "> " (hsep "a" "b" "c"))"#, None, "> a b c"),
    (
        r#"(nest 4 "aa\u{A}\u{A}bb\u{A}cc")"#,
        None,
        "    aa\n\n    bb\n    cc",
    ),
    (
        r#"(cat (hang 4 "  - " (cat (chomp "aa\u{A}\u{A}bb\u{A}cc") cr)) (hang 4 "  - " (cat (chomp "dd\u{A}") cr)))"#,
        None,
        "  - aa\n\n    bb\n    cc\n  - dd\n",
    ),
    (
        r#"(cat "aa" (lblock 2 (above "bb" "cc")) "dd")"#,
        None,
        "aabb\n  ccdd",
    ),
    (
        r#"(cat "aa" (cblock 4 (above "bb" "cc")))"#,
        None,
        "aa bb\n   cc",
    ),
    (r#"(cat (blanklines 2) "aa")"#, None, "\naa"),
    (r#"(cat "aa" (blanklines 2))"#, None, "aa\n"),
    (
        r#"(cat "aa" cr (blanklines 2) (blanklines 0))"#,
        None,
        "aa\n",
    ),
    (
        r#"(cat (nest 2 (cat (nest 3 (cat "aa" blankline)) cr (blanklines 2))) (blanklines 2))"#,
        None,
        "     aa\n",
    ),
    (
        r#"(cat "aa" blankline cr blankline "bb")"#,
        None,
        "aa\n\nbb",
    ),
    (
        r#"(vcat (hang 2 "- " (chomp (cat "aaaaa" space "bbb"))) (hang 2 "- " "aoeu"))"#,
        Some(8),
        "- aaaaa\n  bbb\n- aoeu",
    ),
    (
        r#"(cat "aaaaa" space "bbbbb" blankline "ccccc")"#,
        Some(8),
        "aaaaa\nbbbbb\n\nccccc",
    ),
    (
        r#"(cat (chomp (cat (cat "aa" space) blankline)) "bb")"#,
        None,
        "aabb",
    ),
    (r#"(cat (chomp (cat "aa" space)) "bb")"#, None, "aabb"),
    (r#"(chomp "aa")"#, None, "aa"),
    (r#"(chomp (nest 3 (cat "aa" blankline)))"#, None, "   aa"),
    (
        r#"(cat "aa" cr (chomp (cat (lblock 2 (cat "aa" blankline)) blankline)))"#,
        None,
        "aa\naa",
    ),
    (r#"(above "aa" (above empty "bb"))"#, None, "aa\nbb"),
    (
        r#"(vcat (cat (rblock 4 "aa") (lblock 3 " | ") (cblock 4 "bb") (lblock 3 " | ") (lblock 4 "cc")) (cat (rblock 4 "----") (lblock 3 " | ") (cblock 4 "----") (lblock 3 " | ") (lblock 4 "----")) (cat (rblock 4 "dd") (lblock 3 " | ") (cblock 4 "ee") (lblock 3 " | ") (lblock 4 "ff")))"#,
        None,
        "  aa |  bb  | cc\n---- | ---- | ----\n  dd |  ee  | ff",
    ),
    (
        r#"(cat "aa" space "bbbbb" "ccccc")"#,
        Some(10),
        "aa\nbbbbbccccc",
    ),
    (
        r#"(cat (nest 5 (hsep "hi" "there" "my" "friend")) cr)"#,
        Some(10),
        "     hi\n     there\n     my\n     friend\n",
    ),
    (r#"(cblock 7 (sp "hi" "there"))"#, None, "  hi\n there"),
    (
        r#"(cat (sp "hi" (after_break "!")) (after_break "?") "x" (after_break "?"))"#,
        Some(2),
        "hi\n!x",
    ),
    (
        r#"(cat "[" (nest 1 (above "aaaaaaaaa" "bbbbbbb")) "]")"#,
        Some(5),
        "[aaaaaaaaa\n bbbbbbb]",
    ),
    (
        r#"(above "aa" (above (nest 3 empty) "bb"))"#,
        None,
        "aa\nbb",
    ),
    (r#"(hsep "a" empty "b")"#, None, "a b"),
    (r#"(sp "a" (sp empty "b"))"#, None, "a b"),
    (r#"(cat (vcat "aa" "bb") "cc")"#, None, "aa\nbbcc"),
    ("(vcat)", None, ""),
    (
        r#"(nestle (above (blanklines 2) (above "aa" (cat (blanklines 2) cr))))"#,
        None,
        "aa\n",
    ),
    (
        r#"(prefixed "> " (cblock 4 (above "aa" "bb")))"#,
        None,
        ">  aa\n>  bb",
    ),
    (r#"(cat empty space "x")"#, None, "x"),
    (r#"(hang 5 (nowrap "xxx") empty)"#, None, "xxx"),
    (
        r#"(above (cat (before_non_blank "!!") " ab") (cat (before_non_blank "!!") "a b"))"#,
        None,
        " ab\n!!a b",
    ),
    (
        r#"(cat (vfill "|") (cblock 5 (vcat "a" "bbb" "ccccc")) (lblock 3 "dd") (vfill "+"))"#,
        None,
        "|  a  dd +\n| bbb    +\n|ccccc   +",
    ),
    (
        r#"(cat (vfill "| ") (cblock 5 (vcat "a" "bbb")) (vfill " | ") (lblock 2 (vcat "dd" "ee" "ff")) (vfill " |"))"#,
        None,
        "|   a   | dd |\n|  bbb  | ee |\n|       | ff |",
    ),
    (r#"(cat "\u{366}" space "a")"#, None, "\u{366} a"),
    (r#"(cat "a" cr "\u{A}b" cr "c")"#, None, "a\n\nb\nc"),
    (r#"(nowrap (bold (cat "aa" space "bb")))"#, Some(4), "aa bb"),
    (
        r#"(nowrap (prefixed "> " (cat "aa" space "bb")))"#,
        Some(4),
        "> aa bb",
    ),
    (
        r#"(sp "hi" (fg blue (sp "mom" (sp "and" "dad"))))"#,
        Some(5),
        "hi\nmom\nand\ndad",
    ),
];

#[test]
fn ported_doclayout_renders() {
    for (src, width, want) in PORTED_RENDERS {
        let doc = build(&parse(src).0);
        assert_eq!(doc.render(*width), *want, "{src} at {width:?}");
    }
}

#[test]
fn ported_doclayout_offsets_and_lengths() {
    let offset = |src: &str| build(&parse(src).0).offset();
    assert_eq!(
        offset(r#"(cat (nest 3 (cat "**" "thisIsGoingToBeTooLongAnyway" "**")) blankline)"#),
        35
    );
    assert_eq!(offset(r#"(cat "hello" (nest 2 "world"))"#), 10);
    assert_eq!(offset(r#"(cat "aa" (nest 2 (cat "bb" cr "cc")))"#), 4);
    let bold_chopped = lblock(4, bold(literal("hi there"))).render_ansi(None);
    assert!(bold_chopped.contains("\u{1b}[1m"));
    let lengths: &[(&str, usize)] = &[
        ("This is going to be too long anyway", 35),
        ("Circle\u{25EF}Circle", 13),
        ("*a", 2),
        ("*\u{FE0F}\u{20E3}a", 3),
        ("\u{231A}", 2),
        ("\u{A9}\u{FE0F}", 2),
        ("\u{A9}", 1),
        ("\u{1F170}\u{FE0F}\u{1F1E6}\u{1F1E8}", 4),
        ("\u{1F590}\u{1F3FF}", 2),
        ("1\u{1F3FF}", 3),
    ];
    for (text, want) in lengths {
        assert_eq!(real_length(text), *want, "{text:?}");
    }
    let emoji = include_str!("../../weavon-layout-core/data/emoji.tsv");
    for row in emoji.lines().filter(|row| !row.starts_with('#')) {
        let code_point = row.split('\t').next().unwrap();
        let c = char::from_u32(u32::from_str_radix(code_point, 16).unwrap()).unwrap();
        let base = real_length(&c.to_string());
        assert!(base == 1 || base == 2, "U+{code_point}");
    }
}
