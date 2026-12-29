use crate::coerce::general;
use crate::dates::{Date, day_to_date, month_name, weekday};
use crate::fn_math::{Rounding, round_to};
use crate::workbook::DateSystem;

/// A number format such as `#,##0.00;[Red]-0.00`.
#[derive(Clone, Debug)]
pub(crate) struct Format {
    sections: Vec<Section>,
}

#[derive(Clone, Debug, Default)]
struct Section {
    parts: Vec<Part>,
    condition: Option<(Test, f64)>,
}

#[derive(Clone, Copy, Debug)]
enum Test {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Year,
    /// A month, or a minute beside an hour or a second.
    Month,
    Minute,
    Day,
    Hour,
    Second,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Literal(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// `E+` or `E-`.
    Exponent {
        plus: bool,
    },
    Slash,
    Date(Unit, usize),
    /// Hours, minutes or seconds that do not start again, as in `[h]`.
    Elapsed(Unit, usize),
    /// `AM/PM` or `A/P`.
    Half {
        short: bool,
    },
    /// The digits after the point of the seconds.
    SecondFraction(usize),
    General,
    Text,
}

/// Puts a comma between each group of three digits.
pub(crate) fn group_digits(digits: &str) -> String {
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn unit_of(symbol: char) -> Option<Unit> {
    Some(match symbol.to_ascii_lowercase() {
        'y' => Unit::Year,
        'm' => Unit::Month,
        'd' => Unit::Day,
        'h' => Unit::Hour,
        's' => Unit::Second,
        _ => return None,
    })
}

impl Format {
    /// Returns `None` when Excel does not accept the format.
    pub(crate) fn parse(pattern: &str) -> Option<Self> {
        const MAX_SECTIONS: usize = 4;
        let mut sections = vec![Section::default()];
        let mut rest = pattern;
        while let Some(symbol) = rest.chars().next() {
            let length = symbol.len_utf8();
            let run = rest
                .chars()
                .take_while(|next| next.eq_ignore_ascii_case(&symbol))
                .count();
            let upper = |length: usize| rest.get(..length).map(str::to_ascii_uppercase);
            let section = sections.last_mut()?;
            let mut used = length;
            match symbol {
                ';' => sections.push(Section::default()),
                '"' => {
                    let end = rest.get(1..)?.find('"').unwrap_or(rest.len() - 1);
                    section.literal(rest.get(1..=end)?);
                    used = (end + 2).min(rest.len());
                }
                '\\' | '_' | '*' => {
                    let next = rest.get(1..)?.chars().next()?;
                    match symbol {
                        '\\' => section.literal(next.encode_utf8(&mut [0; 4])),
                        '_' => section.literal(" "),
                        _ => {}
                    }
                    used += next.len_utf8();
                }
                '[' => {
                    let end = rest.find(']')?;
                    section.bracket(rest.get(1..end)?)?;
                    used = end + 1;
                }
                '0' | '#' | '?' => section.parts.push(Part::Digit(symbol)),
                '.' => {
                    let zeros = rest
                        .get(1..)?
                        .bytes()
                        .take_while(|byte| *byte == b'0')
                        .count();
                    if zeros > 0 && section.after_seconds() {
                        section.parts.push(Part::SecondFraction(zeros));
                        used += zeros;
                    } else {
                        section.parts.push(Part::Point);
                    }
                }
                ',' => section.parts.push(Part::Comma),
                '%' => section.parts.push(Part::Percent),
                '/' => section.parts.push(Part::Slash),
                '@' => section.parts.push(Part::Text),
                'E' | 'e' if rest.get(1..)?.starts_with(['+', '-']) => {
                    let plus = rest.get(1..)?.starts_with('+');
                    section.parts.push(Part::Exponent { plus });
                    used = 2;
                }
                _ if upper(7).as_deref() == Some("GENERAL") => {
                    section.parts.push(Part::General);
                    used = 7;
                }
                _ if upper(5).as_deref() == Some("AM/PM") => {
                    section.parts.push(Part::Half { short: false });
                    used = 5;
                }
                _ if upper(3).as_deref() == Some("A/P") => {
                    section.parts.push(Part::Half { short: true });
                    used = 3;
                }
                _ => match unit_of(symbol) {
                    Some(unit) => {
                        section.parts.push(Part::Date(unit, run));
                        used = run;
                    }
                    None if symbol.is_ascii_alphabetic() => return None,
                    None => section.literal(symbol.encode_utf8(&mut [0; 4])),
                },
            }
            rest = rest.get(used..)?;
        }
        sections.iter_mut().for_each(Section::find_minutes);
        (sections.len() <= MAX_SECTIONS).then_some(Self { sections })
    }

    /// Selects the section for a number, and whether it shows the sign itself.
    fn section(&self, number: f64) -> (&Section, bool) {
        const EMPTY: &Section = &Section {
            parts: Vec::new(),
            condition: None,
        };
        let get = |index: usize| self.sections.get(index).unwrap_or(EMPTY);
        let count = self.sections.len().min(3);
        if self
            .sections
            .iter()
            .any(|section| section.condition.is_some())
        {
            let holds = |section: &&Section| section.accepts(number);
            let chosen = self.sections.iter().take(count).position(|s| holds(&s));
            return (get(chosen.unwrap_or(count - 1)), false);
        }
        match count {
            0 | 1 => (get(0), false),
            2 => (get(usize::from(number < 0.0)), number < 0.0),
            _ if number > 0.0 => (get(0), false),
            _ if number < 0.0 => (get(1), true),
            _ => (get(2), false),
        }
    }

    /// Formats a number. Returns `None` for a date outside the calendar.
    pub(crate) fn number(&self, number: f64, dates: DateSystem) -> Option<String> {
        let (section, signed) = self.section(number);
        let is_date = section
            .parts
            .iter()
            .any(|part| matches!(part, Part::Date(..) | Part::Elapsed(..) | Part::Half { .. }));
        if is_date {
            return section.date(number, dates);
        }
        let sign = if number < 0.0 && !signed { "-" } else { "" };
        let body = section.digits(number.abs());
        // Excel leaves out the sign of a number that rounds to 0.
        let zero = !body
            .bytes()
            .any(|byte| byte.is_ascii_digit() && byte != b'0');
        let general = section.parts.contains(&Part::General);
        let placed = section
            .parts
            .iter()
            .any(|part| matches!(part, Part::Digit(_)));
        let sign = if zero && placed && !general { "" } else { sign };
        Some(format!("{sign}{body}"))
    }

    pub(crate) fn text(&self, text: &str) -> String {
        let last = self.sections.last();
        let shows = |section: &&Section| section.parts.contains(&Part::Text);
        let Some(section) = last.filter(|s| shows(s) || self.sections.len() == 4) else {
            return text.to_owned();
        };
        let mut shown = String::new();
        for part in &section.parts {
            match part {
                Part::Literal(literal) => shown.push_str(literal),
                Part::Text => shown.push_str(text),
                _ => {}
            }
        }
        shown
    }
}

impl Section {
    fn literal(&mut self, text: &str) {
        if let Some(Part::Literal(last)) = self.parts.last_mut() {
            last.push_str(text);
        } else {
            self.parts.push(Part::Literal(text.to_owned()));
        }
    }

    fn after_seconds(&self) -> bool {
        matches!(
            self.parts.last(),
            Some(Part::Date(Unit::Second, _) | Part::Elapsed(Unit::Second, _))
        )
    }

    /// Reads a colour, a condition, a currency with a locale, or an elapsed time.
    fn bracket(&mut self, inner: &str) -> Option<()> {
        const TESTS: [(&str, Test); 6] = [
            ("<=", Test::LessEqual),
            (">=", Test::GreaterEqual),
            ("<>", Test::NotEqual),
            ("<", Test::Less),
            (">", Test::Greater),
            ("=", Test::Equal),
        ];
        if let Some(currency) = inner.strip_prefix('$') {
            self.literal(currency.split('-').next().unwrap_or(""));
            return Some(());
        }
        let test = TESTS
            .iter()
            .find_map(|(mark, test)| Some((inner.strip_prefix(mark)?, *test)));
        if let Some((limit, test)) = test {
            self.condition = Some((test, limit.trim().parse().ok()?));
            return Some(());
        }
        let first = inner.chars().next()?;
        let same = inner
            .chars()
            .all(|symbol| symbol.eq_ignore_ascii_case(&first));
        match unit_of(first) {
            Some(Unit::Hour) if same => self.parts.push(Part::Elapsed(Unit::Hour, inner.len())),
            Some(Unit::Month) if same => self.parts.push(Part::Elapsed(Unit::Minute, inner.len())),
            Some(Unit::Second) if same => self.parts.push(Part::Elapsed(Unit::Second, inner.len())),
            _ => {}
        }
        Some(())
    }

    /// An `m` after an hour or before a second stands for minutes.
    fn find_minutes(&mut self) {
        let units: Vec<(usize, Unit)> = self
            .parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| match part {
                Part::Date(unit, _) | Part::Elapsed(unit, _) => Some((index, *unit)),
                _ => None,
            })
            .collect();
        for (at, (index, unit)) in units.iter().enumerate() {
            let before = at.checked_sub(1).and_then(|at| units.get(at));
            let after = units.get(at + 1);
            let minutes = before.is_some_and(|(_, unit)| *unit == Unit::Hour)
                || after.is_some_and(|(_, unit)| *unit == Unit::Second);
            if let (Unit::Month, true, Some(Part::Date(unit, 1 | 2))) =
                (unit, minutes, self.parts.get_mut(*index))
            {
                *unit = Unit::Minute;
            }
        }
    }

    fn accepts(&self, number: f64) -> bool {
        self.condition.is_none_or(|(test, limit)| match test {
            Test::Less => number < limit,
            Test::LessEqual => number <= limit,
            Test::Greater => number > limit,
            Test::GreaterEqual => number >= limit,
            Test::Equal => number == limit,
            Test::NotEqual => number != limit,
        })
    }

    /// Formats a number that is not negative with the digit places.
    fn digits(&self, number: f64) -> String {
        let parts = &self.parts;
        let is_digit = |part: &Part| matches!(part, Part::Digit(_));
        let Some(last) = parts.iter().rposition(is_digit) else {
            return self.fill(number, "", "", None);
        };
        let first = parts.iter().position(is_digit).unwrap_or(0);
        if parts.contains(&Part::Slash) {
            return self.fraction(number);
        }
        let point = parts.iter().position(|part| *part == Part::Point);
        let exponent = parts
            .iter()
            .position(|part| matches!(part, Part::Exponent { .. }));
        let mantissa_end = exponent.unwrap_or(parts.len());
        let whole_end = point.unwrap_or(mantissa_end).min(mantissa_end);
        let count = |range: std::ops::Range<usize>| -> usize {
            parts
                .get(range)
                .unwrap_or(&[])
                .iter()
                .filter(|part| is_digit(part))
                .count()
        };
        let whole_places = count(0..whole_end);
        let decimals = point.map_or(0, |point| count(point..mantissa_end));
        let is_comma = |part: &&Part| **part == Part::Comma;
        let grouped = parts.get(first..last.min(whole_end)).unwrap_or(&[]);
        let grouped = grouped.contains(&Part::Comma);
        let last_whole = parts
            .get(..whole_end)
            .unwrap_or(&[])
            .iter()
            .rposition(is_digit);
        let after = last_whole.unwrap_or(last) + 1;
        let thousands = parts
            .get(after..)
            .unwrap_or(&[])
            .iter()
            .take_while(is_comma)
            .count();
        let trailing = parts
            .get(last + 1..)
            .unwrap_or(&[])
            .iter()
            .take_while(is_comma)
            .count();
        let scale = if last_whole == Some(last) {
            thousands
        } else {
            thousands + trailing
        };
        let percents = parts.iter().filter(|part| **part == Part::Percent).count();
        let mut value = number * 100_f64.powi(percents as i32) / 1_000_f64.powi(scale as i32);
        let mut power = 0;
        if exponent.is_some() && value != 0.0 {
            let step = whole_places.max(1) as i32;
            let digits = value.log10().floor() as i32;
            power = digits.div_euclid(step) * step;
            let scaled = round_to(
                value / 10_f64.powi(power),
                decimals as i64,
                Rounding::Nearest,
            );
            if scaled >= 10_f64.powi(step) {
                power += step;
            }
            value /= 10_f64.powi(power);
        }
        let rounded = round_to(value, decimals as i64, Rounding::Nearest);
        let text = format!("{rounded:.decimals$}");
        let (whole, decimal) = text.split_once('.').unwrap_or((&text, ""));
        let whole = whole.trim_start_matches('0');
        self.place(whole, decimal, grouped, whole_end, power)
    }

    /// Puts the digits in their places. Digits with no place go before the first.
    fn place(
        &self,
        whole: &str,
        decimal: &str,
        grouped: bool,
        whole_end: usize,
        power: i32,
    ) -> String {
        let places = |part: &&Part| matches!(part, Part::Digit(_));
        let whole_parts = self.parts.get(..whole_end).unwrap_or(&[]);
        let mut left = whole_parts.iter().filter(places).count();
        let mut shown = String::new();
        let mut started = false;
        let mut digits = decimal.char_indices();
        let mut in_exponent = false;
        for (index, part) in self.parts.iter().enumerate() {
            match part {
                Part::Digit(kind) if index < whole_end => {
                    let from = if started {
                        whole.len().saturating_sub(left)
                    } else {
                        0
                    };
                    let until = (whole.len() + 1).saturating_sub(left);
                    let taken = whole.get(from..until.max(from)).unwrap_or("");
                    let filler = match (taken.is_empty(), kind) {
                        (false, _) | (_, '#') => "",
                        (_, '?') => " ",
                        _ => "0",
                    };
                    for (offset, digit) in taken.chars().chain(filler.chars()).enumerate() {
                        let remaining = left + taken.len().max(1) - 1 - offset;
                        if grouped && started && digit != ' ' && remaining % 3 == 0 {
                            shown.push(',');
                        }
                        started |= digit != ' ';
                        shown.push(digit);
                    }
                    left -= 1;
                }
                Part::Digit(kind) if !in_exponent => {
                    if let Some((at, digit)) = digits.next() {
                        let rest_is_zero = decimal
                            .get(at..)
                            .is_some_and(|r| r.bytes().all(|b| b == b'0'));
                        match kind {
                            '#' if rest_is_zero => {}
                            '?' if rest_is_zero => shown.push(' '),
                            _ => shown.push(digit),
                        }
                    }
                }
                Part::Digit(_) | Part::Comma => {}
                Part::Point => shown.push('.'),
                Part::Percent => shown.push('%'),
                Part::Exponent { plus } => {
                    in_exponent = true;
                    let sign = match (power < 0, plus) {
                        (true, _) => "-",
                        (false, true) => "+",
                        (false, false) => "",
                    };
                    let after = self.parts.get(index..).unwrap_or(&[]);
                    let width = after.iter().filter(places).count();
                    shown.push_str(&format!("E{sign}{:0width$}", power.abs()));
                }
                Part::Literal(text) => shown.push_str(text),
                _ => {}
            }
        }
        shown
    }

    /// Formats a number as a whole part and a fraction, as in `# ?/?`.
    fn fraction(&self, number: f64) -> String {
        let slash = self
            .parts
            .iter()
            .position(|part| *part == Part::Slash)
            .unwrap_or(0);
        let is_digit = |part: &Part| matches!(part, Part::Digit(_));
        let before = self.parts.get(..slash).unwrap_or(&[]);
        let after = self.parts.get(slash + 1..).unwrap_or(&[]);
        let numerator_at = before
            .iter()
            .rposition(|part| !is_digit(part))
            .map_or(0, |at| at + 1);
        let mixed = before
            .get(..numerator_at)
            .unwrap_or(&[])
            .iter()
            .any(is_digit);
        let width = after
            .iter()
            .take_while(|part| is_digit(part))
            .count()
            .clamp(1, 5);
        let fixed: String = after
            .iter()
            .map_while(|part| match part {
                Part::Literal(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let whole = if mixed { number.floor() } else { 0.0 };
        let rest = number - whole;
        let (mut top, mut bottom) = match fixed.trim().parse::<f64>() {
            Ok(fixed) if fixed > 0.0 => ((rest * fixed).round(), fixed),
            _ => nearest_fraction(rest, 10_f64.powi(width as i32) - 1.0),
        };
        let mut whole = whole;
        if mixed && top >= bottom {
            (whole, top, bottom) = (whole + 1.0, 0.0, 1.0);
        }
        if mixed && top == 0.0 {
            let blank = " ".repeat(2 * width + 1);
            return format!("{} {blank}", general(whole));
        }
        let whole = if mixed && whole > 0.0 {
            general(whole)
        } else {
            String::new()
        };
        let gap = if mixed { " " } else { "" };
        format!("{whole}{gap}{top:>width$}/{bottom:<width$}")
    }

    /// Writes a section that has no digit places.
    fn fill(&self, number: f64, whole: &str, text: &str, _: Option<()>) -> String {
        let mut shown = whole.to_owned();
        for part in &self.parts {
            match part {
                Part::General => shown.push_str(&general(number)),
                Part::Literal(literal) => shown.push_str(literal),
                Part::Percent => shown.push('%'),
                Part::Point => shown.push('.'),
                Part::Text => shown.push_str(&general(number)),
                _ => {}
            }
        }
        shown.push_str(text);
        shown
    }

    fn date(&self, serial: f64, dates: DateSystem) -> Option<String> {
        if serial < 0.0 {
            return None;
        }
        let fraction_digits = self.parts.iter().find_map(|part| match part {
            Part::SecondFraction(digits) => Some(*digits as i32),
            _ => None,
        });
        let precision = 10_f64.powi(fraction_digits.unwrap_or(0));
        let total = (serial * 86_400.0 * precision).round() / precision;
        let day = dates.day((total / 86_400.0).floor()).ok()?;
        let seconds = total - (total / 86_400.0).floor() * 86_400.0;
        let date = day_to_date(day);
        let half = self
            .parts
            .iter()
            .any(|part| matches!(part, Part::Half { .. }));
        let mut shown = String::new();
        for part in &self.parts {
            match part {
                Part::Date(unit, width) => {
                    shown.push_str(&date_part(*unit, *width, &date, day, seconds, half));
                }
                Part::Elapsed(unit, width) => {
                    let size = match unit {
                        Unit::Hour => 3_600.0,
                        Unit::Minute => 60.0,
                        _ => 1.0,
                    };
                    let count = (total / size).floor();
                    shown.push_str(&format!("{count:0width$}"));
                }
                Part::Half { short } => {
                    let name = if seconds < 43_200.0 { "AM" } else { "PM" };
                    shown.push_str(if *short { &name[..1] } else { name });
                }
                Part::SecondFraction(digits) => {
                    let text = format!("{:.*}", *digits, seconds.fract());
                    shown.push_str(text.trim_start_matches('0'));
                }
                Part::Literal(text) => shown.push_str(text),
                Part::Digit(digit) => shown.push(*digit),
                Part::Slash => shown.push('/'),
                Part::Comma => shown.push(','),
                Part::Point => shown.push('.'),
                Part::Percent => shown.push('%'),
                Part::General | Part::Text => shown.push_str(&general(serial)),
                Part::Exponent { .. } => {}
            }
        }
        Some(shown)
    }
}

fn date_part(unit: Unit, width: usize, date: &Date, day: i64, seconds: f64, half: bool) -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let named = |name: &str| {
        let mut letters = name.chars();
        let first = letters.next().map(|letter| letter.to_ascii_uppercase());
        let name: String = first.into_iter().chain(letters).collect();
        match width {
            3 => name.chars().take(3).collect(),
            5 => name.chars().take(1).collect(),
            _ => name,
        }
    };
    let seconds = seconds as i64;
    let padded = |value: i64| match width {
        1 => value.to_string(),
        _ => format!("{value:02}"),
    };
    match unit {
        Unit::Year if width <= 2 => format!("{:02}", date.year % 100),
        Unit::Year => format!("{:04}", date.year),
        Unit::Month if width >= 3 => named(month_name(date.month)),
        Unit::Month => padded(date.month),
        Unit::Day if width >= 3 => {
            let name = DAYS.get(weekday(day) as usize - 1).copied().unwrap_or("");
            if width == 3 {
                name.chars().take(3).collect()
            } else {
                name.to_owned()
            }
        }
        Unit::Day => padded(date.day),
        Unit::Hour if half => padded((seconds / 3_600 + 11) % 12 + 1),
        Unit::Hour => padded(seconds / 3_600),
        Unit::Minute => padded(seconds / 60 % 60),
        Unit::Second => padded(seconds % 60),
    }
}

/// Finds the fraction with a limited denominator that is nearest to a number.
fn nearest_fraction(value: f64, limit: f64) -> (f64, f64) {
    let mut best = (value.round(), 1.0);
    let mut error = (value - best.0).abs();
    let mut bottom = 2.0;
    while bottom <= limit.min(99_999.0) && error > 1e-12 {
        let top = (value * bottom).round();
        let distance = (value - top / bottom).abs();
        if distance < error - 1e-15 {
            best = (top, bottom);
            error = distance;
        }
        bottom += 1.0;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(pattern: &str, number: f64) -> String {
        Format::parse(pattern)
            .and_then(|format| format.number(number, DateSystem::Excel1900))
            .unwrap_or_default()
    }

    #[test]
    fn number_formats() {
        for (pattern, number, text) in [
            ("0", 2.5, "3"),
            ("0.00", 1234.567, "1234.57"),
            ("#,##0", 1_234_567.0, "1,234,567"),
            ("#,##0", 12.0, "12"),
            ("#,##0.00", -1234.5, "-1,234.50"),
            ("0000", 42.0, "0042"),
            ("0,000", 42.0, "0,042"),
            ("#", 0.0, ""),
            ("0%", 0.256, "26%"),
            ("0.0%", 0.2567, "25.7%"),
            ("0,", 12_345.0, "12"),
            ("0.0,,", 12_345_678.0, "12.3"),
            ("0.##", 1.5, "1.5"),
            ("0.##", 1.0, "1."),
            ("0.00E+00", 12_345.0, "1.23E+04"),
            ("0.00E+00", 0.000_999_99, "1.00E-03"),
            ("##0.0E+0", 12_345.0, "12.3E+3"),
            ("+0.0 ;-0.0 ;0.0 ", 1.25, "+1.3 "),
            ("+0.0 ;-0.0 ;0.0 ", -1.25, "-1.3 "),
            ("0;(0)", -5.0, "(5)"),
            ("0.0", -0.01, "0.0"),
            ("[$-en-GB]0;-0", -7.0, "-7"),
            ("[$£-809]#,##0.00", 1500.0, "£1,500.00"),
            ("[>=1000]0,\"k\";0", 2500.0, "3k"),
            ("[>=1000]0,\"k\";0", 25.0, "25"),
            ("000-0000", 5_551_234.0, "555-1234"),
            ("0\"x\"0", 12.0, "1x2"),
            ("# ?/?", 1.5, "1 1/2"),
            ("# ??/??", 0.333, "  1/3 "),
            ("?/?", 0.75, "3/4"),
            ("General", 0.1, "0.1"),
            ("\"n=\"General", -2.0, "-n=2"),
        ] {
            assert_eq!(show(pattern, number), text, "{pattern} of {number}");
        }
    }

    #[test]
    fn date_formats() {
        let serial = 45_658.0 + 13.0 / 24.0 + 5.0 / 1_440.0 + 9.0 / 86_400.0;
        for (pattern, text) in [
            ("yyyy-mm-dd", "2025-01-01"),
            ("d mmmm yyyy", "1 January 2025"),
            ("dd mmm yy", "01 Jan 25"),
            ("dddd, mmmm d, yyyy", "Wednesday, January 1, 2025"),
            ("ddd", "Wed"),
            ("mmmmm", "J"),
            ("hh:mm:ss", "13:05:09"),
            ("h:mm AM/PM", "1:05 PM"),
            ("m/d/yyyy h:mm", "1/1/2025 13:05"),
            ("[h]:mm", "1095805:05"),
            ("mm:ss.0", "05:09.0"),
            ("D MMMM YYYY", "1 January 2025"),
        ] {
            assert_eq!(show(pattern, serial), text, "{pattern}");
        }
        assert_eq!(show("d mmmm yyyy", 60.0), "29 February 1900");
    }
}
