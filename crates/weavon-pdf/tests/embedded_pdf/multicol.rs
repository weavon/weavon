use super::footnotes::{Page, native_with, note, read_pages};
use super::*;

fn render(css: &str, blocks: Vec<Block>) -> Vec<Page> {
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let (pdf, ctx) = native_with(&document, &EmbeddedPdfOptions::default());
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    read_pages(&pdf, 72.0)
}

fn section(style: &str, children: Vec<Block>) -> Block {
    Block::div(
        Attr::new("", vec!["toc".into()], vec![("style".into(), style.into())]),
        children,
    )
}

fn items(n: usize) -> Vec<Block> {
    (1..=n).map(|i| para(&format!("Item {i}."))).collect()
}

#[test]
fn fills_each_page_in_order_and_balances_the_last() {
    let pages = render(
        ".toc { column-count: 2; column-gap: 8mm }",
        vec![
            header(1, "start", "Index"),
            para("Intro"),
            section("", items(240)),
            para("After"),
        ],
    );
    assert!(pages.len() >= 3);
    let right = 72.0 + (468.0 + 8.0 * 72.0 / 25.4) / 2.0;
    let mut next = 1;
    for (index, page) in pages.iter().enumerate() {
        let mut columns = [Vec::new(), Vec::new()];
        for item in page.texts.iter().filter(|t| t.text.starts_with("Item")) {
            assert_eq!(item.text.replace(' ', ""), format!("Item{next}."));
            next += 1;
            let column = usize::from(item.x > 300.0);
            assert!((item.x - [72.0, right][column]).abs() < 0.05, "{item:?}");
            assert!(column == 1 || columns[1].is_empty());
            columns[column].push(item.y);
        }
        let [left, right] = columns;
        assert!(
            !right.is_empty(),
            "page {} has {} left and {} right",
            index + 1,
            left.len(),
            right.len()
        );
        assert!((left[0] - right[0]).abs() < 0.05);
        if index == 0 {
            assert!(left[0] < page.find("Intro").unwrap().y - 11.0);
        } else {
            assert!(left[0] > 700.0);
        }
        for col in [&left, &right] {
            assert!(col.windows(2).all(|pair| pair[0] - pair[1] >= 11.0));
            if index + 1 < pages.len() {
                assert!(*col.last().unwrap() < 100.0);
            }
        }
        assert!(left.len().abs_diff(right.len()) <= 1, "{left:?} {right:?}");
        if index + 1 == pages.len() {
            let after = page.find("After").unwrap();
            assert!((after.x - 72.0).abs() < 0.05);
            assert!(after.y < left.last().unwrap().min(*right.last().unwrap()) - 11.0);
        }
    }
    assert_eq!(next, 241);
}

#[test]
fn inline_columns_balance_or_fill_sequentially_and_restore_width() {
    for (fill, counts) in [("balance", [4, 4, 4]), ("auto", [12, 0, 0])] {
        let style = format!("columns: 3; gap: 1em; column-fill: {fill}");
        let pages = render(
            "",
            vec![
                para("Intro"),
                columns_div(&[("style", &style)], items(12)),
                para(
                    "This sentence needs the full page width to fit on the same line as the final word.",
                ),
            ],
        );
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        let mut seen = [0; 3];
        let mut low = f64::INFINITY;
        for item in page.texts.iter().filter(|t| t.text.starts_with("Item")) {
            let col = ((item.x - 72.0) / (479.0 / 3.0)).round() as usize;
            assert!((item.x - 72.0 - col as f64 * 479.0 / 3.0).abs() < 0.05);
            seen[col] += 1;
            low = low.min(item.y);
        }
        assert_eq!(seen, counts);
        let tail = page
            .texts
            .iter()
            .find(|t| t.text.starts_with("This"))
            .unwrap();
        assert!(tail.y < low - 11.0 && (tail.x - 72.0).abs() < 0.05);
        assert!(tail.text.ends_with("word."), "{:?}", page.texts);
    }
}

