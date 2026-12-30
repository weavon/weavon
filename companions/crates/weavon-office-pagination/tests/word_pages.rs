//! Compares the pages with the pages that Word for Windows made.
//!
//! Word exported the PDF files, and `tools/word_blocks.py` wrote the
//! positions to `fixtures/word_pages.tsv`.

#[path = "common/word.rs"]
mod word;

const PAGES: &str = include_str!("fixtures/word_pages.tsv");

#[test]
fn each_page_starts_with_the_same_line_as_in_word() {
    let score = word::run(&word::read(PAGES).unwrap(), false);
    assert_eq!((score.early, score.late), (0, 0));
    assert_eq!(score.page_starts, 8);
    assert_eq!((score.near, score.lines), (429, 444));
}

/// The comparison must see a wrong rule. Without it, a comparison that skips
/// all the pages would pass.
#[test]
fn the_comparison_sees_added_spaces_and_a_different_mode() {
    use weavon_office_pagination::WordMode;

    let right = word::run(&word::read(PAGES).unwrap(), false);
    let mut added = word::read(PAGES).unwrap();
    for source in &mut added {
        source.compat.no_html_spacing = true;
    }
    assert_ne!(word::run(&added, false), right);

    let mut swapped = word::read(PAGES).unwrap();
    for source in &mut swapped {
        source.compat.mode = match source.compat.mode {
            WordMode::Before2013 => WordMode::Since2013,
            WordMode::Since2013 => WordMode::Before2013,
        };
    }
    assert_ne!(word::run(&swapped, false), right);
}

#[test]
fn isolate_residuals_by_source_and_precision() {
    use weavon_office_pagination::LayoutGrid::*;
    let sources = word::read(PAGES).unwrap();
    let expected = [
        (67, 67, 1),
        (100, 100, 2),
        (91, 91, 1),
        (64, 64, 1),
        (14, 29, 1),
        (41, 41, 1),
        (52, 52, 1),
    ];
    assert_eq!(sources.len(), expected.len());
    for (source, want) in sources.iter().zip(expected) {
        for grid in [None, Some(Unquantized), Some(Word600Dpi)] {
            let score = word::run_grid(std::slice::from_ref(source), false, grid);
            assert_eq!((score.near, score.lines, score.page_starts), want);
            assert_eq!((score.early, score.late), (0, 0));
        }
    }
}

#[test]
fn identical_stored_paragraphs_have_incompatible_reference_advances() {
    let rows: Vec<_> = PAGES.lines().collect();
    let mut steps = Vec::new();
    for pair in rows[872..928].windows(4) {
        if !pair[0].starts_with("paragraph") || pair[0] != pair[2] {
            continue;
        }
        let (Some((a, first)), Some((b, last))) =
            (pair[1].rsplit_once('\t'), pair[3].rsplit_once('\t'))
        else {
            continue;
        };
        if a == b {
            let delta = last.parse::<f64>().unwrap() - first.parse::<f64>().unwrap();
            steps.push((delta * 100.).round() as i32);
        }
    }
    assert!(steps.contains(&3012) && steps.contains(&3168), "{steps:?}");
}

#[test]
fn exact_millipoint_arithmetic_reproduces_all_fifteen_residuals() {
    fn mills(value: &str) -> i64 {
        let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
        let fractional: i64 = format!("{fraction:0<3}").parse().unwrap();
        whole.parse::<i64>().unwrap() * 1000 + fractional
    }
    let rows: Vec<_> = PAGES.lines().collect();
    let mut top = mills(rows[575].split('\t').nth(4).unwrap());
    let mut after = 0;
    let mut previous = 0;
    let mut misses = Vec::new();
    let mut jumps = Vec::new();
    for (index, row) in rows.iter().enumerate().take(927).skip(890) {
        let fields: Vec<_> = row.split('\t').collect();
        if fields[0] == "paragraph" {
            if index > 890 {
                top += after.max(mills(fields[1]));
            }
            after = mills(fields[2]);
            continue;
        }
        assert_eq!(fields[5], "10");
        let delta = top + mills(fields[2]) - mills(fields[6]);
        if (delta - previous).abs() > 500 {
            jumps.push((index + 1, delta - previous));
        }
        if delta.abs() >= 500 {
            misses.push((index + 1, delta));
        }
        previous = delta;
        top += mills(fields[3]);
    }
    assert_eq!(
        jumps,
        [
            (900, -1532),
            (902, -1172),
            (910, -1172),
            (914, -1172),
            (920, -1172)
        ]
    );
    assert_eq!(misses.len(), 15);
    assert_eq!(misses.first(), Some(&(900, -1807)));
    assert_eq!(misses.last(), Some(&(927, -7495)));
    assert_eq!(misses.iter().map(|&(_, delta)| delta).min(), Some(-7523));
}
