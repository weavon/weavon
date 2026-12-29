use weavon_table_split::split_cell;

use crate::support::{
    G17_SUMMARY, between, horizontal, most_numbers_in_a_value_cell, page, rows, tables, text,
};

const PRODUCTION: [&str; 14] = [
    "Total index | 102.0 | 102.3 | 102.2 | 102.8 | 102.4 | 102.3 | .2 | .3 | .0 | .6 | -.4 | -.1 | 1.8",
    "Previous estimates | 102.0 | 102.2 | 102.1 | 102.7 | 102.2 |  | .2 | .2 | -.1 | .6 | -.4 |  | ",
    "Major market groups |  |  |  |  |  |  |  |  |  |  |  |  | ",
    "Final Products | 100.6 | 101.0 | 101.0 | 101.5 | 101.5 | 100.9 | .3 | .5 | -.1 | .6 | .0 | -.6 | 2.1",
    "Consumer goods | 98.2 | 98.3 | 98.5 | 98.9 | 98.8 | 98.3 | .2 | .2 | .1 | .5 | -.2 | -.5 | .8",
    "Business equipment | 104.4 | 105.2 | 104.6 | 105.2 | 105.6 | 104.4 | .3 | .7 | -.6 | .6 | .3 | -1.1 | 4.2",
    "Nonindustrial supplies | 99.2 | 99.0 | 98.6 | 99.4 | 98.8 | 98.7 | .1 | -.2 | -.4 | .8 | -.6 | -.1 | 1.2",
    "Construction | 98.3 | 98.3 | 97.4 | 98.3 | 97.7 | 98.3 | .2 | .0 | -.9 | 1.0 | -.7 | .6 | 2.5",
    "Materials | 104.3 | 104.6 | 104.8 | 105.4 | 104.7 | 104.9 | .1 | .3 | .2 | .5 | -.7 | .3 | 1.9",
    "Major industry groups |  |  |  |  |  |  |  |  |  |  |  |  | ",
    "Manufacturing (see note below) | 100.6 | 100.7 | 100.5 | 100.8 | 101.2 | 101.0 | .2 | .1 | -.2 | .3 | .4 | -.2 | 2.0",
    "Previous estimates | 100.7 | 100.7 | 100.3 | 100.5 | 100.8 |  | .2 | .0 | -.4 | .2 | .3 |  | ",
    "Mining | 108.0 | 108.4 | 108.9 | 108.6 | 106.9 | 109.1 | .5 | .4 | .5 | -.3 | -1.5 | 2.1 | 2.5",
    "Utilities | 103.6 | 105.1 | 105.8 | 109.3 | 104.9 | 102.5 | -.2 | 1.5 | .7 | 3.3 | -4.0 | -2.2 | -.2",
];

#[test]
fn a_band_of_the_g17_page_has_one_number_in_each_cell() {
    let (spans, _) = page(G17_SUMMARY);
    let band = between(&spans, 312.5, 494.1);

    let grid = split_cell(&band, 1_000).unwrap();

    assert_eq!(grid.columns.len(), 14);
    assert_eq!(rows(&grid), PRODUCTION);
    assert_eq!(most_numbers_in_a_value_cell(&grid), 1);
}

#[test]
fn both_g17_tables_have_their_headings_and_their_rows() {
    let (spans, rules) = page(G17_SUMMARY);

    let tables = tables(&spans, &rules);

    let [production, capacity] = tables.as_slice() else {
        panic!("{} tables", tables.len());
    };
    assert_eq!(rows(production)[production.header_rows..], PRODUCTION);
    let group = &production.rows[0].cells;
    assert_eq!(
        (group[0].text.as_str(), group[0].column, group[0].col_span),
        ("2022=100", 1, 6)
    );
    assert_eq!(
        (group[1].text.as_str(), group[1].column),
        ("Percent change", 7)
    );
    assert_eq!(capacity.columns.len(), 14);
    assert_eq!(
        rows(capacity)[capacity.header_rows..][..2],
        [
            "Total industry | 79.4 | 85.2 | 78.7 | 85.1 | 66.4 | 76.4 | 77.0 | 77.1 | 77.0 | 77.3 | 76.9 | 76.7 | 1.4",
            "Previous estimates |  |  |  |  |  |  | 77.0 | 77.1 | 76.8 | 77.2 | 76.8 |  | ",
        ]
    );
    assert!(
        tables
            .iter()
            .all(|table| most_numbers_in_a_value_cell(table) == 1)
    );
}

#[test]
fn one_row_between_two_rules_is_one_row_of_columns() {
    let row = [
        text("Bank credit", 40.0, 100.0),
        text("8.3", 200.0, 100.0),
        text("6.7", 240.0, 100.0),
        text("-0.2", 275.0, 100.0),
    ];
    let rules = [
        horizontal(95.0, 40.0, 300.0),
        horizontal(115.0, 40.0, 300.0),
    ];

    let tables = tables(&row, &rules);

    assert_eq!(rows(&tables[0]), ["Bank credit | 8.3 | 6.7 | -0.2"]);
}

#[test]
fn a_number_keeps_its_sign_its_groups_and_its_unit() {
    let page = [
        text("Exports", 40.0, 100.0),
        text("$", 150.0, 100.0),
        text("12", 170.0, 100.0),
        text("345", 183.0, 100.0),
        text("4.5", 230.0, 100.0),
        text("%", 247.0, 100.0),
        text("Imports", 40.0, 114.0),
        text("$", 150.0, 114.0),
        text("9", 175.0, 114.0),
        text("876", 183.0, 114.0),
        text("(3.1)", 225.0, 114.0),
        text("%", 252.0, 114.0),
    ];

    let grid = split_cell(&page, 1_000).unwrap();

    assert_eq!(
        rows(&grid),
        ["Exports | $ 12 345 | 4.5 %", "Imports | $ 9 876 | (3.1) %"]
    );
}

#[test]
fn note_marks_beside_numbers_have_their_own_column() {
    let page = [
        text("Aircraft", 40.0, 100.0),
        text("15,423", 150.0, 100.0),
        text("i", 189.0, 100.0),
        text("24,571", 220.0, 100.0),
        text("Missiles", 40.0, 114.0),
        text("6,601", 155.0, 114.0),
        text("10,785", 220.0, 114.0),
        text("Vehicles", 40.0, 128.0),
        text("50,914", 150.0, 128.0),
        text("i", 189.0, 128.0),
        text("319,088", 215.0, 128.0),
    ];

    let grid = split_cell(&page, 1_000).unwrap();

    assert_eq!(
        rows(&grid),
        [
            "Aircraft | 15,423 | i | 24,571",
            "Missiles | 6,601 |  | 10,785",
            "Vehicles | 50,914 | i | 319,088"
        ]
    );
}

#[test]
fn one_line_inside_a_ruled_cell_is_split() {
    let cell = [
        text("102.0", 100.0, 100.0),
        text("102.3", 140.0, 100.0),
        text("-.4", 180.0, 100.0),
    ];

    let grid = split_cell(&cell, 1_000).unwrap();

    assert_eq!(rows(&grid), ["102.0 | 102.3 | -.4"]);
}
