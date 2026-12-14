//! A definition in the option of a command, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads it.
//! Pandoc reads most options in the current group, so the definition stays
//! after the command. Each expected native output comes from the
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> oracle.

mod support;

use support::eval;

fn assert_ok(input: &str, expected_native: &str) {
    let (code, stdout, stderr) = eval("latex", input, false, false, &[]);
    assert_eq!(
        (code, stderr.as_str(), stdout.as_str()),
        (0, "", expected_native),
        "input: {input:?}"
    );
}

#[test]
fn a_definition_in_a_citation_option_stays_after_the_citation() {
    assert_ok(
        "\\cite[\\def\\x{q}]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[\\\\def\\\\x{q}]{a}\" ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\cite[p][\\def\\x{q}]{a} \\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = [ Str \"p\" ]\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[p][\\\\def\\\\x{q}]{a}\" ]\n    , Space\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\citep[\\def\\x{q}]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\citep[\\\\def\\\\x{q}]{a}\" ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\autocite[\\def\\x{q}]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\autocite[\\\\def\\\\x{q}]{a}\" ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\cites[\\def\\x{q}]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cites[\\\\def\\\\x{q}]{a}\" ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\footcite[\\def\\x{q}]{a}\\x\n",
        "[ Para\n    [ Note\n        [ Para\n            [ Cite\n                [ Citation\n                    { citationId = \"a\"\n                    , citationPrefix = []\n                    , citationSuffix = []\n                    , citationMode = NormalCitation\n                    , citationNoteNum = 0\n                    , citationHash = 0\n                    }\n                ]\n                [ RawInline\n                    (Format \"latex\") \"\\\\footcite[\\\\def\\\\x{q}]{a}\"\n                ]\n            , Str \".\"\n            ]\n        ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\blockcquote[\\def\\x{q}]{k}{text}\n\n\\x\n",
        "[ BlockQuote\n    [ Para [ Str \"text\" ]\n    , Para\n        [ Cite\n            [ Citation\n                { citationId = \"k\"\n                , citationPrefix = []\n                , citationSuffix = []\n                , citationMode = NormalCitation\n                , citationNoteNum = 0\n                , citationHash = 0\n                }\n            ]\n            []\n        ]\n    ]\n, Para [ Str \"q\" ]\n]\n",
    );
}

#[test]
fn a_definition_in_a_citation_note_in_parentheses_stays_after_the_citation() {
    assert_ok(
        "\\cites(\\def\\x{q})(s)[p][s]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = [ Str \"p\" ]\n            , citationSuffix = [ Str \"s\" , Str \",\" , Space , Str \"s\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline\n            (Format \"latex\") \"\\\\cites(\\\\def\\\\x{q})(s)[p][s]{a}\"\n        ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\cites(pre)(\\def\\x{q}s)[p][s]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = [ Str \"pre\" , Space , Str \"p\" ]\n            , citationSuffix = [ Str \"s\" , Str \",\" , Space , Str \"s\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline\n            (Format \"latex\") \"\\\\cites(pre)(\\\\def\\\\x{q}s)[p][s]{a}\"\n        ]\n    , Str \"q\"\n    ]\n]\n",
    );
    assert_ok(
        "\\parencites(a\\def\\x{q})(b){k}[p]{j} \\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"k\"\n            , citationPrefix = [ Str \"a\" ]\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        , Citation\n            { citationId = \"j\"\n            , citationPrefix = []\n            , citationSuffix = [ Str \"p\" , Str \",\" , Space , Str \"b\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline\n            (Format \"latex\") \"\\\\parencites(a\\\\def\\\\x{q})(b){k}[p]{j}\"\n        ]\n    , Space\n    , Str \"q\"\n    ]\n]\n",
    );
}

#[test]
fn a_definition_in_a_group_of_an_option_ends_with_the_group() {
    assert_ok(
        "\\cite[{\\def\\x{q}}]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline (Format \"latex\") \"\\\\cite[{\\\\def\\\\x{q}}]{a}\" ]\n    ]\n]\n",
    );
    assert_ok(
        "\\cites({\\def\\x{q}})(s)[p][s]{a}\\x\n",
        "[ Para\n    [ Cite\n        [ Citation\n            { citationId = \"a\"\n            , citationPrefix = [ Str \"p\" ]\n            , citationSuffix = [ Str \"s\" , Str \",\" , Space , Str \"s\" ]\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ RawInline\n            (Format \"latex\") \"\\\\cites({\\\\def\\\\x{q}})(s)[p][s]{a}\"\n        ]\n    ]\n]\n",
    );
}

#[test]
fn a_definition_in_a_description_term_stays_after_the_term() {
    assert_ok(
        "\\begin{description}\n\\item[k\\def\\foo{Y}] b \\foo\n\\end{description}\n",
        "[ DefinitionList\n    [ ( [ Str \"k\" ]\n      , [ [ Para [ Str \"b\" , Space , Str \"Y\" ] ] ]\n      )\n    ]\n]\n",
    );
    assert_ok(
        "\\begin{description}\n\\item[k\\newcommand{\\foo}{Y}] b \\foo\n\\end{description}\n",
        "[ DefinitionList\n    [ ( [ Str \"k\" ]\n      , [ [ Para [ Str \"b\" , Space , Str \"Y\" ] ] ]\n      )\n    ]\n]\n",
    );
    assert_ok(
        "\\begin{description}\n\\item[k\\def\\foo{Y}] b\n\\item[\\foo] c\n\\end{description}\n",
        "[ DefinitionList\n    [ ( [ Str \"k\" ] , [ [ Para [ Str \"b\" ] ] ] )\n    , ( [ Str \"Y\" ] , [ [ Para [ Str \"c\" ] ] ] )\n    ]\n]\n",
    );
    assert_ok(
        "\\begin{description}\n\\item[k{\\def\\foo{Y}}] b \\foo\n\\end{description}\n",
        "[ DefinitionList\n    [ ( [ Str \"k\" ] , [ [ Para [ Str \"b\" ] ] ] ) ]\n]\n",
    );
}

#[test]
fn a_definition_in_the_label_of_a_list_item_ends_with_the_label() {
    assert_ok(
        "\\begin{itemize}\\item[k\\def\\x{q}] b \\x\\end{itemize}\n",
        "[ BulletList [ [ Para [ Str \"b\" ] ] ] ]\n",
    );
    assert_ok(
        "\\begin{itemize}\n\\item[k\\def\\x{q}] b \\x\n\\item c\n\\end{itemize}\n",
        "[ BulletList [ [ Para [ Str \"b\" ] ] , [ Para [ Str \"c\" ] ] ]\n]\n",
    );
    assert_ok(
        "\\begin{itemize}\\setcounter{enumi}{0}\\item[k\\def\\x{q}] b \\x\\end{itemize}\n",
        "[ BulletList [ [ Para [ Str \"b\" ] ] ] ]\n",
    );
}
