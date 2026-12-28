//! Long and damaged Asian office documents in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_each_memory, check_no_host_error, module, repeat_part, status,
};
use weavon_wasm_filter::PluginLimits;

use fixtures::hwp::{self, cell, hwp, para, table_properties};
use fixtures::{damage, jtd, ofd, summary};

const PACK: &str = "weavon-plugin-regional";

/// The end of a file name, the place in the file, and the part that the file has many times
/// before this place.
const LONG: [(&str, &str, &str); 3] = [
    (
        "Tpl_0/Content.xml",
        "</ofd:Page>",
        r##"<ofd:Template TemplateID="9#"/>"##,
    ),
    (
        "Page_0/Content.xml",
        "</ofd:Page>",
        r##"<ofd:Template TemplateID="9#"/>"##,
    ),
    (
        "Tags/Invoice.xml",
        "</",
        r##"<Amount><ofd:ObjectRef PageRef="100">9#</ofd:ObjectRef></Amount>"##,
    ),
];

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, place, part)| {
        [60_000, 300_000].map(|len| {
            let mut files = ofd::invoice_files();
            let (_, text) = files
                .iter_mut()
                .find(|(known, _)| known.ends_with(name))
                .unwrap_or_else(|| panic!("{name} is not in the document"));
            let (before, after) = text.split_at(text.rfind(place).unwrap_or(text.len()));
            let long = repeat_part([before, part, after], len);
            *text = String::from_utf8_lossy(&long).into_owned();
            (format!("{name} with {part}, {len} bytes"), ofd::zip(&files))
        })
    });
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

/// Half of the lines start on a different line and end below all the others, so each line
/// crosses many lines.
fn stairs(count: u16) -> Vec<u8> {
    let half = count / 2;
    let bottom = 3.0 * f32::from(count);
    let steps = (0..half).flat_map(|step| {
        let (x, y) = (3.0 * f32::from(half - step), 3.0 * f32::from(step));
        [[x - 1.0, y, x + 1.5, y], [x, y - 1.0, x, bottom]]
    });
    let across = (half..count).map(|line| {
        let y = 3.0 * f32::from(line);
        [0.0, y, 3.0 * f32::from(half) + 3.0, y]
    });
    let lines: Vec<_> = steps.chain(across).collect();
    ofd::ofd(&[ofd::Content::default().lines(&lines)])
}

fn empty_cells(rows: u16) -> Vec<u8> {
    const COLUMNS: u16 = 50;
    let cells = (0..rows).flat_map(|row| (0..COLUMNS).map(move |column| [column, row, 1, 1]));
    let mut table = vec![table_properties(rows, COLUMNS, false)];
    table.extend(cells.flat_map(|place| cell(place, Vec::new())));
    hwp(&[para("").table(table)])
}

#[test]
fn documents_with_many_lines_or_empty_cells_end_with_a_status_in_each_limit() {
    let pages = [120, 500].map(|count| (format!("{count} lines"), stairs(count)));
    let tables = [40, 200].map(|rows| (format!("{rows} rows"), empty_cells(rows)));
    let files: Vec<_> = pages.into_iter().chain(tables).collect();
    check_no_host_error(module(PACK), &files);
}

/// A document of Ichitaro with a table that has `text` in a cell.
fn cell_with(text: &str) -> Vec<u8> {
    let mut units = jtd::top_line(20);
    units.extend(jtd::ruled_line(&[1, 11, 21], &[text, "b"], true));
    units.extend(jtd::text("a\n"));
    jtd::jtd(&units)
}

#[test]
fn long_texts_in_a_document_end_with_a_status_at_each_fuel() {
    let text = "\u{E01}".repeat(65_000);
    let files = [
        ("an equation", hwp(&[para("a").equation(&text)])),
        ("a link", hwp(&[para("a").link(&text, "b")])),
        ("a cell", cell_with(&text)),
    ];
    let files = files.map(|(name, file)| (name.to_owned(), file));
    check_each_fuel(module(PACK), &files);
}

#[test]
fn a_document_with_a_long_title_ends_with_a_status_at_each_memory() {
    let files = [("a long title".to_owned(), summary::long_title())];
    check_each_memory(module(PACK), &files);
}

#[test]
fn notes_and_cells_of_each_length_end_with_a_status() {
    let limits = PluginLimits::restricted();
    for count in (4_900..=6_200).step_by(100) {
        let items = || vec![para("a").shaped(hwp::BULLET); count];
        let note = hwp(&[para("a").footnote(items())]);
        let mut table = vec![table_properties(1, 1, false)];
        table.extend(hwp::list(&[0; 10], items()));
        let short_header = hwp(&[para("").table(table)]);
        for file in [note, short_header] {
            status(module(PACK), &file, &limits);
        }
    }
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let cases = damage::cases().into_iter();
    let cases = cases.map(|(name, file, _)| (name.to_owned(), file));
    let files: Vec<_> = cases.chain(damage::changed_files(2)).collect();
    check_each_fuel(module(PACK), &files);
}

#[test]
fn documents_with_properties_in_shift_jis_end_with_a_status_at_each_fuel() {
    let files = [
        ("a title", summary::in_page_932(2, &[0x85; 110_000])),
        ("keywords", summary::in_page_932(5, &[0x80; 110_000])),
    ];
    let files = files.map(|(name, file)| (name.to_owned(), file));
    check_each_fuel(module(PACK), &files);
}
