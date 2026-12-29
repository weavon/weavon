#![cfg(test)]
//! Rules that must hold for every input, on inputs from a fixed sequence of random numbers.

use weavon_office_layout_rules::CompatMode;
use weavon_office_layout_rules::drawing_wrap::wrap::{
    Exclusion, Interval, LEAST_WIDTH, Wrap, WrapSide, free_parts, next_free_line,
};
use weavon_office_layout_rules::drawing_wrap::{Distances, Rect};
use weavon_office_layout_rules::fields::Instruction;
use weavon_office_layout_rules::fields::picture::DateTime;
use weavon_office_layout_rules::numbers::NumberFormat;
use weavon_office_layout_rules::sections_headers::Columns;
use weavon_office_layout_rules::table_layout::rows::{RowFlow, paginate};
use weavon_office_layout_rules::table_layout::{
    CellSpec, ContentWidth, PreferredWidth, RowSpec, Sides, TableLayout, TableSpec,
};
use weavon_office_layout_rules::tabs_lists::{Indents, Ruler, TabKind, TabStop, add_tab_stops};
use weavon_office_layout_rules::units::{Emu, Twips};

const RUNS: usize = 3000;

/// Marsaglia's xorshift generator.
struct Random(u64);

impl Random {
    fn new() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }

    fn range(&mut self, from: i64, to: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let span = (to - from + 1).unsigned_abs();
        from + i64::try_from(self.0 % span).unwrap_or(0)
    }

    fn count(&mut self, from: i64, to: i64) -> usize {
        usize::try_from(self.range(from, to)).unwrap_or(0)
    }
}

fn random_cell(random: &mut Random) -> CellSpec {
    let min = random.range(0, 2000);
    CellSpec {
        span: random.count(1, 2),
        width: match random.range(0, 3) {
            0 => PreferredWidth::Fixed(Twips(random.range(0, 4000))),
            1 => PreferredWidth::Percent(random.range(0, 4000)),
            _ => PreferredWidth::Auto,
        },
        margins: Sides {
            left: Some(Twips(random.range(0, 200))),
            right: None,
        },
        borders: Sides {
            left: random.range(0, 24),
            right: random.range(0, 24),
        },
        content: ContentWidth {
            min: Twips(min),
            max: Twips(min + random.range(0, 5000)),
        },
        no_wrap: random.range(0, 9) == 0,
        continues_merge: false,
    }
}

#[test]
fn table_columns_hold_the_content_and_the_cells_touch() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let cells: Vec<Vec<CellSpec>> = (0..random.count(1, 4))
            .map(|_| {
                (0..random.count(1, 4))
                    .map(|_| random_cell(&mut random))
                    .collect()
            })
            .collect();
        let rows: Vec<RowSpec<'_>> = cells
            .iter()
            .map(|cells| RowSpec {
                cells,
                ..RowSpec::default()
            })
            .collect();
        let fixed = random.range(0, 1) == 0;
        let grid = [Twips(700); 8];
        let table = TableSpec {
            mode: CompatMode(if random.range(0, 1) == 0 { 12 } else { 15 }),
            layout: if fixed {
                TableLayout::Fixed
            } else {
                TableLayout::Autofit
            },
            right_to_left: random.range(0, 1) == 0,
            grid: if fixed { &grid } else { &[] },
            rows: &rows,
            ..TableSpec::default()
        };
        let available = Twips(random.range(500, 12_000));
        let widths = table.column_widths(available);
        assert_eq!(widths.len(), table.column_count(), "run {run}");
        assert!(
            widths.iter().all(|width| *width >= Twips::ZERO),
            "run {run}"
        );
        for row in &rows {
            let frames: Vec<_> = table.cell_frames(row, &widths, Twips::ZERO).collect();
            for (cell, frame) in row.cells.iter().zip(&frames) {
                let text = frame.text_right - frame.text_left;
                assert!(
                    fixed || text >= cell.content.min,
                    "run {run} {cell:?} {frame:?}"
                );
            }
            for pair in frames.windows(2) {
                let touch = if table.right_to_left {
                    pair[0].left == pair[1].right
                } else {
                    pair[0].right == pair[1].left
                };
                assert!(touch, "run {run}");
            }
        }
    }
}

#[test]
fn an_asked_table_width_is_exact_when_the_content_fits() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let cells: Vec<CellSpec> = (0..random.count(1, 6))
            .map(|_| CellSpec {
                span: 1,
                no_wrap: false,
                ..random_cell(&mut random)
            })
            .collect();
        let rows = [RowSpec {
            cells: &cells,
            ..RowSpec::default()
        }];
        let whole = Twips(random.range(15_000, 30_000));
        let table = TableSpec {
            width: PreferredWidth::Fixed(whole),
            rows: &rows,
            ..TableSpec::default()
        };
        let sum: Twips = table.column_widths(Twips(9000)).into_iter().sum();
        assert_eq!(sum, whole, "run {run}");
    }
}