#[test]
fn toc_leaders_and_target_pages_stay_in_their_columns() {
    let pages = render(
        ".toc { columns: 2 } .toc a::after { content: leader('.') target-counter(attr(href), page) } h1 { break-before: page }",
        vec![
            section(
                "",
                vec![
                    Block::Para(vec![link("#a", "Alpha")]),
                    Block::Para(vec![link("#b", "Beta")]),
                ],
            ),
            header(1, "a", "First"),
            header(1, "b", "Second"),
        ],
    );
    assert_eq!(pages.len(), 3);
    let page = &pages[0];
    for (label, number, left) in [("Alpha", "2", 72.0), ("Beta", "3", 317.0)] {
        let entry = page.find(label).unwrap();
        let digit = page.find(number).unwrap();
        assert!(
            (entry.x - left).abs() < 0.1 && (digit.x - left - 216.88).abs() < 0.2,
            "{:?}",
            page.texts
        );
        assert!((entry.y - digit.y).abs() < 0.1);
        assert!(
            page.texts
                .iter()
                .any(|t| t.text.contains('.') && t.x > entry.x && t.x < digit.x)
        );
    }
}

#[test]
fn explicit_tracks_win_and_inner_flows_leave_notes_at_page_width() {
    let children = vec![
        column_div(&[], items(6)),
        column_div(&[], vec![para("Parallel")]),
    ];
    let pages = render(
        ".columns { columns: 3 }",
        vec![
            columns_div(&[], children),
            section(
                "columns:2",
                vec![
                    section("columns:3", items(2)),
                    Block::Para(vec![Inline::Str("Call".into()), note("Footnote")]),
                    para("End"),
                ],
            ),
            para("Tail"),
        ],
    );
    let page = &pages[0];
    let first = page
        .texts
        .iter()
        .find(|t| t.text.starts_with("Item"))
        .unwrap();
    assert!((page.find("Parallel").unwrap().y - first.y).abs() < 0.1);
    assert!(page.find("End").unwrap().x > 300.0);
    assert!((page.find("Tail").unwrap().x - 72.0).abs() < 0.1);
    assert!(
        page.notes()
            .iter()
            .any(|t| t.text == "Footnote" && t.x < 130.0)
    );
}

#[test]
fn a_long_auto_section_resumes_below_its_full_left_column() {
    let pages = render(
        "",
        vec![
            section("columns: 2; column-fill: auto", items(33)),
            para("Resume"),
        ],
    );
    let first = &pages[0];
    let entries: Vec<_> = first
        .texts
        .iter()
        .filter(|t| t.text.starts_with("Item"))
        .collect();
    assert_eq!(entries.len(), 33);
    assert!(entries[28].x < 100.0 && entries[29].x > 300.0);
    assert!(pages.len() == 2 && pages[1].find("Resume").unwrap().x < 100.0);
}

#[test]
fn counts_are_bounded_by_the_sheet_and_the_available_width() {
    let pages = render("body {columns: 3; column-gap: 12pt}", items(65));
    assert_eq!(pages.len(), 1);
    assert!(pages[0].texts.iter().any(|t| (t.x - 392.0).abs() < 0.05));
    let pages = render("", vec![section("columns: 99; gap: 1rem", items(12))]);
    let entries: Vec<_> = pages[0]
        .texts
        .iter()
        .filter(|t| t.text.starts_with("Item"))
        .collect();
    assert_eq!(entries.len(), 12);
    for (i, pair) in entries.as_chunks::<2>().0.iter().enumerate() {
        assert!((pair[0].x - 72.0 - i as f64 * 479.0 / 6.0).abs() < 0.05);
        assert!((pair[1].x - pair[0].x).abs() < 0.05);
    }
}

#[test]
fn a_section_honours_the_page_limit() {
    let document = doc(&[], vec![section("columns: 2", items(240))]);
    let options = EmbeddedPdfOptions {
        max_pages: 1,
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&document, &options, &mut Context::pure()).unwrap_err();
    assert!(err.to_string().contains("more than 1 pages"), "{err}");
}

#[test]
fn a_rule_divides_the_gap_on_each_page() {
    let document = doc(
        &[],
        vec![section(
            "columns:2; column-gap: 18pt; column-rule: 2pt solid #3276af",
            items(80),
        )],
    );
    let (pdf, _) = native_with(&document, &EmbeddedPdfOptions::default());
    let streams = content_streams(&pdf);
    assert_eq!(streams.len(), 2);
    for stream in streams {
        let rects = page_space_rects(&stream);
        assert!(
            rects.iter().any(|[x, _, w, h]| (x - 305.0).abs() < 0.05
                && (w - 2.0).abs() < 0.05
                && *h > 100.0),
            "{rects:?}"
        );
    }
}

