use super::*;

// ── pagination probes ──────────────────────────────────────────────

fn page_with(rendered: &Rendered, needle: &str) -> Option<usize> {
    rendered.pages.iter().position(|page| page.contains(needle))
}

fn orphan_doc() -> Vec<Block> {
    let mut blocks: Vec<Block> = (1..=14).map(|i| para(&format!("FILL{i:02}"))).collect();
    let long = (1..=30)
        .map(|i| format!("M{i:02} alpha beta gamma delta epsilon zeta eta theta iota kappa."))
        .collect::<Vec<_>>()
        .join(" ");
    blocks.push(para(&long));
    blocks
}

fn orphan_rule(rendered: &Rendered) -> String {
    let moved = !rendered.page(0).contains("M01") && rendered.page(1).contains("M01");
    let widows = rendered.pages.len() >= 3 && rendered.page(2).contains("M24");
    if moved && widows {
        "moved-widows".into()
    } else if moved {
        "moved".into()
    } else if rendered.page(0).contains("M01") {
        "splits-first-page".into()
    } else {
        "unknown".into()
    }
}

fn avoid_before_doc() -> Vec<Block> {
    let mut blocks: Vec<Block> = (1..=12).map(|i| para(&format!("F{i}"))).collect();
    blocks.push(para("BlockA"));
    blocks.push(Block::div(
        Attr::new("", vec!["keep".into()], vec![]),
        vec![para("BlockB")],
    ));
    blocks
}

fn break_before_avoid(rendered: &Rendered) -> String {
    let page = |needle| page_with(rendered, needle);
    match (page("F12"), page("BlockA"), page("BlockB")) {
        (Some(f), Some(a), Some(b)) if a == b && f < a => "kept".into(),
        (Some(_), Some(a), Some(b)) if a != b => "split".into(),
        (Some(_), Some(_), Some(_)) => "same-page".into(),
        _ => "unknown".into(),
    }
}

fn multiline_cell(prefix: &str, lines: usize) -> Cell {
    let mut inlines = Vec::new();
    for i in 1..=lines {
        if i > 1 {
            inlines.push(Inline::LineBreak);
        }
        inlines.push(Inline::Str(format!("{prefix}{i}").into()));
    }
    Cell {
        content: vec![Block::Para(inlines)],
        ..Cell::default()
    }
}

fn paged_table_doc() -> Vec<Block> {
    let header = Row {
        cells: vec![cell("COLH1"), cell("COLH2")],
        ..Row::default()
    };
    let rows = vec![
        Row {
            cells: vec![cell("RowA1"), cell("RowA2")],
            ..Row::default()
        },
        Row {
            cells: vec![multiline_cell("Tall", 12), cell("RightTall")],
            ..Row::default()
        },
        Row {
            cells: vec![cell("RowB1"), cell("RowB2")],
            ..Row::default()
        },
    ];
    vec![Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default(), ColSpec::default()],
        head: TableHead {
            rows: vec![header],
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: rows,
            ..TableBody::default()
        }],
        ..Table::default()
    }))]
}

fn table_row_pagination(rendered: &Rendered) -> String {
    let first = rendered.page(0);
    let second = rendered.page(1);
    if first.contains("Tall1") && !first.contains("Tall12") && second.contains("Tall12") {
        if second.contains("COLH1") {
            "split-repeat".into()
        } else {
            "split".into()
        }
    } else if !first.contains("Tall1")
        && second.contains("Tall1")
        && second.contains("Tall12")
        && second.contains("COLH1")
    {
        "whole-next-repeat".into()
    } else if first.contains("Tall1") && first.contains("Tall12") {
        "whole-first".into()
    } else {
        "unknown".into()
    }
}