#[test]
fn every_row_is_placed_once_and_in_order() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let ends: Vec<Vec<Twips>> = (0..random.count(1, 12))
            .map(|_| {
                let line = random.range(100, 400);
                (1..=random.range(1, 12)).map(|n| Twips(n * line)).collect()
            })
            .collect();
        let breaks: Vec<[&[Twips]; 1]> = ends.iter().map(|ends| [ends.as_slice()]).collect();
        let headers = random.count(0, 2);
        let rows: Vec<RowFlow<'_>> = breaks
            .iter()
            .enumerate()
            .map(|(index, breaks)| RowFlow {
                height: breaks[0].last().copied().unwrap_or_default() + Twips(30),
                least: Twips(40),
                lead: Twips(10),
                trail: Twips(30),
                header: index < headers,
                cant_split: random.range(0, 1) == 0,
                breaks,
            })
            .collect();
        let page_room = Twips(random.range(1000, 6000));
        let first_room = Twips(random.range(0, page_room.0));
        let pieces = paginate(&rows, first_room, page_room);
        let own: Vec<_> = pieces.iter().filter(|piece| !piece.repeated).collect();
        assert!(
            own.windows(2)
                .all(|p| (p[0].row, p[0].page) < (p[1].row, p[1].page + 1)),
            "run {run}"
        );
        for (index, row) in rows.iter().enumerate() {
            let parts: Vec<_> = own.iter().filter(|piece| piece.row == index).collect();
            assert!(!parts.is_empty(), "run {run} row {index}");
            assert!(
                parts
                    .windows(2)
                    .all(|p| p[0].page < p[1].page && p[0].cuts < p[1].cuts)
            );
            let last = parts.last().and_then(|piece| piece.cuts.first());
            let end = row.breaks[0].last();
            assert!(last.is_none() || last == end, "run {run} row {index}");
        }
        for pair in pieces.windows(2) {
            let top = if pair[0].page == pair[1].page {
                pair[0].top + pair[0].height
            } else {
                Twips::ZERO
            };
            assert_eq!(pair[1].top, top, "run {run}");
        }
    }
}

#[test]
fn free_parts_are_wide_enough_in_order_and_clear_of_drawings() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let column = Interval {
            left: Emu(0),
            right: Emu(6_000_000),
        };
        let drawings: Vec<Exclusion<'_>> = (0..random.count(0, 4))
            .map(|_| {
                let (left, top) = (
                    random.range(-500_000, 6_000_000),
                    random.range(0, 3_000_000),
                );
                Exclusion {
                    area: Rect {
                        left: Emu(left),
                        top: Emu(top),
                        right: Emu(left + random.range(1, 3_000_000)),
                        bottom: Emu(top + random.range(1, 2_000_000)),
                    },
                    wrap: [Wrap::Square, Wrap::Tight, Wrap::TopAndBottom][random.count(0, 2)],
                    side: [
                        WrapSide::Both,
                        WrapSide::Left,
                        WrapSide::Right,
                        WrapSide::Largest,
                    ][random.count(0, 3)],
                    distances: Distances {
                        left: Emu(random.range(0, 200_000)),
                        right: Emu(random.range(0, 200_000)),
                        ..Distances::default()
                    },
                    polygon: &[],
                }
            })
            .collect();
        let (top, height) = (Emu(random.range(0, 4_000_000)), Emu(150_000));
        let mut parts = Vec::new();
        free_parts(
            top,
            top + height,
            column,
            &drawings,
            LEAST_WIDTH,
            &mut parts,
        );
        assert!(
            parts.windows(2).all(|p| p[0].right <= p[1].left),
            "run {run}"
        );
        for part in &parts {
            assert!(
                part.left >= column.left && part.right <= column.right,
                "run {run}"
            );
            assert!(part.width() >= LEAST_WIDTH, "run {run}");
            for drawing in &drawings {
                let meets = drawing.area.top < top + height && drawing.area.bottom > top;
                let beside = part.right <= drawing.area.left || part.left >= drawing.area.right;
                assert!(!meets || beside, "run {run}");
            }
        }
        let line = next_free_line(top, height, column, &drawings, LEAST_WIDTH, &mut parts);
        assert!(line >= top && !parts.is_empty(), "run {run}");
    }
}

#[test]
fn a_tab_always_moves_forward() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let mut stops = Vec::new();
        for _ in 0..3 {
            let own: Vec<TabStop> = (0..random.count(0, 4))
                .map(|_| TabStop {
                    position: Twips(random.range(-20, 40) * 100),
                    kind: [TabKind::Left, TabKind::Right, TabKind::Bar, TabKind::Clear]
                        [random.count(0, 3)],
                })
                .collect();
            add_tab_stops(&mut stops, &own);
        }
        assert!(
            stops.windows(2).all(|p| p[0].position < p[1].position),
            "run {run}"
        );
        assert!(
            stops.iter().all(|stop| stop.kind != TabKind::Clear),
            "run {run}"
        );
        let ruler = Ruler {
            stops: &stops,
            default_tab: Twips(random.range(1, 1000)),
            indents: Indents {
                left: Twips(random.range(-1000, 3000)),
                ..Indents::default()
            },
        };
        let position = Twips(random.range(-3000, 6000));
        assert!(
            ruler
                .next_stop(position)
                .is_some_and(|stop| stop.position > position),
            "run {run}"
        );
    }
}