#[test]
fn a_narrow_page_reduces_the_count_and_caps_the_gap() {
    let pages = render(
        "@page { size: 240pt 400pt; margin: 72pt }",
        vec![section(
            "columns:6; gap:900px",
            vec![para("One"), para("Two")],
        )],
    );
    assert_eq!(pages.len(), 1);
    let left = pages[0].find("One").unwrap();
    let right = pages[0].find("Two").unwrap();
    assert!(
        (left.x - 72.0).abs() < 0.05
            && (right.x - 132.0).abs() < 0.05
            && (left.y - right.y).abs() < 0.05,
        "{left:?} {right:?}"
    );
}

#[test]
fn a_box_in_the_flow_reopens_and_a_nested_section_stacks() {
    let boxed = section(
        "border:1pt solid blue; padding:4pt",
        vec![section("columns: 3", items(40))],
    );
    let pages = render(
        "",
        vec![
            section("columns:2; column-fill:auto", vec![boxed]),
            para("After"),
        ],
    );
    let items: Vec<_> = pages[0]
        .texts
        .iter()
        .filter(|t| t.text.starts_with("Item"))
        .collect();
    assert_eq!(items.len(), 40);
    assert!(
        items
            .iter()
            .all(|t| (t.x - 76.0).abs() < 0.05 || (t.x - 321.0).abs() < 0.05)
    );
    assert!(items[39].x > 300.0);
    assert!(pages.last().unwrap().find("After").is_some());
}

#[test]
fn a_kept_pair_moves_to_the_next_column_together() {
    for pair in [
        vec![section(
            "break-inside:avoid",
            vec![para("First"), para("Second")],
        )],
        vec![
            section("break-after:avoid", vec![para("First")]),
            para("Second"),
        ],
    ] {
        let mut children = items(28);
        children.extend(pair);
        let pages = render("", vec![section("columns:2; column-fill:auto", children)]);
        let first = pages[0].find("First").unwrap();
        let second = pages[0].find("Second").unwrap();
        assert!(
            first.x > 300.0 && first.y > 700.0 && (first.x - second.x).abs() < 0.1,
            "{first:?} {second:?}"
        );
    }
}

const RED_RULE: &str = "column-rule: 2pt solid red";

/// The pages, and the red 2 pt rules of each page as `[x, y, width, height]`.
fn render_with_rules(css: &str, blocks: Vec<Block>) -> Vec<(Page, Vec<[f64; 4]>)> {
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let (pdf, _) = native_with(&document, &EmbeddedPdfOptions::default());
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    let rules = content_streams(&pdf).into_iter().map(|stream| {
        page_space_rects(&stream)
            .into_iter()
            .filter(|[_, _, w, h]| (w - 2.0).abs() < 0.05 && *h > 0.0)
            .collect()
    });
    read_pages(&pdf, 72.0).into_iter().zip(rules).collect()
}

fn labelled(label: &str, n: usize) -> Vec<Block> {
    (1..=n).map(|i| para(&format!("{label}{i}."))).collect()
}

fn place(pages: &[(Page, Vec<[f64; 4]>)], text: &str) -> (usize, f64, f64) {
    pages
        .iter()
        .enumerate()
        .find_map(|(page, (texts, _))| texts.find(text).map(|t| (page, t.x, t.y)))
        .unwrap_or_else(|| panic!("{text} is missing"))
}

/// Checks that each page has at most one rule for the gap of two columns, that
/// the rule stands between columns with text, and that it ends in the text area.
fn check_rules(pages: &[(Page, Vec<[f64; 4]>)]) {
    for (page, (texts, rules)) in pages.iter().enumerate() {
        assert!(rules.len() <= 1, "page {page} has the rules {rules:?}");
        for [x, y, _, h] in rules {
            let beside = |right: bool| {
                texts
                    .texts
                    .iter()
                    .any(|t| t.y > *y && t.y < y + h && (t.x > *x) == right)
            };
            assert!(*y > 71.9, "page {page} has the rule {rules:?}");
            assert!(beside(false) && beside(true), "page {page} {rules:?}");
        }
    }
}

