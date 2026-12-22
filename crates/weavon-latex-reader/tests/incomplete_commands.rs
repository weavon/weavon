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
            "Error at (line 2, column 2):\nunexpected ()\n\n ^\n",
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
}
