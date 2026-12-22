// Each expected value is the output of Pandoc for the input in the same entry.

pub(super) const READER: &[(&str, &str, &str)] = &[
    (
        "results_keyword_in_affiliated_keywords",
        "#+begin_src r :exports results\nplot(1)\n#+end_src\n\n#+caption: Totals.\n#+name: totals\n#+RESULTS:\n| n | v |\n|---+---|\n| 1 | 2 |\n",
        "[ Table\n    ( \"totals\" , [] , [] )\n    (Caption Nothing [ Plain [ Str \"Totals.\" ] ])\n    [ ( AlignDefault , ColWidthDefault )\n    , ( AlignDefault , ColWidthDefault )\n    ]\n    (TableHead\n       ( \"\" , [] , [] )\n       [ Row\n           ( \"\" , [] , [] )\n           [ Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Plain [ Str \"n\" ] ]\n           , Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Plain [ Str \"v\" ] ]\n           ]\n       ])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"1\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"2\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "hidden_results_take_their_keywords",
        "#+begin_src r :exports none\nplot(1)\n#+end_src\n\n#+caption: Totals.\n#+RESULTS:\n| n |\n\nAfter.\n",
        "[ Para [ Str \"After.\" ] ]\n",
    ),
    (
        "results_keyword_before_fixed_width",
        "#+begin_src r :exports none\nx\n#+end_src\n#+caption: c\n#+RESULTS:\n: a\n",
        "[ RawBlock (Format \"org\") \"#+RESULTS:\"\n, CodeBlock ( \"\" , [] , [] ) \"a\\n\"\n]\n",
    ),
    (
        "results_keyword_without_source_block",
        "#+RESULTS:\n#+caption: Kept.\n| a |\n",
        "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [ Plain [ Str \"Kept.\" ] ])\n    [ ( AlignDefault , ColWidthDefault ) ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"a\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "org_block_parameters",
        "#+attr_html: :height 3em\n#+begin_box :size big :tone \"dark red\"\ntext\n#+end_box\n",
        "[ Div\n    ( \"\"\n    , [ \"box\" ]\n    , [ ( \"height\" , \"3em\" )\n      , ( \"size\" , \"big\" )\n      , ( \"tone\" , \"dark red\" )\n      ]\n    )\n    [ Para [ Str \"text\" ] ]\n]\n",
    ),
    (
        "python_block_parameters",
        "#+begin_box size=big tone=dark-red\ntext\n#+end_box\n",
        "[ Div\n    ( \"\"\n    , [ \"box\" ]\n    , [ ( \"size\" , \"big\" ) , ( \"tone\" , \"dark-red\" ) ]\n    )\n    [ Para [ Str \"text\" ] ]\n]\n",
    ),
    (
        "other_block_parameters",
        "#+begin_box size: big\ntext\n#+end_box\n\n#+begin_box :size\ntext\n#+end_box\n",
        "[ Div\n    ( \"\" , [ \"box\" ] , [ ( \"parameters\" , \"size: big\" ) ] )\n    [ Para [ Str \"text\" ] ]\n, Div\n    ( \"\" , [ \"box\" ] , [ ( \"parameters\" , \":size\" ) ] )\n    [ Para [ Str \"text\" ] ]\n]\n",
    ),
    (
        "dynamic_block",
        "#+BEGIN: summary :span week\n#+caption: Week.\n| a |\n#+END:\n\n#+begin: plain\ntext\n#+end:\n",
        "[ Div\n    ( \"\" , [ \"summary\" ] , [ ( \"span\" , \"week\" ) ] )\n    [ Table\n        ( \"\" , [] , [] )\n        (Caption Nothing [ Plain [ Str \"Week.\" ] ])\n        [ ( AlignDefault , ColWidthDefault ) ]\n        (TableHead ( \"\" , [] , [] ) [])\n        [ TableBody\n            ( \"\" , [] , [] )\n            (RowHeadColumns 0)\n            []\n            [ Row\n                ( \"\" , [] , [] )\n                [ Cell\n                    ( \"\" , [] , [] )\n                    AlignDefault\n                    (RowSpan 1)\n                    (ColSpan 1)\n                    [ Plain [ Str \"a\" ] ]\n                ]\n            ]\n        ]\n        (TableFoot ( \"\" , [] , [] ) [])\n    ]\n, Div ( \"\" , [ \"plain\" ] , [] ) [ Para [ Str \"text\" ] ]\n]\n",
    ),
    (
        "grid_table_with_head_and_blocks",
        "+------+-------+\n| Name | Notes |\n+:=====+======:+\n| ant  | small |\n|      | quick |\n+------+-------+\n| bee  | - one |\n|      | - two |\n+------+-------+\n",
        "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignLeft , ColWidth 9.722222222222222e-2 )\n    , ( AlignRight , ColWidth 0.1111111111111111 )\n    ]\n    (TableHead\n       ( \"\" , [] , [] )\n       [ Row\n           ( \"\" , [] , [] )\n           [ Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Para [ Str \"Name\" ] ]\n           , Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Para [ Str \"Notes\" ] ]\n           ]\n       ])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Para [ Str \"ant\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Para [ Str \"small\" , SoftBreak , Str \"quick\" ] ]\n            ]\n        , Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Para [ Str \"bee\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ BulletList\n                    [ [ Plain [ Str \"one\" ] ]\n                    , [ Plain [ Str \"two\" ] ]\n                    ]\n                ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "grid_table_with_plain_cells",
        "#+caption: Tools\n#+name: tbl:tools\n+-----+-----+\n| saw | cut |\n| axe | hew |\n+=====+=====+\n| awl | bore|\n+-----+-----+\n",
        "[ Table\n    ( \"tbl:tools\" , [] , [] )\n    (Caption Nothing [ Plain [ Str \"Tools\" ] ])\n    [ ( AlignDefault , ColWidth 8.333333333333333e-2 )\n    , ( AlignDefault , ColWidth 8.333333333333333e-2 )\n    ]\n    (TableHead\n       ( \"\" , [] , [] )\n       [ Row\n           ( \"\" , [] , [] )\n           [ Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Plain [ Str \"saw\" , SoftBreak , Str \"axe\" ] ]\n           , Cell\n               ( \"\" , [] , [] )\n               AlignDefault\n               (RowSpan 1)\n               (ColSpan 1)\n               [ Plain [ Str \"cut\" , SoftBreak , Str \"hew\" ] ]\n           ]\n       ])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"awl\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"bore\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "grid_table_column_span",
        "+---+---+\n| wide  |\n+---+---+\n| a | b |\n+---+---+\n",
        "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignDefault , ColWidth 5.555555555555555e-2 )\n    , ( AlignDefault , ColWidth 5.555555555555555e-2 )\n    ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 2)\n                [ Plain [ Str \"wide\" ] ]\n            ]\n        , Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"a\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"b\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "wide_grid_table",
        "+------------------------------------------------------------+------------------------------+\n| x                                                          | y                            |\n+------------------------------------------------------------+------------------------------+\n",
        "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignDefault , ColWidth 0.6630434782608695 )\n    , ( AlignDefault , ColWidth 0.33695652173913043 )\n    ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"x\" ] ]\n            , Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"y\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "grid_table_without_end",
        "+-----+\n| a   |\n",
        "[ Para [ Strikeout [ Str \"\\8212\\8211\" ] ]\n, Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    [ ( AlignDefault , ColWidthDefault ) ]\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row\n            ( \"\" , [] , [] )\n            [ Cell\n                ( \"\" , [] , [] )\n                AlignDefault\n                (RowSpan 1)\n                (ColSpan 1)\n                [ Plain [ Str \"a\" ] ]\n            ]\n        ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "single_bar_table",
        "|\n| a |\n",
        "[ Table\n    ( \"\" , [] , [] )\n    (Caption Nothing [])\n    []\n    (TableHead ( \"\" , [] , [] ) [])\n    [ TableBody\n        ( \"\" , [] , [] )\n        (RowHeadColumns 0)\n        []\n        [ Row ( \"\" , [] , [] ) [] , Row ( \"\" , [] , [] ) [] ]\n    ]\n    (TableFoot ( \"\" , [] , [] ) [])\n]\n",
    ),
    (
        "list_marker_line_is_text",
        "- 3. items\n- | cell |\n- : fixed\n- -----\n- #+caption: c\n",
        "[ BulletList\n    [ [ Plain [ Str \"3.\" , Space , Str \"items\" ] ]\n    , [ Plain [ Str \"|\" , Space , Str \"cell\" , Space , Str \"|\" ]\n      ]\n    , [ Plain [ Str \":\" , Space , Str \"fixed\" ] ]\n    , [ Plain [ Str \"\\8212\\8211\" ] ]\n    , [ Plain [ Str \"#+caption:\" , Space , Str \"c\" ] ]\n    ]\n]\n",
    ),
    (
        "list_block_keeps_indentation",
        "- item\n  #+begin_example -i\n      deep\n  #+end_example\n     - inner\n          #+begin_example -i\n   shallow\n          #+end_example\n       inner text\n  outer text\nDone.\n",
        "[ BulletList\n    [ [ Para [ Str \"item\" ]\n      , CodeBlock ( \"\" , [] , [] ) \"      deep\\n\"\n      , BulletList\n          [ [ Para [ Str \"inner\" ]\n            , CodeBlock ( \"\" , [] , [] ) \"   shallow\\n\"\n            , Para [ Str \"inner\" , Space , Str \"text\" ]\n            ]\n          ]\n      , Para [ Str \"outer\" , Space , Str \"text\" ]\n      ]\n    ]\n, Para [ Str \"Done.\" ]\n]\n",
    ),
    (
        "exclude_tags_accumulate",
        "#+EXCLUDE_TAGS: red\n#+EXCLUDE_TAGS: blue\n* One :red:\n* Two :blue:\n* Three :noexport:\n",
        "[ Header\n    1\n    ( \"three\" , [] , [] )\n    [ Str \"Three\"\n    , Space\n    , Span\n        ( \"\" , [ \"tag\" ] , [ ( \"tag-name\" , \"noexport\" ) ] )\n        [ SmallCaps [ Str \"noexport\" ] ]\n    ]\n]\n",
    ),
    (
        "inline_source_blocks",
        "Run src_sh{ls -l} and src_python[:exports none]{x()} now, src_r[:var n=1]{n} (src_c++{x}).\n",
        "[ Para\n    [ Str \"Run\"\n    , Space\n    , Code\n        ( \"\" , [ \"bash\" ] , [ ( \"org-language\" , \"sh\" ) ] ) \"ls -l\"\n    , Space\n    , Str \"and\"\n    , Space\n    , Str \"now,\"\n    , Space\n    , Code ( \"\" , [ \"r\" ] , [ ( \"var\" , \"n=1\" ) ] ) \"n\"\n    , Space\n    , Str \"(src\"\n    , Subscript [ Str \"c\" ]\n    , Str \"++{x}).\"\n    ]\n]\n",
    ),
    (
        "windows_file_links",
        "[[file:c:/tmp/a.txt][A]] [[e:/b.txt][B]] [[file:/abs.txt][C]] [[file:x:y][D]]\n",
        "[ Para\n    [ Link\n        ( \"\" , [] , [] ) [ Str \"A\" ] ( \"file:///c:/tmp/a.txt\" , \"\" )\n    , Space\n    , Link\n        ( \"\" , [] , [] ) [ Str \"B\" ] ( \"file:///e:/b.txt\" , \"\" )\n    , Space\n    , Link\n        ( \"\" , [] , [] ) [ Str \"C\" ] ( \"file:///abs.txt\" , \"\" )\n    , Space\n    , Link ( \"\" , [] , [] ) [ Str \"D\" ] ( \"x:y\" , \"\" )\n    ]\n]\n",
    ),
    (
        "org_ref_citations",
        "See cite:&smith2020,jones-2019. and citep:lee, citeyear:kim_ (citet*:&ng).\n",
        "[ Para\n    [ Str \"See\"\n    , Space\n    , Cite\n        [ Citation\n            { citationId = \"smith2020\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = AuthorInText\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        , Citation\n            { citationId = \"jones-2019\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = AuthorInText\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ Str \"cite:&smith2020,jones-2019\" ]\n    , Str \".\"\n    , Space\n    , Str \"and\"\n    , Space\n    , Cite\n        [ Citation\n            { citationId = \"lee\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = NormalCitation\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ Str \"citep:lee\" ]\n    , Str \",\"\n    , Space\n    , Cite\n        [ Citation\n            { citationId = \"kim\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = SuppressAuthor\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ Str \"citeyear:kim\" ]\n    , Str \"_\"\n    , Space\n    , Str \"(\"\n    , Cite\n        [ Citation\n            { citationId = \"ng\"\n            , citationPrefix = []\n            , citationSuffix = []\n            , citationMode = AuthorInText\n            , citationNoteNum = 0\n            , citationHash = 0\n            }\n        ]\n        [ Str \"citet*:&ng\" ]\n    , Str \").\"\n    ]\n]\n",
    ),
    (
        "title_takes_identifier",
        "#+TITLE: Field\n#+TITLE: Notes\n* Field Notes\n* Field\n",
        "[ Header\n    1\n    ( \"field-notes-1\" , [] , [] )\n    [ Str \"Field\" , Space , Str \"Notes\" ]\n, Header 1 ( \"field\" , [] , [] ) [ Str \"Field\" ]\n]\n",
    ),
    (
        "latex_math_environment_is_inline",
        "Energy\n\\begin{equation}\nE = mc^2\n\\end{equation}\nholds \\begin{align*}a\\end{align*}.\n\n\\begin{itemize}x\\end{itemize} and \\end{foo}.\n\n\\begin{gather}\n  a\n    b\n\\end{gather}\n",
        "[ Para\n    [ Str \"Energy\"\n    , SoftBreak\n    , RawInline\n        (Format \"latex\")\n        \"\\\\begin{equation}\\nE = mc^2\\n\\\\end{equation}\"\n    , SoftBreak\n    , Str \"holds\"\n    , Space\n    , RawInline (Format \"latex\") \"\\\\begin{align*}a\\\\end{align*}\"\n    , Str \".\"\n    ]\n, Para\n    [ Str \"\\\\begin{itemize}x\\\\end{itemize}\"\n    , Space\n    , Str \"and\"\n    , Space\n    , Str \"\\\\end{foo}.\"\n    ]\n, Para\n    [ RawInline\n        (Format \"latex\")\n        \"\\\\begin{gather}\\n  a\\n    b\\n\\\\end{gather}\"\n    ]\n]\n",
    ),
];