/// Checks that no text goes under the bottom margin, except the page number.
fn check_margin(pages: &[(Page, Vec<[f64; 4]>)]) {
    for (index, (page, _)) in pages.iter().enumerate() {
        let number = (index + 1).to_string();
        let low = page.texts.iter().find(|t| t.y < 72.0 && t.text != number);
        assert!(low.is_none(), "page {index} {low:?}");
    }
}

#[test]
fn side_by_side_tracks_flow_together_through_the_columns() {
    let card = |label, n| section("flex: 1", labelled(label, n));
    let tracks = |label, n| column_div(&[], labelled(label, n));
    let flex = |style, n| section(style, vec![card("L", n), card("R", n)]);
    let row = |kind, n| match kind {
        "columns" => columns_div(&[], vec![tracks("L", n), tracks("R", n)]),
        "uneven" => columns_div(&[], vec![tracks("L", n), tracks("R", 12)]),
        "flex" => flex("display: flex", n),
        _ => flex("display: flex; border: 1pt solid blue", n),
    };
    for kind in ["columns", "uneven", "flex", "boxed flex"] {
        for (fill, n) in [("auto", 40), ("auto", 70), ("balance", 40), ("balance", 70)] {
            let case = format!("{kind} {fill} {n}");
            let style = format!("columns: 2; column-fill: {fill}; {RED_RULE}");
            let mut blocks = labelled("Before", 4);
            blocks.extend([section(&style, vec![row(kind, n)]), para("After")]);
            let pages = render_with_rules("", blocks);
            check_rules(&pages);
            let offset = place(&pages, "R1.").1 - place(&pages, "L1.").1;
            let mut columns = vec![[0usize; 2]; pages.len()];
            for i in 1..=n {
                let left = place(&pages, &format!("L{i}."));
                columns[left.0][usize::from(left.1 > 300.0)] += 1;
                if kind == "uneven" && i > 12 {
                    continue;
                }
                let right = place(&pages, &format!("R{i}."));
                assert_eq!(left.0, right.0, "{case} row {i}");
                assert!(
                    (left.2 - right.2).abs() < 0.05 && (right.1 - left.1 - offset).abs() < 0.05,
                    "{case} row {i} {left:?} {right:?}"
                );
            }
            let after = place(&pages, "After");
            let lowest = pages[after.0]
                .0
                .texts
                .iter()
                .filter(|t| t.text.starts_with(['L', 'R']))
                .map(|t| t.y)
                .fold(f64::INFINITY, f64::min);
            assert_eq!(after.0, usize::from((fill, n) != ("balance", 40)), "{case}");
            assert!((after.1 - 72.0).abs() < 0.05, "{case} {after:?}");
            assert!(after.2 < lowest - 11.0, "{case} {after:?} {lowest}");
            for ((_, rules), rows) in pages.iter().zip(&columns) {
                assert_eq!(rules.len(), usize::from(rows[1] > 0), "{case} {rules:?}");
            }
            if fill == "balance" {
                let [left, right] = columns[after.0];
                assert!(left.abs_diff(right) <= 2, "{case} {columns:?}");
            }
        }
    }
}

#[test]
fn rows_of_cards_stay_whole_and_share_one_rule() {
    for fill in ["auto", "balance"] {
        let rows = (1..=24).map(|row| {
            let card = |side| section("flex: 1", labelled(&format!("{side}{row}x"), 2));
            section("display: flex; gap: 6pt", vec![card("L"), card("R")])
        });
        let style = format!("columns: 2; column-fill: {fill}; {RED_RULE}");
        let pages = render_with_rules("", vec![section(&style, rows.collect()), para("After")]);
        check_rules(&pages);
        assert_eq!(pages[0].1.len(), 1, "{fill}");
        for row in 1..=24 {
            let [a, b, c, d] = ["L", "R"]
                .map(|side| [1, 2].map(|line| place(&pages, &format!("{side}{row}x{line}."))))
                .as_flattened()
                .try_into()
                .unwrap();
            assert!(
                (a.0, a.2) == (c.0, c.2) && (b.0, b.2) == (d.0, d.2),
                "{fill} {row}"
            );
            assert!(a.0 == b.0 && a.1 == b.1, "{fill} {row}");
            assert!((c.1 - a.1 - 114.5).abs() < 1.0, "{fill} {row} {a:?} {c:?}");
        }
    }
}

