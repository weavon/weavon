use super::*;

/// Renders the first table rows that hold only plain text and simple inlines,
/// without attributes and spans. A cell is a heading cell when its column is
/// before `row_heads`.
pub fn render_simple_rows(
    out: &mut Sink,
    buf: &mut String,
    tags: Tags<'_>,
    rows: &[Row],
    col_specs: &[ColSpec],
    row_heads: usize,
    cfg: FillConfig,
) -> Batch {
    render_batch(out, buf, tags, rows, cfg, |fill, row| {
        fill.line("<tr>");
        let simple = row.cells.iter().enumerate().all(|(column, cell)| {
            let heading = column < row_heads;
            let open = cell_open_tag(heading, cell.align, col_specs, column, cfg.inline.html5);
            let close = if heading { "</th>" } else { "</td>" };
            let inlines = match cell.content.as_slice() {
                [] => None,
                [Block::Plain(inlines)] => Some(inlines.as_slice()),
                _ => return false,
            };
            if !cell.attr.is_empty() {
                return false;
            }
            if let Some([Inline::Str(text)]) = inlines
                && fill.plain_line(open, text, close)
            {
                return true;
            }
            if open.len() == "<td>".len() {
                fill.open(open);
            } else {
                fill.open_with_attribute(open, "<td".len());
            }
            let simple = inlines.is_none_or(|inlines| fill.inlines(inlines));
            fill.close(close);
            simple
        });
        fill.line("</tr>");
        simple && row.attr.is_empty()
    })
}

/// Returns the start tag of a cell without attributes of its own. A cell
/// with the default alignment takes the alignment of its column.
pub fn cell_open_tag(
    heading: bool,
    align: Alignment,
    col_specs: &[ColSpec],
    column: usize,
    html5: bool,
) -> &'static str {
    let align = match align {
        Alignment::AlignDefault => col_specs
            .get(column)
            .map_or(Alignment::AlignDefault, |spec| spec.align),
        other => other,
    };
    match (heading, html5, align) {
        (true, _, Alignment::AlignDefault) => "<th>",
        (true, true, Alignment::AlignLeft) => "<th style=\"text-align: left;\">",
        (true, true, Alignment::AlignRight) => "<th style=\"text-align: right;\">",
        (true, true, Alignment::AlignCenter) => "<th style=\"text-align: center;\">",
        (true, false, Alignment::AlignLeft) => "<th align=\"left\">",
        (true, false, Alignment::AlignRight) => "<th align=\"right\">",
        (true, false, Alignment::AlignCenter) => "<th align=\"center\">",
        (false, _, Alignment::AlignDefault) => "<td>",
        (false, true, Alignment::AlignLeft) => "<td style=\"text-align: left;\">",
        (false, true, Alignment::AlignRight) => "<td style=\"text-align: right;\">",
        (false, true, Alignment::AlignCenter) => "<td style=\"text-align: center;\">",
        (false, false, Alignment::AlignLeft) => "<td align=\"left\">",
        (false, false, Alignment::AlignRight) => "<td align=\"right\">",
        (false, false, Alignment::AlignCenter) => "<td align=\"center\">",
    }
}
