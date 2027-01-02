use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn tabular_environment(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        if name != "tabular" && name != "longtable" {
            self.argument_tokens();
        }
        if name == "tabular*" {
            self.skip_spaces();
            if !self
                .peek_raw()
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                return Err(Stop::Unexpected(
                    "Expected table column specification".into_text(),
                ));
            }
        }
        match self.tabular(name) {
            Ok(table) => blocks.push(table),
            Err(Stop::NestedDocument) => {
                let (_, closed) = self.environment_body_tokens(name)?;
                if !closed {
                    self.unclosed(name)?;
                }
                return Ok(());
            }
            Err(other) => return Err(other),
        }
        self.close_environment(name)
    }

    pub(super) fn figure(&mut self, name: &str) -> R<Block> {
        let mut placement = self
            .bracket_tokens()?
            .map(|tokens| self.tokens_text(&tokens));
        if name == "subfigure" {
            self.argument_tokens();
            placement = None;
        }
        self.floats.push(Float::figure());
        let content = self.blocks(End::Environment(name));
        let float = self.floats.pop().unwrap_or_default();
        let content = content?;
        if name == "subfigure"
            && let Some(parent) = self.floats.last_mut()
        {
            if float.caption.is_some() {
                parent.caption = float.caption.clone();
            }
            if float.label.is_some() {
                parent.label = float.label.clone();
            }
        }
        let label = float.label.unwrap_or_default();
        self.number_float(Series::Figure, &label, 1);
        let mut attr = Attr {
            id: label,
            ..Attr::default()
        };
        if let Some(placement) = placement {
            attr.attributes
                .push(("latex-placement".into_text(), placement));
        }
        let caption = match float.caption {
            Some((short, long)) => Caption { short, long },
            None => Caption::default(),
        };
        let mut content = content;
        walk_blocks_mut(&mut content, |block| {
            if let Block::Para(inlines) = block
                && let [Inline::Image(b)] = inlines.as_slice()
                && matches!(b.1.as_slice(), [Inline::Str(text)] if text == "image")
            {
                *block = Block::Plain(vec![Inline::image(b.0.clone(), Vec::new(), b.2.clone())]);
            }
        });
        Ok(Block::figure(attr, caption, content))
    }

    pub(super) fn table_float(&mut self, name: &str) -> R<Vec<Block>> {
        self.skip_options()?;
        self.floats.push(Float::default());
        let content = self.blocks(End::Environment(name));
        let float = self.floats.pop().unwrap_or_default();
        let mut content = content?;
        let mut tables = 0;
        walk_blocks_mut(&mut content, |block| {
            if let Block::Table(table) = block {
                tables += 1;
                if let Some((short, long)) = float.caption.clone() {
                    table.caption = Caption { short, long };
                }
                if let Some(label) = &float.label {
                    table.attr.id = label.clone();
                    remove_label_spans(&mut **table, label);
                }
            }
        });
        if let Some(label) = &float.label {
            self.number_float(Series::Table, label, tables);
        }
        Ok(content)
    }

    fn number_float(&mut self, series: Series, label: &str, floats: u64) {
        if !label.is_empty() && floats > 0 {
            let chapter = self.sections.chapter();
            let count = self.series.add(chapter, series, floats);
            self.section_numbers
                .push((label.into_text(), theorem::numbered(chapter, count)));
        }
    }

    /// A tabular environment, read in place up to its `\end`. As in Pandoc,
    /// the rows end at `\\` and the cells at `&` also inside a group, but
    /// not inside a nested environment, and each cell is read alone.
    fn tabular(&mut self, name: &str) -> R<Block> {
        let is_longtable = matches!(name, "longtable" | "xltabular");
        if is_longtable {
            self.floats.push(Float::default());
        }
        let result = self.tabular_inner(name, is_longtable);
        let float = if is_longtable {
            self.floats.pop().unwrap_or_default()
        } else {
            Float::default()
        };
        let mut block = result?;
        if is_longtable && let Block::Table(table) = &mut block {
            if let Some((short, long)) = float.caption {
                table.caption = Caption { short, long };
            }
            if let Some(label) = float.label {
                self.number_float(Series::Table, &label, 1);
                remove_label_spans(&mut **table, &label);
                table.attr.id = label;
            }
        }
        Ok(block)
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn tabular_inner(&mut self, name: &str, is_longtable: bool) -> R<Block> {
        self.skip_options()?;
        let spec = self.argument_tokens().unwrap_or_default();
        let cell_limit = self.context.limits.max_table_cells;
        let (specifications, _) = column_specifications(
            &spec,
            cell_limit,
            self.max_depth.min(64),
            !self.native_features,
            (self.input, &self.pool),
        )?;
        let columns = specifications.len();
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let mut head_section: Vec<Vec<Cell>> = Vec::new();
        let mut foot_section: Vec<Vec<Cell>> = Vec::new();
        let mut has_firsthead = false;
        let mut saw_explicit_head = false;
        let mut head_rows = None;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.skip_blank();
            let plain_empty = self.peek_raw().is_some_and(|tok| tok.is_symbol('\\'));
            let marker = self.skip_rules(is_longtable)?;
            if marker.end_first_head {
                head_section = std::mem::take(&mut rows);
                has_firsthead = true;
                saw_explicit_head = true;
            }
            if marker.end_head {
                if !has_firsthead {
                    head_section = std::mem::take(&mut rows);
                } else {
                    rows.clear();
                }
                saw_explicit_head = true;
            }
            if marker.end_foot || marker.end_last_foot {
                foot_section = std::mem::take(&mut rows);
            }
            let rule = marker.saw_rule;
            if rule && !saw_explicit_head && !rows.is_empty() && head_rows.is_none() {
                head_rows = Some(rows.len());
            }
            if self.peek_raw().is_none() || self.at_end_of(name) {
                break;
            }
            let total_rows = head_section.len() + foot_section.len() + rows.len();
            let available = cell_limit.saturating_sub(total_rows.saturating_mul(columns));
            if available < columns.max(1) {
                return Err(Stop::TableLimit);
            }
            let row = self.row_tokens(name, available)?;
            let is_caption_row = row.len() == 1
                && row[0]
                    .iter()
                    .find(|tok| {
                        !matches!(
                            tok.tag(),
                            KindTag::Space | KindTag::Newline | KindTag::Par | KindTag::Comment
                        )
                    })
                    .is_some_and(|tok| self.is_word(tok, "caption"));
            let empty_candidate =
                row.len() == 1 && (plain_empty && row[0].is_empty() || is_caption_row);
            let mut cells = Vec::new();
            for (index, tokens) in row.into_iter().enumerate() {
                if index & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                    return Err(Stop::Late);
                }
                if specifications.get(index).is_some_and(|(_, math)| *math) {
                    let expanded = self.expand_tokens(tokens)?;
                    let text = self.tokens_text_checked(&expanded)?;
                    cells.push(Cell {
                        content: vec![Block::Para(vec![Inline::Math(
                            MathType::InlineMath,
                            text.trim().into_text(),
                        )])],
                        ..Cell::default()
                    });
                } else {
                    cells.push(self.unrecorded(|parser| Cold(parser).cell(tokens))?);
                }
            }
            if is_longtable && is_caption_row && cells.at(0).content.is_empty() {
                continue;
            }
            if !rule && rows.is_empty() && empty_candidate && cells.at(0).content.is_empty() {
                continue;
            }
            rows.push(cells);
        }
        if head_section
            .iter()
            .chain(rows.iter())
            .chain(foot_section.iter())
            .any(|cells| cells.len() > columns)
        {
            return Err(Stop::Unexpected(text_from(
                "a row has more cells than the table has columns",
            )));
        }
        let simple = head_section
            .iter()
            .chain(rows.iter())
            .chain(foot_section.iter())
            .flatten()
            .all(|cell| matches!(cell.content.as_slice(), [] | [Block::Para(_)]));
        let head_cells = if saw_explicit_head {
            head_section
        } else {
            match head_rows {
                Some(1) => rows.drain(..1).collect(),
                _ => Vec::new(),
            }
        };
        let head = fit_section(head_cells, columns, simple, self.context)?;
        let rows = fit_section(rows, columns, simple, self.context)?;
        let foot = fit_section(foot_section, columns, simple, self.context)?;
        if self.context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        Ok(Block::Table(Box::new(Table {
            col_specs: specifications.into_iter().map(|(spec, _)| spec).collect(),
            head: TableHead {
                attr: Attr::default(),
                rows: head,
            },
            bodies: vec![TableBody {
                body: rows,
                ..TableBody::default()
            }],
            foot: weavon_ast::TableFoot {
                attr: Attr::default(),
                rows: foot,
            },
            ..Table::default()
        })))
    }

    /// True when the next tokens are `\end{NAME}`.
    fn at_end_of(&self, name: &str) -> bool {
        self.peek_raw().is_some_and(|tok| self.is_word(tok, "end"))
            && self.environment_name_ahead().as_deref() == Some(name)
    }

    /// The tokens of the cells of one row, up to its `\\` (which it
    /// consumes with a star and an option) or the `\end` of the table.
    /// An environment that has its `\end` is one unit of a cell.
    fn row_tokens(&mut self, name: &str, cell_limit: usize) -> R<Vec<Vec<Tok>>> {
        let mut cells = vec![Vec::new()];
        let mut open: Vec<Text> = Vec::new();
        let mut has_url = false;
        let mut nesting = 0isize;
        let mut tab = None;
        let mut steps = 0usize;
        while let Some(&tok) = self.peek_raw() {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                return Err(Stop::Late);
            }
            let is_row_end = open.is_empty()
                && ((tok.tag() == KindTag::Symbol && tok.is_symbol('\\'))
                    || (tok.tag() == KindTag::Word
                        && self.tok_word(&tok) == Some("tabularnewline")));
            if is_row_end {
                self.bump();
                let starred = self.star();
                self.bracket_tokens()?;
                if !starred
                    && cells.len() == 1
                    && cells.at(0).is_empty()
                    && self
                        .peek_raw()
                        .is_some_and(|tok| tok.tag() == KindTag::Open)
                {
                    continue;
                }
                break;
            }
            match tok.tag() {
                KindTag::Word => match self.tok_word(&tok) {
                    Some("begin") if self.begin_is_closed() => {
                        open.push(self.environment_name_ahead().unwrap_or_default());
                    }
                    Some("end") => {
                        let ahead = self.environment_name_ahead();
                        if open.is_empty() && ahead.as_deref() == Some(name) {
                            break;
                        }
                        if open.last() == ahead.as_ref() {
                            open.pop();
                        }
                    }
                    Some("parbox") if open.is_empty() => {
                        if let Some(cell) = cells.last_mut() {
                            self.unknown_command_tokens(Some(cell))?;
                        }
                        continue;
                    }
                    Some("url" | "href" | "nolinkurl" | "verb")
                        if open.is_empty() && (self.next_depth() == 0 || nesting > 0) =>
                    {
                        has_url = true;
                    }
                    _ => {}
                },
                KindTag::Tab if open.is_empty() => {
                    if cells.len() == cell_limit {
                        return Err(Stop::TableLimit);
                    }
                    tab = self.bump();
                    nesting = 0;
                    cells.push(Vec::new());
                    continue;
                }
                KindTag::Open => nesting += 1,
                KindTag::Close => nesting -= 1,
                _ => {}
            }
            if let (Some(tok), Some(cell)) = (self.bump(), cells.last_mut()) {
                cell.push(tok);
            }
        }
        if has_url
            && !self.native_features
            && let Some(tab) = tab
        {
            self.repeat_cells_after_urls(&mut cells, tab);
        }
        Ok(cells)
    }

    /// True when the next `\begin` has its `\end` in the input. A token of a
    /// macro expansion counts as closed.
    pub(super) fn begin_is_closed(&self) -> bool {
        if !self.pending.is_empty() {
            return true;
        }
        self.environment_marks()
            .is_closed_begin(self.raw_position())
    }

    /// A parse error inside a cell ends the cell, and the cell keeps the
    /// blocks before the error, as in Pandoc. An error of `$` math fails the
    /// table instead.
    pub(super) fn cell(&mut self, tokens: Vec<Tok>) -> R<Cell> {
        if let Some(cell) = self.plain_cell(&tokens)? {
            return Ok(cell);
        }
        self.scope(|parser| {
            parser.with_tokens(tokens, |parser| {
                let saved = (parser.cell_copies, parser.top_depth);
                (parser.cell_copies, parser.top_depth) = (parser.copies, parser.depth);
                let cell = parser.cell_content();
                (parser.cell_copies, parser.top_depth) = saved;
                cell
            })
        })
    }

    fn plain_cell(&mut self, tokens: &[Tok]) -> R<Option<Cell>> {
        if plain_scans()
            || self.spans.is_some()
            || self.depth >= self.max_depth
            || !self.may_copy(tokens.len())
        {
            return Ok(None);
        }
        let mut inlines = self.take_inlines();
        let code_text = self.code_text > 0;
        let bumps = plain_cell_inlines(tokens, self.input, code_text, self.context, &mut inlines)?;
        let Some(bumps) = bumps else {
            self.recycle_inlines(inlines);
            return Ok(None);
        };
        self.bumps += bumps;
        let inlines = self.finish_inlines_trimmed(inlines);
        let mut cell = Cell::default();
        if !inlines.is_empty() {
            self.round(&mut Rounds::default())?;
            cell.content = vec![Block::Para(inlines)];
        }
        Ok(Some(cell))
    }

    fn cell_content(&mut self) -> R<Cell> {
        let mut cell = Cell::default();
        self.skip_spaces();
        if self.peek_tag()? == Some(KindTag::Word) {
            let word = self
                .peek_raw()
                .and_then(|tok| self.tok_word_cow(tok))
                .unwrap_or_default();
            if word == "label" && !self.raw_tex() && !self.starred_label_at(1) {
                self.check_argument("label", 1)?;
                self.bump();
                self.star();
                self.skip_options()?;
                let label = self.argument_text()?;
                if let Some(float) = self.floats.last_mut() {
                    float.label = Some(label);
                }
            } else if word == "multirow" {
                self.parse_multirow(&mut cell)?;
            } else if word == "tabularnewline" {
                self.bump();
            } else if word == "multicolumn" {
                self.bump();
                let span = self.argument_text()?;
                let spec = self.argument_tokens().unwrap_or_default();
                cell.col_span = span.trim().parse().unwrap_or(1);
                cell.align = column_specifications(
                    &spec,
                    self.context.limits.max_table_cells,
                    self.max_depth.min(64),
                    false,
                    (self.input, &self.pool),
                )?
                .0
                .first()
                .map_or(Alignment::AlignDefault, |(spec, _)| spec.align);
                let content = self.argument_tokens().unwrap_or_default();
                self.unread(content);
                self.skip_spaces();
                if self.peek_tag()? == Some(KindTag::Word)
                    && self.peek_raw().and_then(|tok| self.tok_word(tok)) == Some("multirow")
                {
                    self.parse_multirow(&mut cell)?;
                }
            }
        }
        match self.blocks_into(&mut cell.content, End::Input) {
            Ok(()) => Ok(cell),
            Err(Stop::Unexpected(_)) if !self.math_failed => Ok(cell),
            Err(other) => Err(other),
        }
    }

    fn parse_multirow(&mut self, cell: &mut Cell) -> R<()> {
        self.bump();
        self.skip_options()?;
        let span = self.argument_text()?;
        cell.row_span = span.trim().parse::<i64>().unwrap_or(1).max(1);
        self.skip_options()?;
        self.argument_tokens();
        self.skip_options()?;
        let content = self.argument_tokens().unwrap_or_default();
        self.unread(content);
        Ok(())
    }

    /// Skips the spaces, rules, and `longtable` section markers between rows.
    fn skip_rules(&mut self, is_longtable: bool) -> R<TableRuleMarker> {
        let mut marker = TableRuleMarker::default();
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.skip_blank();
            if self.peek_tag()? != Some(KindTag::Word) {
                return Ok(marker);
            }
            let Some(word) = self.peek_raw().and_then(|tok| self.tok_word(tok)) else {
                return Ok(marker);
            };
            weavon_ast::match_name! { word,
                "hline" | "toprule" | "midrule" | "bottomrule" => {
                    self.bump();
                    marker.saw_rule = true;
                },
                "noalign" => {
                    self.bump();
                    self.argument_tokens();
                },
                "endfirsthead" => {
                    if is_longtable {
                        self.bump();
                        marker.end_first_head = true;
                        marker.saw_rule = true;
                    } else {
                        return Ok(marker);
                    }
                },
                "endhead" => {
                    if is_longtable {
                        self.bump();
                        marker.end_head = true;
                        marker.saw_rule = true;
                    } else {
                        return Ok(marker);
                    }
                },
                "endfoot" => {
                    if is_longtable {
                        self.bump();
                        marker.end_foot = true;
                    } else {
                        return Ok(marker);
                    }
                },
                "endlastfoot" => {
                    if is_longtable {
                        self.bump();
                        marker.end_last_foot = true;
                    } else {
                        return Ok(marker);
                    }
                },
                "cline" => {
                    self.bump();
                    marker.saw_rule = true;
                    return Ok(marker);
                },
                "cmidrule" => {
                    self.bump();
                    self.skip_options()?;
                    self.skip_spaces();
                    if self.peek_raw().is_some_and(|tok| tok.is_other('(')) {
                        self.bump();
                        let mut depth = 1usize;
                        let mut paren_rounds = Rounds::default();
                        while let Some(tok) = self.bump() {
                            self.round(&mut paren_rounds)?;
                            match tok.kind() {
                                Kind::Other('(') => depth += 1,
                                Kind::Other(')') => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    marker.saw_rule = true;
                    return Ok(marker);
                },
                _ => return Ok(marker),
            }
        }
    }
}

#[derive(Default)]
struct TableRuleMarker {
    saw_rule: bool,
    end_first_head: bool,
    end_head: bool,
    end_foot: bool,
    end_last_foot: bool,
}

/// Fits all rows of a table section (`head` or `body`) to the column count:
/// clamps `row_span` to the remaining rows in the section, elides placeholder
/// cells covered by an earlier row's `\multirow`, drops cells past the last
/// column, and pads short rows with empty cells. In a table where each cell
/// holds one paragraph at most, the paragraphs are plain.
fn fit_section(
    rows: Vec<Vec<Cell>>,
    columns: usize,
    simple: bool,
    context: &Context,
) -> R<Vec<Row>> {
    if rows.iter().all(|cells| {
        cells.len() == columns && cells.iter().all(|c| c.row_span <= 1 && c.col_span <= 1)
    }) {
        let mut out = Vec::with_capacity(rows.len());
        for (row_idx, mut cells) in rows.into_iter().enumerate() {
            if row_idx & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            for cell in &mut cells {
                cell.col_span = 1;
                cell.row_span = 1;
                if simple
                    && let [block] = cell.content.as_mut_slice()
                    && let Block::Para(inlines) = block
                {
                    *block = Block::Plain(std::mem::take(inlines));
                }
            }
            out.push(Row {
                attr: Attr::default(),
                cells,
            });
        }
        return Ok(out);
    }
    let total_rows = rows.len();
    let mut occupied = vec![0usize; columns];
    let mut out = Vec::with_capacity(total_rows);
    for (row_idx, cells) in rows.into_iter().enumerate() {
        if row_idx & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && context.check_deadline().is_err()
        {
            return Err(Stop::Late);
        }
        let remaining_rows = total_rows - row_idx;
        let mut next_occupied = vec![0usize; columns];
        for (slot, &rem) in next_occupied.iter_mut().zip(&occupied) {
            *slot = rem.saturating_sub(1);
        }
        let mut col = 0usize;
        let mut fitted = Vec::with_capacity(columns);
        let mut emitted_cols = 0usize;
        let free_cols = occupied.iter().filter(|&&rem| rem == 0).count();
        for mut cell in cells {
            if col >= columns {
                break;
            }
            let raw_span = usize::try_from(cell.col_span.max(1))
                .unwrap_or(1)
                .min(columns - col);
            if occupied.copy_at(col) > 0 {
                col += raw_span;
                continue;
            }
            let mut span = 1usize;
            while span < raw_span && occupied.copy_at(col + span) == 0 {
                span += 1;
            }
            let row_span = usize::try_from(cell.row_span.max(1))
                .unwrap_or(1)
                .min(remaining_rows);
            cell.col_span = i64::try_from(span).unwrap_or(1);
            cell.row_span = i64::try_from(row_span).unwrap_or(1);
            if row_span > 1 {
                for slot in next_occupied.at_mut(col..col + span) {
                    *slot = (*slot).max(row_span - 1);
                }
            }
            if simple
                && let [block] = cell.content.as_mut_slice()
                && let Block::Para(inlines) = block
            {
                *block = Block::Plain(std::mem::take(inlines));
            }
            fitted.push(cell);
            emitted_cols += span;
            col += raw_span;
        }
        while emitted_cols < free_cols {
            fitted.push(Cell::default());
            emitted_cols += 1;
        }
        occupied = next_occupied;
        out.push(Row {
            attr: Attr::default(),
            cells: fitted,
        });
    }
    Ok(out)
}

/// The columns of a table with true for a column of math, and true when the
/// last column still takes a group. Each column takes one group after it, on
/// the same line or on the next one, and the group can hold its width. A strict
/// list with a token that Pandoc does not take in a list, such as `&`, makes
/// the table an environment that Pandoc does not know.
fn column_specifications(
    spec: &[Tok],
    limit: usize,
    depth: usize,
    is_strict: bool,
    (input, pool): (&str, &TextPool),
) -> R<(Vec<(ColSpec, bool)>, bool)> {
    if depth == 0 {
        return Err(Stop::TooDeep);
    }
    let not_a_column = || Err(Stop::Unexpected("unexpected column".into_text()));
    let mut columns = Vec::new();
    let mut takes_group = false;
    let mut iter = spec.iter();
    let mut math_prefix = false;
    let mut math_suffix = false;
    while let Some(tok) = iter.next() {
        let follows_column = std::mem::take(&mut takes_group);
        match tok.kind() {
            Kind::Letters => {
                for letter in tok.text(input, pool).chars() {
                    let align = match letter {
                        'l' | 'X' | 'p' | 'm' | 'b' => Alignment::AlignLeft,
                        'c' => Alignment::AlignCenter,
                        'r' => Alignment::AlignRight,
                        ' ' => continue,
                        _ if is_strict => return not_a_column(),
                        _ => continue,
                    };
                    if columns.len() == limit {
                        return Err(Stop::TableLimit);
                    }
                    let width = ColWidth::ColWidthDefault;
                    columns.push((ColSpec { align, width }, std::mem::take(&mut math_prefix)));
                    math_suffix = false;
                    takes_group = true;
                }
            }
            Kind::Other('*') => {
                let mut count = Text::default();
                skip_column_gap(&mut iter);
                read_token_group(&mut iter, |tok| count.push_str(tok.text(input, pool)));
                let mut repeating = Vec::new();
                skip_column_gap(&mut iter);
                read_token_group(&mut iter, |tok| repeating.push(*tok));
                let Some(count) = count
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|count| *count > 0)
                else {
                    continue;
                };
                // Pandoc knows no repeat that starts with another repeat.
                if is_strict && repeating.first().is_some_and(|tok| tok.is_other('*')) {
                    return not_a_column();
                }
                let available = limit - columns.len();
                let (repeating, repeated_takes_group) = column_specifications(
                    &repeating,
                    available / count,
                    depth - 1,
                    is_strict,
                    (input, pool),
                )?;
                takes_group = repeated_takes_group;
                if !repeating.is_empty() {
                    columns.reserve(repeating.len() * count);
                    for _ in 0..count {
                        columns.extend_from_slice(&repeating);
                    }
                }
            }
            Kind::Other('>' | '<') => {
                let mut text = Text::default();
                read_token_group(&mut iter, |tok| text.push_str(tok.text(input, pool)));
                let math = text.trim() == "$";
                if tok.is_other('>') {
                    math_prefix = math;
                } else if let Some((_, previous)) = columns.last_mut() {
                    math_suffix |= math;
                    *previous &= math_suffix;
                }
            }
            Kind::Other('@') => read_token_group(&mut iter, |_| {}),
            Kind::Other('!') if !is_strict => read_token_group(&mut iter, |_| {}),
            Kind::Space | Kind::Newline | Kind::Comment => takes_group = follows_column,
            Kind::Other('|') | Kind::Par | Kind::Close => {}
            Kind::Open if follows_column => {
                let mut text = Text::default();
                let mut group = std::iter::once(tok).chain(&mut iter);
                read_token_group(&mut group, |tok| text.push_str(tok.text(input, pool)));
                if let Some((column, _)) = columns.last_mut() {
                    column.width = relative_column_width(&text);
                }
            }
            _ if is_strict => return not_a_column(),
            _ => {}
        }
    }
    Ok((columns, takes_group))
}

