use super::*;

pub(super) use weavon_layout::char_width;

/// Returns the display width of a text.
fn text_width(text: &str) -> usize {
    weavon_layout::real_length(text)
}

/// One column of a simple or multiline table, from its run of dashes.
#[derive(Clone, Copy)]
struct DashColumn {
    /// The display column where the dashes start.
    pub(super) start: usize,
    /// The number of dashes.
    dashes: usize,
}

/// Parses a line of dash runs separated by spaces. Returns the runs, or None when the line is not a dashed line.
fn dashed_line(line: &str) -> Option<Vec<DashColumn>> {
    let line = line.trim_end_matches(SPACE);
    if indent(line) > 3 || line.is_empty() {
        return None;
    }
    let mut columns: Vec<DashColumn> = Vec::new();
    let mut previous = ' ';
    for (position, c) in line.chars().enumerate() {
        match c {
            '-' if previous == '-' => {
                if let Some(last) = columns.last_mut() {
                    last.dashes += 1;
                }
            }
            '-' => columns.push(DashColumn {
                start: position,
                dashes: 1,
            }),
            ' ' => {}
            _ => return None,
        }
        previous = c;
    }
    if columns.is_empty() {
        None
    } else {
        Some(columns)
    }
}

/// Returns true when the line is a dashed line.
fn is_dashed(line: &str) -> bool {
    dashed_line(line).is_some()
}

/// Returns the end display column of each column (the start of the next column), or None for the last column.
fn column_ends(columns: &[DashColumn]) -> Vec<Option<usize>> {
    let mut ends: Vec<Option<usize>> = columns
        .iter()
        .skip(1)
        .map(|column| Some(column.start))
        .collect();
    ends.push(None);
    ends
}

/// Splits a line into the raw text of each column, in one pass over the line.
fn split_columns(line: &str, columns: &[DashColumn]) -> Vec<String> {
    let ends = column_ends(columns);
    let mut out = vec![String::new(); columns.len()];
    let mut k = 0;
    let mut column = 0;
    for c in line.chars() {
        while ends
            .get(k)
            .copied()
            .flatten()
            .is_some_and(|end| column >= end)
        {
            k += 1;
        }
        if let Some(cell) = out.get_mut(k)
            && columns.get(k).is_some_and(|dash| column >= dash.start)
        {
            cell.push(c);
        }
        column += char_width(c);
    }
    out
}

/// Finds the alignment of a column from its raw text lines and its dash
/// count. The shortest line decides (the first of equal lines).
fn column_alignment(texts: &[&str], dashes: usize) -> Alignment {
    let shortest = texts
        .iter()
        .map(|text| text.trim_end_matches(SPACE))
        .filter(|text| !text.is_empty())
        .min_by_key(|text| text.chars().count());
    let left = shortest.is_some_and(|text| text.starts_with(' '));
    let right = shortest.is_some_and(|text| text_width(text) < dashes);
    match (left, right) {
        (true, true) => Alignment::AlignCenter,
        (false, true) => Alignment::AlignLeft,
        (true, false) => Alignment::AlignRight,
        (false, false) => Alignment::AlignDefault,
    }
}

/// Finds the alignment of each column from the lines of the header (or of the first row).
fn alignments(lines: &[&str], columns: &[DashColumn]) -> Vec<Alignment> {
    let split: Vec<Vec<String>> = lines
        .iter()
        .map(|line| split_columns(line, columns))
        .collect();
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let texts: Vec<&str> = split
                .iter()
                .filter_map(|parts| parts.get(index).map(String::as_str))
                .collect();
            column_alignment(&texts, column.dashes)
        })
        .collect()
}

/// Makes a cell with a `Plain` block of the inlines, or no block for an empty text.
pub(super) fn inline_cell(text: &str, parser: &mut dyn CellParser) -> Cell {
    let text = text.trim_matches(SPACE);
    let content = if text.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(parser.inlines(text))]
    };
    Cell {
        content,
        ..Cell::default()
    }
}

/// Makes a row from the lines of a simple or multiline row. The lines of a column are joined with newlines.
fn line_row(lines: &[&str], columns: &[DashColumn], parser: &mut dyn CellParser) -> Row {
    let split: Vec<Vec<String>> = lines
        .iter()
        .map(|line| split_columns(line, columns))
        .collect();
    let cells = (0..columns.len())
        .map(|index| {
            let parts: Vec<&str> = split
                .iter()
                .filter_map(|parts| parts.get(index).map(|part| part.trim_matches(SPACE)))
                .filter(|part| !part.is_empty())
                .collect();
            inline_cell(&parts.join("\n"), parser)
        })
        .collect();
    Row {
        attr: Attr::default(),
        cells,
    }
}

