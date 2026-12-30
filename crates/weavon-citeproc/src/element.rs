//! Formatting attributes, the locale element, terms and dates: a port of
//! `Citeproc.Element` (citeproc 0.14.1.1, BSD-2-Clause, see `NOTICE.md`).

use crate::error::{CiteResult, CiteprocError};
use crate::gather::Gather as _;
use crate::lang::parse_lang;
use crate::types::{
    DatePart, DatePartForm, DatePartName, DateType, DisplayStyle, Element, ElementType, FontStyle,
    FontVariant, FontWeight, Formatting, Locale, ShowDateParts, Term, TermForm, TermGender,
    TermMatch, TermNumber, TextCase, TextDecoration, Variable, VerticalAlign,
};
use crate::xml::XmlElement;
use weavon_ast::slicing::EditExt as _;

/// The formatting attributes of an element (`getFormatting`).
pub(crate) fn formatting(node: &XmlElement) -> Formatting {
    let attr = |name| node.attr(name);
    Formatting {
        lang: None,
        font_style: weavon_ast::match_name! { attr("font-style").unwrap_or_default(),
            "italic" => Some(FontStyle::Italic),
            "oblique" => Some(FontStyle::Oblique),
            "normal" => Some(FontStyle::Normal),
            _ => None,
        },
        font_variant: weavon_ast::match_name! { attr("font-variant").unwrap_or_default(),
            "small-caps" => Some(FontVariant::SmallCaps),
            "normal" => Some(FontVariant::Normal),
            _ => None,
        },
        font_weight: weavon_ast::match_name! { attr("font-weight").unwrap_or_default(),
            "bold" => Some(FontWeight::Bold),
            "light" => Some(FontWeight::Light),
            "normal" => Some(FontWeight::Normal),
            _ => None,
        },
        text_decoration: weavon_ast::match_name! { attr("text-decoration").unwrap_or_default(),
            "underline" => Some(TextDecoration::Underline),
            "none" => Some(TextDecoration::None),
            _ => None,
        },
        vertical_align: weavon_ast::match_name! { attr("vertical-align").unwrap_or_default(),
            "sup" => Some(VerticalAlign::Sup),
            "sub" => Some(VerticalAlign::Sub),
            "baseline" => Some(VerticalAlign::Baseline),
            _ => None,
        },
        prefix: attr("prefix").map(str::to_owned),
        suffix: attr("suffix").map(str::to_owned),
        display: weavon_ast::match_name! { attr("display").unwrap_or_default(),
            "block" => Some(DisplayStyle::Block),
            "left-margin" => Some(DisplayStyle::LeftMargin),
            "right-inline" => Some(DisplayStyle::RightInline),
            "indent" => Some(DisplayStyle::Indent),
            _ => None,
        },
        text_case: weavon_ast::match_name! { attr("text-case").unwrap_or_default(),
            "lowercase" => Some(TextCase::Lowercase),
            "uppercase" => Some(TextCase::Uppercase),
            "capitalize-first" => Some(TextCase::CapitalizeFirst),
            "capitalize-all" => Some(TextCase::CapitalizeAll),
            "sentence" => Some(TextCase::SentenceCase),
            "title" => Some(TextCase::TitleCase),
            _ => None,
        },
        delimiter: attr("delimiter").map(str::to_owned),
        strip_periods: attr("strip-periods") == Some("true"),
        quotes: attr("quotes") == Some("true"),
        affixes_inside: false,
    }
}

/// The `form` of a term, a label or `and` (`Long` by default).
pub(crate) fn term_form(value: Option<&str>) -> TermForm {
    weavon_ast::match_name! { value.unwrap_or_default(),
        "short" => TermForm::Short,
        "verb" => TermForm::Verb,
        "verb-short" => TermForm::VerbShort,
        "symbol" => TermForm::Symbol,
        _ => TermForm::Long,
    }
}

/// A `locale` element (`pLocale`).
pub(crate) fn locale(node: &XmlElement) -> CiteResult<Locale> {
    let language = match node.attr("lang") {
        None => None,
        Some(tag) => Some(parse_lang(tag).map_err(CiteprocError::Parse)?),
    };
    // `mconcat` of attribute maps keeps the first value of each key.
    let mut punctuation_in_quote: Option<bool> = None;
    let mut limit_day_ordinals_to_day_1: Option<bool> = None;
    for options in node.children_named("style-options") {
        for (key, value) in &options.attributes {
            match key.as_str() {
                "punctuation-in-quote" if punctuation_in_quote.is_none() => {
                    punctuation_in_quote = Some(value == "true");
                }
                "limit-day-ordinals-to-day-1" if limit_day_ordinals_to_day_1.is_none() => {
                    limit_day_ordinals_to_day_1 = Some(value == "true");
                }
                _ => {}
            }
        }
    }
    let mut dates: Vec<(DateType, Element)> = Vec::new();
    for date_node in node.children_named("date") {
        let element = date(date_node);
        if let ElementType::Date { date_type, .. } = element.kind
            && !dates.iter().any(|(dt, _)| *dt == date_type)
        {
            dates.push((date_type, element));
        }
    }
    let mut terms: Vec<(String, Vec<(Term, String)>)> = Vec::new();
    for terms_node in node.children_named("terms") {
        for term_node in terms_node.children_named("term") {
            parse_term(&mut terms, term_node)?;
        }
    }
    // The upstream code prepends each term, so the last term of the file comes first.
    for (_, list) in &mut terms {
        list.reverse();
    }
    Ok(Locale {
        language,
        punctuation_in_quote,
        limit_day_ordinals_to_day_1,
        dates,
        terms,
    })
}