#[test]
fn a_section_near_the_page_end_starts_where_its_first_unit_fits() {
    let large = section("", vec![para("One"), para("Two")]);
    let kept = section("", vec![header(2, "", "One"), para("Two")]);
    let tail = section("", vec![header(2, "", "One"), section("", items(6))]);
    for (name, css, body) in [
        ("24pt", "font-size: 24pt", large.clone()),
        ("36pt", "font-size: 36pt", large),
        ("kept", "", kept),
        ("kept box", "", tail),
    ] {
        let css = format!(
            "h2 {{ break-after: avoid }} .toc .toc {{ {css} }} .flow {{ columns: 2; {RED_RULE} }}"
        );
        for before in 20..=31 {
            let mut blocks = labelled("Before", before);
            blocks.push(Block::div(
                Attr::new("", vec!["flow".into(), "toc".into()], vec![]),
                vec![body.clone()],
            ));
            blocks.push(para("After"));
            let pages = render_with_rules(&css, blocks);
            check_rules(&pages);
            let one = place(&pages, "One");
            assert!((one.1 - 72.0).abs() < 0.05, "{name} {before} {one:?}");
            check_margin(&pages);
        }
    }
}

#[test]
fn a_tall_unit_leaves_a_short_column_for_the_next_page() {
    for before in 20..=30 {
        for tall in [
            section("font-size: 60pt", vec![para("Tall")]),
            section("break-inside: avoid", {
                let mut kept = vec![para("Tall")];
                kept.extend(labelled("Kept", 20));
                kept
            }),
        ] {
            let mut blocks = labelled("Before", before);
            let children = vec![para("One"), tall, para("Two")];
            let style = format!("columns: 2; column-fill: auto; {RED_RULE}");
            blocks.push(section(&style, children));
            let pages = render_with_rules("", blocks);
            check_rules(&pages);
            check_margin(&pages);
        }
    }
}

#[test]
fn an_em_gap_follows_the_font_size_of_the_section() {
    for (style, left) in [
        ("font-size: 22pt; column-gap: 1em", 317.0),
        ("font-size: 22pt; gap: 1em", 317.0),
        ("font-size: 2em; column-gap: 1em", 317.0),
        ("font-size: 22pt; column-gap: 1rem", 311.5),
        ("column-gap: 1em", 311.5),
    ] {
        let style = format!("columns: 2; {style}");
        let pages = render("", vec![section(&style, vec![para("One"), para("Two")])]);
        let two = pages[0].find("Two").unwrap();
        assert!((two.x - left).abs() < 0.05, "{style} {two:?}");
    }
    let inner = section(
        "columns: 2; column-gap: 1em",
        vec![para("One"), para("Two")],
    );
    let pages = render("", vec![section("font-size: 22pt", vec![inner])]);
    assert!((pages[0].find("Two").unwrap().x - 317.0).abs() < 0.05);
}

#[test]
fn body_columns_take_the_rule_the_fill_and_the_gap_of_a_section() {
    let css = |fill: &str| format!("columns: 2; gap: 1em; {RED_RULE}; column-fill: {fill}");
    for (fill, counts) in [("balance", [6, 6]), ("auto", [12, 0])] {
        let body = render_with_rules(&format!("body {{ {} }}", css(fill)), items(12));
        let div = render_with_rules("", vec![section(&css(fill), items(12))]);
        let mut seen = [0; 2];
        for i in 1..=12 {
            let (page, x, y) = place(&body, &format!("Item {i}."));
            assert_eq!((page, x, y), place(&div, &format!("Item {i}.")), "{fill}");
            seen[usize::from(x > 300.0)] += 1;
        }
        assert_eq!(seen, counts, "{fill}");
        assert_eq!(body[0].1, div[0].1, "{fill}");
        assert_eq!(body[0].1.len(), usize::from(fill == "balance"));
    }
    let pages = render_with_rules(&format!("body {{ {} }}", css("auto")), items(100));
    assert_eq!(pages.len(), 2);
    check_rules(&pages);
    assert!(pages.iter().all(|(_, rules)| rules.len() == 1));
}

