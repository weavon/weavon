use super::*;

/// Evaluates one citation with the citation layout of `style`: the
/// pipeline of [`crate::citeproc::evaluate`] for a document with this one
/// citation and the references of its items. `locale` is the merged locale
/// of the style. An item with no reference gives the bold identifier and a
/// question mark, with a warning.
pub fn eval_citation(
    style: &Style,
    locale: &Locale,
    citation: &Citation,
    max_depth: usize,
) -> Result<Evaluated, EvalError> {
    let mut seen = HashSet::new();
    let mut references = Vec::new();
    for item in &citation.items {
        if let Some(reference) = item.reference
            && seen.insert(item.id.as_str())
        {
            let mut reference = reference.clone();
            reference.id.clone_from(&item.id);
            references.push(reference);
        }
    }
    let cite = crate::citeproc::Citation {
        id: None,
        note_number: citation.note_number,
        reset_position: false,
        prefix: citation.prefix.clone(),
        suffix: citation.suffix.clone(),
        items: citation
            .items
            .iter()
            .map(|item| crate::citeproc::CitationItem {
                id: item.id.clone(),
                kind: item.kind,
                label: item.label.clone(),
                locator: item.locator.clone(),
                prefix: item.prefix.clone(),
                suffix: item.suffix.clone(),
            })
            .collect(),
    };
    let input = crate::citeproc::Input {
        style,
        locale,
        collator: crate::collate::Collator::root(),
        abbreviations: None,
        references,
        citations: std::slice::from_ref(&cite),
        max_depth,
    };
    let evaluated = crate::citeproc::evaluate(input)?;
    Ok(Evaluated {
        output: evaluated
            .citations
            .into_iter()
            .next()
            .unwrap_or(Output::Null),
        warnings: evaluated.warnings,
    })
}

/// `addCitationAffixes`: the prefix of the citation goes before the prefix
/// of the first item, the suffix after the suffix of the last item.
pub(crate) fn add_citation_affixes(
    citation: &crate::citeproc::Citation,
) -> Cow<'_, [crate::citeproc::CitationItem]> {
    if citation.prefix.is_none() && citation.suffix.is_none() {
        return Cow::Borrowed(&citation.items);
    }
    let mut items = citation.items.clone();
    if let (Some(prefix), Some(first)) = (&citation.prefix, items.first_mut()) {
        let mut joined = crate::csljson::Inlines(prefix.clone());
        joined.extend(first.prefix.take().unwrap_or_default());
        first.prefix = Some(joined.0);
    }
    if let (Some(suffix), Some(last)) = (&citation.suffix, items.last_mut()) {
        let mut joined = crate::csljson::Inlines(last.suffix.take().unwrap_or_default());
        joined.extend(suffix.clone());
        last.suffix = Some(joined.0);
    }
    Cow::Owned(items)
}

/// The steps of `evalItem'` after the evaluation of the layout.
pub(crate) fn wrap_item(
    item: &crate::citeproc::CitationItem,
    mut xs: Vec<Output>,
    is_note: bool,
    second_field_align: bool,
) -> Output {
    if second_field_align {
        xs = align_second_field(xs);
    }
    let whole_sentence = |prefix: &Vec<Inline>| {
        let text = output::stringify(prefix);
        text.ends_with(". ") && text.matches(' ').count() > 1
    };
    if is_note && item.prefix.as_ref().is_some_and(whole_sentence) {
        capitalize_initial_term(&mut xs);
    }
    if item.kind == ItemType::AuthorOnly {
        let x = output::formatted(Formatting::default(), xs);
        xs = vec![first_names(&x).cloned().unwrap_or(Output::Null)];
    }
    let mut x = match output::formatted(Formatting::default(), xs) {
        Output::Null => Output::Null,
        x => Output::Tagged(
            Tag::Item {
                kind: item.kind,
                id: item.id.clone(),
            },
            Box::new(x),
        ),
    };
    if let Some(suffix) = &item.suffix {
        x = output::formatted(
            Formatting::default(),
            vec![
                x,
                Output::Tagged(Tag::Suffix, Box::new(Output::Literal(suffix.clone()))),
            ],
        );
    }
    if let Some(prefix) = &item.prefix {
        x = output::formatted(
            Formatting::default(),
            vec![
                Output::Tagged(Tag::Prefix, Box::new(Output::Literal(prefix.clone()))),
                x,
            ],
        );
    }
    x
}

