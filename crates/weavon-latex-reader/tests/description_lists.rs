//! Oracle-verified output for `description` lists with content before the first item,
//! and for environments that are not a valid list.

mod support;

#[cfg(test)]
mod tests {
    use weavon_core::CompatMode;

    use crate::support::{eval, eval_in};

    fn assert_trees_in(mode: CompatMode, cases: &[(&str, &str)]) {
        for &(input, tree) in cases {
            let (code, native, messages) = eval_in(mode, "latex", input, false, false, &[]);
            let result = (code, messages.as_str(), native.as_str());
            assert_eq!(result, (0, "", tree), "{input}");
        }
    }

    fn assert_compat_trees(cases: &[(&str, &str)]) {
        assert_trees_in(CompatMode::Pandoc3_14, cases);
    }

    fn assert_modes(cases: &[(&str, &str, &str)]) {
        for &(input, compat, native) in cases {
            assert_compat_trees(&[(input, compat)]);
            assert_trees_in(CompatMode::Native, &[(input, native)]);
        }
    }

    #[test]
    fn the_default_mode_keeps_what_pandoc_leaves_out_of_a_description() {
        assert_modes(&[
            (
                "\\begin{description}\n\\tightlist\n\\item[a] x\n\\item[b] y\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n]\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n    , ( [ Str \"b\" ] , [ [ Para [ Str \"y\" ] ] ] )\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\tightlist\n\\item[a] y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , DefinitionList\n          [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}[style=nextline]\n\\item[a] y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , DefinitionList\n          [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\label{l}\n\\item[a] y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Para [ Span ( \"l\" , [] , [ ( \"label\" , \"l\" ) ] ) [] ]\n      , DefinitionList\n          [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\setlength{\\itemsep}{0pt}\n\\item[a] y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , DefinitionList\n          [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\item y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{minipage}{1cm}\n\\begin{description}\n\\item y\n\\end{description}\n\\end{minipage}\n\\end{itemize}\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ] , Div ( \"\" , [ \"minipage\" ] , [] ) [] ]\n    ]\n]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Div\n          ( \"\" , [ \"minipage\" ] , [] )\n          [ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ] ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{tabular}{l}\n\\begin{itemize}\n\\item a\n\\begin{description}\n\\tightlist\n\\item[b] c\n\\end{description}\n\\end{itemize}\n\\end{tabular}\n\\end{itemize}\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Table\n          ( \"\" , [] , [] )\n          (Caption Nothing [])\n          [ ( AlignLeft , ColWidthDefault ) ]\n          (TableHead ( \"\" , [] , [] ) [])\n          [ TableBody\n              ( \"\" , [] , [] )\n              (RowHeadColumns 0)\n              []\n              [ Row\n                  ( \"\" , [] , [] )\n                  [ Cell\n                      ( \"\" , [] , [] )\n                      AlignDefault\n                      (RowSpan 1)\n                      (ColSpan 1)\n                      [ BulletList [ [ Para [ Str \"a\" ] ] ] ]\n                  ]\n              ]\n          ]\n          (TableFoot ( \"\" , [] , [] ) [])\n      ]\n    ]\n]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Table\n          ( \"\" , [] , [] )\n          (Caption Nothing [])\n          [ ( AlignLeft , ColWidthDefault ) ]\n          (TableHead ( \"\" , [] , [] ) [])\n          [ TableBody\n              ( \"\" , [] , [] )\n              (RowHeadColumns 0)\n              []\n              [ Row\n                  ( \"\" , [] , [] )\n                  [ Cell\n                      ( \"\" , [] , [] )\n                      AlignDefault\n                      (RowSpan 1)\n                      (ColSpan 1)\n                      [ BulletList\n                          [ [ Para [ Str \"a\" ]\n                            , DefinitionList\n                                [ ( [ Str \"b\" ]\n                                  , [ [ Para [ Str \"c\" ] ] ]\n                                  )\n                                ]\n                            ]\n                          ]\n                      ]\n                  ]\n              ]\n          ]\n          (TableFoot ( \"\" , [] , [] ) [])\n      ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn the_default_mode_keeps_the_terms_and_the_text_around_the_items() {
        assert_modes(&[
            (
                "\\begin{description}[style=nextline]\n\\item[a] y\n\\end{description}\n",
                "[ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ] ]\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\begin{description}\n\\item[a] x\n\\item y\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n]\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n    , ( [] , [ [ Para [ Str \"y\" ] ] ] )\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item z\n\\begin{description}\n\\item[a] x\n\\item y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"z\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"z\" ]\n      , DefinitionList\n          [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n          , ( [] , [ [ Para [ Str \"y\" ] ] ] )\n          ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\item\n\ny\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{description}\n\\label{l}\n\\item[a] y\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Span ( \"l\" , [] , [ ( \"label\" , \"l\" ) ] ) [] ]\n    , Para [ Str \"y\" ]\n    ]\n]\n",
                "[ Para [ Span ( \"l\" , [] , [ ( \"label\" , \"l\" ) ] ) [] ]\n, DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\begin{description}\nt\n\\item[a] y\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"t\" ] , Para [ Str \"y\" ] ]\n]\n",
                "[ Para [ Str \"t\" ]\n, DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"y\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\newcommand{\\b}{\\begin{description}}\n\\begin{description}\n\\item[t] a \\b\n\\item x\n\\end{description}\n\\end{description}\n",
                "[ DefinitionList\n    [ ( [ Str \"t\" ] , [ [ Para [ Str \"a\" ] ] ] ) ]\n]\n",
                "[ DefinitionList\n    [ ( [ Str \"t\" ]\n      , [ [ Para [ Str \"a\" ]\n          , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ]\n          ]\n        ]\n      )\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn the_default_mode_keeps_raw_tex_before_the_items() {
        let list = "DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"b\" ] ] ] ) ]\n]\n";
        for (lead, raw) in [
            ("\\tightlist", ""),
            ("\\foo{t}", "\\\\foo{t}"),
            ("\\begin{foo}t\\end{foo}", "\\\\begin{foo}t\\\\end{foo}"),
        ] {
            let input = format!("\\begin{{description}}{lead}\\item[a] b\\end{{description}}\n");
            let tree = match raw {
                "" => format!("[ {list}"),
                _ => format!("[ RawBlock (Format \"latex\") \"{raw}\"\n, {list}"),
            };
            let from = "latex+raw_tex";
            let (code, native, _) = eval_in(CompatMode::Native, from, &input, false, false, &[]);
            assert_eq!((code, native), (0, tree), "{input}");
        }
    }

    #[test]
    fn content_before_the_first_item_makes_a_div() {
        assert_compat_trees(&[
            (
                "\\begin{description}\n\\tightlist\n\\item[a] x\n\\item[b] y\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n]\n",
            ),
            (
                "\\begin{description}\n\\tightlist\n\\item x\n\ny\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n]\n",
            ),
            (
                "\\begin{description}\n\\tightlist\n\\end{description}\n",
                "[ Div ( \"\" , [ \"description\" ] , [] ) [] ]\n",
            ),
            (
                "\\begin{description}\n\\label{a}\n\\item[b] x\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Span ( \"a\" , [] , [ ( \"label\" , \"a\" ) ] ) [] ]\n    , Para [ Str \"x\" ]\n    ]\n]\n",
            ),
            (
                "\\begin{description}\n\\par\n\\item[a] x\n\\end{description}\n",
                "[ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ] ]\n",
            ),
            (
                "\\begin{description}\n\\par [b]\n\\item[a] x\n\\end{description}\n",
                "[ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ] ]\n",
            ),
            (
                "\\begin{description}\n\\def\\a{b}\n\\item[a] \\a\n\\end{description}\n",
                "[ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"b\" ] ] ]\n",
            ),
            (
                "\\begin{description}\n% c\n\n\\item[a] \\tightlist x\n\\tightlist\n\\end{description}\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\newcommand{\\tightlist}{}\n\\begin{description}\n\\tightlist\n\\item[a] x\n\\end{description}\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\begin{description}\n\\tightlist\n\\item[a] x\n\\begin{description}\n\\tightlist\n\\item[b] y\n\\end{description}\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn a_description_that_is_no_list_is_not_in_the_item_of_a_list() {
        assert_compat_trees(&[
            (
                "\\begin{itemize}\n\\tightlist\n\\item x\n\\begin{description}\n\\tightlist\n\\item[a] y\n\\end{description}\nz\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] , Para [ Str \"z\" ] ] ] ]\n",
            ),
            (
                "\\begin{description}\n\\item[a] x\n\\begin{description}\n\\tightlist\n\\item[b] y\n\\end{description}\n\\end{description}\n",
                "[ DefinitionList\n    [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] ) ]\n]\n",
            ),
            (
                "\\begin{enumerate}[a.]\n\\item x\n\\begin{quote}\n\\begin{description}\n\\tightlist\n\\item[a] y\n\\end{description}\n\\end{quote}\n\\end{enumerate}\n",
                "[ OrderedList\n    ( 1 , LowerAlpha , Period )\n    [ [ Para [ Str \"x\" ] , BlockQuote [] ] ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\\footnote{\\begin{description}\n\\tightlist\n\\item[a] y\n\\end{description}}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" , Note [] ] ] ] ]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\item y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}[b]\n\\item[a] y\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ] ]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\begin{description}\n\\tightlist\n\\end{description}\n\\end{itemize}\n",
                "[ BulletList\n    [ [ Para [ Str \"x\" ]\n      , Div ( \"\" , [ \"description\" ] , [] ) []\n      ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item x\n\\end{itemize}\n\\begin{description}\n\\tightlist\n\\item[a] y\n\\end{description}\n",
                "[ BulletList [ [ Para [ Str \"x\" ] ] ]\n, Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn a_description_with_the_end_of_another_environment_is_skipped() {
        for start in ["", "\\par\n", "\\tightlist\n", "\\item[a] x\n"] {
            for definition in ["", "\\newcommand{\\tightlist}{}\n"] {
                let input = format!(
                    "{definition}\\begin{{description}}\n{start}\\end{{itemize}}\n\\end{{description}}\nb\n"
                );
                let (code, native, messages) = eval("latex", &input, false, false, &[]);
                let result = (code, messages.as_str(), native.as_str());
                assert_eq!(result, (0, "", "[ Para [ Str \"b\" ] ]\n"), "{input}");
            }
        }
    }

    #[test]
    fn an_environment_that_is_no_list_is_read_again_as_a_div() {
        assert_compat_trees(&[
            (
                "\\begin{itemize}\n\\item x\n\\begin{center}\n\\item y\n\\end{center}\nz\n\\end{itemize}\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Div ( \"\" , [ \"center\" ] , [] ) [ Para [ Str \"y\" ] ]\n    , Para [ Str \"z\" ]\n    ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\begin{center}\n\\item y\n\\end{center}\n\\end{itemize}\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Div ( \"\" , [ \"center\" ] , [] ) [ Para [ Str \"y\" ] ] ]\n]\n",
            ),
            (
                "\\begin{description}\n\\item[a] x\n\\begin{center}\n\\item y\n\\end{center}\n\\item z\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Div ( \"\" , [ \"center\" ] , [] ) [ Para [ Str \"y\" ] ]\n    , Para [ Str \"z\" ]\n    ]\n]\n",
            ),
            (
                "\\newcommand{\\bi}{\\begin{itemize}}\n\\newcommand{\\ei}{\\end{itemize}}\n\\bi x \\ei\n",
                "[ Div ( \"\" , [ \"itemize\" ] , [] ) [ Para [ Str \"x\" ] ] ]\n",
            ),
            (
                "\\newcommand{\\q}{b}\n\\begin{description}\n\\item[a] \\renewcommand{\\q}{c}\\q\n\\item \\q\n\\end{description}\n\\q\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"c\" ] , Para [ Str \"c\" ] ]\n, Para [ Str \"b\" ]\n]\n",
            ),
            (
                "\\newtheorem{t}{T}\n\\begin{description}\n\\item[a] \\begin{t}\\label{x}y\\end{t}\n\\item z\\footnote{\\label{n}\\ref{n}}\n\\end{description}\n\\begin{t}\\label{w}\\ref{x} \\ref{w}\\end{t}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Div\n        ( \"x\" , [ \"t\" ] , [] )\n        [ Para\n            [ Strong [ Str \"T\" , Space , Str \"1\" ]\n            , Str \".\"\n            , Space\n            , Space\n            , Emph [ Str \"y\" ]\n            ]\n        ]\n    , Para\n        [ Str \"z\"\n        , Note\n            [ Para\n                [ Span ( \"n\" , [] , [ ( \"label\" , \"n\" ) ] ) []\n                , Link\n                    ( \"\"\n                    , []\n                    , [ ( \"reference-type\" , \"ref\" )\n                      , ( \"reference\" , \"n\" )\n                      ]\n                    )\n                    [ Str \"1\" ]\n                    ( \"#n\" , \"\" )\n                ]\n            ]\n        ]\n    ]\n, Div\n    ( \"w\" , [ \"t\" ] , [] )\n    [ Para\n        [ Strong [ Str \"T\" , Space , Str \"2\" ]\n        , Str \".\"\n        , Space\n        , Space\n        , Emph\n            [ Link\n                ( \"\"\n                , []\n                , [ ( \"reference-type\" , \"ref\" )\n                  , ( \"reference\" , \"x\" )\n                  ]\n                )\n                [ Str \"1\" ]\n                ( \"#x\" , \"\" )\n            , Space\n            , Link\n                ( \"\"\n                , []\n                , [ ( \"reference-type\" , \"ref\" )\n                  , ( \"reference\" , \"w\" )\n                  ]\n                )\n                [ Str \"2\" ]\n                ( \"#w\" , \"\" )\n            ]\n        ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn a_list_keeps_the_text_of_a_nested_description_that_failed() {
        assert_compat_trees(&[
            (
                "\\begin{itemize}\n\\begin{description}\n\\item[a] x\n\\item y\n\\end{description}\n\\end{itemize}\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Div\n        ( \"\" , [ \"description\" ] , [] )\n        [ Para [ Str \"x\" ] , Para [ Str \"y\" ] ]\n    ]\n]\n",
            ),
            (
                "\\begin{description}\n\\item[a] x\n\\begin{description}\n\\item y\n\\end{description}\n\\item z\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n    , Para [ Str \"z\" ]\n    ]\n]\n",
            ),
            (
                "\\newcommand{\\bd}{\\begin{description}\\item[a] x }\n\\newcommand{\\ed}{\\item y \\end{description}}\n\\bd \\bd \\bd z \\ed \\ed \\ed\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Div\n        ( \"\" , [ \"description\" ] , [] )\n        [ Para [ Str \"x\" ]\n        , Div\n            ( \"\" , [ \"description\" ] , [] )\n            [ Para [ Str \"x\" , Space , Str \"z\" ] , Para [ Str \"y\" ] ]\n        , Para [ Str \"y\" ]\n        ]\n    , Para [ Str \"y\" ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn a_list_fails_with_a_failed_description_that_the_next_end_does_not_close() {
        assert_compat_trees(&[
            (
                "\\begin{itemize}\n\\item a\n\\begin{description}\n\\item x\n\\begin{description}\n\\item y\n\\end{description}\n\\end{description}\n\\end{itemize}\nz\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"a\" ]\n    , Div\n        ( \"\" , [ \"description\" ] , [] )\n        [ Para [ Str \"x\" ]\n        , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n        ]\n    ]\n, Para [ Str \"z\" ]\n]\n",
            ),
            (
                "\\begin{itemize}\n\\item a\n\\begin{quote}\n\\begin{description}\n\\item x\n\\begin{description}\n\\item y\n\\end{description}\n\\end{description}\n\\end{quote}\n\\end{itemize}\nz\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"a\" ]\n    , BlockQuote\n        [ Div\n            ( \"\" , [ \"description\" ] , [] )\n            [ Para [ Str \"x\" ]\n            , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"y\" ] ]\n            ]\n        ]\n    ]\n, Para [ Str \"z\" ]\n]\n",
            ),
            (
                "\\newcommand{\\e}[1]{\\end{#1}}\n\\begin{itemize}\n\\item a\n\\begin{description}\n\\item x \\e{description}\n\\end{itemize}\nz\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"a\" ]\n    , Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ]\n    ]\n, Para [ Str \"z\" ]\n]\n",
            ),
            (
                "\\begin{tabular}{l}\na & \\begin{enumerate}\n\\begin{description}\n\\item x\n\\end{description}\n\\end{enumerate}\n\\end{tabular}\n",
                "[ Div\n    ( \"\" , [ \"tabular\" ] , [] )\n    [ Para\n        [ Span ( \"\" , [] , [] ) [ Str \"l\" ]\n        , SoftBreak\n        , Str \"a\"\n        , Space\n        , Str \"&\"\n        ]\n    , Div\n        ( \"\" , [ \"enumerate\" ] , [] )\n        [ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ] ]\n    ]\n]\n",
            ),
            (
                "\\newcommand{\\e}[1]{\\end{#1}}\n\\begin{description}\n\\item[t]\n\\begin{flushleft}\n\\begin{description}\n\\item x \\e{description}\ny \\e{flushleft}\n\\end{description}\n",
                "[ Div\n    ( \"\" , [ \"description\" ] , [] )\n    [ Div\n        ( \"\" , [ \"flushleft\" ] , [] )\n        [ Div ( \"\" , [ \"description\" ] , [] ) [ Para [ Str \"x\" ] ]\n        , Para [ Str \"y\" ]\n        ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn a_list_keeps_a_failed_description_that_starts_in_a_macro_and_has_the_next_end() {
        assert_compat_trees(&[(
            "\\newcommand{\\b}{\\begin{description}}\n\\begin{description}\n\\item[t] a \\b\n\\item x\n\\end{description}\n\\end{description}\n",
            "[ DefinitionList\n    [ ( [ Str \"t\" ] , [ [ Para [ Str \"a\" ] ] ] ) ]\n]\n",
        )]);
    }

    #[test]
    fn a_failed_list_in_a_table_of_a_list_keeps_its_text_in_the_default_mode() {
        assert_trees_in(
            CompatMode::Native,
            &[
                (
                    "\\begin{itemize}\n\\item a\n\\begin{tabular}{l}\n\\begin{description}\n\\item\n\\begin{description}\n\\end{description}\nw\n\\end{description}\n\\end{tabular}\n\\end{itemize}\n",
                    "[ BulletList\n    [ [ Para [ Str \"a\" ]\n      , Table\n          ( \"\" , [] , [] )\n          (Caption Nothing [])\n          [ ( AlignLeft , ColWidthDefault ) ]\n          (TableHead ( \"\" , [] , [] ) [])\n          [ TableBody\n              ( \"\" , [] , [] )\n              (RowHeadColumns 0)\n              []\n              [ Row\n                  ( \"\" , [] , [] )\n                  [ Cell\n                      ( \"\" , [] , [] )\n                      AlignDefault\n                      (RowSpan 1)\n                      (ColSpan 1)\n                      [ Div\n                          ( \"\" , [ \"description\" ] , [] )\n                          [ Div ( \"\" , [ \"description\" ] , [] ) []\n                          , Para [ Str \"w\" ]\n                          ]\n                      ]\n                  ]\n              ]\n          ]\n          (TableFoot ( \"\" , [] , [] ) [])\n      ]\n    ]\n]\n",
                ),
                (
                    "\\begin{itemize}\n\\item a\n\\begin{tabular}{l}\n\\begin{description}\n\\item\n\\begin{description}\n\\end{description}\n\\end{description}\n& w &\n\\end{tabular}\n\\end{itemize}\n",
                    "[ BulletList\n    [ [ Para [ Str \"a\" ]\n      , Div\n          ( \"\" , [ \"tabular\" ] , [] )\n          [ Para [ Span ( \"\" , [] , [] ) [ Str \"l\" ] ]\n          , Div\n              ( \"\" , [ \"description\" ] , [] )\n              [ Div ( \"\" , [ \"description\" ] , [] ) [] ]\n          , Para [ Str \"&\" , Space , Str \"w\" , Space , Str \"&\" ]\n          ]\n      ]\n    ]\n]\n",
                ),
            ],
        );
    }

    #[test]
    fn a_failed_description_without_an_end_is_skipped_with_the_list_around_it() {
        assert_compat_trees(&[(
            "\\begin{enumerate}\n\\item z\n\\begin{description}\n\\item y\n\\begin{description}\n\\end{enumerate}\nb\n",
            "[ Para [ Str \"b\" ] ]\n",
        )]);
    }

    #[test]
    fn the_source_text_of_a_failed_table_ends_at_its_first_end() {
        assert_compat_trees(&[
            (
                "\\begin{tabular}{l}\n\\begin{description}\n\\begin{description}\n\\end{description}\n\\begin{tabular}{l}\n\\end{description}\n\\end{tabular}\nz\n",
                "[ Para [ Str \"z\" ] ]\n",
            ),
            (
                "\\begin{itemize}\n\\item a\n\\begin{tabular}{l}\nb & \\begin{tabular}{l}\nc\n\\end{tabular}\n\\item d\n\\end{tabular}\n\\end{itemize}\nz\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"a\" ]\n    , Div\n        ( \"\" , [ \"tabular\" ] , [] )\n        [ Para\n            [ Span ( \"\" , [] , [] ) [ Str \"l\" ]\n            , SoftBreak\n            , Str \"b\"\n            , Space\n            , Str \"&\"\n            ]\n        , Table\n            ( \"\" , [] , [] )\n            (Caption Nothing [])\n            [ ( AlignLeft , ColWidthDefault ) ]\n            (TableHead ( \"\" , [] , [] ) [])\n            [ TableBody\n                ( \"\" , [] , [] )\n                (RowHeadColumns 0)\n                []\n                [ Row\n                    ( \"\" , [] , [] )\n                    [ Cell\n                        ( \"\" , [] , [] )\n                        AlignDefault\n                        (RowSpan 1)\n                        (ColSpan 1)\n                        [ Plain [ Str \"c\" ] ]\n                    ]\n                ]\n            ]\n            (TableFoot ( \"\" , [] , [] ) [])\n        , Para [ Str \"d\" ]\n        ]\n    ]\n, Para [ Str \"z\" ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn an_environment_that_raw_tex_keeps_counts_its_content() {
        for (input, tree) in [
            (
                "\\begin{description}\n\\item x\n\\section{Intro}\n\\end{description}\n\\section{Intro}\n",
                "[ RawBlock\n    (Format \"latex\")\n    \"\\\\begin{description}\\n\\\\item x\\n\\\\section{Intro}\\n\\\\end{description}\"\n, Header 1 ( \"intro-1\" , [] , [] ) [ Str \"Intro\" ]\n]\n",
            ),
            (
                "\\newtheorem{t}{T}\n\\begin{tabular}{l}\na & b \\begin{t}c\\end{t}\n\\end{tabular}\n\\begin{t}d\\end{t}\n",
                "[ RawBlock\n    (Format \"latex\")\n    \"\\\\begin{tabular}{l}\\na & b \\\\begin{t}c\\\\end{t}\\n\\\\end{tabular}\"\n, Div\n    ( \"\" , [ \"t\" ] , [] )\n    [ Para\n        [ Strong [ Str \"T\" , Space , Str \"2\" ]\n        , Str \".\"\n        , Space\n        , Space\n        , Emph [ Str \"d\" ]\n        ]\n    ]\n]\n",
            ),
        ] {
            for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
                let (code, native, _) = eval_in(mode, "latex+raw_tex", input, false, false, &[]);
                assert_eq!((code, native.as_str()), (0, tree), "{input}");
            }
        }
    }

    #[test]
    fn a_failed_description_in_a_failed_description_is_read_once_for_each_rule() {
        let depth = 100;
        let input = format!(
            "{}x{}\n",
            "\\begin{description}\\item[a] ".repeat(depth),
            "\\item y\\end{description}".repeat(depth)
        );
        for (mode, element) in [
            (CompatMode::Pandoc3_14, "\"description\""),
            (CompatMode::Native, "DefinitionList"),
        ] {
            let (code, native, messages) = eval_in(mode, "latex", &input, false, false, &[]);
            assert_eq!((code, messages.as_str()), (0, ""));
            assert_eq!(native.matches(element).count(), depth);
        }
    }

    #[test]
    fn failed_environments_do_not_read_the_rest_of_the_document_again() {
        let macros = "\\newcommand{\\bd}{\\begin{description}\\item[a] x }\n\
                      \\newcommand{\\ed}{\\item y\\end{description}}\n";
        let failed = "\\bd \\bd \\bd x\\ed \\ed \\ed\n\n";
        for end in ["", "\\begin{description}\\item[z] z\\end{description}\n"] {
            let input = format!("{macros}{}{end}", failed.repeat(2_000));
            let (code, _, messages) =
                eval_in(CompatMode::Pandoc3_14, "latex", &input, false, false, &[]);
            assert_eq!((code, messages.as_str()), (0, ""), "{end}");
        }
    }

    #[test]
    fn a_failed_environment_gives_back_its_numbers_and_identifiers() {
        assert_compat_trees(&[
            (
                "\\begin{itemize}\nx\n\\section{Intro}\n\\end{itemize}\n\\section{Intro}\n",
                "[ Div\n    ( \"\" , [ \"itemize\" ] , [] )\n    [ Para [ Str \"x\" ]\n    , Header 1 ( \"intro\" , [] , [] ) [ Str \"Intro\" ]\n    ]\n, Header 1 ( \"intro-1\" , [] , [] ) [ Str \"Intro\" ]\n]\n",
            ),
            (
                "\\begin{tabular}{l}\na & b \\section{Intro}\n\\end{tabular}\n\\section{Intro}\n",
                "[ Div\n    ( \"\" , [ \"tabular\" ] , [] )\n    [ Para\n        [ Span ( \"\" , [] , [] ) [ Str \"l\" ]\n        , SoftBreak\n        , Str \"a\"\n        , Space\n        , Str \"&\"\n        , Space\n        , Str \"b\"\n        ]\n    , Header 1 ( \"intro\" , [] , [] ) [ Str \"Intro\" ]\n    ]\n, Header 1 ( \"intro-1\" , [] , [] ) [ Str \"Intro\" ]\n]\n",
            ),
            (
                "\\newtheorem{t}{T}\n\\begin{tabular}{l}\na & b \\begin{t}c\\end{t}\n\\end{tabular}\n\\begin{t}d\\end{t}\n",
                "[ Div\n    ( \"\" , [ \"tabular\" ] , [] )\n    [ Para\n        [ Span ( \"\" , [] , [] ) [ Str \"l\" ]\n        , SoftBreak\n        , Str \"a\"\n        , Space\n        , Str \"&\"\n        , Space\n        , Str \"b\"\n        ]\n    , Div\n        ( \"\" , [ \"t\" ] , [] )\n        [ Para\n            [ Strong [ Str \"T\" , Space , Str \"1\" ]\n            , Str \".\"\n            , Space\n            , Space\n            , Emph [ Str \"c\" ]\n            ]\n        ]\n    ]\n, Div\n    ( \"\" , [ \"t\" ] , [] )\n    [ Para\n        [ Strong [ Str \"T\" , Space , Str \"2\" ]\n        , Str \".\"\n        , Space\n        , Space\n        , Emph [ Str \"d\" ]\n        ]\n    ]\n]\n",
            ),
            (
                "\\newtheorem{t}{T}\n\\begin{tabular}{l}\n\\begin{tabular}{l}\na & b \\begin{t}c\\end{t}\n\\end{tabular}\n\\end{tabular}\n\\begin{t}d\\end{t}\n",
                "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignLeft , ColWidthDefault ) ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Div\n                    ( \"\" , [ \"tabular\" ] , [] )\n                    [ Para\n                        [ Span ( \"\" , [] , [] ) [ Str \"l\" ]\n                        , SoftBreak\n                        , Str \"a\"\n                        , Space\n                        , Str \"&\"\n                        , Space\n                        , Str \"b\"\n                        ]\n                    , Div\n                        ( \"\" , [ \"t\" ] , [] )\n                        [ Para\n                            [ Strong [ Str \"T\" , Space , Str \"2\" ]\n                            , Str \".\"\n                            , Space\n                            , Space\n                            , Emph [ Str \"c\" ]\n                            ]\n                        ]\n                    ]\n                ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n, Div\n    ( \"\" , [ \"t\" ] , [] )\n    [ Para\n        [ Strong [ Str \"T\" , Space , Str \"3\" ]\n        , Str \".\"\n        , Space\n        , Space\n        , Emph [ Str \"d\" ]\n        ]\n    ]\n]\n",
            ),
        ]);
    }

    #[test]
    fn an_open_list_or_table_with_a_definition_does_not_stop_the_document() {
        assert_compat_trees(&[
            (
                "\\begin{quote}\\begin{description}\n\\item[a] b \\def\\c{d}\n\\end{quote}\ne\n",
                "[ Para [ Str \"e\" ] ]\n",
            ),
            (
                "\\begin{center}\\begin{itemize}\n\\item b \\newcommand{\\c}{d}\n\\end{center}\ne\n",
                "[ Para [ Str \"e\" ] ]\n",
            ),
            (
                "\\begin{quote}\\begin{tabular}{l}\nb \\def\\c{d}\n\\end{quote}\ne\n",
                "[ Para [ Str \"e\" ] ]\n",
            ),
        ]);
    }
}
