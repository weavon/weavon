//! The label and the start number of an `enumerate`.

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::read_as_int as decimal_wrapping;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// The counter command at the start of an `enumerate`:
    /// `\setcounter{enumN}{VALUE}` gives the start VALUE + 1. Pandoc examines only the first
    /// command of the list, and only a counter name of `enum` and the
    /// letters `i` and `v`, and only a decimal VALUE (64-bit wrap).
    pub(super) fn counter_start(&mut self) -> R<Counter> {
        if self.peek_kind()? != Some(Kind::Word)
            || !self
                .peek_raw()
                .is_some_and(|tok| self.is_word(tok, "setcounter"))
            || self.next_is_other_after('*')
        {
            return Ok(Counter::Absent);
        }
        self.bump();
        let mut texts = Vec::new();
        for _ in 0..2 {
            self.skip_spaces();
            if !self
                .peek_raw()
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                return Ok(Counter::Other);
            }
            texts.push(self.argument_text()?);
        }
        let counter_ok = texts
            .at(0)
            .strip_prefix("enum")
            .is_some_and(|rest| rest.chars().all(|c| matches!(c, 'i' | 'v')));
        if !counter_ok {
            return Ok(Counter::Other);
        }
        Ok(Counter::Enum(
            decimal_wrapping(texts.at(1).trim()).map(|value| value.wrapping_add(1)),
        ))
    }
}

/// The number style and the delimiter of an `enumerate` label such as `(a)`.
pub(super) fn list_label(label: &str) -> (ListNumberStyle, ListNumberDelim) {
    let default = (ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
    let (number, delim) = if let Some(inner) = label
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        (inner, ListNumberDelim::TwoParens)
    } else if let Some(inner) = label.strip_suffix(')') {
        (inner, ListNumberDelim::OneParen)
    } else if let Some(inner) = label.strip_suffix('.') {
        (inner, ListNumberDelim::Period)
    } else {
        return default;
    };
    let style = weavon_ast::match_name! { number,
        "1" => ListNumberStyle::Decimal,
        "a" => ListNumberStyle::LowerAlpha,
        "A" => ListNumberStyle::UpperAlpha,
        "i" => ListNumberStyle::LowerRoman,
        "I" => ListNumberStyle::UpperRoman,
        _ => return default,
    };
    (style, delim)
}

/// The first command of an `enumerate`, as its start number reads it.
pub(super) enum Counter {
    /// No `\setcounter` comes first.
    Absent,
    /// `\setcounter` of an `enum` counter, with VALUE + 1 when VALUE is
    /// decimal. It is a part of the list, also without items.
    Enum(Option<i64>),
    /// `\setcounter` of another counter, or without its two groups.
    Other,
}