/// Parses a simple table, with a header line or without one.
pub(super) fn simple_table<L: AsRef<str>>(
    lines: &[L],
    parser: &mut dyn CellParser,
) -> Option<(Parts, usize)> {
    let first = lines.first()?.as_ref();
    let (header, columns, mut pos) = match dashed_line(first) {
        Some(columns) => (None, columns, 1),
        None => {
            if is_blank(first) {
                return None;
            }
            (Some(first), dashed_line(lines.get(1)?.as_ref())?, 2)
        }
    };
    let rows_start = pos;
    let mut footer = false;
    while let Some(line) = lines.get(pos) {
        let line = line.as_ref();
        if is_blank(line) {
            break;
        }
        pos += 1;
        if is_dashed(line) {
            footer = true;
            break;
        }
    }
    let row_end = if footer { pos - 1 } else { pos };
    let rows = lines.get(rows_start..row_end)?;
    if rows.is_empty() || (header.is_none() && !footer) {
        return None;
    }
    let align_lines: Vec<&str> = match header {
        Some(line) => vec![line],
        None => rows.iter().take(1).map(AsRef::as_ref).collect(),
    };
    let col_specs = alignments(&align_lines, &columns)
        .into_iter()
        .map(|align| ColSpec {
            align,
            width: ColWidth::ColWidthDefault,
        })
        .collect();
    let head = header
        .map(|line| line_row(&[line], &columns, parser))
        .into_iter()
        .collect();
    let body = rows
        .iter()
        .map(|line| line_row(&[line.as_ref()], &columns, parser))
        .collect();
    let parts = Parts {
        col_specs,
        head,
        body,
        foot: Vec::new(),
    };
    Some((parts, pos))
}

/// Parses a multiline table. With `headless`, the first dashed line gives the columns and there is no header.
pub(super) fn multiline_table<L: AsRef<str>>(
    lines: &[L],
    options: &TableOptions,
    parser: &mut dyn CellParser,
    headless: bool,
) -> Option<(Parts, usize)> {
    let first_columns = dashed_line(lines.first()?.as_ref())?;
    let mut pos = 1;
    let mut header_lines: Vec<&str> = Vec::new();
    let columns = if headless {
        first_columns
    } else {
        while let Some(line) = lines.get(pos) {
            let line = line.as_ref();
            if is_blank(line) {
                let after = pos + count_blank(rest(lines, pos));
                if lines
                    .get(after)
                    .is_some_and(|next| is_dashed(next.as_ref()))
                {
                    pos = after;
                    break;
                }
                return None;
            }
            if is_dashed(line) {
                break;
            }
            header_lines.push(line);
            pos += 1;
        }
        let separator = dashed_line(lines.get(pos)?.as_ref())?;
        if header_lines.is_empty() {
            return None;
        }
        pos += 1;
        // Oracle probes: a blank line after the separator makes it the end
        // of a table with no rows, which is no multiline table.
        if lines.get(pos).is_some_and(|line| is_blank(line.as_ref())) {
            return None;
        }
        separator
    };
    let mut rows: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    loop {
        let line = lines.get(pos)?.as_ref();
        pos += 1;
        if is_dashed(line) {
            break;
        }
        if is_blank(line) {
            if !current.is_empty() {
                rows.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    let first_row = rows.first()?;
    let align_lines = if headless {
        first_row.get(..1)?
    } else {
        &header_lines
    };
    let widths = multiline_widths(
        lines.first().map_or(0, |l| indent(l.as_ref())),
        &columns,
        options,
    );
    let col_specs = alignments(align_lines, &columns)
        .into_iter()
        .zip(widths)
        .map(|(align, width)| ColSpec {
            align,
            width: ColWidth::ColWidth(width),
        })
        .collect();
    let head = if headless {
        Vec::new()
    } else {
        vec![line_row(&header_lines, &columns, parser)]
    };
    let body = rows
        .iter()
        .map(|row| line_row(row, &columns, parser))
        .collect();
    let parts = Parts {
        col_specs,
        head,
        body,
        foot: Vec::new(),
    };
    Some((parts, pos))
}

/// Computes the relative column widths of a multiline table.
/// A column is as wide as its dashes and the spaces after them; the last column gets one extra space.
fn multiline_widths(
    first_indent: usize,
    columns: &[DashColumn],
    options: &TableOptions,
) -> Vec<f64> {
    let mut lengths: Vec<usize> = columns
        .iter()
        .zip(column_ends(columns))
        .map(|(column, end)| match end {
            Some(end) => end.saturating_sub(column.start),
            None => column.dashes + 1,
        })
        .collect();
    let line_end = first_indent + lengths.iter().sum::<usize>();
    // A last column that is up to 2 columns narrower than the column before it gets the same width.
    if let [.., before, last] = lengths.as_mut_slice()
        && *last < *before
        && *before - *last <= 2
    {
        *last = *before;
    }
    let total: usize = lengths.iter().sum();
    let available = options.columns.max(line_end);
    let quotient = if total > available { total } else { available };
    lengths
        .iter()
        .map(|length| *length as f64 / quotient as f64)
        .collect()
}
