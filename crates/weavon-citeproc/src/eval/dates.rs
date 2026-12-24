use super::*;
use weavon_ast::SortCold as _;

impl<'a> Eval<'a, '_> {
    /// `eDate`. A date form of the locale gives the parts; the parts of the
    /// element change their forms.
    pub(super) fn date(
        &mut self,
        variable: &Variable,
        date_type: DateType,
        show: Option<ShowDateParts>,
        parts: &[DatePart],
        formatting: &Formatting,
        depth: usize,
    ) -> Result<Output, EvalError> {
        if variable.as_str().is_empty() {
            self.warnings
                .push("skipping date element with no variable attribute set".into());
            return Ok(Output::Null);
        }
        let value = self.ask_variable(variable.folded_name());
        if value.is_some() {
            self.delete_substituted(variable.folded_name());
        }
        let date = match value.as_deref() {
            None => return Ok(Output::Null),
            Some(Val::Date(date)) => date,
            Some(_) => {
                self.warnings.push(weavon_data::concat2(
                    "date element for variable with non-date value ",
                    variable.as_str(),
                ));
                return Ok(Output::Null);
            }
        };
        let shown = |part: &DatePart| match show {
            Some(ShowDateParts::Year) => part.name == DatePartName::Year,
            Some(ShowDateParts::YearMonth) => part.name != DatePartName::Day,
            Some(ShowDateParts::YearMonthDay) | None => true,
        };
        let mut first_part: [Option<&DatePart>; 3] = [None; 3];
        for part in parts {
            first_part[date_part_index(part.name)].get_or_insert(part);
        }
        let (parts, formatting): (Vec<Cow<DatePart>>, Formatting) =
            match self.locale.date(date_type) {
                Some(Element {
                    kind:
                        ElementType::Date {
                            parts: locale_parts,
                            ..
                        },
                    formatting: locale_formatting,
                }) => (
                    locale_parts
                        .iter()
                        .map(|old| match first_part[date_part_index(old.name)] {
                            Some(new) => Cow::Owned(DatePart {
                                formatting: old.formatting.combine(&new.formatting),
                                ..new.clone()
                            }),
                            None => Cow::Borrowed(old),
                        })
                        .filter(|part| shown(part))
                        .collect(),
                    formatting.combine(locale_formatting),
                ),
                _ => (
                    parts
                        .iter()
                        .filter(|p| shown(p))
                        .map(Cow::Borrowed)
                        .collect(),
                    formatting.clone(),
                ),
            };
        if let Some(text) = &date.literal {
            // A literal stands for the year: parts with no year leave it out.
            if parts.is_empty() || parts.iter().any(|p| p.name == DatePartName::Year) {
                return Ok(output::formatted(
                    formatting,
                    vec![Output::Literal(output::from_text(text))],
                ));
            }
            self.update_var_count(0, -1);
            return Ok(Output::Null);
        }
        let mut dates = date.parts.clone();
        if let (Some(season), [DateParts(year)]) = (date.season, dates.as_slice())
            && let [year] = year.as_slice()
        {
            dates = vec![DateParts(vec![*year, season.wrapping_add(12)])];
        }
        let mut xs = if self.in_sort_key {
            let sort_date = |ymd: Ymd| format_sort_date(&parts, ymd);
            match (dates.first(), dates.get(1)) {
                (first, None) => vec![sort_date(bind_date_parts(first))],
                (first, Some(next)) => vec![
                    sort_date(bind_date_parts(first)),
                    Output::Literal(output::from_text("-")),
                    sort_date(bind_date_parts(Some(next))),
                ],
            }
        } else {
            self.date_parts(&parts, dates.first(), dates.get(1), depth)?
        };
        if xs.iter().all(Output::is_null) {
            self.update_var_count(0, -1);
        }
        xs.extend(self.year_suffix());
        Ok(Output::Tagged(
            Tag::Date(Box::new(date.clone())),
            Box::new(output::formatted(formatting, xs)),
        ))
    }

    /// `formatDateParts`: one date, or a range that shows the parts that
    /// are equal once.
    fn date_parts(
        &mut self,
        specs: &[Cow<DatePart>],
        date: Option<&DateParts>,
        next: Option<&DateParts>,
        depth: usize,
    ) -> Result<Vec<Output>, EvalError> {
        let ymd = bind_date_parts(date);
        let Some(next) = next.map(|next| bind_date_parts(Some(next))) else {
            let mut out = Vec::with_capacity(specs.len());
            for spec in specs {
                out.push(self.date_part(ymd, spec, depth)?);
            }
            return Ok(out);
        };
        let index = date_part_index;
        let mut names: Vec<DatePartName> = specs.iter().map(|p| p.name).collect();
        names.sort_cold();
        let mut same = [false; 3];
        for name in names {
            if ymd[index(name)] != next[index(name)] {
                break;
            }
            same[index(name)] = true;
        }
        let is_same = |p: &Cow<DatePart>| same[index(p.name)];
        let split = specs
            .iter()
            .position(|p| !is_same(p))
            .unwrap_or(specs.len());
        let (sames1, rest) = specs.split_at(split);
        let split = rest.iter().position(is_same).unwrap_or(rest.len());
        let (diffs, sames2) = rest.split_at(split);
        let sames1 = self.date_parts_present(ymd, sames1, depth)?;
        let mut left = self.date_parts_present(ymd, diffs, depth)?;
        let mut right = self.date_parts_present(next, diffs, depth)?;
        let sames2 = self.date_parts_present(ymd, sames2, depth)?;
        let range_delimiter = diffs
            .iter()
            .min_by_key(|p| p.name)
            .map(|p| p.range_delimiter.clone());
        let open_range = next == [Some(0), None, None];
        if open_range {
            let mut parts = sames1;
            parts.extend(left);
            remove_last_suffix(&mut parts);
            return Ok(vec![Output::Formatted(
                Box::new(Formatting {
                    suffix: range_delimiter,
                    ..Formatting::default()
                }),
                parts,
            )]);
        }
        remove_last_suffix(&mut left);
        if let Some(Output::Formatted(f, _)) = right.first_mut() {
            f.prefix = None;
        }
        let mut out = sames1;
        match left.pop() {
            Some(last) => {
                out.extend(left);
                let mut right = right.into_iter();
                let first = right.next().unwrap_or(Output::Literal(Vec::new()));
                out.push(Output::Formatted(
                    Box::new(Formatting {
                        delimiter: range_delimiter,
                        ..Formatting::default()
                    }),
                    vec![last, first],
                ));
                out.extend(right);
            }
            None => out.append(&mut right),
        }
        out.extend(sames2);
        remove_last_suffix(&mut out);
        Ok(out)
    }

    /// The parts of a date that give output.
    fn date_parts_present(
        &mut self,
        ymd: Ymd,
        specs: &[Cow<DatePart>],
        depth: usize,
    ) -> Result<Vec<Output>, EvalError> {
        let mut out = Vec::with_capacity(specs.len());
        for spec in specs {
            let part = self.date_part(ymd, spec, depth)?;
            if !part.is_null() {
                out.push(part);
            }
        }
        Ok(out)
    }

    /// `eDP`: one part of a date.
    fn date_part(&mut self, ymd: Ymd, spec: &DatePart, depth: usize) -> Result<Output, EvalError> {
        let is_year = spec.name == DatePartName::Year;
        let Some(n) = ymd[date_part_index(spec.name)] else {
            return Ok(Output::Null);
        };
        if n == 0 && is_year {
            return Ok(Output::Literal(Vec::new()));
        }
        let era = match n {
            _ if !is_year => None,
            n if n < 0 => Some("bc"),
            1..=999 => Some("ad"),
            _ => None,
        };
        let suffix = match era {
            Some(era) => self.term(term_named(era), depth)?,
            None => Output::Null,
        };
        let n = if is_year { n.wrapping_abs() } else { n };
        let text = |text: String| Ok(Output::Literal(output::from_text(&text)));
        let main = match spec.form {
            DatePartForm::Numeric => text(weavon_data::i64_str(n)),
            DatePartForm::NumericLeadingZeros => text(weavon_data::prefix_i64_padded("", n, 2)),
            DatePartForm::Ordinal => {
                if self.locale.limit_day_ordinals_to_day_1 == Some(true) && n != 1 {
                    text(weavon_data::i64_str(n))
                } else {
                    self.eval_number(NumberForm::Ordinal, None, &Val::Num(n), depth)
                }
            }
            form @ (DatePartForm::Long | DatePartForm::Short) => {
                let term = |name| TermKey {
                    form: if form == DatePartForm::Short {
                        TermForm::Short
                    } else {
                        TermForm::Long
                    },
                    ..term_named(name)
                };
                match spec.name {
                    DatePartName::Month if n <= 0 => Ok(Output::Null),
                    DatePartName::Month if n <= 12 => {
                        let name = weavon_data::prefix_i64_padded("month-", n, 2);
                        self.term(term(&name), depth)
                    }
                    DatePartName::Month => {
                        let season = match n {
                            13..=16 => n - 12,
                            17..=20 => n - 16,
                            _ => n - 20,
                        };
                        let name = weavon_data::prefix_i64_padded("season-", season, 2);
                        self.term(term(&name), depth)
                    }
                    _ => text(weavon_data::i64_str(n)),
                }
            }
        }?;
        Ok(output::formatted(
            spec.formatting.clone(),
            vec![main, suffix],
        ))
    }
}

