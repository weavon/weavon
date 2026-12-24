use super::*;

impl<'a> Eval<'a, '_> {
    /// `eNames`: the names of the variables, or the first `substitute`
    /// element that gives output when all variables are empty.
    pub(super) fn names(
        &mut self,
        variables: &[Variable],
        own_format: &NamesFormat,
        substitute: &[Element],
        element_formatting: &Formatting,
        depth: usize,
    ) -> Result<Output, EvalError> {
        let mut formatting = element_formatting.clone();
        if formatting.delimiter.is_none() {
            formatting.delimiter = self.name_format.delimiter.map(str::to_owned);
        }
        let names_format = match &self.substitute_names_form {
            None => Cow::Borrowed(own_format),
            Some(outer) => Cow::Owned(NamesFormat {
                // `sort_DropNameLabelInSort.txt`.
                label: if self.in_sort_key {
                    None
                } else {
                    own_format.label.clone().or_else(|| outer.label.clone())
                },
                et_al: own_format.et_al.clone().or_else(|| outer.et_al.clone()),
                name: own_format.name.clone().or_else(|| outer.name.clone()),
                label_before_name: if own_format.name.is_some() && own_format.label.is_some() {
                    own_format.label_before_name
                } else {
                    outer.label_before_name
                },
            }),
        };
        let mut names: Vec<VariableName> = variables.iter().map(VariableName::from).collect();
        let has = |name: &str| variables.iter().any(|v| v.as_str() == name);
        if has("editor") && has("translator") {
            let editor = self.ask_variable("editor");
            let translator = self.ask_variable("translator");
            let form = match &names_format.label {
                Some((form, _, _)) => *form,
                None => TermForm::Long,
            };
            let term = self.term(
                TermKey {
                    form,
                    ..term_named("editortranslator")
                },
                depth,
            )?;
            if editor == translator && !term.is_null() {
                names.retain(|name| !matches!(name.original, "editor" | "translator"));
                let both = "editortranslator";
                names.insert_at(
                    0,
                    VariableName {
                        original: both,
                        folded: both,
                    },
                );
            }
        }
        let outer_formatting = Formatting {
            prefix: None,
            suffix: None,
            delimiter: None,
            ..formatting.clone()
        };
        let (name_format, name_formatting) = match &names_format.name {
            None => (self.name_format, outer_formatting),
            Some((own, f)) => (self.name_format.with(own), f.combine(&outer_formatting)),
        };
        let mut contributions = Vec::with_capacity(names.len());
        for name in names {
            let asked = match name.folded {
                "editortranslator" => "editor",
                folded => folded,
            };
            contributions.push((name, self.ask_variable(asked)));
        }
        if contributions.iter().all(|(_, value)| value.is_none()) {
            if substitute.is_empty() || self.substitute_names_form.is_some() {
                return Ok(Output::Null);
            }
            let names_format = names_format.into_owned();
            self.substitute_names_form = Some(names_format.clone());
            let found = self.substitute(substitute, depth);
            self.substitute_names_form = None;
            let found = found?;
            return Ok(match found {
                Some(found @ Output::Tagged(Tag::Names { .. }, _)) => {
                    output::formatted(formatting, vec![found])
                }
                found => output::formatted(
                    formatting,
                    vec![Output::Tagged(
                        Tag::Names {
                            variable: String::new(),
                            format: Box::new(names_format),
                            names: Vec::new(),
                        },
                        Box::new(found.unwrap_or(Output::Null)),
                    )],
                ),
            });
        }
        let mut xs = Vec::with_capacity(contributions.len());
        let mut count = 0;
        for (name, value) in &contributions {
            let (x, shown) = self.format_names(
                &names_format,
                &name_format,
                &name_formatting,
                *name,
                value.as_deref(),
                depth,
            )?;
            xs.push(x);
            count += shown;
        }
        for (name, value) in &contributions {
            if value.is_some() {
                self.delete_substituted(name.folded);
            }
        }
        Ok(if name_format.form == Some(NameForm::Count) {
            Output::Literal(output::from_text(&weavon_data::usize_str(count)))
        } else {
            output::formatted(
                Formatting {
                    prefix: formatting.prefix,
                    suffix: formatting.suffix,
                    delimiter: formatting.delimiter,
                    ..Formatting::default()
                },
                xs,
            )
        })
    }

    /// `eSubstitute`: the first output of the first element that gives one.
    fn substitute(
        &mut self,
        elements: &[Element],
        depth: usize,
    ) -> Result<Option<Output>, EvalError> {
        for element in elements {
            let mut outputs = Vec::new();
            self.element(element, depth, &mut outputs)?;
            let found = outputs.into_iter().find(|x| !x.is_null());
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// `formatNames`: the names of one variable with their delimiters, `and`,
    /// `et-al` and the label. The second value counts the names shown.
    fn format_names(
        &mut self,
        names_format: &NamesFormat,
        name_format: &NameOptions,
        formatting: &Formatting,
        variable: VariableName,
        value: Option<&Val<Vec<Inline>>>,
        depth: usize,
    ) -> Result<(Output, usize), EvalError> {
        let names = match value {
            None => return Ok((Output::Null, 0)),
            Some(Val::Names(names)) => names,
            Some(_) => {
                self.warnings.push(weavon_data::concat2(
                    "ignoring non-name value for variable ",
                    variable.original,
                ));
                return Ok((Output::Null, 0));
            }
        };
        let mut formatted_names = Vec::with_capacity(names.len());
        for (order, name) in (1..).zip(names) {
            formatted_names.push(self.format_name(name_format, formatting, order, name));
        }
        let cut = self.et_al_cut(name_format, names);
        let delimiter = name_delimiter(name_format, formatting);
        let label = match &names_format.label {
            Some((form, pluralize, label_formatting)) if !self.in_sort_key => {
                Some(self.label(variable, *form, *pluralize, label_formatting, depth)?)
            }
            _ => None,
        };
        let last_delimiter =
            self.last_name_delimiter(name_format, formatting, &delimiter, names, cut.count);
        let before_et_al = before_et_al(name_format, formatting, &delimiter, names, &cut);
        let et_al = self.et_al_output(names_format, before_et_al, cut.show_last, depth)?;
        let (mut parts, shown) =
            self.join_names(formatted_names, &cut, &et_al, &delimiter, &last_delimiter)?;
        if let Some(label) = label {
            if names_format.label_before_name {
                parts.insert(0, label);
            } else {
                parts.push(label);
            }
        }
        Ok((
            Output::Tagged(
                Tag::Names {
                    variable: variable.original.to_owned(),
                    // No step after a sort key reads the format.
                    format: Box::new(if self.in_sort_key {
                        NamesFormat::default()
                    } else {
                        names_format.clone()
                    }),
                    names: names.clone(),
                },
                Box::new(output::formatted(Formatting::default(), parts)),
            ),
            shown,
        ))
    }

    fn et_al_cut(&self, name_format: &NameOptions, names: &[Name]) -> EtAlCut {
        let has_subsequent_options = name_format.et_al_subsequent_min.is_some()
            || name_format.et_al_subsequent_use_first.is_some();
        let subsequent = has_subsequent_options && !self.in_bibliography && {
            self.used.positions.set(true);
            self.positions.contains(&Position::Subsequent)
        };
        let (et_al_min, et_al_use_first) = if subsequent {
            (
                name_format.et_al_subsequent_min.or(name_format.et_al_min),
                name_format
                    .et_al_subsequent_use_first
                    .or(name_format.et_al_use_first),
            )
        } else {
            (name_format.et_al_min, name_format.et_al_use_first)
        };
        let count = i64::try_from(names.len()).unwrap_or(i64::MAX);
        let final_is_others = names
            .last()
            .is_some_and(|name| name.literal.as_deref() == Some("others"));
        let names_before_et_al = match et_al_min {
            Some(min) if count >= min => {
                match (self.disamb.and_then(|d| d.et_al_names), et_al_use_first) {
                    (Some(n), Some(m)) => Some(m.max(n)),
                    (_, y) => y,
                }
            }
            Some(_) if final_is_others => Some(count - 1),
            _ => None,
        };
        EtAlCut {
            count,
            names_before_et_al,
            show_last: name_format.et_al_use_last.unwrap_or(false) && !final_is_others,
        }
    }

    fn last_name_delimiter(
        &self,
        name_format: &NameOptions,
        formatting: &Formatting,
        delimiter: &str,
        names: &[Name],
        count: i64,
    ) -> String {
        let and_term = match name_format.and_style {
            Some(TermForm::Symbol) => Some(
                self.lookup_term(TermKey {
                    form: TermForm::Symbol,
                    ..term_named("and")
                })
                .unwrap_or("&"),
            ),
            Some(_) => self.lookup_term(term_named("and")),
            None => None,
        };
        let before_last = match and_term {
            None => delimiter,
            Some(_) => {
                let precedes = name_format
                    .delimiter_precedes_last
                    .unwrap_or(DelimiterPrecedes::Contextual);
                let with_delimiter = match precedes {
                    DelimiterPrecedes::Contextual => count > 2,
                    DelimiterPrecedes::AfterInvertedName => inverted(name_format, names, count - 1),
                    DelimiterPrecedes::Always => true,
                    DelimiterPrecedes::Never => false,
                };
                if with_delimiter { delimiter } else { "" }
            }
        };
        let suffix_ends_space = formatting.suffix.as_deref().is_some_and(ends_with_space);
        let and_pre_space = if before_last.is_empty() {
            if suffix_ends_space { "" } else { " " }
        } else if ends_with_space(before_last) {
            ""
        } else {
            " "
        };
        let and_post_space = if formatting.prefix.as_deref().is_some_and(begins_with_space) {
            ""
        } else {
            " "
        };
        let and_delimiter = and_term
            .map(|term| weavon_data::concat3(and_pre_space, term, and_post_space))
            .unwrap_or_default();
        weavon_data::concat2(before_last, &and_delimiter)
    }

    fn et_al_output(
        &mut self,
        names_format: &NamesFormat,
        before_et_al: String,
        show_last: bool,
        depth: usize,
    ) -> Result<Output, EvalError> {
        let et_al_term = match &names_format.et_al {
            Some((term, _)) => term.as_str(),
            None => "et-al",
        };
        let et_al = match &names_format.et_al {
            Some((term, f)) => {
                let prefix = weavon_data::concat2(&before_et_al, f.prefix.as_deref().unwrap_or(""));
                let f = Formatting {
                    prefix: Some(remove_double_spaces(prefix)),
                    ..f.clone()
                };
                let term = self.term(term_named(term), depth)?;
                self.with_formatting(&f, term)
            }
            None if show_last => Output::Formatted(
                Box::new(Formatting {
                    prefix: Some(before_et_al),
                    ..Formatting::default()
                }),
                vec![Output::Literal(output::from_text("\u{2026} "))],
            ),
            None => Output::Formatted(
                Box::new(Formatting {
                    prefix: Some(before_et_al),
                    ..Formatting::default()
                }),
                vec![self.term(term_named("et-al"), depth)?],
            ),
        };
        Ok(Output::Tagged(
            Tag::Term(Box::new(Term::named(et_al_term))),
            Box::new(et_al),
        ))
    }

    fn join_names(
        &mut self,
        formatted_names: Vec<Output>,
        cut: &EtAlCut,
        et_al: &Output,
        delimiter: &str,
        last_delimiter: &str,
    ) -> Result<(Vec<Output>, usize), EvalError> {
        let with_prefix = |prefix: String, name: Output| {
            output::formatted(
                Formatting {
                    prefix: Some(prefix),
                    ..Formatting::default()
                },
                vec![name],
            )
        };
        let names_before_et_al = cut.names_before_et_al;
        let mut shown = 0;
        let mut parts = Vec::with_capacity(formatted_names.len() + 1);
        for (index, name) in (1..).zip(formatted_names) {
            self.budget.step()?;
            let past_et_al = |by: i64| names_before_et_al.is_some_and(|t| index - 1 - by >= t);
            let part = if names_before_et_al == Some(0) {
                Output::Null
            } else if index == 1 {
                shown += 1;
                name
            } else if names_before_et_al == Some(index - 1) {
                if self.in_sort_key {
                    Output::Null
                } else {
                    et_al.clone()
                }
            } else if index == cut.count && cut.show_last && past_et_al(0) {
                shown += 1;
                name
            } else if past_et_al(1) {
                Output::Null
            } else if self.in_sort_key {
                shown += 1;
                name
            } else if index == cut.count {
                shown += 1;
                with_prefix(last_delimiter.to_owned(), name)
            } else {
                shown += 1;
                with_prefix(delimiter.to_owned(), name)
            };
            parts.push(part);
        }
        Ok((parts, shown))
    }

    /// `formatName`: a literal name, or the parts of a personal name.
    fn format_name(
        &self,
        name_format: &NameOptions,
        formatting: &Formatting,
        order: i64,
        name: &Name,
    ) -> Output {
        let hinted;
        let hint = self.disamb.and_then(|d| d.name_hint(name));
        let name_format = match hint {
            None => name_format,
            Some(hint) => {
                let primary = order == 1;
                let (form, full) = match hint {
                    NameHint::AddInitials => (true, false),
                    NameHint::AddInitialsIfPrimary => (primary, false),
                    NameHint::AddGivenName => (true, true),
                    NameHint::AddGivenNameIfPrimary => (primary, primary),
                };
                hinted = NameOptions {
                    form: if form {
                        Some(NameForm::Long)
                    } else {
                        name_format.form
                    },
                    initialize: if full {
                        Some(false)
                    } else {
                        name_format.initialize
                    },
                    ..*name_format
                };
                &hinted
            }
        };
        let output = match &name.literal {
            Some(text) => {
                let literal = Output::Literal(output::from_text(text));
                output::formatted(
                    formatting.clone(),
                    vec![match name_format.family_formatting {
                        Some(f) => Output::Formatted(Box::new(f.clone()), vec![literal]),
                        None => literal,
                    }],
                )
            }
            None => self.display_name(name_format, formatting, order, name),
        };
        Output::Tagged(Tag::Name(Box::new(name.clone())), Box::new(output))
    }

    /// `getDisplayName`: the parts of a personal name in the order of the
    /// name options.
    fn display_name(
        &self,
        name_format: &NameOptions,
        formatting: &Formatting,
        order: i64,
        name: &Name,
    ) -> Output {
        let options = &self.style.options;
        step();
        let byzantine = name.family.as_deref().is_some_and(output::is_byzantine);
        let lang = self.locale.language.as_ref();
        let separator = name_format.sort_separator.unwrap_or(", ");
        let join = |x: Output, y: Output| join_space(byzantine, x, y);
        let sort_join = |x: Output, y: Output| join_separator(separator, x, y);
        let affixes = |f: Option<&Formatting>, parts: Vec<Output>| {
            let f = f.map_or_else(Formatting::default, |f| Formatting {
                prefix: f.prefix.clone(),
                suffix: f.suffix.clone(),
                ..Formatting::default()
            });
            output::formatted(f, parts)
        };
        let part_formatting = |f: Option<&Formatting>, text: &Option<String>, initialize: bool| {
            let Some(text) = text else {
                return Output::Null;
            };
            let text = match (&name.family, name_format.initialize_with, initialize) {
                (Some(_), Some(with), true) => Cow::Owned(initialize_name(
                    lang,
                    name_format.initialize.unwrap_or(true),
                    options.initialize_with_hyphen,
                    with,
                    text,
                )),
                _ => Cow::Borrowed(text.as_str()),
            };
            let f = f.map_or_else(Formatting::default, |f| Formatting {
                prefix: None,
                suffix: None,
                ..f.clone()
            });
            output::formatted(f, vec![Output::Literal(output::from_text(&text))])
        };
        let family_affixes = |parts| affixes(name_format.family_formatting, parts);
        let given_affixes = |parts| affixes(name_format.given_formatting, parts);
        let non_dropping = || {
            part_formatting(
                name_format.family_formatting,
                &name.non_dropping_particle,
                false,
            )
        };
        let dropping =
            || part_formatting(name_format.given_formatting, &name.dropping_particle, false);
        let given = || part_formatting(name_format.given_formatting, &name.given, true);
        let family = || part_formatting(name_format.family_formatting, &name.family, false);
        let suffix = || match &name.suffix {
            Some(text) => Output::Literal(output::from_text(text)),
            None => Output::Null,
        };
        let as_sort = match name_format.as_sort_order {
            Some(NameAsSortOrder::All) => true,
            Some(NameAsSortOrder::First) => order == 1,
            None => false,
        };
        let form = name_format.form.unwrap_or(NameForm::Long);
        let demote = options.demote_non_dropping_particle;
        let sort_key = self.in_sort_key;
        let output = if byzantine {
            match form {
                NameForm::Long
                    if (demote == DemoteNonDroppingParticle::Never && (sort_key || as_sort))
                        || (demote == DemoteNonDroppingParticle::SortOnly
                            && !sort_key
                            && as_sort) =>
                {
                    sort_join(
                        sort_join(
                            family_affixes(vec![join(non_dropping(), family())]),
                            given_affixes(vec![join(given(), dropping())]),
                        ),
                        suffix(),
                    )
                }
                NameForm::Long
                    if (demote == DemoteNonDroppingParticle::SortOnly && sort_key)
                        || (demote == DemoteNonDroppingParticle::DisplayAndSort
                            && (sort_key || as_sort)) =>
                {
                    sort_join(
                        sort_join(
                            family_affixes(vec![family()]),
                            given_affixes(vec![join(join(given(), dropping()), non_dropping())]),
                        ),
                        suffix(),
                    )
                }
                NameForm::Long if name.comma_suffix => join(
                    given_affixes(vec![given()]),
                    family_affixes(vec![sort_join(
                        join(join(dropping(), non_dropping()), family()),
                        suffix(),
                    )]),
                ),
                NameForm::Long => join(
                    given_affixes(vec![given()]),
                    family_affixes(vec![join(
                        join(join(dropping(), non_dropping()), family()),
                        suffix(),
                    )]),
                ),
                NameForm::Short => family_affixes(vec![join(non_dropping(), family())]),
                NameForm::Count => Output::Null,
            }
        } else {
            match form {
                NameForm::Long => output::formatted(
                    Formatting::default(),
                    vec![family_affixes(vec![family()]), given_affixes(vec![given()])],
                ),
                NameForm::Short => family_affixes(vec![family()]),
                NameForm::Count => Output::Null,
            }
        };
        output::formatted(formatting.clone(), vec![output])
    }
}

/// `<+>` of `getDisplayName`: two name parts with a space between them,
/// except after an apostrophe, a hyphen, an en dash or a no-break space.
fn join_space(byzantine: bool, mut x: Output, y: Output) -> Output {
    if y.is_null() {
        return x;
    }
    if matches!(x, Output::Linked(..)) {
        return output::formatted(
            Formatting {
                delimiter: Some(" ".into()),
                ..Formatting::default()
            },
            vec![x, y],
        );
    }
    match &mut x {
        Output::Null => y,
        Output::Literal(x) => {
            let x = std::mem::take(x);
            let joined = output::stringify(&x)
                .chars()
                .last()
                .is_some_and(|c| matches!(c, '\u{2019}' | '\'' | '-' | '\u{2013}' | '\u{a0}'));
            let delimiter = (byzantine && !joined).then(|| " ".to_owned());
            output::formatted(
                Formatting {
                    delimiter,
                    ..Formatting::default()
                },
                vec![Output::Literal(x), y],
            )
        }
        Output::Formatted(f, x) => {
            let f = std::mem::take(&mut **f);
            let x = std::mem::take(x);
            let delimiter =
                (!f.suffix.as_deref().is_some_and(ends_with_space)).then(|| " ".to_owned());
            output::formatted(
                Formatting {
                    delimiter,
                    ..Formatting::default()
                },
                vec![output::formatted(f, x), y],
            )
        }
        Output::Linked(..) => Output::Null,
        Output::Tagged(_, x) | Output::InNote(x) => {
            join_space(byzantine, std::mem::replace(&mut **x, Output::Null), y)
        }
    }
}

/// `<:>` of `getDisplayName`: two name parts with the sort separator.
fn join_separator(separator: &str, mut x: Output, y: Output) -> Output {
    match (&mut x, y) {
        (_, Output::Null) => x,
        (Output::Null, y) => y,
        (Output::Tagged(_, inner) | Output::InNote(inner), y) => {
            join_separator(separator, std::mem::replace(&mut **inner, Output::Null), y)
        }
        (_, y) => output::formatted(
            Formatting {
                delimiter: Some(separator.to_owned()),
                ..Formatting::default()
            },
            vec![x, y],
        ),
    }
}

/// A word of a given name: `Left` upstream when it is an initial already.
enum Word {
    Initial(String),
    Full(String),
}

/// `initialize`: the given name as initials with `initialize-with` after
/// each one.
pub(crate) fn initialize_name(
    lang: Option<&crate::lang::Lang>,
    make_initials: bool,
    use_hyphen: bool,
    with: &str,
    text: &str,
) -> String {
    let turkish = lang.is_some_and(|lang| lang.language == "tr");
    let mut words = Vec::new();
    let mut current = String::new();
    let take = |current: &mut String| std::mem::take(current);
    for c in text.chars() {
        step();
        match c {
            '.' if current.is_empty() => {}
            '.' => words.push(Word::Initial(take(&mut current))),
            '-' if current.is_empty() => current.push('-'),
            '-' => {
                words.push(Word::Full(take(&mut current)));
                current.push('-');
            }
            ' ' if current.is_empty() => {}
            ' ' if current.chars().count() == 1 => words.push(Word::Initial(take(&mut current))),
            ' ' => words.push(Word::Full(take(&mut current))),
            c => current.push(c),
        }
    }
    match current.chars().count() {
        0 => {}
        1 => words.push(Word::Initial(current)),
        _ => words.push(Word::Full(current)),
    }
    let add_suffix = |t: String| if t.is_empty() { t } else { t + with };
    let caseless = |c: char| {
        is_letter(c)
            && !is_upper(c)
            && !is_lower(c)
            && output::is_byzantine(c.encode_utf8(&mut [0; 4]))
    };
    let to_initial = |t: &str| -> String {
        let mut chars = t.chars();
        match chars.next() {
            Some('-') => match chars.next() {
                Some(c) if is_upper(c) && use_hyphen => {
                    weavon_data::concat2("-", &(to_upper(turkish, c.encode_utf8(&mut [0; 4]))))
                }
                Some(c) if is_upper(c) => to_upper(turkish, c.encode_utf8(&mut [0; 4])),
                _ => String::new(),
            },
            Some(c) if caseless(c) => c.to_string(),
            Some(c) if is_upper(c) => {
                let rest = chars.as_str();
                let mut tail = rest.chars();
                match tail.next() {
                    Some(d)
                        if is_upper(d)
                            && !tail.as_str().is_empty()
                            && tail.as_str().chars().all(is_lower) =>
                    {
                        weavon_data::concat2(
                            (c).encode_utf8(&mut [0; 4]),
                            &(to_lower(turkish, d.encode_utf8(&mut [0; 4]))),
                        )
                    }
                    _ => c.to_string(),
                }
            }
            _ => t.to_owned(),
        }
    };
    let mut out = String::new();
    for word in words {
        step();
        match word {
            Word::Initial(t) => out.push_str(&add_suffix(t)),
            Word::Full(t) if t.chars().all(is_lower) => {
                if ends_with_space(with) {
                    out.push_str(&t);
                    out.push(' ');
                } else {
                    out.push(' ');
                    out.push_str(&t);
                    out.push(' ');
                }
            }
            Word::Full(t) if !output::is_byzantine(&t) || !make_initials => {
                out.push_str(&t);
                out.push(' ');
            }
            Word::Full(t) => out.push_str(&add_suffix(to_initial(&t))),
        }
    }
    out.replace(" -", "-").trim_matches(' ').to_owned()
}

struct EtAlCut {
    count: i64,
    names_before_et_al: Option<i64>,
    show_last: bool,
}

fn name_delimiter(name_format: &NameOptions, formatting: &Formatting) -> String {
    let delimiter = formatting
        .delimiter
        .as_deref()
        .or(name_format.delimiter)
        .unwrap_or(", ");
    let suffix_space = formatting.suffix.as_deref().is_some_and(begins_with_space);
    let prefix_space = formatting.prefix.as_deref().is_some_and(ends_with_space);
    match (suffix_space, prefix_space) {
        (true, true) => crate::haskell::strip(delimiter),
        (true, false) => delimiter.trim_start_matches(crate::haskell::is_space),
        (false, true) => delimiter.trim_end_matches(crate::haskell::is_space),
        (false, false) => delimiter,
    }
    .to_owned()
}

fn before_et_al(
    name_format: &NameOptions,
    formatting: &Formatting,
    delimiter: &str,
    names: &[Name],
    cut: &EtAlCut,
) -> String {
    let et_al_pre_space = if formatting.suffix.as_deref().is_some_and(ends_with_space) {
        ""
    } else {
        " "
    };
    match name_format
        .delimiter_precedes_et_al
        .unwrap_or(DelimiterPrecedes::Contextual)
    {
        DelimiterPrecedes::Contextual
            if cut.count > 2 && cut.names_before_et_al.is_some_and(|t| t > 1) =>
        {
            delimiter
        }
        DelimiterPrecedes::AfterInvertedName
            if cut
                .names_before_et_al
                .is_some_and(|t| inverted(name_format, names, t)) =>
        {
            delimiter
        }
        DelimiterPrecedes::Always => delimiter,
        _ => et_al_pre_space,
    }
    .to_owned()
}

fn inverted(name_format: &NameOptions, names: &[Name], position: i64) -> bool {
    usize::try_from(position - 1)
        .ok()
        .and_then(|index| names.get(index))
        .is_some_and(|name| name.family.is_some())
        && match name_format.as_sort_order {
            Some(NameAsSortOrder::All) => true,
            Some(NameAsSortOrder::First) => position == 1,
            None => false,
        }
}

/// `removeDoubleSpaces`: each run of spaces becomes one space.
fn remove_double_spaces(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !(c == ' ' && out.ends_with(' ')) {
            out.push(c);
        }
    }
    out
}

fn ends_with_space(text: &str) -> bool {
    text.chars().last().is_some_and(crate::haskell::is_space)
}

pub(super) fn begins_with_space(text: &str) -> bool {
    text.chars().next().is_some_and(crate::haskell::is_space)
}