#[test]
fn a_table_row_leaves_a_short_column_for_the_next_page() {
    let row = |text: &str| vec![vec![para("Cell")], vec![para(text)]];
    let long = "Long text ".repeat(20);
    for before in 24..=28 {
        let table = table_of(row("Head"), vec![row(&long), row("Short"), row(&long)]);
        let mut blocks = labelled("Before", before);
        let style = format!("columns: 2; column-fill: auto; {RED_RULE}");
        blocks.push(section(&style, vec![table]));
        let pages = render_with_rules("", blocks);
        check_rules(&pages);
        check_margin(&pages);
    }
}

#[test]
fn a_box_around_balanced_tracks_ends_above_the_text_after_it() {
    let row = section(
        "display: flex; background: #dde",
        vec![
            section("flex: 1", labelled("L", 20)),
            section("flex: 1", labelled("R", 20)),
        ],
    );
    let blocks = vec![section("columns: 2", vec![row]), para("After")];
    let (pdf, _) = native_with(&doc(&[], blocks), &EmbeddedPdfOptions::default());
    let pages = read_pages(&pdf, 72.0);
    let after = pages[0].find("After").unwrap().y;
    let boxes: Vec<_> = page_space_rects(&content_streams(&pdf)[0])
        .into_iter()
        .filter(|[_, _, w, h]| *w > 200.0 && *h > 100.0)
        .collect();
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    assert!(
        boxes.iter().all(|[_, y, ..]| *y > after),
        "{boxes:?} {after}"
    );
}

#[test]
fn balanced_rule_and_following_text_end_at_the_longer_boxed_track() {
    let border = "border: 1pt solid blue";
    let mut failures = Vec::new();
    for (kind, n) in [("flex", 70), ("flex", 55), ("columns", 70)] {
        let left = labelled("L", n);
        let right = labelled("R", 10);
        let row = if kind == "flex" {
            section(
                &format!("display: flex; {border}"),
                vec![section("flex: 1", left), section("flex: 1", right)],
            )
        } else {
            columns_div(
                &[("style", border)],
                vec![column_div(&[], left), column_div(&[], right)],
            )
        };
        let style = format!("columns: 2; column-fill: balance; {RED_RULE}");
        let mut blocks = labelled("Pre", 4);
        blocks.extend([section(&style, vec![row]), para("After")]);
        let pages = render_with_rules("", blocks);
        check_rules(&pages);
        let (page, _, after) = place(&pages, "After");
        assert_eq!(page, 1);
        let (texts, rules) = &pages[page];
        assert_eq!(rules.len(), 1, "{kind} {n}");
        let bottom = rules[0][1];
        let lowest = texts
            .texts
            .iter()
            .filter(|t| t.text.starts_with('L'))
            .map(|t| t.y)
            .fold(f64::INFINITY, f64::min);
        if !(0.0..16.0).contains(&(lowest - bottom)) || !(11.0..30.0).contains(&(bottom - after)) {
            failures.push((kind, n, lowest, bottom, after));
        }
    }
    assert!(
        failures.is_empty(),
        "track, length, last baseline, rule, After: {failures:?}"
    );
}

#[test]
fn a_kept_heading_shares_its_column_with_the_first_line() {
    let mut failures = Vec::new();
    for (before, columns, fill, size, count) in [
        (26, 2, "auto", 24, 3),
        (26, 3, "auto", 24, 3),
        (28, 3, "balance", 11, 3),
        (0, 2, "balance", 11, 1),
        (0, 2, "balance", 11, 2),
        (0, 3, "balance", 11, 1),
        (0, 3, "balance", 11, 2),
        (0, 3, "balance", 11, 3),
    ] {
        let style = format!("columns: {columns}; column-fill: {fill}; font-size: {size}pt");
        let mut blocks = labelled("Pre", before);
        let mut body = vec![header(2, "", "Head1")];
        body.extend(labelled("Col", count));
        blocks.push(section(&style, body));
        let pages = render_with_rules("h2 { break-after: avoid }", blocks);
        check_margin(&pages);
        let head = place(&pages, "Head1");
        let first = place(&pages, "Col1.");
        if head.0 != first.0 || (head.1 - first.1).abs() > 0.05 || head.2 <= first.2 {
            failures.push((before, columns, fill, count, head, first));
        }
    }
    assert!(
        failures.is_empty(),
        "pre, columns, fill, count, heading, first: {failures:?}"
    );
}
