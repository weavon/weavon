//! The pictures of dates (`\@`) and of numbers (`\#`).

/// A date with a time of day, in the time zone of the reader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    /// The year.
    pub year: i64,
    /// The month, from 1 to 12.
    pub month: u8,
    /// The day of the month, from 1.
    pub day: u8,
    /// The hour, from 0 to 23.
    pub hour: u8,
    /// The minute.
    pub minute: u8,
    /// The second.
    pub second: u8,
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

impl DateTime {
    /// The day of the week, from 0 for Sunday.
    #[must_use]
    pub fn weekday(&self) -> usize {
        let month = i64::from(self.month.max(1));
        // January and February count as months of the year before (Zeller's rule).
        let year = self.year.rem_euclid(400);
        let (year, month) = if month < 3 {
            (year - 1, month + 12)
        } else {
            (year, month)
        };
        let century = year.div_euclid(100);
        let rest = year.rem_euclid(100);
        let sum = i64::from(self.day)
            + 13 * (month + 1) / 5
            + rest
            + rest / 4
            + century.div_euclid(4)
            + 5 * century;
        usize::try_from((sum + 6).rem_euclid(7)).unwrap_or_default()
    }
}

/// Writes a date with a picture such as `dddd, MMMM d, yyyy`. The names are English.
///
/// - `d` and `M` are the day and the month, and `dd` and `MM` have two digits. Three letters
///   give the short name, and four the full name.
/// - `yy` has two digits, and `yyyy` all four.
/// - `h` counts 12 hours, and `H` counts 24. `m` is the minute and `s` the second. Two letters
///   give two digits.
/// - `am/pm` is the half of the day. Word always writes it in capitals.
/// - Text in single quotation marks and all other letters stay as they are.
#[must_use]
pub fn format_date(date: &DateTime, picture: &str) -> String {
    let mut out = String::with_capacity(picture.len() + 8);
    let mut rest = picture;
    while let Some(letter) = rest.chars().next() {
        if letter == '\'' {
            let inside = rest.get(1..).unwrap_or_default();
            let end = inside.find('\'').unwrap_or(inside.len());
            out.push_str(inside.get(..end).unwrap_or_default());
            rest = inside.get(end + 1..).unwrap_or_default();
            continue;
        }
        if let Some(half) = rest
            .get(..5)
            .filter(|half| half.eq_ignore_ascii_case("am/pm"))
        {
            out.push_str(if date.hour < 12 { "AM" } else { "PM" });
            rest = rest.get(half.len()..).unwrap_or_default();
            continue;
        }
        let run = rest
            .chars()
            .take(4)
            .take_while(|next| *next == letter)
            .count();
        let run = run.min(
            if letter == 'y' || letter == 'Y' || letter == 'M' || letter == 'd' || letter == 'D' {
                4
            } else {
                2
            },
        );
        let taken = match date_part(date, letter, run) {
            Some(text) => {
                out.push_str(&text);
                run * letter.len_utf8()
            }
            None => {
                out.push(letter);
                letter.len_utf8()
            }
        };
        rest = rest.get(taken..).unwrap_or_default();
    }
    out
}

fn date_part(date: &DateTime, letter: char, run: usize) -> Option<String> {
    let digits = |value: u8| {
        if run > 1 {
            format!("{value:02}")
        } else {
            value.to_string()
        }
    };
    let name = |names: &[&str], index: usize| {
        let name = names.get(index).copied().unwrap_or_default();
        let length = if run == 3 { 3 } else { name.len() };
        name.get(..length).unwrap_or(name).to_owned()
    };
    Some(match (letter, run) {
        ('d' | 'D', 3..) => name(&DAYS, date.weekday()),
        ('d' | 'D', _) => digits(date.day),
        ('M', 3..) => name(&MONTHS, usize::from(date.month.max(1)) - 1),
        ('M', _) => digits(date.month),
        ('y' | 'Y', 3..) => format!("{:04}", date.year),
        ('y' | 'Y', _) => format!("{:02}", date.year.rem_euclid(100)),
        ('h', _) => digits(match date.hour % 12 {
            0 => 12,
            hour => hour,
        }),
        ('H', _) => digits(date.hour),
        ('m', _) => digits(date.minute),
        ('s' | 'S', _) => digits(date.second),
        _ => return None,
    })
}

/// Writes a number with a picture such as `#,##0.00`.
///
/// `0` is a digit that always shows, `#` one that leaves a space when the number has none, and
/// `x` cuts the digits before it. A comma between the digits groups them by thousands. The
/// parts after a semicolon are for negative numbers and for zero. Grouped numbers omit leading
/// spaces. A non-finite number gives an empty string.
#[must_use]
pub fn format_number(number: f64, picture: &str) -> String {
    if !number.is_finite() {
        return String::new();
    }
    number_picture(&number.abs().to_string(), number < 0.0, picture)
}