fn take_first(xs: Vec<Output>) -> Option<(Output, Vec<Output>)> {
    let mut iter = xs.into_iter();
    let first = iter.next()?;
    Some((first, iter.collect()))
}

/// `secondFieldAlign`: the first part goes in the left margin, the rest
/// inline on the right. A link around all parts gives its first part up.
fn align_second_field(mut xs: Vec<Output>) -> Vec<Output> {
    if let [Output::Linked(url, parts)] = xs.as_mut_slice()
        && let Some((first, tail)) = take_first(std::mem::take(parts))
    {
        let rest = Output::Linked(std::mem::take(url), tail);
        return align_second_field(vec![first, rest]);
    }
    let Some((first, xs)) = take_first(xs) else {
        return Vec::new();
    };
    let display = |display, parts| {
        output::formatted(
            Formatting {
                display: Some(display),
                ..Formatting::default()
            },
            parts,
        )
    };
    vec![
        display(crate::types::DisplayStyle::LeftMargin, vec![first]),
        display(crate::types::DisplayStyle::RightInline, xs),
    ]
}

/// `capitalizeInitialTerm`: the first term of the first part, along the
/// first parts, starts with a capital letter.
fn capitalize_initial_term(xs: &mut [Output]) {
    let mut current = xs.first_mut();
    while let Some(x) = current {
        current = match x {
            Output::Tagged(Tag::Term(_), inner) => {
                let term = std::mem::replace(inner.as_mut(), Output::Null);
                **inner = output::formatted(
                    Formatting {
                        text_case: Some(TextCase::CapitalizeFirst),
                        ..Formatting::default()
                    },
                    vec![term],
                );
                None
            }
            Output::Formatted(_, parts) => parts.first_mut(),
            Output::Tagged(_, inner) => Some(inner.as_mut()),
            _ => None,
        };
    }
}

/// `getAuthors`: the first names output in pre-order.
pub(crate) fn first_names(x: &Output) -> Option<&Output> {
    let mut pending = vec![x];
    while let Some(x) = pending.pop() {
        match x {
            Output::Tagged(Tag::Names { .. }, _) => return Some(x),
            Output::Tagged(_, inner) | Output::InNote(inner) => pending.push(inner),
            Output::Formatted(_, parts) | Output::Linked(_, parts) => {
                pending.extend(parts.iter().rev());
            }
            Output::Literal(_) | Output::Null => {}
        }
    }
    None
}

/// `moveSuffixInsideDisplay`: the suffix of the layout goes into the last
/// part with a `display` attribute, along the last parts.
pub(crate) fn move_suffix_inside_display(
    zs: &[Output],
    suffix: &str,
    depth: usize,
) -> Result<Option<Vec<Output>>, EvalError> {
    let depth = depth.checked_sub(1).ok_or(EvalError::TooDeep)?;
    let Some((last, init)) = zs.split_last() else {
        return Ok(None);
    };
    let moved = match last {
        Output::Tagged(tag @ Tag::Item { .. }, inner) => match inner.as_ref() {
            Output::Formatted(f, ys) => move_suffix_inside_display(ys, suffix, depth)?
                .map(|ys| Output::Tagged(tag.clone(), Box::new(Output::Formatted(f.clone(), ys)))),
            _ => None,
        },
        Output::Formatted(f, ys) if f.display.is_some() => {
            let mut f = f.clone();
            f.suffix = Some(weavon_data::concat2(
                f.suffix.as_deref().unwrap_or(""),
                suffix,
            ));
            Some(Output::Formatted(f, ys.clone()))
        }
        Output::Formatted(f, ys) => move_suffix_inside_display(ys, suffix, depth)?
            .map(|ys| Output::Formatted(f.clone(), ys)),
        _ => None,
    };
    Ok(moved.map(|moved| {
        let mut zs = init.to_vec();
        zs.push(moved);
        zs
    }))
}