fn gender(value: Option<&str>) -> Option<TermGender> {
    weavon_ast::match_name! { value.unwrap_or_default(),
        "masculine" => Some(TermGender::Masculine),
        "feminine" => Some(TermGender::Feminine),
        _ => None,
    }
}

fn parse_term(terms: &mut Vec<(String, Vec<(Term, String)>)>, node: &XmlElement) -> CiteResult<()> {
    let Some(name) = node.attr("name") else {
        return Err(CiteprocError::Parse("Text node has no name attribute".to_owned()).into());
    };
    // Whitespace alone defines an empty term; other whitespace is kept.
    let unless_blank = |text: String| {
        if text.trim().is_empty() {
            String::new()
        } else {
            text
        }
    };
    let joined =
        |child: &str| unless_blank(node.children_named(child).map(XmlElement::text).collect());
    let single = joined("single");
    let multiple = joined("multiple");
    let text = unless_blank(node.text());
    let term = Term {
        name: name.to_owned(),
        form: term_form(node.attr("form")),
        number: None,
        gender: gender(node.attr("gender")),
        gender_form: gender(node.attr("gender-form")),
        matching: weavon_ast::match_name! { node.attr("match").unwrap_or_default(),
            "last-digit" => Some(TermMatch::LastDigit),
            "last-two-digits" => Some(TermMatch::LastTwoDigits),
            "whole-number" => Some(TermMatch::WholeNumber),
            _ => None,
        },
    };
    let idx = match terms.binary_search_by(|(k, _)| k.as_str().cmp(term.name.as_str())) {
        Ok(idx) => idx,
        Err(idx) => {
            terms.insert_at(idx, (term.name.clone(), Vec::new()));
            idx
        }
    };
    let list = &mut terms[idx].1;
    if single.is_empty() {
        list.push((term, text));
    } else {
        let plural = Term {
            number: Some(TermNumber::Plural),
            ..term.clone()
        };
        let singular = Term {
            number: Some(TermNumber::Singular),
            ..term
        };
        list.push((plural, multiple));
        list.push((singular, single));
    }
    Ok(())
}

/// A `date` element (`pDate`).
pub(crate) fn date(node: &XmlElement) -> Element {
    let show_date_parts = weavon_ast::match_name! { node.attr("date-parts").unwrap_or_default(),
        "year-month-day" => Some(ShowDateParts::YearMonthDay),
        "year-month" => Some(ShowDateParts::YearMonth),
        "year" => Some(ShowDateParts::Year),
        _ => None,
    };
    let date_type = weavon_ast::match_name! { node.attr("form").unwrap_or_default(),
        "numeric" => DateType::LocalizedNumeric,
        "text" => DateType::LocalizedText,
        _ => DateType::NonLocalized,
    };
    let parts = node.children_named("date-part").map(date_part).gather();
    Element {
        kind: ElementType::Date {
            variable: Variable::new(node.attr("variable").unwrap_or("")),
            date_type,
            show_date_parts,
            parts,
        },
        formatting: formatting(node),
    }
}

#[inline(never)]
fn date_part(node: &XmlElement) -> DatePart {
    let name = weavon_ast::match_name! { node.attr("name").unwrap_or_default(),
        "day" => DatePartName::Day,
        "month" => DatePartName::Month,
        _ => DatePartName::Year,
    };
    let form = weavon_ast::match_name! { node.attr("form").unwrap_or_default(),
        "numeric" => DatePartForm::Numeric,
        "numeric-leading-zeros" => DatePartForm::NumericLeadingZeros,
        "ordinal" => DatePartForm::Ordinal,
        "long" => DatePartForm::Long,
        "short" => DatePartForm::Short,
        _ => if name == DatePartName::Day { DatePartForm::Numeric } else { DatePartForm::Long },
    };
    DatePart {
        name,
        form,
        range_delimiter: node
            .attr("range-delimiter")
            .unwrap_or("\u{2013}")
            .to_owned(),
        formatting: formatting(node),
    }
}

#[cfg(test)]
mod tests {
    use crate::locale::parse_locale;
    use crate::types::{DateType, ElementType, Term, TermForm, TermGender, TermMatch, TermNumber};