/// `formatSortDate`: the parts of the date that the element shows, as
/// digits that sort (the year plus 5000).
fn format_sort_date(specs: &[Cow<DatePart>], ymd: Ymd) -> Output {
    let has = |name: DatePartName| specs.iter().any(|p| p.name == name);
    let mut text = String::new();
    if let (Some(year), true) = (ymd[0], has(DatePartName::Year)) {
        weavon_data::push_i64_padded(&mut text, year.saturating_add(5000), 4);
    }
    if let (Some(month), true) = (ymd[1], has(DatePartName::Month)) {
        weavon_data::push_i64_padded(&mut text, month, 2);
    }
    if let (Some(day), true) = (ymd[2], has(DatePartName::Day)) {
        weavon_data::push_i64_padded(&mut text, day, 2);
    }
    Output::Literal(output::from_text(&text))
}

/// The place of a date part in [`Ymd`].
fn date_part_index(name: DatePartName) -> usize {
    match name {
        DatePartName::Year => 0,
        DatePartName::Month => 1,
        DatePartName::Day => 2,
    }
}

fn bind_date_parts(date: Option<&DateParts>) -> Ymd {
    match date.map(|d| d.0.as_slice()) {
        Some([y, m, d, ..]) => [Some(*y), Some(*m), Some(*d)],
        Some([y, m]) => [Some(*y), Some(*m), None],
        Some([y]) => [Some(*y), None, None],
        _ => [None; 3],
    }
}

/// `removeLastSuffix`: the last part loses its suffix when it is formatted.
fn remove_last_suffix(parts: &mut [Output]) {
    if let Some(Output::Formatted(f, _)) = parts.last_mut() {
        f.suffix = None;
    }
}