pub(super) const WRITER: &[(&str, &str, &[&str], &str, &str)] = &[
    (
        "smart_quotes_option",
        "org+smart_quotes-special_strings",
        &["-s"],
        "[Para [Quoted DoubleQuote [Str \"It’s\"], Space, Str \"–\", Space, Str \"ok\"]]",
        "#+options: ':t\n#+options: -:nil\n\n\"It’s\" – ok\n",
    ),
    (
        "note_stays_on_the_line",
        "org",
        &[],
        "[Para [Str \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\", Space, Note [Para [Str \"b\"]], Space, Str \"c\"]]",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA [fn:1]\nc\n\n[fn:1] b\n",
    ),
    (
        "item_starts_with_block",
        "org",
        &[],
        "[BulletList [[CodeBlock (\"\",[],[]) \"x\"], [Plain [Str \"c\"]], [Plain [Str \"d\"], BulletList [[Para [Str \"e\"]]]], [Plain [Str \"f\"]]]]",
        "- \n  #+begin_example\n  x\n  #+end_example\n\n- c\n\n- d\n  - e\n\n- f\n",
    ),
    (
        "tags_fill_the_columns",
        "org",
        &["--columns=78"],
        "[Header 1 (\"\",[],[]) [Str \"Notes\", Space, Span (\"\",[\"tag\"],[(\"tag-name\",\"a\")]) [SmallCaps [Str \"a\"]], Str \" \", Span (\"\",[\"tag\"],[(\"tag-name\",\"b\")]) [SmallCaps [Str \"b\"]]]]",
        "* Notes                                                                  :a:b:\n",
    ),
    (
        "citation_suffixes",
        "org",
        &[],
        "[Para [Cite [Citation {citationId = \"a\", citationPrefix = [], citationSuffix = [Str \"p.\", Space, Str \"4\"], citationMode = AuthorInText, citationNoteNum = 0, citationHash = 0}, Citation {citationId = \"b\", citationPrefix = [], citationSuffix = [Str \",\", Space, Str \"chap.\", Space, Str \"2\"], citationMode = NormalCitation, citationNoteNum = 0, citationHash = 0}, Citation {citationId = \"c\", citationPrefix = [], citationSuffix = [Str \"and\", Space, Str \"more\"], citationMode = NormalCitation, citationNoteNum = 0, citationHash = 0}] []]]",
        "[cite/t:@a p. 4; @b chap. 2; @c , and more]\n",
    ),
    (
        "jupyter_cells",
        "org",
        &[],
        "[Div (\"\",[\"cell\",\"code\"],[(\"execution_count\",\"1\")]) [CodeBlock (\"\",[\"r\"],[]) \"1 + 1\", Div (\"\",[\"output\",\"execute_result\"],[]) [CodeBlock (\"\",[],[]) \"2\\n\\n3\"]], Div (\"\",[\"cell\",\"code\"],[]) [CodeBlock (\"\",[\"python\"],[]) \"x\", Div (\"\",[\"output\",\"stream\"],[]) [CodeBlock (\"\",[],[]) \"out\"]]]",
        "#+begin_src jupyter-R\n1 + 1\n#+end_src\n\n#+RESULTS:\n: 2\n: 3\n#+begin_src jupyter-python\nx\n#+end_src\n\n#+begin_example\nout\n#+end_example\n",
    ),
    (
        "blocks_after_plain_text",
        "org",
        &[],
        "[Plain [Str \"a\"], Table (\"\",[],[]) (Caption Nothing []) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"x\"]]]]] (TableFoot (\"\",[],[]) []), Plain [Str \"b\"], Div (\"\",[\"note\"],[]) [Para [Str \"n\"]], Plain [Str \"c\"], Div (\"i\",[],[]) [Plain [Str \"d\"]]]",
        "a\n| x |\n\nb\n\n#+begin_note\nn\n#+end_note\n\nc\n\n<<i>>\nd\n",
    ),
    (
        "heading_keeps_the_spaces_at_its_ends",
        "org",
        &[],
        "[Header 1 (\"h\",[],[]) [Space,Str \"x\"],Header 1 (\"\",[],[]) [SoftBreak,SoftBreak,Str \"x\"],Header 1 (\"\",[],[]) [Str \"x\",SoftBreak],Header 1 (\"\",[],[]) [Str \"x\",Space,SoftBreak],Header 1 (\"\",[],[]) [Str \"x\",SoftBreak,Space],Header 1 (\"\",[],[]) [Str \"x\",Space,Space,Str \"y\"],Header 1 (\"h2\",[],[]) [Str \"x\",LineBreak]]",
        "*  x\n:PROPERTIES:\n:CUSTOM_ID: h\n:END:\n*   x\n* x \n* x  \n* x \n* x  y\n* x\\\\\n:PROPERTIES:\n:CUSTOM_ID: h2\n:END:\n",
    ),
    (
        "verse_line_keeps_the_spaces_at_its_ends",
        "org",
        &[],
        "[LineBlock [[Space,Str \"x\"],[Str \"x\",Space],[SoftBreak,Str \"y\"],[LineBreak,Str \"z\"],[Str \"w\",LineBreak],[Str \"b\"]]]",
        "#+begin_verse\n   x\n  x \n   y\n  \\\\\n  z\n  w\\\\\n  b\n#+end_verse\n",
    ),
    (
        "table_cell_width_counts_the_spaces_at_its_ends",
        "org",
        &[],
        "[Table (\"\",[],[]) (Caption Nothing []) [(AlignDefault,ColWidthDefault),(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) [Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Space,Str \"x\"]],Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"y\",SoftBreak]]]]) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Para [Str \"a\",Space]],Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"b\"]]]]] (TableFoot (\"\",[],[]) [])]",
        "| x  | y  |\n|----+----|\n| a  | b  |\n",
    ),
    (
        "heading_keeps_a_soft_break_at_its_start_under_wrap_preserve",
        "org",
        &["--wrap=preserve"],
        "[Header 1 (\"\",[],[]) [SoftBreak,Str \"a\",SoftBreak,Str \"b\"],Header 2 (\"\",[],[]) [Space,SoftBreak,Str \"c\"],Header 1 (\"\",[],[]) [SoftBreak,Space,Str \"d\"],Header 1 (\"\",[],[]) [Str \"e\",Space,SoftBreak,Str \"f\"],Header 1 (\"\",[],[]) [Str \"g\",SoftBreak],Header 1 (\"h\",[],[]) [SoftBreak,Str \"i\"],Header 1 (\"\",[],[]) [SoftBreak]]",
        "* \na\nb\n**  \nc\n* \n d\n* e \nf\n* g\n* \ni\n:PROPERTIES:\n:CUSTOM_ID: h\n:END:\n* \n",
    ),
    (
        "heading_tags_follow_the_widest_title_line_under_wrap_preserve",
        "org",
        &["--wrap=preserve"],
        "[Header 1 (\"\",[],[]) [Str \"a\",SoftBreak,Str \"bbbbb\",Space,Span (\"\",[\"tag\"],[(\"tag-name\",\"t\")]) [SmallCaps [Str \"t\"]]],Header 1 (\"\",[],[]) [SoftBreak,Str \"c\",Space,Span (\"\",[\"tag\"],[(\"tag-name\",\"t\")]) [SmallCaps [Str \"t\"]]]]",
        "* a\nbbbbb                                                                :t:\n* \nc                                                                   :t:\n",
    ),
];