fn skip_column_gap(tokens: &mut std::slice::Iter<'_, Tok>) {
    while (tokens.as_slice().first())
        .is_some_and(|tok| matches!(tok.kind(), Kind::Space | Kind::Newline | Kind::Comment))
    {
        tokens.next();
    }
}

pub(super) fn read_token_group<'a>(
    iter: &mut impl Iterator<Item = &'a Tok>,
    mut read: impl FnMut(&Tok),
) {
    let mut nesting = 0usize;
    for tok in iter {
        match tok.kind() {
            Kind::Open => nesting += 1,
            Kind::Close => {
                nesting = nesting.saturating_sub(1);
                if nesting == 0 {
                    return;
                }
            }
            _ if nesting == 0 => return,
            _ => {}
        }
        if nesting != 1 || tok.tag() != KindTag::Open {
            read(tok);
        }
    }
}

fn relative_column_width(text: &str) -> ColWidth {
    text.strip_suffix(r"\linewidth")
        .map(str::trim)
        .filter(|width| width.starts_with(|ch: char| ch.is_ascii_digit()))
        .and_then(|width| width.parse::<f64>().ok())
        .filter(|width| width.is_finite() && *width >= 0.0)
        .map_or(ColWidth::ColWidthDefault, ColWidth::ColWidth)
}

/// Removes from `node` each empty span of `\label{label}` and the space or
/// line end directly after it, as Pandoc does when the label names the table
/// or the theorem that holds the span.
pub(super) fn remove_label_spans<T: Walkable + ?Sized>(node: &mut T, label: &str) {
    struct LabelSpans<'l>(&'l str);
    impl VisitorMut for LabelSpans<'_> {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let mut after_label = false;
            inlines.retain(|inline| {
                let keep = if is_label_span(inline, self.0) {
                    false
                } else {
                    !(after_label && matches!(inline, Inline::Space | Inline::SoftBreak))
                };
                after_label = !keep;
                keep
            });
        }
    }
    walk_mut(node, &mut LabelSpans(label));
}

pub(super) fn is_label_span(inline: &Inline, label: &str) -> bool {
    matches!(
        inline,
        Inline::Span(b)
            if b.0.id.as_str() == label
                && b.0.classes.is_empty()
                && b.1.is_empty()
                && matches!(
                    b.0.attributes.as_slice(),
                    [(k, v)] if k.as_str() == "label" && v.as_str() == label
                )
    )
}