fn flex_cards_doc(prefixes: &[&str], fillers: usize) -> Vec<Block> {
    let mut blocks: Vec<Block> = (1..=fillers).map(|i| para(&format!("Filler{i}"))).collect();
    let cards = prefixes
        .iter()
        .enumerate()
        .map(|(offset, prefix)| {
            let i = offset + 1;
            let inlines = vec![
                Inline::Str(format!("{prefix}{i:02}a").into()),
                Inline::LineBreak,
                Inline::Str(format!("{prefix}{i:02}b").into()),
            ];
            Block::div(
                Attr::new("", vec!["card".into()], vec![]),
                vec![Block::Para(inlines)],
            )
        })
        .collect();
    blocks.push(Block::div(
        Attr::new("", vec!["wrap".into()], vec![]),
        cards,
    ));
    blocks.push(para("AfterFlex"));
    blocks
}

fn flex_rows_across_pages(rendered: &Rendered) -> String {
    let first = rendered.page(0);
    let second = rendered.page(1);
    if first.contains("C01a")
        && !first.contains("C07a")
        && second.contains("C07a")
        && second.contains("AfterFlex")
    {
        "spans".into()
    } else if first.contains("C07a") {
        "single-page".into()
    } else {
        "unknown".into()
    }
}

fn flex_container_keep(rendered: &Rendered) -> String {
    let page = |needle| page_with(rendered, needle);
    match (
        page("Filler4"),
        page("C01a"),
        page("C04b"),
        page("AfterFlex"),
    ) {
        (Some(f), Some(c), Some(last), Some(after)) if f < c && c == last && c == after => {
            "kept".into()
        }
        (Some(f), Some(c), _, _) if f < c => "moved".into(),
        (Some(_), Some(_), _, _) => "same-page".into(),
        _ => "unknown".into(),
    }
}

fn flex_container_split(rendered: &Rendered) -> String {
    let page = |needle| page_with(rendered, needle);
    match (
        page("Filler4"),
        page("C01a"),
        page("C03a"),
        page("C04b"),
        page("AfterFlex"),
    ) {
        (Some(f), Some(a), Some(c), Some(last), Some(after))
            if f == a && c > a && c == last && c == after =>
        {
            "split".into()
        }
        (Some(f), Some(a), Some(c), _, _) if f < a && c > a => "split".into(),
        _ => "unknown".into(),
    }
}

fn text_x_with_cm(page: &str, needle: &str) -> Option<f64> {
    let mut offsets = vec![0.0f64];
    let mut found = None;
    for line in page.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("q ") {
            let mut x = offsets.last().copied().unwrap_or(0.0);
            if let Some(matrix) = rest.strip_prefix("1 0 0 1 ") {
                let parts: Vec<f64> = matrix
                    .split_whitespace()
                    .take(2)
                    .filter_map(|token| token.parse().ok())
                    .collect();
                if let [dx, 0.0] = parts[..] {
                    x += dx;
                }
            }
            offsets.push(x);
        } else if trimmed == "Q" && offsets.len() > 1 {
            offsets.pop();
        }
        if line.contains(needle)
            && let Some((before, _)) = line.split_once(" Td ")
        {
            let nums: Vec<f64> = before
                .split_whitespace()
                .rev()
                .take(2)
                .filter_map(|token| token.parse().ok())
                .collect();
            if let [_, x] = nums[..] {
                found = Some(offsets.last().copied().unwrap_or(0.0) + x);
            }
        }
    }
    found
}

fn multicol_cross_page(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let left = text_x_with_cm(page, "M01");
    let right = text_x_with_cm(page, "M12");
    if left.is_some_and(|x| x < 100.0)
        && right.is_some_and(|x| x > 100.0)
        && page.contains("M22")
        && !page.contains("M23")
        && rendered.page(1).contains("M23")
        && rendered.page(1).contains("AfterCols")
    {
        "columns-pages".into()
    } else {
        "unknown".into()
    }
}

fn multicol_keep_column(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let left = text_x_with_cm(page, "M01");
    let ks: Vec<Option<f64>> = (1..=5)
        .map(|i| text_x_with_cm(page, &format!("K{i}")))
        .collect();
    let all_right = ks.iter().all(|x| x.is_some_and(|x| x > 100.0));
    let one_column = ks
        .windows(2)
        .all(|pair| matches!(pair, [Some(a), Some(b)] if (a - b).abs() < 0.5));
    if left.is_some_and(|x| x < 100.0)
        && all_right
        && one_column
        && rendered.page(1).contains("M16")
    {
        "kept-column".into()
    } else {
        "unknown".into()
    }
}