/// `handleAuthorOnly`: an author-only item at the start of the citation
/// stands apart from the other items.
pub(crate) fn handle_author_only(cite: Output, is_note: bool) -> Output {
    let is_author_only = |x: &Output| {
        matches!(
            x,
            Output::Tagged(
                Tag::Item {
                    kind: ItemType::AuthorOnly,
                    ..
                },
                _
            )
        )
    };
    let apart =
        |x: Output, others: Option<Output>, joined_by: fn(Vec<Output>) -> Output| match others {
            None => joined_by(vec![x]),
            Some(others) if is_note => joined_by(vec![x, Output::InNote(Box::new(others))]),
            Some(others) => joined_by(vec![x, Output::Literal(output::from_text(" ")), others]),
        };
    let formatted: fn(Vec<Output>) -> Output =
        |parts| output::formatted(Formatting::default(), parts);
    let plain: fn(Vec<Output>) -> Output = |parts| Output::Formatted(Box::default(), parts);
    let mut cite = cite;
    if let Output::Formatted(f, xs) = &mut cite
        && xs.first().is_some_and(is_author_only)
        && let Some((x, xs)) = take_first(std::mem::take(xs))
    {
        let f = std::mem::take(&mut **f);
        let others = (!xs.is_empty()).then(|| output::formatted(f, xs));
        return apart(x, others, formatted);
    }
    if let Output::Formatted(f, ys) = &mut cite
        && let Some(Output::Formatted(f2, xs)) = ys.first_mut()
        && xs.first().is_some_and(is_author_only)
        && let Some((x, xs)) = take_first(std::mem::take(xs))
    {
        let f2 = std::mem::take(&mut **f2);
        let f = std::mem::take(&mut **f);
        let ys = take_first(std::mem::take(ys)).map_or_else(Vec::new, |(_, tail)| tail);
        let others = (!xs.is_empty() || !ys.is_empty()).then(|| {
            let mut parts = vec![output::formatted(f2, xs)];
            parts.extend(ys);
            output::formatted(f, parts)
        });
        return apart(x, others, if is_note { formatted } else { plain });
    }
    if is_note {
        Output::InNote(Box::new(cite))
    } else {
        cite
    }
}

/// `removeNamesIfSuppressAuthor` on each part (`transform`): in a
/// suppress-author item, each part equal to the first names is removed.
pub(crate) fn remove_names_if_suppress_author(
    x: &mut Output,
    depth: usize,
) -> Result<(), EvalError> {
    let depth = depth.checked_sub(1).ok_or(EvalError::TooDeep)?;
    for child in children_mut(x) {
        remove_names_if_suppress_author(child, depth)?;
    }
    if let Output::Tagged(
        Tag::Item {
            kind: ItemType::SuppressAuthor,
            ..
        },
        inner,
    ) = x
        && let Some(authors) = first_names(inner).cloned()
    {
        remove_equal(inner, &authors, depth)?;
    }
    Ok(())
}

/// `transform (removeIfEqual y)`: each part equal to `y` becomes nothing.
fn remove_equal(x: &mut Output, y: &Output, depth: usize) -> Result<(), EvalError> {
    let depth = depth.checked_sub(1).ok_or(EvalError::TooDeep)?;
    for child in children_mut(x) {
        remove_equal(child, y, depth)?;
    }
    if x == y {
        *x = Output::Null;
    }
    Ok(())
}

/// The direct output parts of an output (the children of `uniplate`).
pub(crate) fn children_mut(x: &mut Output) -> Vec<&mut Output> {
    match x {
        Output::Formatted(_, parts) | Output::Linked(_, parts) => parts.iter_mut().collect(),
        Output::Tagged(_, inner) | Output::InNote(inner) => vec![inner.as_mut()],
        Output::Literal(_) | Output::Null => Vec::new(),
    }
}

/// `citationLabel`: a trigraph from the names and the year of the reference.
pub(crate) fn citation_label(reference: &Reference<Vec<Inline>>) -> String {
    let names = |variable: &reference::Variable| match reference.variables.get(variable) {
        Some(Val::Names(names)) => {
            let take = match names.len() {
                1 => 4,
                n if n >= 4 => 1,
                _ => 2,
            };
            names
                .iter()
                .take(4)
                .map(|name| {
                    name.family
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .take(take)
                        .collect::<String>()
                })
                .collect()
        }
        _ => String::new(),
    };
    let author = reference::Variable::new("author");
    let name_part = if reference.variables.contains_key(&author) {
        names(&author)
    } else {
        match reference
            .variables
            .keys()
            .find(|v| v.kind() == reference::VariableType::Name)
        {
            Some(variable) => names(variable),
            None => "Xyz".to_owned(),
        }
    };
    let date_part = match reference.variables.get(&reference::Variable::new("issued")) {
        Some(Val::Date(date)) => match date.parts.first().and_then(|p| p.0.first()) {
            Some(year) => weavon_data::prefix_i64_padded("", year.rem_euclid(100), 2),
            None => String::new(),
        },
        _ => String::new(),
    };
    name_part + &date_part
}
