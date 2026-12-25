use super::*;

/// A cell parser that splits words into `Str` and `Space` (or `SoftBreak` at a newline).
struct WordParser;

impl CellParser for WordParser {
    fn inlines(&mut self, text: &str) -> Vec<Inline> {
        let mut out = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if index > 0 {
                out.push(Inline::SoftBreak);
            }
            for (word_index, word) in line.split_whitespace().enumerate() {
                if word_index > 0 {
                    out.push(Inline::Space);
                }
                out.push(Inline::Str(word.into()));
            }
        }
        out
    }

    fn blocks(&mut self, text: &str) -> Vec<Block> {
        text.split("\n\n")
            .filter(|chunk| !chunk.trim_matches(SPACE).is_empty())
            .map(|chunk| Block::Para(self.inlines(chunk.trim_matches(SPACE))))
            .collect()
    }

    fn attributes(&mut self, text: &str) -> Option<Attr> {
        let inner = text.strip_prefix('{')?.strip_suffix('}')?;
        let mut attr = Attr::default();
        for word in inner.split_whitespace() {
            if let Some(id) = word.strip_prefix('#') {
                attr.id = id.into();
            } else if let Some(class) = word.strip_prefix('.') {
                attr.classes.push(class.into());
            } else {
                let (key, value) = word.split_once('=')?;
                if key.is_empty() || value.is_empty() {
                    return None;
                }
                attr.attributes.push((key.into(), value.into()));
            }
        }
        Some(attr)
    }

    fn split_pipes_slow(
        &mut self,
        line: &str,
        extensions: Extensions,
        out: &mut SmallBuf<(usize, usize)>,
    ) -> bool {
        super::split_pipes_slow(line, extensions, self, out)
    }

    fn join_pipe_pi<'a>(
        &mut self,
        line: &str,
        next_line: &mut dyn FnMut(usize) -> Option<&'a str>,
        scanned_pi_end: &mut bool,
    ) -> PipePiJoin {
        super::join_pipe_pi(line, next_line, scanned_pi_end, self)
    }
}

fn options() -> TableOptions {
    TableOptions {
        extensions: Extensions::from_list(&[
            Extension::SimpleTables,
            Extension::RawHtml,
            Extension::MultilineTables,
            Extension::GridTables,
            Extension::PipeTables,
            Extension::TableCaptions,
            Extension::TableAttributes,
        ]),
        columns: 72,
    }
}

fn inline_text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Str(text) => text.to_string(),
            Inline::Space => " ".to_string(),
            Inline::SoftBreak => "/".to_string(),
            _ => "<other>".to_string(),
        })
        .collect()
}

fn block_text(block: &Block) -> String {
    match block {
        Block::Plain(inlines) => inline_text(inlines),
        Block::Para(inlines) => format!("P:{}", inline_text(inlines)),
        _ => "<block>".to_string(),
    }
}