fn margin_break_discard(rendered: &Rendered) -> String {
    match find_text_xy(rendered.page(1), "TopHeading") {
        Some((_, y)) if y > 350.0 => "discarded".into(),
        Some((_, y)) => format!("kept:{y:.1}"),
        None => "missing".into(),
    }
}

const PAGINATION_TABLE_CSS: &str = "@page { size: 300pt 200pt; margin: 20pt; } \
    body { margin: 0; font-size: 9pt; line-height: 1.2; } \
    table { width: 100%; } th, td { border: 1pt solid #000; padding: 2pt; font-size: 8pt; }";
const PAGINATION_TABLE_AUTO_CSS: &str = "@page { size: 300pt 200pt; margin: 20pt; } \
    body { margin: 0; font-size: 9pt; line-height: 1.2; } \
    table { width: 100%; } th, td { border: 1pt solid #000; padding: 2pt; font-size: 8pt; } \
    tr { break-inside: auto; }";
const PAGINATION_TABLE_AVOID_CSS: &str = "@page { size: 300pt 200pt; margin: 20pt; } \
    body { margin: 0; font-size: 9pt; line-height: 1.2; } \
    table { width: 100%; } th, td { border: 1pt solid #000; padding: 2pt; font-size: 8pt; } \
    tr { break-inside: avoid; }";

const PAGINATION_FLEX_CSS: &str = "@page { size: 300pt 150pt; margin: 20pt; } \
    body { margin: 0; font-size: 9pt; line-height: 1.2; } \
    .wrap { display: flex; flex-wrap: wrap; gap: 4pt; } \
    .card { flex: 0 0 120pt; border: 1pt solid #000; padding: 3pt; }";

