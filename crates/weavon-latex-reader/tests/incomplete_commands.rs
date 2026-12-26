//! Oracle-verified output for commands, options and groups that stop too early.

#[path = "support/asserts.rs"]
mod asserts;
mod support;

#[cfg(test)]
mod tests {
    use crate::asserts::{assert_err, assert_ok};

    #[test]
    fn an_option_without_an_end_is_text_or_an_error() {
        assert_ok("latex", "\\hspace[o\n", "[ Para [ Str \"[o\" ] ]\n");
        assert_ok("latex", "\\foo[o\n", "[ Para [ Str \"[o\" ] ]\n");
        assert_ok("latex", "\\linebreak[o\n", "[ Para [ Str \"[o\" ] ]\n");
        assert_ok(
            "latex",
            "a \\rule[o b\n",
            "[ Para [ Str \"a\" ] , HorizontalRule , Para [ Str \"b\" ] ]\n",
        );
        assert_err(
            "latex",
            "\\cite[o\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\href[o\n",
            "Error at (line 1, column 6):\nunexpected [\n\\href[o\n     ^\n",
        );
        assert_err(
            "latex",
            "\\includegraphics[o\n",
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\section[o\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\footnotemark[o\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\minisec[o {x}\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok(
            "latex",
            "\\textfrench[o{x}\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"[\" ]\n    , Str \"o\"\n    , Span ( \"\" , [] , [] ) [ Str \"x\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{figure}[o a\\end{figure}\n",
            "[ Div\n    ( \"\" , [ \"figure\" ] , [] )\n    [ Para [ Str \"[o\" , Space , Str \"a\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{proof}[o a\\end{proof}\n",
            "[ Div\n    ( \"\" , [ \"proof\" ] , [] )\n    [ Para\n        [ Emph [ Str \"Proof.\" ]\n        , Space\n        , Str \"[o\"\n        , Space\n        , Str \"a\"\n        , Str \"\\160\\9723\"\n        ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\newtheorem{t}{T}\\begin{t}[o a\\end{t}\n",
            "[ Div\n    ( \"\" , [ \"t\" ] , [] )\n    [ Para\n        [ Strong [ Str \"T\" , Space , Str \"1\" ]\n        , Str \".\"\n        , Space\n        , Space\n        , Emph [ Str \"[o\" , Space , Str \"a\" ]\n        ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{enumerate}[a. \\item b\\end{enumerate}\n",
            "[ Div\n    ( \"\" , [ \"enumerate\" ] , [] )\n    [ Para [ Str \"[a.\" ] , Para [ Str \"b\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cite[x \\cite[a]{b} y\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"b\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"x\" , Space ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[x \\\\cite[a]{b}\" ]\n    , Space\n    , Str \"y\"\n    ]\n]\n",
        );
    }

    #[test]
    fn a_definition_without_the_end_of_its_body_stops_the_document() {
        assert_err(
            "latex",
            "\\def\\x{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "a \\def\\x#1{b #1\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\newcommand{\\x}{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\newenvironment{a}{b}{c\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\NewDocumentCommand{\\y}{m}{b#1\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\NewDocumentCommand{\\y\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok("latex", "\\NewDocumentCommand{\\y}{m}\n", "[]\n");
    }

    #[test]
    fn a_brace_without_its_end_in_dollar_math_is_an_error() {
        assert_err(
            "latex",
            "$a{b$\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "a $x{y$ b $z$\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "$\\frac{a$\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok(
            "latex",
            "\\begin{equation}a{b\\end{equation}\n",
            "[ Para\n    [ Math DisplayMath \"\\\\begin{equation}\\na{b\\n\\\\end{equation}\"\n    ]\n]\n",
        );
    }

    #[test]
    fn a_note_without_an_end_stops_the_document() {
        assert_err(
            "latex",
            "\\footnote{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "b\\footnote{a c\n\nd\n",
            "Error at (line 4, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\footnote{\\emph{a}\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\footnote{a {c\n",
            "Error at (line 2, column 2):\nunexpected ()\nexpecting \\end{document}\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\footnote[1]{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\emph{\\footnote{a}\n",
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\footnotetext{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\thanks{a\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
    }

    #[test]
    fn a_letter_accent_without_an_argument_is_its_mark() {
        assert_ok("latex", "\\c\n", "[ Para [ Str \"\\807\" ] ]\n");
        assert_ok("latex", "\\v\n", "[ Para [ Str \"\\780\" ] ]\n");
        assert_ok("latex", "\\u\n", "[ Para [ Str \"\\774\" ] ]\n");
        assert_ok("latex", "\\H\n", "[ Para [ Str \"\\779\" ] ]\n");
        assert_ok("latex", "\\r\n", "[ Para [ Str \"\\778\" ] ]\n");
        assert_ok("latex", "\\k\n", "[ Para [ Str \"\\808\" ] ]\n");
        assert_ok("latex", "\\d\n", "[ Para [ Str \"\\803\" ] ]\n");
        assert_ok("latex", "\\b\n", "[ Para [ Str \"\\817\" ] ]\n");
        assert_ok("latex", "\\t\n", "[ Para [ Str \"\\865\" ] ]\n");
        assert_ok(
            "latex",
            "a \\H b\n",
            "[ Para [ Str \"a\" , Space , Str \"b\\779\" ] ]\n",
        );
        assert_ok("latex", "\\H\n\na\n", "[ Para [ Str \"a\\779\" ] ]\n");
        assert_ok(
            "latex",
            "\\H{} a\n",
            "[ Para [ Str \"\\779\" , Space , Str \"a\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\textbf{\\H}\n",
            "[ Para [ Strong [ Str \"\\779\" ] ] ]\n",
        );
        assert_ok("latex", "\\H\\relax\n", "[ Para [ Str \"\\779\" ] ]\n");
        assert_ok("latex", "\\H\\H\n", "[ Para [ Str \"\\779\\779\" ] ]\n");
        assert_ok(
            "latex",
            "\\c{\\textbf{c}} d\n",
            "[ Para [ Strong [ Str \"c\" ] , Space , Str \"d\" ] ]\n",
        );
        assert_ok("latex", "\\H'x\n", "[ Para [ Str \"'\\779x\" ] ]\n");
        assert_ok(
            "latex",
            "\\H\\emph{ab}\n",
            "[ Para [ Emph [ Str \"ab\" ] ] ]\n",
        );
    }

    #[test]
    fn an_option_of_a_citation_keeps_its_spaces() {
        assert_ok(
            "latex",
            "\\cite[x ]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"x\" , Space ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[x ]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\citep[see ][ p. 3 ]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = [ Str \"see\" , Space ]\n            , citationSuffix =\n                [ Space , Str \"p.\" , Space , Str \"3\" , Space ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\citep[see ][ p. 3 ]{k}\" ]\n    ]\n]\n",
        );
    }

    #[test]
    fn an_option_of_a_line_break_a_paragraph_or_an_item_without_an_end_is_text() {
        assert_ok("latex", "\\\\[o\n", "[ Para [ LineBreak , Str \"[o\" ] ]\n");
        assert_ok("latex", "\\par[o\n", "[ Para [ Str \"[o\" ] ]\n");
        assert_ok(
            "latex",
            "\\begin{itemize}\\item[o a\\end{itemize}\n",
            "[ BulletList [ [ Para [ Str \"[o\" , Space , Str \"a\" ] ] ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{enumerate}\\item [o\\item c\\end{enumerate}\n",
            "[ OrderedList\n    ( 1 , DefaultStyle , DefaultDelim )\n    [ [ Para [ Str \"[o\" ] ] , [ Para [ Str \"c\" ] ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{Shaded}[o\nx\\end{Shaded}\n",
            "[ Div\n    ( \"\" , [ \"Shaded\" ] , [] )\n    [ Para [ Str \"[o\" , SoftBreak , Str \"x\" ] ]\n]\n",
        );
    }

    #[test]
    fn a_brace_in_paren_math_needs_no_end() {
        assert_ok(
            "latex",
            "\\(a{b\\) c\n",
            "[ Para [ Math InlineMath \"a{b\" , Space , Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\[a{b\\] c\n",
            "[ Para [ Math DisplayMath \"a{b\" , Space , Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\emph{\\(a{b\\)} c\n",
            "[ Para [ Emph [ Math InlineMath \"a{b\" ] , Space , Str \"c\" ]\n]\n",
        );
    }

    #[test]
    fn dollar_math_ends_outside_each_group() {
        for input in ["$a{b$$\n", "$a{b$ c$\n"] {
            assert_err(
                "latex",
                input,
                "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
            );
        }
        for input in ["$$a{b$$\n", "$$a{b$$ c\n", "$$a{b\n"] {
            assert_err(
                "latex",
                input,
                "Error at (line 2, column 2):\nunexpected ()\nexpecting \\end{document}\n\n ^\n",
            );
        }
        assert_err(
            "latex",
            "\\emph{$$a{b$$} c\n",
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
        );
        for input in [
            "\\def\\x{}\n$$a{b\n",
            "\\def\\x{}\n$$a{b$$\n",
            "\\def\\x{y}\n$$\\x{b$$ c\n",
            "\\def\\x{$$}\n$$a{b\\x c\n",
        ] {
            assert_err(
                "latex",
                input,
                "Error at (line 3, column 2):\nunexpected ()\nexpecting \\end{document}\n\n ^\n",
            );
        }
        assert_ok(
            "latex",
            "$$a\\bgroup b$$ c\n",
            "[ Para [ Math DisplayMath \"a\\\\bgroup b\" , Space , Str \"c\" ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{$$}\n$$a\\x b\n",
            "[ Para [ Math DisplayMath \"a\" , Str \"b\" ] ]\n",
        );
    }

    #[test]
    fn two_dollars_without_an_end_in_their_group_are_empty_math() {
        assert_ok(
            "latex",
            "\\def\\x{}\n$$a\n",
            "[ Para [ Math InlineMath \"\" , Str \"a\" ] ]\n",
        );
        assert_ok(
            "latex",
            "$$a{$$}b\n",
            "[ Para\n    [ Math InlineMath \"\"\n    , Str \"a\"\n    , Span ( \"\" , [] , [] ) [ Math InlineMath \"\" ]\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\textbf{$$a} b$$c$$\n",
            "[ Para\n    [ Strong [ Math InlineMath \"\" , Str \"a\" ]\n    , Space\n    , Str \"b\"\n    , Math DisplayMath \"c\"\n    ]\n]\n",
        );
        assert_err(
            "latex",
            "$$a}b$$ c\n",
            "Error at (line 1, column 4):\nunexpected Tok (line 1, column 4) Symbol \"}\"\nexpecting end of input\n$$a}b$$ c\n   ^\n",
        );
    }

    #[test]
    fn a_symbol_accent_without_an_argument_is_its_mark() {
        assert_ok("latex", "\\\"\n", "[ Para [ Str \"\\776\" ] ]\n");
        assert_ok("latex", "\\'\n", "[ Para [ Str \"'\" ] ]\n");
        assert_ok("latex", "\\^\n", "[ Para [ Str \"^\" ] ]\n");
        assert_ok("latex", "\\~\n", "[ Para [ Str \"~\" ] ]\n");
        assert_ok("latex", "\\`\n", "[ Para [ Str \"`\" ] ]\n");
        assert_ok("latex", "\\=\n", "[ Para [ Str \"\\772\" ] ]\n");
        assert_ok("latex", "\\.\n", "[ Para [ Str \"\\775\" ] ]\n");
        assert_ok("latex", "a\\\"\n", "[ Para [ Str \"a\\776\" ] ]\n");
        assert_ok(
            "latex",
            "{\\\"}\n",
            "[ Para [ Span ( \"\" , [] , [] ) [ Str \"\\776\" ] ] ]\n",
        );
        assert_ok("latex", "\\H\\\"\n", "[ Para [ Str \"\\776\\779\" ] ]\n");
    }

    #[test]
    fn a_conditional_ends_at_the_fi_of_its_own_expansion() {
        assert_ok(
            "latex",
            "\\def\\d{\\iffalse z}\\def\\c{\\iffalse x\\fi}a\\d w\\fi \\c b\n",
            "[ Para [ Str \"ab\" ] ]\n",
        );
    }

    #[test]
    fn a_lookahead_reads_only_the_branch_that_is_chosen() {
        assert_ok(
            "latex",
            "\\iftrue \\textfrench[a \\else ]\\fi b\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"[\" ]\n    , Str \"a\"\n    , Space\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_err(
            "latex",
            "\\iftrue \\cite[a \\else ]\\fi {k}\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\iftrue \\cite[a \\else {\\fi ]{k} } c\n",
            "Error at (line 1, column 33):\nunexpected Tok (line 1, column 33) Symbol \"}\"\nexpecting end of input\n\\iftrue \\cite[a \\else {\\fi ]{k} } c\n                                ^\n",
        );
        assert_ok(
            "latex",
            "\\iftrue \\iftrue \\cite[a \\else ]\\fi \\else ]\\fi ]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"a\" , Space ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[a ]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse ]\\else \\cite[a \\fi b]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"a\" , Space , Str \"b\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[a b]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\iftrue \\\\[2pt \\else ]\\fi b\n",
            "[ Para [ LineBreak , Str \"[2pt\" , Space , Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{itemize}\\iftrue \\item[a \\else ]\\fi b\\end{itemize}\n",
            "[ BulletList [ [ Para [ Str \"[a\" , Space , Str \"b\" ] ] ] ]\n",
        );
        assert_err(
            "latex",
            "\\def\\t{\\iftrue}\\t \\cite[a \\else ]\\fi {k}\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok(
            "latex",
            "\\iftrue $$a \\else $$\\fi b\n",
            "[ Para [ Math InlineMath \"\" , Str \"a\" , Space , Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iftrue \\cites(a \\else )\\fi b){k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix =\n                [ Str \",\" , Space , Str \"a\" , Space , Str \"b\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(a b){k}\" ]\n    ]\n]\n",
        );
    }

    #[test]
    fn a_global_note_of_cites_ends_at_the_parenthesis_after_its_inlines() {
        assert_ok(
            "latex",
            "\\cites(aa{b)c}d){a}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix =\n                [ Str \",\"\n                , Space\n                , Str \"aa\"\n                , Span ( \"\" , [] , [] ) [ Str \"b)c\" ]\n                , Str \"d\"\n                ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(aa{b)c}d){a}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cites(\\emph{a)})($)$){k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = [ Emph [ Str \"a)\" ] ]\n            , citationSuffix = [ Str \",\" , Space , Math InlineMath \")\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(\\\\emph{a)})($)$){k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cites( a ){k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix =\n                [ Str \",\" , Space , Space , Str \"a\" , Space ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites( a ){k}\" ]\n    ]\n]\n",
        );
        assert_err(
            "latex",
            "\\cites(a}b){k}\n",
            "Error at (line 1, column 9):\nunexpected }\n\\cites(a}b){k}\n        ^\n",
        );
        assert_err(
            "latex",
            "\\cites(a\n\nb){k}\n",
            "Error at (line 3, column 1):\nunexpected ()\nb){k}\n^\n",
        );
        assert_err(
            "latex",
            "\\cites(a{b){k}\n",
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
        );
        assert_err(
            "latex",
            "\\cites(a) (b){k}\n",
            "Error at (line 1, column 11):\nunexpected (\n\\cites(a) (b){k}\n          ^\n",
        );
        assert_err(
            "latex",
            "\\cites(\\section{a}){k}\n",
            "Error at (line 1, column 16):\nunexpected {\n\\cites(\\section{a}){k}\n               ^\n",
        );
        assert_err(
            "latex",
            "\\emph{\\cites(a}b){k}\n",
            "Error at (line 1, column 15):\nunexpected }\n\\emph{\\cites(a}b){k}\n              ^\n",
        );
    }

    #[test]
    fn a_global_note_of_cites_has_no_length_limit() {
        let note = "x~".repeat(300);
        let shown = "x\\160".repeat(300);
        assert_ok(
            "latex",
            &format!("\\cites({note}){{a}}\n"),
            &[
                "[ Para",
                "    [ Cite",
                "        [ Citation",
                "            { citationId = \"a\"",
                "            , citationPrefix = []",
                "            , citationSuffix =",
                "                [ Str \",\"",
                "                , Space",
                "                , Str",
                &format!("                    \"{shown}\""),
                "                ]",
                "            , citationMode = NormalCitation",
                "            , citationNoteNum = 0",
                "            , citationHash = 0",
                "            }",
                "        ]",
                "        [ RawInline",
                "            (Format \"latex\")",
                &format!("            \"\\\\cites({note}){{a}}\""),
                "        ]",
                "    ]",
                "]",
                "",
            ]
            .join("\n"),
        );
    }

    #[test]
    fn a_language_environment_reads_only_an_option_with_an_end() {
        assert_ok(
            "latex",
            "\\begin{otherlanguage}[unclosed\nfoo\\end{otherlanguage}\n",
            "[ Div\n    ( \"\" , [ \"otherlanguage\" ] , [] )\n    [ Para [ Str \"[unclosed\" , SoftBreak , Str \"foo\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{otherlanguage}[a}b\\end{otherlanguage}\n",
            "[]\n",
        );
        assert_ok(
            "latex",
            "\\begin{otherlanguage}[a]{french}b\\end{otherlanguage}\n",
            "[ Div\n    ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Para [ Str \"b\" ] ]\n]\n",
        );
        assert_err(
            "latex",
            "\\begin{otherlanguage}[a]b\\end{otherlanguage}\n",
            "Error at (line 1, column 25):\nunexpected b\n\\begin{otherlanguage}[a]b\\end{otherlanguage}\n                        ^\n",
        );
    }

    #[test]
    fn two_dollars_without_an_end_before_a_macro_are_empty_math() {
        assert_ok(
            "latex",
            "\\def\\x{y}\n$$\\x a\n",
            "[ Para [ Math InlineMath \"\" , Str \"ya\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{}\n$$a\\x\n",
            "[ Para [ Math InlineMath \"\" , Str \"a\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{y}\n$$a\\x b\n",
            "[ Para [ Math InlineMath \"\" , Str \"ayb\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{y}\n\\emph{$$a\\x}\n",
            "[ Para [ Emph [ Math InlineMath \"\" , Str \"ay\" ] ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{y}\n$$a{\\x}b\n",
            "[ Para\n    [ Math InlineMath \"\"\n    , Str \"a\"\n    , Span ( \"\" , [] , [] ) [ Str \"y\" ]\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{y}\n{$$a {$$\\x {$$ b\\x} c} d}\n",
            "[ Para\n    [ Span\n        ( \"\" , [] , [] )\n        [ Math InlineMath \"\"\n        , Str \"a\"\n        , Space\n        , Span\n            ( \"\" , [] , [] )\n            [ Math InlineMath \"\"\n            , Str \"y\"\n            , Span\n                ( \"\" , [] , [] )\n                [ Math InlineMath \"\" , Space , Str \"by\" ]\n            , Space\n            , Str \"c\"\n            ]\n        , Space\n        , Str \"d\"\n        ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{$$}\n$$a\\x b\n",
            "[ Para [ Math DisplayMath \"a\" , Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{$$}\n$$a{\\x}b\n",
            "[ Para\n    [ Math InlineMath \"\"\n    , Str \"a\"\n    , Span ( \"\" , [] , [] ) [ Math InlineMath \"\" ]\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x#1{#1}\n$$a\\x{$$} c\n",
            "[ Para [ Math DisplayMath \"a\" , Space , Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x#1{#1}\n$$a\\x{b} c\n",
            "[ Para [ Math InlineMath \"\" , Str \"ab\" , Space , Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newcommand{\\x}[1][o]{(#1)}\n$$a \\x[b {c} b\n",
            "[ Para\n    [ Math InlineMath \"\"\n    , Str \"a\"\n    , Space\n    , Str \"[b\"\n    , Space\n    , Span ( \"\" , [] , [] ) [ Str \"c\" ]\n    , Space\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{\\iftrue}\n$$a\\x b\\fi c\n",
            "[ Para [ Math InlineMath \"\" , Str \"abc\" ] ]\n",
        );
        assert_ok(
            "latex",
            "$$a\\iffalse $$\\fi c\n",
            "[ Para [ Math InlineMath \"\" , Str \"ac\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{y}\n$$a\n\nb\\x\n",
            "[ Para [ Math InlineMath \"\" , Str \"a\" ]\n, Para [ Str \"by\" ]\n]\n",
        );
        assert_err(
            "latex",
            "\\def\\x{}\n$$a{b\n",
            "Error at (line 3, column 2):\nunexpected ()\nexpecting \\end{document}\n\n ^\n",
        );
    }

    #[test]
    fn a_brace_without_its_start_in_dollar_math_is_an_error() {
        assert_err(
            "latex",
            "$a}b$\n",
            "Error at (line 1, column 2):\nunexpected a\n$a}b$\n ^\n",
        );
        assert_err(
            "latex",
            "$}$\n",
            "Error at (line 1, column 2):\nunexpected }\n$}$\n ^\n",
        );
        assert_err(
            "latex",
            "$a{b}}$\n",
            "Error at (line 1, column 2):\nunexpected a\n$a{b}}$\n ^\n",
        );
        assert_err(
            "latex",
            "{$a}b$\n",
            "Error at (line 1, column 3):\nunexpected a\n{$a}b$\n  ^\n",
        );
        assert_err(
            "latex",
            "\\def\\x{y}\n$a\\x}b$\n",
            "Error at (line 2, column 2):\nunexpected a\n$a\\x}b$\n ^\n",
        );
        assert_err(
            "latex",
            "\\def\\x{y}\n$\\x}b$\n",
            "Error at (line 2, column 2):\nunexpected y\n$\\x}b$\n ^\n",
        );
        assert_err(
            "latex",
            "$ a}b$\n",
            "Error at (line 1, column 2):\nunexpected  \n$ a}b$\n ^\n",
        );
        assert_err(
            "latex",
            "$\\alpha b}c$\n",
            "Error at (line 1, column 2):\nunexpected \\alpha \n$\\alpha b}c$\n ^\n",
        );
        assert_err(
            "latex",
            "\\emph{$a}b$}\n",
            "Error at (line 1, column 8):\nunexpected a\n\\emph{$a}b$}\n       ^\n",
        );
        assert_err(
            "latex",
            "$a{b$$\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok(
            "latex",
            "$a{b}{c}$\n",
            "[ Para [ Math InlineMath \"a{b}{c}\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\(a}b\\)\n",
            "[ Para [ Math InlineMath \"a}b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\[a}b\\]\n",
            "[ Para [ Math DisplayMath \"a}b\" ] ]\n",
        );
    }

    #[test]
    fn dollar_math_without_an_end_fails_the_environment_around_it() {
        assert_err(
            "latex",
            "\\begin{quote}$a}b$\\end{quote}\n",
            "Error at (line 1, column 15):\nunexpected a\n\\begin{quote}$a}b$\\end{quote}\n              ^\n",
        );
        assert_ok("latex", "\\begin{quote}{$a}b$}\\end{quote}\n", "[]\n");
        assert_ok(
            "latex",
            "\\begin{tabular}{l}x $a}b$\\end{tabular} c\n",
            "[ Para [ Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{tabular}{l}x \\emph{$a}b$}\\end{tabular} c\n",
            "[ Para [ Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{tabular}{l}x\\emph\\end{tabular} c\n",
            "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignLeft , ColWidthDefault ) ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"x\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n, Para [ Str \"c\" ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{tabular}{l}x \\begin{b}$a}b$\\end{b} \\emph\\end{tabular} c\n",
            "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignLeft , ColWidthDefault ) ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"x\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n, Para [ Str \"c\" ]\n]\n",
        );
    }

    #[test]
    fn the_source_of_a_citation_has_each_letter_one_time() {
        assert_ok(
            "latex",
            "\\cite[\\'ea]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"\\233a\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[\\\\'ea]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cites(\\emph ab){k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix =\n                [ Str \",\" , Space , Emph [ Str \"a\" ] , Str \"b\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(\\\\emph ab){k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{q}\n\\cite[\\emph\\x y]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Emph [ Str \"q\" ] , Str \"y\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[\\\\emph qy]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cite[\\iffalse ab\\else c\\fi d]{k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"cd\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[cd]{k}\" ]\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cites(\\iftrue ab\\else c\\fi d){k}\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \",\" , Space , Str \"abd\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(abd){k}\" ]\n    ]\n]\n",
        );
    }

    #[test]
    fn a_delimited_macro_in_a_note_of_cites_needs_its_delimiter() {
        assert_ok(
            "latex",
            "\\def\\x#1.{#1}\n\\cites(a\\x{r}){k} c\n\nd\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \",\" , Space , Str \"a\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(a\\\\x{r}){k}\" ]\n    , Space\n    , Str \"c\"\n    ]\n, Para [ Str \"d\" ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x#1.{#1}\n\\cites(a\\x{r}.){k} c\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \",\" , Space , Str \"ar\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites(ar){k}\" ]\n    , Space\n    , Str \"c\"\n    ]\n]\n",
        );
        assert_err(
            "latex",
            "\\def\\x#1.{#1}\n\\cites(a\\x{r}\n\nb){k}\n",
            "Error at (line 4, column 1):\nunexpected ()\nb){k}\n^\n",
        );
        assert_err(
            "latex",
            "\\def\\x#1.{#1}\n\\cites(a\\x{r}\n\nb.){k}\n",
            "Error at (line 2, column 9):\nunexpected ()\n\\cites(a\\x{r}\n        ^\n",
        );
    }

    #[test]
    fn a_line_break_with_an_option_reads_one_blank_line() {
        assert_ok(
            "latex",
            "a\\\\[2pt]\n\nb\n",
            "[ Para [ Str \"a\" , LineBreak , Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "a\\\\[2pt] b\n",
            "[ Para [ Str \"a\" , LineBreak , Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\emph{a\\\\[2pt]\n\nb}\n",
            "[ Para [ Emph [ Str \"a\" , LineBreak , Str \"b\" ] ] ]\n",
        );
        assert_ok(
            "latex",
            "a\\\\[2pt]\n\n\\section{b}\n",
            "[ Para [ Str \"a\" , LineBreak ]\n, Header 1 ( \"b\" , [] , [] ) [ Str \"b\" ]\n]\n",
        );
    }

    #[test]
    fn broken_math_in_a_figure_drops_the_figure() {
        assert_ok(
            "latex",
            "b\n\n\\begin{figure}$a}b$\\end{figure}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "b\n\n\\begin{figure*}[h]x $a}b$ y\\end{figure*}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "b\n\n\\begin{figure}x\n\n$a}b$\\end{figure}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "b\n\n\\begin{figure}x $a\\end{figure}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "b\n\n\\begin{figure}x ``$a}b$''\\end{figure}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "b\n\n\\begin{figure}\\caption{c}\\label{q}$a}b$\\end{figure}\n\nd\n",
            "[ Para [ Str \"b\" ] , Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{quote}x \\begin{figure}$a}b$\\end{figure} y\\end{quote}\n\nd\n",
            "[ BlockQuote [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n, Para [ Str \"d\" ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{quote}\\begin{figure}$a}b$\\end{figure}\\end{quote}\n\nd\n",
            "[ BlockQuote [] , Para [ Str \"d\" ] ]\n",
        );
        assert_err(
            "latex",
            "\\begin{figure}x \\emph{$a}b$}\\end{figure}\n",
            "Error at (line 1, column 24):\nunexpected a\n\\begin{figure}x \\emph{$a}b$}\\end{figure}\n                       ^\n",
        );
        assert_err(
            "latex",
            "\\begin{figure}x \\begin{center}$a}b$\\end{center}\\end{figure}\n",
            "Error at (line 1, column 32):\nunexpected a\n\\begin{figure}x \\begin{center}$a}b$\\end{center}\\end{figure}\n                               ^\n",
        );
        assert_err(
            "latex",
            "\\begin{figure}x \\begin{subfigure}{1cm}$a}b$\\end{subfigure}\\end{figure}\n",
            "Error at (line 1, column 40):\nunexpected a\n\\begin{figure}x \\begin{subfigure}{1cm}$a}b$\\end{subfigure}\\end{figure}\n                                       ^\n",
        );
        assert_err(
            "latex",
            "\\begin{subfigure}{1cm}$a}b$\\end{subfigure}\n",
            "Error at (line 1, column 24):\nunexpected a\n\\begin{subfigure}{1cm}$a}b$\\end{subfigure}\n                       ^\n",
        );
        assert_err(
            "latex",
            "\\begin{table}x $a}b$\\end{table}\n",
            "Error at (line 1, column 17):\nunexpected a\n\\begin{table}x $a}b$\\end{table}\n                ^\n",
        );
        assert_err(
            "latex",
            "\\begin{figure}x $$a}b$$\\end{figure}\n",
            "Error at (line 1, column 20):\nunexpected }\nexpecting \\end{figure}\n\\begin{figure}x $$a}b$$\\end{figure}\n                   ^\n",
        );
        assert_err(
            "latex",
            "\\begin{figure}x $a}b$\n\nd\n",
            "Error at (line 4, column 2):\nunexpected end of input\nexpecting \\end{figure} or \\begin{figure}\n\n ^\n",
        );
    }

    #[test]
    fn an_option_reads_only_the_chosen_branch_of_a_conditional() {
        assert_ok(
            "latex",
            "\\iftrue \\textfrench[a \\else ]\\fi b\n\n\\iftrue \\textfrench[a \\else ]\\fi b\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"[\" ]\n    , Str \"a\"\n    , Space\n    , Str \"b\"\n    ]\n, Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"[\" ]\n    , Str \"a\"\n    , Space\n    , Str \"b\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\hspace[a \\iffalse ]\\fi c\n",
            "[ Para [ Str \"[a\" , Space , Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a \\iftrue b\\else ]\\fi c]d\n",
            "[ Para [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\textfrench[a \\iffalse x\\else ]\\fi{d}e\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"d\" ]\n    , Str \"e\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a \\iffalse \\iftrue ]\\else ]\\fi ]\\else b\\fi c] w\n",
            "[ Para [ Str \"w\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a {\\iffalse ]}\\fi c]} z] w\n",
            "[ Para [ Str \"w\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq {\\qtrue\\foo[a \\ifq ]\\fi c]}\\foo[a \\ifq ]\\fi c] z\n",
            "[ Para [ Span ( \"\" , [] , [] ) [ Str \"c]\" ] , Str \"z\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a \\ifx ]\\fi c] w\n",
            "[ Para [ Str \"c]\" , Space , Str \"w\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{itemize}\\item[a \\iffalse ]\\fi c]d\\end{itemize}\n",
            "[ BulletList [ [ Para [ Str \"d\" ] ] ] ]\n",
        );
        assert_ok(
            "latex",
            "\\begin{figure}[\\iftrue h\\else t\\fi]d\\end{figure}\n",
            "[ Figure\n    ( \"\" , [] , [ ( \"latex-placement\" , \"h\" ) ] )\n    (Caption Nothing [])\n    [ Para [ Str \"d\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\begin{figure}[a \\iffalse ]\\fi c\\end{figure}\n",
            "[ Div\n    ( \"\" , [ \"figure\" ] , [] )\n    [ Para [ Str \"[a\" , Space , Str \"c\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\cite[a][d \\iffalse ]\\fi c]{k}e\n",
            "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = [ Str \"a\" ]\n            , citationSuffix = [ Str \"d\" , Space , Str \"c\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[a][d c]{k}\" ]\n    , Str \"e\"\n    ]\n]\n",
        );
        assert_err(
            "latex",
            "\\cite[a \\iffalse ]\\fi c\n",
            "Error at (line 2, column 2):\nunexpected end of input\n\n ^\n",
        );
        assert_ok(
            "latex",
            "\\section[a \\iffalse ]\\fi c]{d}\n",
            "[ Header 1 ( \"d\" , [] , [] ) [ Str \"d\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\includegraphics[\\iftrue width=1cm\\else height=1cm\\fi]{f}\n",
            "[ Para\n    [ Image\n        ( \"\" , [] , [ ( \"width\" , \"1cm\" ) ] )\n        [ Str \"image\" ]\n        ( \"f\" , \"\" )\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\includegraphics[width=\\iffalse ]\\fi 1cm]{f}\n",
            "[ Para\n    [ Image\n        ( \"\" , [] , [ ( \"width\" , \"1cm\" ) ] )\n        [ Str \"image\" ]\n        ( \"f\" , \"\" )\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x#1{\\textfrench[a \\iffalse ]\\fi #1]{d}}\\x{c} z\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"d\" ]\n    , Space\n    , Str \"z\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\newcommand\\y[1][a \\iffalse x\\fi b]{(#1)}\\y{} z\n",
            "[ Para [ Str \"(a\" , Space , Str \"b)\" , Space , Str \"z\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newenvironment{e}[1][a]{(#1)}{)}\\begin{e}[b \\iffalse ]\\fi c]d\\end{e}\n",
            "[ Para\n    [ Span ( \"\" , [] , [] ) [ Str \"(b\" , Space , Str \"c]d)\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\textfrench[{\\iffalse \\iffalse ]\\fi }]{S}\n",
            "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"S\" ] ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a \\iftrue ]\\else b\\fi c]d\n",
            "[ Para [ Str \"c]d\" ] ]\n",
        );
        assert_err(
            "latex",
            "\\cite[{f] g} \\iftrue t \\else h]\n",
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
        );
    }

    #[test]
    fn an_open_option_passes_over_each_later_branch() {
        for (start, unit) in [
            ("", "\\iftrue \\foo[a \\else ]\\fi b\n\n"),
            ("", "\\foo[a \\iffalse ]\\fi b\n\n"),
            ("\\newif\\ifq", "\\foo[a \\ifq ]\\fi b\n\n"),
        ] {
            let input = format!("{start}{}", unit.repeat(400));
            let paragraph = "Para [ Str \"[a\" , Space , Str \"b\" ]";
            let expected = format!("[ {}\n]\n", vec![paragraph; 400].join("\n, "));
            assert_ok("latex", &input, &expected);
        }
    }

    #[test]
    fn only_a_conditional_of_tex_or_a_flag_needs_a_fi() {
        assert_ok(
            "latex",
            "\\iftrue \\ifthenelse{a}{b}{c}d\\else e\\fi f",
            "[ Para [ Str \"df\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse \\ifpdf d\\else e\\fi f\\fi g",
            "[ Para [ Str \"efg\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse \\ifx d\\else e\\fi f\\fi g",
            "[ Para [ Str \"g\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{\\iffalse \\ifpdf d\\else e\\fi f\\fi g}\\x",
            "[ Para [ Str \"efg\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\def\\x{\\iftrue}\\x \\ifpdf a\\else b\\fi c",
            "[ Para [ Str \"ac\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\foo[a \\iffalse \\ifpdf ]\\fi b]c",
            "[ Para [ Str \"c\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq\\foo[a \\else ]\\fi b",
            "[ Para [ Str \"b\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse \\newif\\ifq x\\fi y",
            "[ Para [ Str \"y\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq\\iffalse \\ifq x\\fi y\\fi z",
            "[ Para [ Str \"z\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse\\newif\\ifq\\fi\\ifq x\\else y\\fi z",
            "[ Para [ Str \"xyz\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iffalse x\\fi \\def\\m{\\newif\\ifq\\qtrue}\\m\\ifq x\\else y\\fi z",
            "[ Para [ Str \"xz\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\iftrue\\newif\\ifq\\qtrue\\ifq x\\else y\\fi\\fi z",
            "[ Para [ Str \"xz\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\footnote{\\iffalse\\ifpdf x\\fi y} z",
            "[ Para [ Note [ Para [ Str \"y\" ] ] , Space , Str \"z\" ] ]\n",
        );
    }

    #[test]
    fn a_lookahead_reads_the_present_value_of_a_flag() {
        assert_ok(
            "latex",
            "\\newif\\ifq\\foo[a \\ifq x\\fi]\\foo[b \\ifq ]\\fi c\\qtrue\\foo[d \\ifq ]\\fi e",
            "[ Para [ Str \"[b\" , Space , Str \"ce\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq\\foo[b \\ifq ]\\fi c\\footnote{\\global\\qtrue}\\foo[d \\ifq ]\\fi e",
            "[ Para [ Str \"[b\" , Space , Str \"c\" , Note [] , Str \"e\" ] ]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq\\foo[b \\ifq ]\\fi c\\emph{\\global\\qtrue x}\\foo[d \\ifq ]\\fi e",
            "[ Para\n    [ Str \"[b\" , Space , Str \"c\" , Emph [ Str \"x\" ] , Str \"e\" ]\n]\n",
        );
        assert_ok(
            "latex",
            "\\newif\\ifq\\foo[b \\ifq ]\\fi c{\\qtrue\\foo[d \\ifq ]\\fi e}\\foo[f \\ifq ]\\fi g",
            "[ Para\n    [ Str \"[b\"\n    , Space\n    , Str \"c\"\n    , Span ( \"\" , [] , [] ) [ Str \"e\" ]\n    , Str \"[f\"\n    , Space\n    , Str \"g\"\n    ]\n]\n",
        );
        assert_ok(
            "latex",
            "{\\newif\\ifq\\iftrue a\\fi}\\iffalse \\ifq x\\fi y\\fi z",
            "[ Para [ Span ( \"\" , [] , [] ) [ Str \"a\" ] , Str \"yz\" ] ]\n",
        );
    }
}