#[test]
fn equal_columns_fill_the_text_area() {
    let mut random = Random::new();
    for run in 0..RUNS {
        let columns = Columns::Equal {
            count: random.count(1, 9),
            space: Twips(random.range(0, 800)),
        };
        let width = Twips(random.range(8000, 20_000));
        for right_to_left in [false, true] {
            let mut places: Vec<_> = (0..columns.count())
                .filter_map(|index| columns.column(index, width, right_to_left))
                .collect();
            places.sort_by_key(|column| column.left);
            let widths = places.iter().map(|column| column.width);
            let spread = widths
                .clone()
                .max()
                .zip(widths.min())
                .map(|(most, least)| most - least);
            assert!(spread.is_some_and(|spread| spread <= Twips(1)), "run {run}");
            assert_eq!(places.first().map(|column| column.left), Some(Twips::ZERO));
            assert_eq!(
                places.last().map(|column| column.left + column.width),
                Some(width)
            );
        }
    }
}

#[test]
fn roman_numbers_read_back() {
    let value = |letter| match letter {
        'I' => 1,
        'V' => 5,
        'X' => 10,
        'L' => 50,
        'C' => 100,
        'D' => 500,
        'M' => 1000,
        _ => 0,
    };
    for number in 1..4000 {
        let text = NumberFormat::UpperRoman.format(number);
        let values: Vec<i64> = text.chars().map(value).collect();
        let read: i64 = values
            .iter()
            .enumerate()
            .map(|(index, own)| {
                if values.get(index + 1) > Some(own) {
                    -own
                } else {
                    *own
                }
            })
            .sum();
        assert_eq!(read, number, "{text}");
    }
}

/// 1 January 1900 was a Monday.
#[test]
fn weekdays_follow_each_other() {
    let mut weekday = 1;
    for year in 1900..2200 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        for (month, days) in (1..).zip(lengths) {
            for day in 1..=days {
                let date = DateTime {
                    year,
                    month,
                    day,
                    ..DateTime::default()
                };
                assert_eq!(date.weekday(), weekday, "{date:?}");
                weekday = (weekday + 1) % 7;
            }
        }
    }
}

#[test]
fn any_field_code_can_be_read() {
    let mut random = Random::new();
    let letters: Vec<char> = "ab \\\"“”*#@19-\t\u{a0}é".chars().collect();
    let last = i64::try_from(letters.len()).unwrap() - 1;
    for _ in 0..RUNS {
        let code: String = (0..random.count(0, 20))
            .filter_map(|_| letters.get(random.count(0, last)))
            .collect();
        if let Some(field) = Instruction::parse(&code) {
            assert_eq!(field.name, field.name.to_ascii_uppercase(), "{code}");
        }
    }
}

#[test]
fn extreme_dimensions_keep_layout_finite_and_ordered() {
    let values = [i64::MIN, -1, 0, 1, i64::MAX / 2, i64::MAX];
    for a in values {
        for b in values {
            for c in values {
                let grid = [Twips(a), Twips(b), Twips(c)];
                let cells = grid.map(|width| CellSpec {
                    width: PreferredWidth::Percent(width.0),
                    content: ContentWidth {
                        min: width,
                        max: Twips(c),
                    },
                    ..CellSpec::default()
                });
                let rows = [RowSpec {
                    cells: &cells,
                    ..RowSpec::default()
                }];
                for layout in [TableLayout::Fixed, TableLayout::Autofit] {
                    let table = TableSpec {
                        layout,
                        width: PreferredWidth::Fixed(Twips(c)),
                        rows: &rows,
                        grid: &grid,
                        cell_spacing: Twips(b),
                        ..TableSpec::default()
                    };
                    let widths = table.column_widths(Twips(a));
                    assert!(widths.iter().all(|width| *width >= Twips::ZERO));
                    for frame in table.cell_frames(&rows[0], &widths, Twips(b)) {
                        assert!(
                            frame.left <= frame.text_left
                                && frame.text_left <= frame.text_right
                                && frame.text_right <= frame.right
                        );
                    }
                }
                let column = Interval {
                    left: Emu(-100),
                    right: Emu(100),
                };
                let shape = Exclusion {
                    area: Rect {
                        left: Emu(a),
                        top: Emu(b),
                        right: Emu(c),
                        bottom: Emu(i64::MAX),
                    },
                    wrap: Wrap::Through,
                    polygon: &[(a, b), (b, c), (c, a)],
                    ..Exclusion::default()
                };
                let mut parts = Vec::new();
                let line = next_free_line(Emu(a), Emu(c), column, &[shape], Emu(1), &mut parts);
                assert!(line >= Emu(a));
                assert!(parts.iter().all(|part| part.left < part.right
                    && part.left >= column.left
                    && part.right <= column.right));
                assert!(Emu(a).scale(b, c).to_points().is_finite());
                assert!(Twips(a).scale(b, c).to_emu().to_points().is_finite());
            }
        }
    }
}