fn pagination_probes() -> Vec<Probe> {
    vec![
        Probe {
            id: "pagination-orphans-widows",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                body { margin: 0; font-size: 10pt; } \
                p { margin: 0 0 6pt; line-height: 1.2; orphans: 10; widows: 10; }",
            blocks: orphan_doc,
            observe: orphan_rule,
            expected: "moved-widows",
        },
        Probe {
            id: "pagination-orphans-default",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                body { margin: 0; font-size: 10pt; } \
                p { margin: 0 0 6pt; line-height: 1.2; }",
            blocks: orphan_doc,
            observe: orphan_rule,
            expected: "splits-first-page",
        },
        Probe {
            id: "pagination-break-before-avoid",
            css: "@page { size: 300pt 250pt; margin: 20pt; } \
                body { margin: 0; font-size: 10pt; line-height: 1.2; } \
                p { margin: 0 0 4pt; } \
                .keep { break-before: avoid; }",
            blocks: avoid_before_doc,
            observe: break_before_avoid,
            expected: "kept",
        },
        Probe {
            id: "pagination-table-row-default",
            css: PAGINATION_TABLE_CSS,
            blocks: paged_table_doc,
            observe: table_row_pagination,
            expected: "whole-next-repeat",
        },
        Probe {
            id: "pagination-table-row-auto",
            css: PAGINATION_TABLE_AUTO_CSS,
            blocks: paged_table_doc,
            observe: table_row_pagination,
            expected: "split-repeat",
        },
        Probe {
            id: "pagination-table-row-avoid",
            css: PAGINATION_TABLE_AVOID_CSS,
            blocks: paged_table_doc,
            observe: table_row_pagination,
            expected: "whole-next-repeat",
        },
        Probe {
            id: "pagination-flex-rows",
            css: PAGINATION_FLEX_CSS,
            blocks: || flex_cards_doc(&["C"; 10], 0),
            observe: flex_rows_across_pages,
            expected: "spans",
        },
        Probe {
            id: "pagination-flex-container-keep",
            css: "@page { size: 300pt 150pt; margin: 20pt; } \
                body { margin: 0; font-size: 9pt; line-height: 1.2; } \
                p { margin: 0 0 3pt; } \
                .wrap { display: flex; flex-wrap: wrap; gap: 4pt; break-inside: avoid; } \
                .card { flex: 0 0 120pt; border: 1pt solid #000; padding: 3pt; }",
            blocks: || flex_cards_doc(&["C"; 4], 4),
            observe: flex_container_keep,
            expected: "kept",
        },
        Probe {
            id: "pagination-flex-container-auto",
            css: "@page { size: 300pt 150pt; margin: 20pt; } \
                body { margin: 0; font-size: 9pt; line-height: 1.2; } \
                p { margin: 0 0 3pt; } \
                .wrap { display: flex; flex-wrap: wrap; gap: 4pt; break-inside: auto; } \
                .card { flex: 0 0 120pt; border: 1pt solid #000; padding: 3pt; }",
            blocks: || flex_cards_doc(&["C"; 4], 4),
            observe: flex_container_split,
            expected: "split",
        },
        Probe {
            id: "pagination-multicol-cross-page",
            css: "@page { size: 300pt 200pt; margin: 20pt; } \
                body { margin: 0; font-size: 9pt; line-height: 1.2; } \
                p { margin: 0 0 3pt; } \
                .cols { column-count: 2; column-gap: 10pt; column-fill: auto; }",
            blocks: || {
                let items: Vec<Block> = (1..=30).map(|i| para(&format!("M{i:02}"))).collect();
                vec![
                    Block::div(Attr::new("", vec!["cols".into()], vec![]), items),
                    para("AfterCols"),
                ]
            },
            observe: multicol_cross_page,
            expected: "columns-pages",
        },
        Probe {
            id: "pagination-multicol-keep-column",
            css: "@page { size: 300pt 200pt; margin: 20pt; } \
                body { margin: 0; font-size: 9pt; line-height: 1.2; } \
                p { margin: 0 0 3pt; } \
                .cols { column-count: 2; column-gap: 10pt; column-fill: auto; } \
                .keep { break-inside: avoid; border: 1pt solid #000; }",
            blocks: || {
                let mut items: Vec<Block> = (1..=10).map(|i| para(&format!("M{i:02}"))).collect();
                let keep = (1..=5).map(|i| para(&format!("K{i}"))).collect();
                items.push(Block::div(Attr::new("", vec!["keep".into()], vec![]), keep));
                items.extend((11..=22).map(|i| para(&format!("M{i:02}"))));
                vec![
                    Block::div(Attr::new("", vec!["cols".into()], vec![]), items),
                    para("AfterCols"),
                ]
            },
            observe: multicol_keep_column,
            expected: "kept-column",
        },
        Probe {
            id: "pagination-margin-break-discard",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                body { margin: 0; font-size: 10pt; line-height: 1.2; } \
                h1 { margin-top: 60pt; break-before: page; margin-break: discard; }",
            blocks: || {
                vec![
                    para("PageOneBody"),
                    header(1, "", "TopHeading"),
                    para("AfterHeading"),
                ]
            },
            observe: margin_break_discard,
            expected: "discarded",
        },
    ]
}

#[test]
fn css_pagination_probes_match_the_recorded_boundaries() {
    let mut changed = Vec::new();
    for probe in pagination_probes() {
        let rendered = render(probe.css, (probe.blocks)());
        let got = (probe.observe)(&rendered);
        if got != probe.expected {
            changed.push(format!(
                "- {}: expected {}, got {}",
                probe.id, probe.expected, got
            ));
        }
    }
    assert!(
        changed.is_empty(),
        "CSS pagination probe boundaries changed:\n{}",
        changed.join("\n")
    );
}

#[test]
fn margin_break_is_reported_and_discards_the_page_top_margin() {
    let rendered = render_native(
        "@page { size: 300pt 420pt; margin: 30pt; } \
         body { margin: 0; font-size: 10pt; line-height: 1.2; } \
         h1 { margin-top: 60pt; break-before: page; margin-break: discard; }",
        vec![para("PageOneBody"), header(1, "", "TopHeading")],
        1,
    );
    assert_eq!(margin_break_discard(&rendered), "discarded");
}
