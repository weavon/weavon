//! The numbers of ordered lists, and lists with no blank line between their items.

use weavon_ast::{Block, ListAttributes, ListNumberDelim, ListNumberStyle, roman_numeral};

/// Returns the number of an item in `style`. A letter stands for 1 to 26, and
/// a Roman numeral for 1 to 3,999. Each other number has decimal digits.
pub fn list_number(style: ListNumberStyle, number: i64) -> String {
    use ListNumberStyle::{LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};
    match style {
        LowerAlpha if (1..=26).contains(&number) => letter(b'a', number - 1),
        UpperAlpha if (1..=26).contains(&number) => letter(b'A', number - 1),
        LowerRoman | UpperRoman if number > 0 => roman_numeral(number, style == UpperRoman),
        _ => None,
    }
    .unwrap_or_else(|| weavon_data::i64_str(number))
}

/// Returns the number of the item at `index` of a list that starts at `start`.
/// After `z` the letters start again at `a`, and a number without a Roman
/// numeral is `?`.
pub fn cyclic_list_number(style: ListNumberStyle, start: i64, index: usize) -> String {
    use ListNumberStyle::{LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};
    let index = i64::try_from(index).unwrap_or(i64::MAX);
    let number = start.saturating_add(index);
    let place = || (start.saturating_sub(1).max(0) % 26 + index % 26) % 26;
    match style {
        LowerAlpha => letter(b'a', place()),
        UpperAlpha => letter(b'A', place()),
        LowerRoman | UpperRoman => roman_numeral(number, style == UpperRoman),
        _ => return weavon_data::i64_str(number),
    }
    .unwrap_or_else(|| "?".to_owned())
}

/// Puts the characters of `delim` around the number of an item.
pub fn delimited_number(delim: ListNumberDelim, number: &str) -> String {
    let (open, close) = match delim {
        ListNumberDelim::OneParen => ("", ")"),
        ListNumberDelim::TwoParens => ("(", ")"),
        _ => ("", "."),
    };
    weavon_data::concat3(open, number, close)
}

/// Returns the marker of the item with this number: its [`list_number`] with
/// the characters of the delimiter around it.
pub fn list_marker(attributes: ListAttributes, number: i64) -> String {
    delimited_number(attributes.delim, &list_number(attributes.style, number))
}

fn letter(first: u8, place: i64) -> Option<String> {
    let place = u8::try_from(place).ok()?;
    Some(char::from(first + place).to_string())
}

/// Returns the value of Roman digits in any order. A digit below the digit
/// after it counts as negative. Gives `None` for another character and for a
/// value below 1.
pub fn roman_digits_value(text: &str) -> Option<i64> {
    let mut total = 0;
    let mut previous = 0;
    for digit in text.bytes().rev() {
        let value = match digit.to_ascii_lowercase() {
            b'i' => 1,
            b'v' => 5,
            b'x' => 10,
            b'l' => 50,
            b'c' => 100,
            b'd' => 500,
            b'm' => 1000,
            _ => return None,
        };
        total += if value < previous { -value } else { value };
        previous = value;
    }
    (total > 0).then_some(total)
}

/// Returns whether the last text of a list item is plain text, so that the
/// next item can follow without a blank line.
pub fn ends_with_plain(item: &[Block]) -> bool {
    let last = match item.last() {
        Some(Block::Plain(_)) => return true,
        Some(Block::BulletList(items)) => items.last(),
        Some(Block::OrderedList(list)) => list.1.last(),
        Some(Block::DefinitionList(items)) => {
            items.last().and_then(|(_, definitions)| definitions.last())
        }
        _ => None,
    };
    last.is_some_and(|item| ends_with_plain(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ListNumberStyle::{Decimal, LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};

    #[test]
    fn a_number_without_a_letter_or_numeral_has_decimal_digits() {
        for (style, number, expected) in [
            (LowerAlpha, 1, "a"),
            (UpperAlpha, 26, "Z"),
            (LowerAlpha, 27, "27"),
            (LowerAlpha, 0, "0"),
            (UpperRoman, 3999, "MMMCMXCIX"),
            (LowerRoman, 4, "iv"),
            (LowerRoman, 0, "0"),
            (LowerRoman, 4000, "4000"),
            (Decimal, -3, "-3"),
            (UpperAlpha, i64::MIN, "-9223372036854775808"),
        ] {
            assert_eq!(list_number(style, number), expected);
        }
    }

    #[test]
    fn cyclic_letters_start_again_and_numerals_have_a_limit() {
        for (style, start, index, expected) in [
            (LowerAlpha, 0, 0, "a"),
            (LowerAlpha, 0, 1, "b"),
            (LowerAlpha, 26, 0, "z"),
            (LowerAlpha, 26, 1, "a"),
            (LowerAlpha, 27, 0, "a"),
            (UpperAlpha, 28, 0, "B"),
            (LowerAlpha, i64::MAX, usize::MAX, "n"),
            (UpperRoman, 3999, 0, "MMMCMXCIX"),
            (UpperRoman, 4000, 0, "?"),
            (LowerRoman, 0, 0, ""),
            (LowerRoman, -1, 0, "?"),
            (Decimal, 7, 2, "9"),
        ] {
            assert_eq!(cyclic_list_number(style, start, index), expected);
        }
    }

    #[test]
    fn the_delimiter_goes_around_the_number() {
        for (delim, expected) in [
            (ListNumberDelim::DefaultDelim, "ii."),
            (ListNumberDelim::Period, "ii."),
            (ListNumberDelim::OneParen, "ii)"),
            (ListNumberDelim::TwoParens, "(ii)"),
        ] {
            let attributes = ListAttributes {
                start: 1,
                style: LowerRoman,
                delim,
            };
            assert_eq!(list_marker(attributes, 2), expected);
        }
    }

    #[test]
    fn roman_digits_count_in_any_order() {
        for (text, value) in [
            ("xiv", Some(14)),
            ("IIX", Some(10)),
            ("", None),
            ("ivy", None),
        ] {
            assert_eq!(roman_digits_value(text), value, "{text}");
        }
    }
}
