use weavon_resolve::resolution::{AmbiguityCode, AskResolution, Candidate, EditOp, Resolution};
use weavon_resolve::{
    AnalysisId, CurrencyCode, Decimal, Evidence, NonEmpty, NonEmptyText, QuantityId, QuoteExcerpt,
    Revision, RuleId, Selection, Sha256Digest, Unit,
};
use weavon_truth_checker as truth;

fn invalid(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(super) fn revision(
    source: &str,
    digest: Sha256Digest,
    segmentation: &str,
) -> Result<Revision, String> {
    Ok(Revision {
        source_id: NonEmptyText::new(source).map_err(invalid)?,
        digest,
        analysis: AnalysisId {
            segmentation_version: NonEmptyText::new(segmentation).map_err(invalid)?,
            fingerprint: None,
        },
    })
}

/// Asks which number of a wrong sum to correct.
///
/// The total or one of its addends can be wrong, and the document does not
/// say which one. So the answer is always a question with one candidate for
/// each number, and each candidate makes the sum true on its own.
///
/// # Errors
///
/// A number of the relation has no form in a resolution.
#[inline(never)]
pub(super) fn question(
    graph: &truth::NumberGraph,
    finding: &truth::Finding,
    source: &Revision,
) -> Result<Resolution, String> {
    let truth::FindingKind::Discrepancy {
        stated,
        expected,
        delta,
        ..
    } = &finding.kind
    else {
        return Err("the finding is not a discrepancy".to_owned());
    };
    let relation = graph
        .relations()
        .iter()
        .find(|relation| relation.id == finding.relation)
        .ok_or_else(|| format!("no relation {}", finding.relation))?;
    let quantity = |id: &str| {
        graph
            .quantities()
            .iter()
            .find(|quantity| quantity.id == id)
            .ok_or_else(|| format!("no quantity {id}"))
    };
    let quote = QuoteExcerpt::first_of(&finding.quote)
        .ok_or_else(|| "the finding has no quote".to_owned())?;

    let mut changes = vec![(quantity(stated)?, Some(*expected))];
    for (input, is_negative) in &relation.inputs {
        let input = quantity(input)?;
        let change = if *is_negative {
            input.value.checked_sub(*delta)
        } else {
            input.value.checked_add(*delta)
        };
        changes.push((input, change));
    }
    let mut candidates = Vec::new();
    for (quantity, value) in changes {
        let value = value.ok_or_else(|| "a sum is too large".to_owned())?;
        candidates.push(candidate(quantity, value, &quote, source)?);
    }
    let ids: Vec<_> = candidates.iter().map(|one| one.id().clone()).collect();
    let candidates = candidates
        .into_iter()
        .map(|one| {
            let others: Vec<_> = ids.iter().filter(|id| *id != one.id()).cloned().collect();
            one.with_conflicts(others)
        })
        .collect();
    let candidates =
        NonEmpty::from_vec(candidates).ok_or_else(|| "the relation has no number".to_owned())?;
    let prompt = NonEmptyText::new(format!("{} Select the number to correct.", finding.message))
        .map_err(invalid)?;
    AskResolution::new(prompt, Some(AmbiguityCode::CandidateRelation), candidates)
        .map(|ask| Resolution::Ask(Box::new(ask)))
        .map_err(invalid)
}

fn candidate(
    quantity: &truth::Quantity,
    value: truth::Fixed,
    quote: &QuoteExcerpt,
    source: &Revision,
) -> Result<Candidate, String> {
    let locator = quantity.locator.parse().map_err(invalid)?;
    let at = Selection::new(locator, source.clone()).map_err(invalid)?;
    let new = reprint(quantity, value)
        .ok_or_else(|| format!("{} cannot be printed again", quantity.raw_text))?;
    let evidence = Evidence {
        at: at.clone(),
        rule: RuleId::new("truth.sum_differs").map_err(invalid)?,
        quote_excerpt: quote.clone(),
        source_digest: source.digest,
        note: None,
    };
    let op = EditOp::SetNumber {
        at,
        quantity_id: QuantityId::new(&*quantity.id).map_err(invalid)?,
        old_raw_text: NonEmptyText::new(&*quantity.raw_text).map_err(invalid)?,
        new_raw_text: NonEmptyText::new(&*new).map_err(invalid)?,
        value: Decimal::new(value.units(), value.exponent())
            .ok_or_else(|| "the power of ten is out of range".to_owned())?,
        unit: unit(&quantity.unit)?,
    };
    let summary = format!("Change {} to {new}.", quantity.raw_text);
    Candidate::new(
        NonEmptyText::new(&*quantity.id).map_err(invalid)?,
        op,
        NonEmpty::new(evidence),
        NonEmptyText::new(summary).map_err(invalid)?,
    )
    .map_err(invalid)
}

/// Prints `value` with the scale, the decimals and the currency sign of the
/// number that it replaces. `None` when the value needs more decimals.
fn reprint(quantity: &truth::Quantity, value: truth::Fixed) -> Option<String> {
    let decimals = i32::try_from(quantity.rounding.shown_decimals).ok()?;
    let step = value.exponent() - (quantity.rounding.header_scale - decimals);
    let units = if step >= 0 {
        value
            .units()
            .checked_mul(10_i128.checked_pow(step.unsigned_abs())?)?
    } else {
        let divisor = 10_i128.checked_pow(step.unsigned_abs())?;
        (value.units() % divisor == 0).then_some(value.units() / divisor)?
    };
    let negative = units < 0;
    let abs_units = units.unsigned_abs();
    let raw = &quantity.raw_text;
    let first = raw.find(|c: char| c.is_ascii_digit())?;
    let last = raw.rfind(|c: char| c.is_ascii_digit())? + 1;
    let digits = format!("{abs_units:0>width$}", width = decimals as usize + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals as usize);
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let point = if fraction.is_empty() { "" } else { "." };
    let prefix = &raw[..first];
    let suffix = &raw[last..];
    let (pre, suf): (std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>) =
        if prefix.contains('(') && suffix.contains(')') {
            if negative {
                (prefix.into(), suffix.into())
            } else {
                (
                    prefix.replacen('(', "", 1).into(),
                    suffix.replacen(')', "", 1).into(),
                )
            }
        } else if prefix.contains(['-', '\u{2212}', '\u{2013}']) {
            if negative {
                (prefix.into(), suffix.into())
            } else {
                (
                    prefix
                        .chars()
                        .filter(|&c| !matches!(c, '-' | '\u{2212}' | '\u{2013}'))
                        .collect::<String>()
                        .into(),
                    suffix.into(),
                )
            }
        } else if suffix.contains(['-', '\u{2212}']) {
            if negative {
                (prefix.into(), suffix.into())
            } else {
                (
                    prefix.into(),
                    suffix
                        .chars()
                        .filter(|&c| !matches!(c, '-' | '\u{2212}'))
                        .collect::<String>()
                        .into(),
                )
            }
        } else if prefix.contains('+') {
            if negative {
                (
                    format!("-{}", prefix.replacen('+', "", 1)).into(),
                    suffix.into(),
                )
            } else {
                (prefix.into(), suffix.into())
            }
        } else if negative {
            (format!("-{prefix}").into(), suffix.into())
        } else {
            (prefix.into(), suffix.into())
        };
    let candidate = format!("{pre}{grouped}{point}{fraction}{suf}");
    truth::parses_to(raw, &candidate, quantity.rounding.header_scale, value).then_some(candidate)
}

fn unit(unit: &truth::Unit) -> Result<Unit, String> {
    let label = |text: &str| NonEmptyText::new(text).map_err(invalid);
    Ok(match unit {
        truth::Unit::Currency(currency) => match currency.code {
            Some(code) => Unit::Currency(CurrencyCode::new(code).map_err(invalid)?),
            None => Unit::CurrencySymbol(label(currency.symbol)?),
        },
        truth::Unit::Percent => Unit::Percent,
        truth::Unit::PercentagePoints => Unit::PercentagePoints,
        truth::Unit::BasisPoints => Unit::BasisPoints,
        truth::Unit::Index { base } => Unit::Index {
            base: base.as_deref().map(label).transpose()?,
        },
        truth::Unit::Count { label: text } => Unit::Count {
            label: label(text)?,
        },
        truth::Unit::Dimensionless => Unit::Dimensionless,
        truth::Unit::Other { label: text } => Unit::Other {
            label: label(text)?,
        },
        other => return Err(format!("the unit {other:?} is not known")),
    })
}