fn rows_text(rows: &[Row]) -> String {
    rows.iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| {
                    let mut text: Vec<String> = cell.content.iter().map(block_text).collect();
                    let mut text = std::mem::take(&mut text).join(" ~ ");
                    if cell.row_span != 1 || cell.col_span != 1 {
                        text.push_str(&format!("{{{},{}}}", cell.row_span, cell.col_span));
                    }
                    text
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Summarizes a table in the same format as the oracle script.
fn summary(block: &Block) -> String {
    let Block::Table(table) = block else {
        return "not a table".to_string();
    };
    let cols = table
        .col_specs
        .iter()
        .map(|spec| {
            let align = match spec.align {
                Alignment::AlignLeft => "L",
                Alignment::AlignRight => "R",
                Alignment::AlignCenter => "C",
                Alignment::AlignDefault => "D",
            };
            let width = match spec.width {
                ColWidth::ColWidth(width) => format!("{width:?}"),
                ColWidth::ColWidthDefault => "D".to_string(),
            };
            format!("{align}:{width}")
        })
        .collect::<Vec<_>>()
        .join(",");
    let bodies = table
        .bodies
        .iter()
        .map(|body| rows_text(&body.body))
        .collect::<Vec<_>>()
        .join(";");
    let caption = table
        .caption
        .long
        .iter()
        .map(block_text)
        .collect::<Vec<_>>()
        .join(" ~ ");
    let attr = format!(
        "{}{}",
        table.attr.id,
        table
            .attr
            .classes
            .iter()
            .map(|class| format!(".{class}"))
            .collect::<String>()
    );
    format!(
        "cols={cols} head=[{}] body=[{bodies}] foot=[{}] cap=[{caption}] attr=[{attr}]",
        rows_text(&table.head.rows),
        rows_text(&table.foot.rows)
    )
}

/// The input, then the oracle summary and the line count, or None when Pandoc gives no table.
/// The summaries come from `pandoc -f markdown -t json`.
type Case = (&'static str, &'static str, Option<(&'static str, usize)>);

/// The test cases.
const CASES: &[Case] = &[
    (
        "simple_basic",
        r#"a   b
--- ---
1   2"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "simple_alignment_from_header",
        r#"Right  Left   Center
-----  ----  --------
    1  1        1"#,
        Some((
            "cols=D:D,D:D,C:D head=[Right|Left|Center] body=[1|1|1] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "simple_caption_before",
        r#"Table: Caption first.

a   b
--- ---
1   2"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|2] foot=[] cap=[Caption first.] attr=[]",
            5,
        )),
    ),
    (
        "simple_caption_after",
        r#"a   b
--- ---
1   2


: Colon caption.

next"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|2] foot=[] cap=[Colon caption.] attr=[]",
            7,
        )),
    ),
    (
        "simple_empty_cell",
        r#"a   b
--- ---
1
    2"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|;|2] foot=[] cap=[] attr=[]",
            4,
        )),
    ),
    (
        "simple_ends_at_blank",
        r#"a   b
--- ---
1   2

Paragraph."#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            4,
        )),
    ),
    (
        "simple_headerless",
        r#"--- ---
1   2
--- ---"#,
        Some(("cols=L:D,L:D head=[] body=[1|2] foot=[] cap=[] attr=[]", 3)),
    ),
    (
        "simple_text_wider_than_column",
        r#"a   b
--- ---
long text 2"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[long|text 2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "simple_footer_then_text",
        r#"a   b
--- ---
1   2
--- ---
x"#,
        Some((
            "cols=L:D,L:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            4,
        )),
    ),
    (
        "simple_indented_dashes",
        r#"a  b
  --- ---
  1   2"#,
        Some((
            "cols=C:D,D:D head=[b|] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "simple_wide_characters",
        r#"日本  b
----- ---
日本  2"#,
        Some((
            "cols=L:D,L:D head=[日本|b] body=[日本|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "simple_headerless_needs_footer",
        r#"--- ---
1   2
3   4"#,
        None,
    ),
    (
        "simple_needs_rows",
        r#"a   b
--- ---

x"#,
        None,
    ),
    (
        "multiline_basic",
        r#"----------- -----------
Head 1      Head 2
----------- -----------
cell one    cell two
continued

second row  x
----------- -----------"#,
        Some((
            "cols=L:0.16666666666666666,L:0.16666666666666666 head=[Head 1|Head 2] body=[cell one/continued|cell two;second row|x] foot=[] cap=[] attr=[]",
            8,
        )),
    ),
    (
        "multiline_relative_widths",
        r#"---------------------------- ----
Wide column                  N
---------------------------- ----
text                         1
---------------------------- ----"#,
        Some((
            "cols=L:0.4027777777777778,L:0.06944444444444445 head=[Wide column|N] body=[text|1] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "multiline_caption_attributes",
        r#"----- -----
a     b
----- -----
1     2
----- -----

Table: Cap. {#tbl:x}"#,
        Some((
            "cols=L:0.08333333333333333,L:0.08333333333333333 head=[a|b] body=[1|2] foot=[] cap=[Cap.] attr=[tbl:x]",
            7,
        )),
    ),
    (
        "multiline_last_column_widened",
        r#"-----   --  -----
a       b   c
-----   --  -----
1       2   3
-----   --  -----"#,
        Some((
            "cols=L:0.1111111111111111,L:0.05555555555555555,L:0.08333333333333333 head=[a|b|c] body=[1|2|3] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "multiline_last_column_copy",
        r#"-----   -----
a       b
-----   -----
1       2
-----   -----"#,
        Some((
            "cols=L:0.1111111111111111,L:0.1111111111111111 head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "multiline_wider_than_columns",
        r#"------------------------------------------------ ------------------------------------
a b
------------------------------------------------ ------------------------------------
1 2
------------------------------------------------ ------------------------------------"#,
        Some((
            "cols=L:0.5697674418604651,D:0.43023255813953487 head=[a b|] body=[1 2|] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "multiline_center_alignment",
        r#"-----  -----
 a     b
 c
-----  -----
1     2

-----  -----"#,
        Some((
            "cols=C:0.09722222222222222,L:0.09722222222222222 head=[a/c|b] body=[1 2|] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "multiline_headless",
        r#"----- -----
1     2

3     4
----- -----"#,
        Some((
            "cols=L:0.08333333333333333,L:0.08333333333333333 head=[] body=[1|2;3|4] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "multiline_headless_one_row_is_simple",
        r#"----- -----
1     2
3     4
----- -----"#,
        Some((
            "cols=L:D,L:D head=[] body=[1|2;3|4] foot=[] cap=[] attr=[]",
            4,
        )),
    ),
    (
        "multiline_one_row_no_blank",
        r#"-----------
a     b
----- -----
1     2
-----------"#,
        Some((
            "cols=L:0.08333333333333333,L:0.08333333333333333 head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_basic",
        r#"+---+---+
| a | b |
+===+===+
| 1 | 2 |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_headerless",
        r#"+---+---+
| 1 | 2 |
+---+---+
| 3 | 4 |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[1|2;3|4] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_col_span",
        r#"+---+---+
| a | b |
+===+===+
| spans |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a|b] body=[spans{1,2}] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_block_content",
        r#"+---------------+
| Head          |
+===============+
| Para one.     |
|               |
| Para two.     |
+---------------+"#,
        Some((
            "cols=D:0.2222222222222222 head=[P:Head] body=[P:Para one. ~ P:Para two.] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_row_spans",
        r#"+---------------------+----------+
| Fruit               | Plum     |
+=============+=======+==========+
|             | low   | 3 kg     |
| Harvest     +-------+----------+
| 2024        | mid   | 7 kg     |
|             +-------+----------+
|             | top   | 12 kg    |
+-------------+-------+----------+"#,
        Some((
            "cols=D:0.19444444444444445,D:0.1111111111111111,D:0.1527777777777778 head=[Fruit{1,2}|Plum] body=[Harvest/2024{3,1}|low|3 kg;mid|7 kg;top|12 kg] foot=[] cap=[] attr=[]",
            9,
        )),
    ),
    (
        "grid_multi_row_header",
        r#"+---------------------+-----------------------+
| Station             | Rainfall 2001-2010    |
|                     | in millimetres        |
|                     +-------+-------+-------+
|                     | low   | avg   | high  |
+=====================+=======+=======+=======+
| Lowlands            | 12.5  | N/A   | 90.1  |
+---------------------+-------+-------+-------+"#,
        Some((
            "cols=D:0.3055555555555556,D:0.1111111111111111,D:0.1111111111111111,D:0.1111111111111111 head=[Station{2,1}|Rainfall 2001-2010/in millimetres{1,3};low|avg|high] body=[Lowlands|12.5|N/A|90.1] foot=[] cap=[] attr=[]",
            8,
        )),
    ),
    (
        "grid_foot",
        r#"+-----+-----+
| F   | P   |
+=====+=====+
| B   | 1   |
+-----+-----+
| O   | 2   |
+=====+=====+
| Sum | 3   |
+=====+=====+"#,
        Some((
            "cols=D:0.08333333333333333,D:0.08333333333333333 head=[F|P] body=[B|1;O|2] foot=[Sum|3] cap=[] attr=[]",
            9,
        )),
    ),
    (
        "grid_foot_without_head",
        r#"+---+
| a |
+---+
| b |
+===+
| c |
+===+"#,
        Some((
            "cols=D:0.05555555555555555 head=[a;b] body=[] foot=[c] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_head_only",
        r#"+---+
| a |
+---+
| b |
+===+"#,
        Some((
            "cols=D:0.05555555555555555 head=[a;b] body=[] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_middle_separators",
        r#"+---+
| a |
+===+
| b |
+===+
| c |
+---+
| d |
+---+"#,
        Some((
            "cols=D:0.05555555555555555 head=[a] body=[b;c;d] foot=[] cap=[] attr=[]",
            9,
        )),
    ),
    (
        "grid_alignments",
        r#"+-----+-----+------+
| R   | L   | C    |
+====:+:====+:====:+
| 1   | 2   | 3    |
+-----+-----+------+"#,
        Some((
            "cols=R:0.08333333333333333,L:0.08333333333333333,C:0.09722222222222222 head=[R|L|C] body=[1|2|3] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_headerless_alignments",
        r#"+-----:+:-----+:----:+
| R    | L    | C    |
+------+------+------+"#,
        Some((
            "cols=R:0.09722222222222222,L:0.09722222222222222,C:0.09722222222222222 head=[] body=[R|L|C] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "grid_unicode_width",
        r#"+------+------+
| 日本 | ab   |
+======+======+
| é    | 😀   |
+------+------+"#,
        Some((
            "cols=D:0.09722222222222222,D:0.09722222222222222 head=[日本|ab] body=[é|😀] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_broken_right_border",
        r#"+---+---+
| a   b
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a b{1,2}] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "grid_header_span",
        r#"+---+---+
| a | b |
+=======+
| 1 | 2 |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a | b{1,2}] body=[1 | 2{1,2}] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_empty_cells",
        r#"+---+---+
|   |   |
+===+===+
|   | x |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[|x] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_wider_than_columns",
        r#"+------------------------------------------------------------+------------------------------+
| a                                                          | b                            |
+------------------------------------------------------------+------------------------------+"#,
        Some((
            "cols=D:0.6630434782608695,D:0.33695652173913043 head=[] body=[a|b] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "grid_no_closing_border",
        r#"+---+
| a |"#,
        None,
    ),
    (
        "grid_caption_after",
        r#"+---+
| a |
+---+

Table: After."#,
        Some((
            "cols=D:0.05555555555555555 head=[] body=[a] foot=[] cap=[After.] attr=[]",
            5,
        )),
    ),
    (
        "grid_then_text",
        r#"+---+
| a |
+---+
text"#,
        Some((
            "cols=D:0.05555555555555555 head=[] body=[a] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_basic",
        r#"| a | b |
|---|---|
| 1 | 2 |"#,
        Some((
            "cols=D:D,D:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_alignments",
        r#"| l | c | r | d |
|:--|:-:|--:|---|
| 1 | 2 | 3 | 4 |"#,
        Some((
            "cols=L:D,C:D,R:D,D:D head=[l|c|r|d] body=[1|2|3|4] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_header_only",
        r#"| a | b |
|---|---|"#,
        Some(("cols=D:D,D:D head=[a|b] body=[] foot=[] cap=[] attr=[]", 2)),
    ),
    (
        "pipe_uneven_cells",
        r#"| a | b | c |
|---|---|---|
| 1 |
| 1 | 2 | 3 | 4 |"#,
        Some((
            "cols=D:D,D:D,D:D head=[a|b|c] body=[1||;1|2|3] foot=[] cap=[] attr=[]",
            4,
        )),
    ),
    (
        "pipe_long_row_relative_widths",
        r#"| a | b |
|---|---------------------------------------------------------------------------|
| short | this is a much longer cell that should make the table use relative widths when long |"#,
        Some((
            "cols=D:0.038461538461538464,D:0.9615384615384616 head=[a|b] body=[short|this is a much longer cell that should make the table use relative widths when long] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_line_of_72_keeps_default_widths",
        r#"| a | b |
|---|---|
| 1 | yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy |"#,
        Some((
            "cols=D:D,D:D head=[a|b] body=[1|yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_line_of_73_gives_widths",
        r#"| a | b |
|:-|---|
| 1 | yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy |"#,
        Some((
            "cols=L:0.4,D:0.6 head=[a|b] body=[1|yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_cjk_row_display_width_gives_widths",
        r#"| a | b |
|---|---|
| 1 | 链接工作树链接工作树链接工作树链接工作树链接工作树链接工作树链接工作树 |"#,
        Some((
            "cols=D:0.5,D:0.5 head=[a|b] body=[1|链接工作树链接工作树链接工作树链接工作树链接工作树链接工作树链接工作树] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_no_leading_pipe",
        r#"a | b
--|--
1 | 2"#,
        Some((
            "cols=D:D,D:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_orgtbl_separator",
        r#"| a | b |
|-----+-----|
| 1 | 2 |"#,
        Some((
            "cols=D:D,D:D head=[a|b] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_empty_cells",
        r#"| a |  |
|---|--|
|   | 1 |"#,
        Some(("cols=D:D,D:D head=[a|] body=[|1] foot=[] cap=[] attr=[]", 3)),
    ),
    (
        "pipe_double_leading_pipe",
        r#"| a | b |
|---|---|
|| x |"#,
        Some((
            "cols=D:D,D:D head=[a|b] body=[|x] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_link_is_split",
        r#"| [a|b](u) | c |
|---|---|
| 1 | 2 |"#,
        Some((
            "cols=D:D,D:D head=[[a|b](u)] body=[1|2] foot=[] cap=[] attr=[]",
            3,
        )),
    ),
    (
        "pipe_row_needs_pipe",
        r#"| a |
|---|
1
two | three"#,
        Some(("cols=D:D head=[a] body=[] foot=[] cap=[] attr=[]", 2)),
    ),
    (
        "pipe_header_needs_pipe",
        r#"a
|-
1"#,
        None,
    ),
    (
        "pipe_caption_attributes",
        r#"| a |
|---|
| 1 |

: Caption {#tbl .wide}"#,
        Some((
            "cols=D:D head=[a] body=[1] foot=[] cap=[Caption] attr=[tbl.wide]",
            5,
        )),
    ),
    (
        "pipe_caption_directly_after",
        r#"| a |
|---|
| 1 |
: cap
more"#,
        Some((
            "cols=D:D head=[a] body=[1] foot=[] cap=[cap/more] attr=[]",
            5,
        )),
    ),
    (
        "caption_attributes_only",
        r#"| a |
|---|
| 1 |

: {#id}"#,
        Some(("cols=D:D head=[a] body=[1] foot=[] cap=[] attr=[id]", 5)),
    ),
    (
        "caption_invalid_attributes",
        r#"| a |
|---|
| 1 |

: cap {.a b c=}"#,
        Some((
            "cols=D:D head=[a] body=[1] foot=[] cap=[cap {.a b c=}] attr=[]",
            5,
        )),
    ),
    (
        "caption_before_wins",
        r#"Table: before

| a |
|---|
| 1 |

Table: after"#,
        Some(("cols=D:D head=[a] body=[1] foot=[] cap=[before] attr=[]", 6)),
    ),
    (
        "caption_before_needs_blank",
        r#"Table: cap
| a |
|---|
| 1 |"#,
        None,
    ),
    (
        "caption_lowercase",
        r#"| a |
|---|
| 1 |

table: lower"#,
        Some(("cols=D:D head=[a] body=[1] foot=[] cap=[lower] attr=[]", 5)),
    ),
    (
        "grid_colon_line_is_cell_text",
        r#"+---+---+
| a | b |
+---:---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b/---:---/c | d{2,2};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_partial_border_open_column",
        r#"+---+---+
| a | b |
+---+   +
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[P:a|P:b ~ P:d{2,1};P:c] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_partial_border_letter",
        r#"+---+---+
| a | b |
+---+-x-+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a|b/-x-/d{2,1};c] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_top_border_without_column_corner",
        r#"+-------+
| a | b |
+---+---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b{1,2};c|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_partial_border_letter_left",
        r#"+---+---+
| a | b |
+-x-+---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a/-x-/c{2,1}|b;d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_partial_border_three_columns",
        r#"+---+---+---+
| a | b | c |
+---+---+   +
| d | e | f |
+---+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555,D:0.05555555555555555 head=[] body=[P:a|P:b|P:c ~ P:f{2,1};P:d|P:e] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_colon_line_before_head_separator",
        r#"+---+---+
| a | b |
+---:---+
| c | d |
+===+===+
| e | f |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a | b/---:---/c | d{2,2};] body=[e|f] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_equals_colon_line_is_cell_text",
        r#"+---+---+
| a | b |
+===:===+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b/===:===/c | d{2,2};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_inner_colons_are_cell_text",
        r#"+---+---+
| a | b |
+--:+:--+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a/--:/c{2,1}|b/:--/d{2,1};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_plus_inside_cell_adds_row",
        r#"+---+---+
| a | b |
|   +   |
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[P:a ~ P:c{2,1}|P:b ~ P:d{2,1};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_plus_at_edges_adds_row",
        r#"+---+---+
| a | b |
+ x   y +
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b/x y/c | d{2,2};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_plus_at_right_edge_adds_row",
        r#"+---+---+
| a | b |
| x   y +
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b/x y/c | d{2,2};] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_head_separator_alignment",
        r#"+:--+---+
| a | b |
+:==+===+
| c | d |
+---+---+"#,
        Some((
            "cols=L:0.05555555555555555,D:0.05555555555555555 head=[a|b] body=[c|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_colon_in_body_border_is_cell_text",
        r#"+---+---+
| a | b |
+:--+---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a/:--/c{2,1}|b;d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_bottom_corner_adds_column",
        r#"+---+---+
| a | b |
+--++---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.041666666666666664,D:0.013888888888888888,D:0.05555555555555555 head=[] body=[a{1,2}|b;c{1,2}|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_full_rule_without_corner",
        r#"+---+---+
| a | b |
+-------+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b{1,2};c | d{1,2}] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_two_colon_lines",
        r#"+---+---+
| a | b |
+---:---+
| c | d |
+---:---+
| e | f |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a | b/---:---/c | d/---:---/e | f{3,2};;] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_top_border_inner_colon",
        r#"+-:-+---+
| a | b |
+---+---+"#,
        None,
    ),
    (
        "grid_top_border_alignment",
        r#"+:--+--:+
| a | b |
+---+---+
| c | d |
+---+---+"#,
        Some((
            "cols=L:0.05555555555555555,R:0.05555555555555555 head=[] body=[a|b;c|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_head_separator_both_colons",
        r#"+---+---+
| a | b |
+:=:+===+
| c | d |
+---+---+"#,
        Some((
            "cols=C:0.05555555555555555,D:0.05555555555555555 head=[a|b] body=[c|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_colon_bottom_border_leaves_hole",
        r#"+---+---+
| a | b |
+---+---+
| c | d |
+:--+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a|b;|d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_foot_separator_with_colon",
        r#"+---+---+
| a | b |
+===+===+
| c | d |
+===+===+
| e | f |
+:==+===+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a|b] body=[c|d] foot=[e|f] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_equals_bottom_border",
        r#"+---+---+
| a | b |
+---+---+
| c | d |
+===+===+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[a|b;c|d] body=[] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_mixed_rule_is_cell_text",
        r#"+---+---+
| a | b |
+=-=+---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a/=-=/c{2,1}|b;d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_colon_equals_dash_rule_is_cell_text",
        r#"+---+---+
| a | b |
+:=:+---+
| c | d |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a/:=:/c{2,1}|b;d] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_colon_line_merges_rows",
        r#"+---+---+
| a | b |
+---+---+
| c | d |
+:--+---+
| e | f |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a|b;c/:--/e{2,1}|d;f] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
    (
        "grid_missing_cell_is_empty",
        r#"+---+---+---+
| a | b | c |
+---+---+---+
| d | e |
+---+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a|b|c;d|e|] foot=[] cap=[] attr=[]",
            5,
        )),
    ),
    (
        "grid_open_cell_spans_rows",
        r#"+---+---+
| a | b |
+---+---+
| c |   |
+---+   +
| e | f |
+---+---+"#,
        Some((
            "cols=D:0.05555555555555555,D:0.05555555555555555 head=[] body=[a|b;c|f{2,1};e] foot=[] cap=[] attr=[]",
            7,
        )),
    ),
];

#[test]
fn matches_the_oracle() {
    let mut failures = Vec::new();
    for (name, input, expected) in CASES {
        let lines: Vec<&str> = input.lines().collect();
        let got = parse_table(&lines, &options(), &mut WordParser)
            .map(|(block, used)| (summary(&block), used));
        let expected = expected.map(|(text, used)| (text.to_string(), used));
        if got != expected {
            failures.push(format!(
                "{name}:\n  got      {got:?}\n  expected {expected:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn extensions_turn_kinds_off() {
    let pipe = ["| a |", "|---|", "| 1 |"];
    let mut off = options();
    off.extensions.disable(Extension::PipeTables);
    assert!(parse_table(&pipe, &off, &mut WordParser).is_none());
    let grid = ["+---+", "| a |", "+---+"];
    let mut off = options();
    off.extensions.disable(Extension::GridTables);
    assert!(parse_table(&grid, &off, &mut WordParser).is_none());
}

#[test]
fn caption_extensions() {
    let lines = ["| a |", "|---|", "| 1 |", "", ": Caption {#tbl}"];
    let mut no_captions = options();
    no_captions.extensions.disable(Extension::TableCaptions);
    let (block, used) =
        parse_table(&lines, &no_captions, &mut WordParser).unwrap_or((Block::HorizontalRule, 0));
    assert_eq!(used, 4);
    assert!(summary(&block).ends_with("cap=[] attr=[]"));
    let mut no_attributes = options();
    no_attributes.extensions.disable(Extension::TableAttributes);
    let (block, used) =
        parse_table(&lines, &no_attributes, &mut WordParser).unwrap_or((Block::HorizontalRule, 0));
    assert_eq!(used, 5);
    assert!(summary(&block).ends_with("cap=[Caption {#tbl}] attr=[]"));
}

#[test]
fn grid_cell_text_keeps_indentation_after_one_space() {
    struct Recorder(Vec<String>);
    impl CellParser for Recorder {
        fn inlines(&mut self, _: &str) -> Vec<Inline> {
            Vec::new()
        }
        fn blocks(&mut self, text: &str) -> Vec<Block> {
            self.0.push(text.to_string());
            Vec::new()
        }
        fn attributes(&mut self, _: &str) -> Option<Attr> {
            None
        }
    }
    let mut recorder = Recorder(Vec::new());
    let lines = ["+--------+", "|     x  |", "+--------+", "|x     |"];
    let lines2 = ["+------+", "|x     |", "|  y   |", "+------+"];
    assert!(parse_table(&lines, &options(), &mut recorder).is_some());
    assert!(parse_table(&lines2, &options(), &mut recorder).is_some());
    assert_eq!(recorder.0, vec!["    x".to_string(), "x\n  y".to_string()]);
}

#[test]
fn pipe_table_inner_scans_abort_immediately_on_expired_deadline() {
    struct BudgetParser {
        remaining: usize,
        checks: usize,
    }
    impl CellParser for BudgetParser {
        fn inlines(&mut self, _: &str) -> Vec<Inline> {
            Vec::new()
        }
        fn blocks(&mut self, _: &str) -> Vec<Block> {
            Vec::new()
        }
        fn attributes(&mut self, _: &str) -> Option<Attr> {
            None
        }
        fn can_read(&mut self) -> bool {
            self.checks += 1;
            if self.remaining == 0 {
                return false;
            }
            self.remaining -= 1;
            true
        }
        fn split_pipes_slow(
            &mut self,
            line: &str,
            extensions: Extensions,
            out: &mut SmallBuf<(usize, usize)>,
        ) -> bool {
            super::split_pipes_slow(line, extensions, self, out)
        }
        fn join_pipe_pi<'a>(
            &mut self,
            line: &str,
            next_line: &mut dyn FnMut(usize) -> Option<&'a str>,
            scanned_pi_end: &mut bool,
        ) -> PipePiJoin {
            super::join_pipe_pi(line, next_line, scanned_pi_end, self)
        }
    }

    // 1. Long HTML processing-instruction `>` scan aborts when deadline expires mid-scan.
    let pi_line = format!("| <?a{}> |", "x".repeat(4096));
    let mut out = SmallBuf::new((0, 0));
    let mut parser = BudgetParser {
        remaining: 2,
        checks: 0,
    };
    let mut raw_html_ext = Extensions::empty();
    raw_html_ext.enable(Extension::RawHtml);
    assert!(!split_pipes(&pi_line, raw_html_ext, &mut parser, &mut out));
    assert_eq!(parser.checks, 3);

    // 2. Long closing-backtick scan aborts when deadline expires mid-scan.
    let backtick_line = format!("| `{}` |", "x".repeat(4096));
    let mut parser = BudgetParser {
        remaining: 2,
        checks: 0,
    };
    assert!(!split_pipes(
        &backtick_line,
        raw_html_ext,
        &mut parser,
        &mut out
    ));
    assert_eq!(parser.checks, 3);

    // 3. Long opening-backtick run aborts when deadline expires mid-run.
    let run_line = format!("| {} |", "`".repeat(4096));
    let mut parser = BudgetParser {
        remaining: 2,
        checks: 0,
    };
    assert!(!split_pipes(&run_line, raw_html_ext, &mut parser, &mut out));
    assert_eq!(parser.checks, 3);

    // 4. Long pipe-table separator line aborts cleanly when deadline expires mid-scan.
    let sep_line = format!("|{}|", "-".repeat(4096));
    let mut parser = BudgetParser {
        remaining: 2,
        checks: 0,
    };
    assert!(pipe_separator(&sep_line, &mut parser).is_none());
    assert_eq!(parser.checks, 3);

    // 5. Multiline processing-instruction scan aborts cleanly when deadline expires mid-scan.
    let mut opts = options();
    opts.extensions.enable(Extension::RawHtml);
    let long_continuation = "x".repeat(4096);
    let pi_table_lines = vec![
        "| a |".to_string(),
        "| - |".to_string(),
        "| <?pi start".to_string(),
        long_continuation,
        "end ?> |".to_string(),
    ];
    // Header + separator + row check + rsplit_once_pi + tail `>` check consume a small
    // fixed number of checks before entering the 4096-byte continuation line.
    let mut parser = BudgetParser {
        remaining: 7,
        checks: 0,
    };
    assert!(pipe_table(&pi_table_lines, &opts, &mut parser).is_none());
    assert_eq!(parser.checks, 8);
}

#[test]
fn grid_table_scan_stops_inside_the_trace() {
    /// Counts the stop checks and the cell parses. After `allowed` checks,
    /// each check fails.
    struct StopParser {
        allowed: usize,
        checks: usize,
        cell_parses: usize,
    }
    impl CellParser for StopParser {
        fn inlines(&mut self, _: &str) -> Vec<Inline> {
            Vec::new()
        }
        fn blocks(&mut self, _: &str) -> Vec<Block> {
            self.cell_parses += 1;
            Vec::new()
        }
        fn attributes(&mut self, _: &str) -> Option<Attr> {
            None
        }
        fn can_read(&mut self) -> bool {
            self.checks += 1;
            self.checks <= self.allowed
        }
    }

    let columns = 5000;
    let border = format!("+{}", "-+".repeat(columns));
    let row = format!("|{}", "a|".repeat(columns));
    let rule = format!("+{}", "=+".repeat(columns));
    let lines = [&border, &row, &rule, &row, &border];
    let characters: usize = lines.iter().map(|line| line.len() + 1).sum();

    // The index reads each character twice, one check for each 64 units.
    let index_checks = 2 * characters / 64 + 2;
    let mut probe = StopParser {
        allowed: usize::MAX,
        checks: 0,
        cell_parses: 0,
    };
    // A full parse: the checks before the first cell parse are the checks
    // of the index and of the trace.
    let trace_checks = {
        struct Until<'a>(&'a mut StopParser, Option<usize>);
        impl CellParser for Until<'_> {
            fn inlines(&mut self, text: &str) -> Vec<Inline> {
                self.0.inlines(text)
            }
            fn blocks(&mut self, text: &str) -> Vec<Block> {
                self.1.get_or_insert(self.0.checks);
                self.0.blocks(text)
            }
            fn attributes(&mut self, text: &str) -> Option<Attr> {
                self.0.attributes(text)
            }
            fn can_read(&mut self) -> bool {
                self.0.can_read()
            }
        }
        let mut until = Until(&mut probe, None);
        assert!(grid_table(&lines, &options(), &mut until).is_some());
        until.1.unwrap_or(0)
    };
    assert!(
        trace_checks > index_checks + 100,
        "the trace makes too few checks: {trace_checks} after {index_checks}"
    );

    // Stop in the middle of the trace: after the index, before the first
    // cell parse.
    let allowed = (index_checks + trace_checks) / 2;
    let mut stopped = StopParser {
        allowed,
        checks: 0,
        cell_parses: 0,
    };
    assert!(grid_table(&lines, &options(), &mut stopped).is_none());
    assert_eq!(
        stopped.checks,
        allowed + 1,
        "the scan continued after the stop"
    );
    assert_eq!(stopped.cell_parses, 0, "the stop came after the trace");
}