/// Each group holds native input and the exact result of `pandoc.write` in a
/// Lua script. The command line adds a line end, so its output does not show
/// whether the writer ends with one.
pub(super) const WRITER_LUA: &[(&str, &[(&str, &str)])] = &[
    (
        "link_text",
        &[
            (
                "[Para [Link (\"\",[],[]) [Space] (\"http://x.org\",\"\")]]",
                "[[http://x.org][ ]]\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [Space,Str \"a\",Space] (\"http://x.org\",\"\")]]",
                "[[http://x.org][ a ]]\n",
            ),
            (
                "[Para [Str \"x\",Space,Link (\"\",[],[]) [Space,Str \"a\",Space] (\"http://x.org\",\"\"),Space,Str \"y\"]]",
                "x [[http://x.org][ a ]] y\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [Space,Space] (\"http://x.org\",\"\")]]",
                "[[http://x.org][  ]]\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [Str \"http://x.org\",Space] (\"http://x.org\",\"\")]]",
                "[[http://x.org][http://x.org ]]\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Plain [Space]]) [Para [Str \"a\"]]]",
                "#+caption: \na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Para [Str \"a\"],Para [Str \"b\"]]) [Para [Str \"a\"]]]",
                "#+caption: a\\\\\nb\na\n",
            ),
            ("[BulletList [[DefinitionList []],[]]]", "- \n\n- \n"),
            (
                "[BulletList [[DefinitionList []],[Plain [Str \"a\"]]]]",
                "- \n\n- a\n",
            ),
            (
                "[BulletList [[BulletList []],[Plain [Str \"a\"]]]]",
                "- \n\n- a\n",
            ),
            (
                "[BulletList [[OrderedList (1,Decimal,Period) []],[Plain [Str \"a\"]]]]",
                "- \n\n- a\n",
            ),
            (
                "[BulletList [[DefinitionList [([Str \"x\"],[])]],[Plain [Str \"a\"]]]]",
                "- \n  - x :: \n\n- a\n",
            ),
            (
                "[BulletList [[DefinitionList [([Str \"x\"],[[]])]],[Plain [Str \"a\"]]]]",
                "- \n  - x :: \n\n- a\n",
            ),
            (
                "[BulletList [[DefinitionList [([Str \"x\"],[[Plain [Str \"z\"]]])]],[Plain [Str \"a\"]]]]",
                "- \n  - x :: z\n\n- a\n",
            ),
            (
                "[BulletList [[BulletList [[]]],[Plain [Str \"a\"]]]]",
                "- \n  - \n\n- a\n",
            ),
        ],
    ),
    (
        "link_text_spaces",
        &[
            (
                "[Para [Link (\"\",[],[]) [Emph [Space,Str \"a\"],Space,Space,Str \"b\",SoftBreak] (\"http://x.org\",\"\")]]",
                "[[http://x.org][/ a/  b ]]\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [Space,LineBreak,Space] (\"http://x.org\",\"\")]]",
                "[[http://x.org][ \\\\\n ]]\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [Space,Str \"http://x.org\"] (\"http://x.org\",\"\")]]",
                "[[http://x.org][ http://x.org]]\n",
            ),
            (
                "[Para [Link (\"\",[],[]) [SoftBreak,Str \"x\",SoftBreak,SoftBreak,Str \"y\"] (\"http://x.org\",\"\")]]",
                "[[http://x.org][ x  y]]\n",
            ),
        ],
    ),
    (
        "captions_and_empty_tables",
        &[
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Plain []]) [Para [Str \"a\"]]]",
                "#+caption: \na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Plain [],Plain []]) [Para [Str \"a\"]]]",
                "#+caption: \\\\\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [BulletList [[Plain [Str \"x\"]],[Plain [Str \"y\"]]]]) [Para [Str \"a\"]]]",
                "#+caption: xy\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [BlockQuote [Plain [Str \"x\"]],Plain [Str \"x\",SoftBreak,Str \"y\",LineBreak,Str \"z\"]]) [Para [Str \"a\"]]]",
                "#+caption: x\\\\\nx y\\\\\nz\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [CodeBlock (\"\",[],[]) \"x\\ny\"]) [Para [Str \"a\"]]]",
                "#+caption: =x\ny=\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [HorizontalRule]) [Para [Str \"a\"]]]",
                "#+caption: \na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [DefinitionList [([Str \"x\"],[[Plain [Str \"z\"]],[Plain [Str \"w\"]]])]]) [Para [Str \"a\"]]]",
                "#+caption: x: zw\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [LineBlock [[Str \"x\"],[Str \"y\"]]]) [Para [Str \"a\"]]]",
                "#+caption: x\\\\\ny\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Header 1 (\"\",[],[]) [Str \"h\"],RawBlock (Format \"org\") \"zz\"]) [Para [Str \"a\"]]]",
                "#+caption: h\\\\\nzz\na\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Plain [Str \"a\"],Plain []]) [Para [Str \"a\"]]]",
                "#+caption: a\\\\\na\n",
            ),
            (
                "[Table (\"\",[],[]) (Caption Nothing [Para [Str \"a\"],Para [Str \"b\"]]) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [] (TableFoot (\"\",[],[]) [])]",
                "#+caption: a\\\\\nb\n",
            ),
            (
                "[Table (\"\",[],[]) (Caption Nothing []) [] (TableHead (\"\",[],[]) []) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) []]] (TableFoot (\"\",[],[]) [])]",
                "|  |\n",
            ),
            (
                "[Table (\"\",[],[]) (Caption Nothing []) [] (TableHead (\"\",[],[]) []) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) [],Row (\"\",[],[]) []]] (TableFoot (\"\",[],[]) [])]",
                "|  |\n|  |\n",
            ),
            (
                "[Figure (\"\",[],[]) (Caption Nothing [Table (\"\",[],[]) (Caption Nothing []) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"q\"]]]]] (TableFoot (\"\",[],[]) [])]) [Para [Str \"a\"]]]",
                "#+caption: q\na\n",
            ),
            (
                "[Table (\"\",[],[]) (Caption Nothing [HorizontalRule]) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [] (TableFoot (\"\",[],[]) [])]",
                "",
            ),
            (
                "[Table (\"\",[],[]) (Caption Nothing [Plain [],Plain []]) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [] (TableFoot (\"\",[],[]) [])]",
                "#+caption: \\\\\n",
            ),
        ],
    ),
    (
        "empty_list_items",
        &[
            ("[OrderedList (1,Decimal,OneParen) [[Para []]]]", "1)\n"),
            ("[OrderedList (1,Decimal,OneParen) [[Plain []]]]", "1)\n"),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [],Plain [Str \"a\"]],[Plain []],[]]]",
                "1) a\n2)\n3) \n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [Space]]]]",
                "1)\n",
            ),
            (
                "[OrderedList (3,Decimal,OneParen) [[Plain []]]]",
                "3) [@3]\n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [RawInline (Format \"x\") \"a\"]]]]",
                "1)\n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain []],[Plain [Str \"x\"]]]]",
                "1)\n2) x\n",
            ),
        ],
    ),
    (
        "list_item_first_blocks",
        &[
            ("[BulletList [[Plain [],Plain [Str \"a\"]]]]", "- a\n"),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [RawInline (Format \"x\") \"a\"],Plain [Str \"a\"]]]]",
                "1) a\n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [],CodeBlock (\"\",[],[]) \"x\"]]]",
                "1) #+begin_example\n   x\n   #+end_example\n",
            ),
            (
                "[OrderedList (3,Decimal,OneParen) [[Plain [],Plain [Str \"x\"]]]]",
                "3) [@3] x\n",
            ),
            (
                "[OrderedList (3,Decimal,OneParen) [[Plain [],BulletList [[Plain [Str \"x\"]]]]]]",
                "3) [@3] - x\n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [Str \"\\9744\"],Plain [Str \"x\"]]]]",
                "1) ☐\n   x\n",
            ),
        ],
    ),
    (
        "checkboxes",
        &[
            (
                "[BulletList [[Plain [Str \"\\9744\"],Plain [Str \"x\"]]]]",
                "- ☐\n  x\n",
            ),
            ("[BulletList [[Plain [Str \"\\9744\"]]]]", "- ☐\n"),
            (
                "[BulletList [[Plain [Str \"\\9744\",SoftBreak,Str \"a\"]]]]",
                "- ☐ a\n",
            ),
            ("[BulletList [[Para [Str \"\\9744\"]]]]", "- ☐\n"),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [Str \"\\9744\"]]]]",
                "1) ☐\n",
            ),
            (
                "[OrderedList (1,Decimal,OneParen) [[Plain [Str \"\\9746\",Str \"a\"]]]]",
                "1) ☒a\n",
            ),
            (
                "[BulletList [[Plain [Str \"\\9744\",Str \"a\"]]]]",
                "- ☐a\n",
            ),
            (
                "[BulletList [[Plain [Str \"\\9744\",Emph [Str \"a\"]]]]]",
                "- ☐/a/\n",
            ),
        ],
    ),
    (
        "code_languages_and_verses",
        &[
            (
                "[CodeBlock (\"\",[\"numberLines\",\"python\"],[]) \"x\"]",
                "#+begin_src numberLines -n\nx\n#+end_src\n",
            ),
            (
                "[CodeBlock (\"\",[\"numberLines\"],[(\"startFrom\",\"3\"),(\"a\",\"b\")]) \"x\"]",
                "#+begin_src numberLines -n 3 :a b\nx\n#+end_src\n",
            ),
            (
                "[CodeBlock (\"\",[\"continuedSourceBlock\"],[]) \"x\"]",
                "#+begin_src continuedSourceBlock\nx\n#+end_src\n",
            ),
            (
                "[CodeBlock (\"\",[\"numberLines\",\"continuedSourceBlock\"],[]) \"x\"]",
                "#+begin_src numberLines +n\nx\n#+end_src\n",
            ),
            (
                "[CodeBlock (\"\",[\"continuedSourceBlock\",\"numberLines\",\"python\"],[]) \"x\"]",
                "#+begin_src continuedSourceBlock +n\nx\n#+end_src\n",
            ),
            (
                "[CodeBlock (\"\",[\"example\"],[]) \"x\"]",
                "#+begin_example\nx\n#+end_example\n",
            ),
            (
                "[CodeBlock (\"\",[\"example\",\"python\"],[]) \"x\"]",
                "#+begin_src python\nx\n#+end_src\n",
            ),
            (
                "[Div (\"\",[\"cell\",\"code\"],[]) [CodeBlock (\"\",[\"numberLines\",\"python\"],[]) \"x\"]]",
                "#+begin_src jupyter-numberLines -n\nx\n#+end_src\n",
            ),
            (
                "[Div (\"\",[\"output\",\"execute_result\"],[(\"execution_count\",\"1\")]) [CodeBlock (\"\",[],[]) \"x\"]]",
                "#+RESULTS:\n: x",
            ),
            (
                "[Div (\"i\",[\"output\",\"execute_result\"],[]) [CodeBlock (\"\",[],[]) \"x\"]]",
                "#+RESULTS:\n: x",
            ),
            (
                "[Div (\"i\",[\"output\",\"execute_result\"],[]) [CodeBlock (\"q\",[\"a\"],[(\"k\",\"v\")]) \"\\n  x\\n\\ny\\n\\n\"]]",
                "#+RESULTS:\n:   x\n: y",
            ),
            (
                "[LineBlock [[Str \"a\"],[],[Span (\"\",[],[]) []],[Str \"b\"]]]",
                "#+begin_verse\n  a\n\n  b\n#+end_verse\n",
            ),
            (
                "[LineBlock [[Str \"a\"],[Span (\"\",[],[]) []]]]",
                "#+begin_verse\n  a\n#+end_verse\n",
            ),
            (
                "[LineBlock [[Str \"a\"],[Span (\"\",[],[]) []],[]]]",
                "#+begin_verse\n  a\n#+end_verse\n",
            ),
            (
                "[BulletList [[Plain [],Table (\"\",[],[]) (Caption Nothing [Plain [Str \"cap\"]]) [(AlignDefault,ColWidthDefault)] (TableHead (\"\",[],[]) []) [TableBody (\"\",[],[]) (RowHeadColumns 0) [] [Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"q\"]]],Row (\"\",[],[]) [Cell (\"\",[],[]) AlignDefault (RowSpan 1) (ColSpan 1) [Plain [Str \"q\"]]]]] (TableFoot (\"\",[],[]) []),Para [Str \"z\"]]]]",
                "- | q |\n  | q |\n  #+caption: cap\n\n  z\n",
            ),
        ],
    ),
    (
        "nested_empty_items",
        &[(
            "[OrderedList (3,Decimal,OneParen) [[Para []],[]]]",
            "3) [@3]\n\n4) \n",
        )],
    ),
    (
        "final_line_end_blocks",
        &[
            (
                "[RawBlock (Format \"org\") \"a\",RawBlock (Format \"foo\") \"b\"]",
                "a",
            ),
            ("[RawBlock (Format \"org\") \"a\",Plain []]", "a"),
            ("[Plain [Str \"x\"],RawBlock (Format \"org\") \"\"]", "x"),
            (
                "[RawBlock (Format \"org\") \"a\",Para [Str \"x\",Note [RawBlock (Format \"org\") \"a\"]]]",
                "a\nx[fn:1]\n\n[fn:1] a",
            ),
            (
                "[Plain [Note [RawBlock (Format \"org\") \"a\"]]]",
                "[fn:1]\n\n[fn:1] a",
            ),
            (
                "[Div (\"\",[\"output\",\"execute_result\"],[]) [CodeBlock (\"\",[],[]) \"\"]]",
                "#+RESULTS:",
            ),
            (
                "[Div (\"\",[\"cell\",\"code\"],[]) [CodeBlock (\"\",[\"r\"],[]) \"x\",Div (\"\",[\"output\",\"execute_result\"],[]) [CodeBlock (\"\",[],[]) \"x\"]]]",
                "#+begin_src jupyter-R\nx\n#+end_src\n\n#+RESULTS:\n: x",
            ),
            (
                "[Div (\"\",[\"drawer\",\"drawer\"],[]) [CodeBlock (\"\",[],[]) \"x\"],RawBlock (Format \"org\") \"a\"]",
                "#+begin_example\nx\n#+end_example\n\na",
            ),
        ],
    ),
    (
        "final_line_end_inlines",
        &[
            ("[Plain [Str \"x\"]]", "x"),
            ("[Plain [Str \"{z}\"]]", "{z}"),
            ("[Plain [Str \"xx\"]]", "xx"),
            ("[Plain [Str \"x\"],Plain [Str \"y\"]]", "x\ny"),
            ("[Plain [Emph [Str \"x\"]]]", "/x/"),
            ("[Plain [Str \"x\",Space,Str \"y\"]]", "x y"),
            ("[Para [Str \"a\"],Plain [Str \"{z}\"]]", "a\n\n{z}"),
            (
                "[Plain [Str \"x\",Note [Plain [Str \"y\"]]]]",
                "x[fn:1]\n\n[fn:1] y",
            ),
            (
                "[Para [Str \"x\",Note [Plain [Str \"y\"]]]]",
                "x[fn:1]\n\n[fn:1] y",
            ),
            ("[Plain [Code (\"\",[],[]) \"x\"]]", "=x="),
            ("[Plain [RawInline (Format \"org\") \"a\"]]", "a"),
            ("[Plain [Math InlineMath \"a\"]]", "\\(a\\)"),
            (
                "[Plain [Link (\"\",[],[]) [Str \"a\"] (\"u\",\"\")]]",
                "[[file:u][a]]",
            ),
            (
                "[Plain [Image (\"\",[],[]) [Str \"a\"] (\"u\",\"\")]]",
                "[[file:u]]",
            ),
            ("[Plain [Str \"x\",SoftBreak]]", "x"),
            ("[Plain [Str \"x\",Space]]", "x"),
            ("[Plain [Str \"x\",Emph [LineBreak]]]", "x/\\\\\n/"),
            ("[Plain [Math DisplayMath \"x\"]]", "\\[x\\]"),
            (
                "[Div (\"\",[\"drawer\",\"a\"],[]) [Plain [Str \"x\"]]]",
                ":a:\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"\",[\"drawer\",\"drawer\"],[]) [Plain [Str \"x\"]]]",
                "x\n",
            ),
            (
                "[Div (\"\",[\"b\",\"drawer\",\"c\"],[]) [Plain [Str \"x\"]]]",
                ":b:\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"\",[\"b\",\"c\",\"drawer\"],[]) [Plain [Str \"x\"]]]",
                ":b:\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"z\",[\"drawer\",\"drawer\"],[(\"a\",\"b\")]) [Plain [Str \"x\"]]]",
                "<<z>>\nx\n",
            ),
            (
                "[Div (\"z\",[\"b\",\"drawer\"],[(\"a\",\"b\")]) [Plain [Str \"x\"]]]",
                ":b:\n:a: b\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"z\",[\"b\",\"drawer\"],[(\"a\",\"b\")]) []]",
                ":b:\n:a: b\n\n:END:\n",
            ),
        ],
    ),
    (
        "div_classes",
        &[
            (
                "[Div (\"\",[\"drawer\",\"note\"],[(\"a\",\"b\"),(\"c\",\"\")]) [Plain [Str \"x\"]]]",
                ":note:\n:a: b\n:c:\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"\",[\"note\",\"drawer\"],[(\"a\",\"b\"),(\"c\",\"d e\")]) [Plain [Str \"x\"]]]",
                ":note:\n:a: b\n:c: d e\n\nx\n\n:END:\n",
            ),
            (
                "[Div (\"\",[\"note\",\"b\"],[(\"a\",\"b\"),(\"c\",\"d e\")]) [Plain [Str \"x\"]]]",
                "#+attr_html: :class b :a b :c d e\n#+begin_note\nx\n#+end_note\n",
            ),
            (
                "[Para [Str \"p\"],Div (\"\",[\"drawer\",\"x\"],[]) [Plain [Str \"x\"]],Para [Str \"p\"]]",
                "p\n\n:x:\n\nx\n\n:END:\n\np\n",
            ),
            (
                "[Plain [Str \"p\"],Div (\"\",[\"drawer\",\"x\"],[]) [Plain [Str \"x\"]],Plain [Str \"p\"]]",
                "p\n:x:\n\nx\n\n:END:\n\np",
            ),
            (
                "[Plain [Str \"p\"],Div (\"\",[\"drawer\"],[]) [Plain [Str \"x\"]],Plain [Str \"p\"]]",
                "p\n\nx\n\np",
            ),
            (
                "[Div (\"i\",[\"b\",\"note\"],[]) [Plain [Str \"x\"]]]",
                "#+name: i\n#+attr_html: :class b\n#+begin_note\nx\n#+end_note\n",
            ),
        ],
    ),
    (
        "block_classes",
        &[
            (
                "[Div (\"\",[\"note\",\"tip\"],[(\"a\",\"b\"),(\"c\",\"\")]) [Plain [Str \"x\"]]]",
                "#+attr_html: :class tip :a b :c \n#+begin_note\nx\n#+end_note\n",
            ),
            (
                "[Div (\"\",[\"note\",\"note\"],[]) [Plain [Str \"x\"]]]",
                "#+attr_html: :class note\n#+begin_note\nx\n#+end_note\n",
            ),
            (
                "[Div (\"\",[\"x\",\"note\",\"z\",\"tip\",\"y\"],[(\"class\",\"q\")]) [Plain [Str \"x\"]]]",
                "#+attr_html: :class x z y tip :class q\n#+begin_note\nx\n#+end_note\n",
            ),
            (
                "[Div (\"\",[\"x\",\"NOTE\",\"z\"],[]) [Div (\"\",[\"title\"],[]) [Plain [Str \"x\"]],Para [Str \"y\"]]]",
                "#+attr_html: :class x z\n#+begin_NOTE\n\nx\n\ny\n#+end_NOTE\n",
            ),
            (
                "[Div (\"\",[\"x\",\"note\",\"z\"],[]) [Div (\"\",[\"title\"],[]) [Plain [Str \"x\"]],Para [Str \"y\"]]]",
                "#+attr_html: :class x z\n#+begin_note\ny\n#+end_note\n",
            ),
            (
                "[Div (\"\",[\"center\",\"z\"],[]) [Div (\"\",[\"title\"],[]) [Plain [Str \"x\"]],Para [Str \"y\"]]]",
                "#+attr_html: :class z\n#+begin_center\n\nx\n\ny\n#+end_center\n",
            ),
            (
                "[Div (\"\",[\"quote\",\"z\"],[]) [Para [Str \"y\"]]]",
                "#+attr_html: :class z\n#+begin_quote\ny\n#+end_quote\n",
            ),
        ],
    ),
];