    #[test]
    fn a_locale_reads_terms_dates_and_style_options() {
        let text = "<locale xml:lang=\"xx-YY\"><style-options punctuation-in-quote=\"true\"/>\
            <style-options punctuation-in-quote=\"false\" limit-day-ordinals-to-day-1=\"yes\"/>\
            <date form=\"text\" prefix=\"1\"/><date form=\"text\" prefix=\"2\"/><date form=\"numeric\"/>\
            <terms><term name=\"and\">and</term><term name=\"and\" form=\"symbol\">&amp;</term>\
            <term name=\"page\" form=\"short\"><single>p.</single><multiple>pp.</multiple></term>\
            <term name=\"blank\">  </term><term name=\"ad\"> AD</term>\
            <term name=\"ordinal-01\" gender-form=\"feminine\" match=\"last-two-digits\">e</term>\
            <term name=\"month-01\" gender=\"masculine\">m</term>\
            <term name=\"o\" match=\"last-digit\" form=\"verb\">a</term><term name=\"o\" match=\"whole-number\" form=\"verb-short\">b</term>\
            <term name=\"o\" match=\"x\" gender=\"x\">c</term></terms><terms><term name=\"and\">und</term></terms></locale>";
        let locale = parse_locale(text, 128).unwrap();
        assert_eq!(
            locale
                .language
                .as_ref()
                .map(|l| (l.language.clone(), l.region.clone())),
            Some(("xx".into(), Some("YY".into())))
        );
        assert_eq!(locale.punctuation_in_quote, Some(true));
        assert_eq!(locale.limit_day_ordinals_to_day_1, Some(false));
        assert_eq!(locale.dates.len(), 2);
        assert_eq!(
            locale
                .date(DateType::LocalizedText)
                .unwrap()
                .formatting
                .prefix
                .as_deref(),
            Some("1")
        );
        assert!(matches!(
            locale.date(DateType::LocalizedNumeric).unwrap().kind,
            ElementType::Date { .. }
        ));
        let and: Vec<(TermForm, &str)> = locale
            .term_list("and")
            .unwrap()
            .iter()
            .map(|(t, s)| (t.form, s.as_str()))
            .collect();
        assert_eq!(
            and,
            [
                (TermForm::Long, "und"),
                (TermForm::Symbol, "&"),
                (TermForm::Long, "and")
            ]
        );
        let page: Vec<(Option<TermNumber>, &str)> = locale
            .term_list("page")
            .unwrap()
            .iter()
            .map(|(t, s)| (t.number, s.as_str()))
            .collect();
        assert_eq!(
            page,
            [
                (Some(TermNumber::Singular), "p."),
                (Some(TermNumber::Plural), "pp.")
            ]
        );
        assert_eq!(locale.term_list("page").unwrap()[0].0.form, TermForm::Short);
        assert_eq!(locale.term_list("blank").unwrap()[0].1, "");
        assert_eq!(locale.term_list("ad").unwrap()[0].1, " AD");
        let ordinal = &locale.term_list("ordinal-01").unwrap()[0].0;
        assert_eq!(
            (ordinal.gender_form, ordinal.matching),
            (Some(TermGender::Feminine), Some(TermMatch::LastTwoDigits))
        );
        assert_eq!(
            locale.term_list("month-01").unwrap()[0].0.gender,
            Some(TermGender::Masculine)
        );
        let o: Vec<&Term> = locale
            .term_list("o")
            .unwrap()
            .iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(
            (o[0].matching, o[0].gender, o[0].form),
            (None, None, TermForm::Long)
        );
        assert_eq!(
            (o[1].matching, o[1].form),
            (Some(TermMatch::WholeNumber), TermForm::VerbShort)
        );
        assert_eq!(
            (o[2].matching, o[2].form),
            (Some(TermMatch::LastDigit), TermForm::Verb)
        );
    }

    #[test]
    fn a_locale_without_language_or_options_has_none() {
        let locale = parse_locale("<locale/>", 128).unwrap();
        assert_eq!(locale, crate::types::Locale::default());
        let single_blank = parse_locale("<locale><terms><term name=\"t\"><single> </single><multiple>x</multiple>y</term></terms></locale>", 128).unwrap();
        assert_eq!(
            single_blank.term_list("t").unwrap(),
            [(Term::named("t"), "y".to_owned())]
        );
    }

    #[test]
    fn locale_errors_have_the_upstream_texts() {
        assert_eq!(
            parse_locale("<locale><terms><term>x</term></terms></locale>", 128)
                .unwrap_err()
                .to_string(),
            "CiteprocParseError: Text node has no name attribute"
        );
        assert_eq!(
            parse_locale("<locale xml:lang=\"!\"/>", 128)
                .unwrap_err()
                .to_string(),
            "CiteprocParseError: \"lang\" (line 1, column 1):\nunexpected !\nexpecting language"
        );
        assert_eq!(
            parse_locale("", 128).unwrap_err().to_string(),
            "CiteprocXMLError: 1:1: expected the root element"
        );
    }
}