pub(super) fn format_integer(number: i64, picture: &str) -> String {
    number_picture(&number.unsigned_abs().to_string(), number < 0, picture)
}

fn number_picture(magnitude: &str, negative: bool, picture: &str) -> String {
    let mut parts = split_parts(picture);
    let positive = parts.next().unwrap_or_default();
    let (shape, signed) = match (parts.next(), parts.next()) {
        (Some(negative_shape), _) if negative => (negative_shape, false),
        (_, Some(zero)) if magnitude == "0" => (zero, false),
        _ => (positive, negative),
    };
    let is_digit = |letter: char| matches!(letter, '0' | '#' | 'x' | 'X');
    let mut quoted = false;
    let mut slots = shape.char_indices().filter_map(|(index, letter)| {
        if letter == '\'' {
            quoted = !quoted;
        }
        (!quoted && is_digit(letter)).then_some(index)
    });
    let Some(first) = slots.next() else {
        return shape.replace('\'', "");
    };
    let last = slots.last().unwrap_or(first);
    let first = if first > 0 && shape.as_bytes().get(first - 1) == Some(&b'.') {
        first - 1
    } else {
        first
    };
    let before = shape[..first].replace('\'', "");
    let digits = &shape[first..=last];
    let after = shape[last + 1..].replace('\'', "");
    let (whole, decimals) = digits.split_once('.').unwrap_or((digits, ""));
    let places = decimals.chars().filter(|letter| is_digit(*letter)).count();
    let (whole_digits, decimal_digits) = round_half_up(magnitude, places);
    let mut out = String::new();
    if signed && (whole_digits != "0" || decimal_digits.contains(|c| c != '0')) {
        out.push('-');
    }
    out.push_str(&before);
    push_whole(whole, &whole_digits, &mut out);
    if !decimals.is_empty() {
        out.push('.');
        push_decimals(decimals, &decimal_digits, &mut out);
    }
    out.push_str(&after);
    out
}

/// Round the decimal digits directly. Binary multiplication can move a half below the midpoint.
fn round_half_up(magnitude: &str, places: usize) -> (String, String) {
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let mut digits = String::from(whole);
    digits.extend(fraction.chars().chain(std::iter::repeat('0')).take(places));
    if fraction
        .as_bytes()
        .get(places)
        .is_some_and(|next| *next >= b'5')
    {
        let mut carry = true;
        let mut zeros = 0;
        while let Some(digit) = digits.pop() {
            if digit != '9' {
                digits.push(char::from(digit as u8 + 1));
                carry = false;
                break;
            }
            zeros += 1;
        }
        if carry {
            digits.push('1');
        }
        digits.extend(std::iter::repeat_n('0', zeros));
    }
    let fraction = digits.split_off(digits.len() - places);
    (digits, fraction)
}

fn push_whole(shape: &str, digits: &str, out: &mut String) {
    let slots: Vec<char> = shape.chars().filter(|letter| *letter != ',').collect();
    let digits = if digits == "0" && !slots.contains(&'0') {
        ""
    } else {
        digits
    };
    let digits = match slots.first() {
        Some('x' | 'X') => digits.get(digits.len().saturating_sub(slots.len())..),
        _ => Some(digits),
    }
    .unwrap_or_default();
    let missing = slots.len().saturating_sub(digits.len());
    let mut row: Vec<char> = Vec::with_capacity(slots.len().max(digits.len()));
    let grouped = shape.contains(',');
    for slot in slots
        .iter()
        .take(missing)
        .skip_while(|slot| grouped && **slot == '#')
    {
        row.push(if *slot == '0' { '0' } else { ' ' });
    }
    if let Some(first) = row.iter().position(|digit| *digit == '0') {
        for digit in row.iter_mut().skip(first) {
            *digit = '0';
        }
    }
    row.extend(digits.chars());
    for (index, digit) in row.iter().enumerate() {
        let left = row.len() - index;
        let earlier = index > 0 && row.get(index - 1) != Some(&' ');
        if grouped && left.is_multiple_of(3) && earlier {
            out.push(',');
        }
        out.push(*digit);
    }
}

/// A `#` at the end leaves a space for a zero.
fn push_decimals(shape: &str, digits: &str, out: &mut String) {
    let slots: Vec<char> = shape.chars().collect();
    let digits: Vec<char> = digits.chars().collect();
    let kept = slots
        .iter()
        .zip(&digits)
        .rposition(|(slot, digit)| *slot != '#' || *digit != '0')
        .map_or(0, |index| index + 1);
    for (index, digit) in digits.iter().enumerate() {
        out.push(if index < kept { *digit } else { ' ' });
    }
}

/// The parts of a number picture between semicolons outside quotation marks.
fn split_parts(picture: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    picture.split(move |letter| {
        if letter == '\'' {
            quoted = !quoted;
        }
        letter == ';' && !quoted
    })
}
