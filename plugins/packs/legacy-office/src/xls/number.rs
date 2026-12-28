use std::collections::BTreeMap;

use weavon_core::shared::civil_date;
use weavon_plugin_kit::work::{Kept, check_fuel};
use weavon_plugin_sdk::Failure;

const SECONDS_PER_DAY: i64 = 86_400;
/// The serial number of 9999-12-31, the last date of Excel.
const LAST_SERIAL: f64 = 2_958_465.0;
const MAX_ZERO_PADDING: usize = 255;
const MAX_DECIMALS: usize = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Hours,
    Minutes,
    Seconds,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Format {
    #[default]
    General,
    ZeroPadded {
        width: usize,
    },
    Percent {
        decimals: usize,
    },
    Moment {
        date: bool,
        time: Option<Clock>,
    },
    Elapsed {
        unit: Unit,
        width: usize,
        fields: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clock {
    Minutes,
    Seconds,
}

impl Format {
    /// The built-in formats of ECMA-376 part 1, section 18.8.30.
    fn built_in(id: u16) -> Format {
        let moment = |date, time| Format::Moment { date, time };
        match id {
            9 => Format::Percent { decimals: 0 },
            10 => Format::Percent { decimals: 2 },
            14..=17 => moment(true, None),
            18 | 20 => moment(false, Some(Clock::Minutes)),
            19 | 21 | 45 | 47 => moment(false, Some(Clock::Seconds)),
            22 => moment(true, Some(Clock::Minutes)),
            46 => Format::Elapsed {
                unit: Unit::Hours,
                width: 1,
                fields: 2,
            },
            _ => Format::General,
        }
    }

    fn from_code(code: &str) -> Format {
        if (1..=MAX_ZERO_PADDING).contains(&code.len()) && code.bytes().all(|byte| byte == b'0') {
            return Format::ZeroPadded { width: code.len() };
        }
        if let Some(decimals) = percent_decimals(code) {
            return Format::Percent { decimals };
        }
        elapsed(code).unwrap_or_else(|| {
            let letters = date_letters(code);
            let has = |letter| letters.contains(letter);
            let time = match (has('h'), has('s')) {
                (_, true) => Some(Clock::Seconds),
                (true, false) => Some(Clock::Minutes),
                (false, false) => None,
            };
            let date = has('y') || has('d') || (has('m') && time.is_none());
            if date || time.is_some() {
                Format::Moment { date, time }
            } else {
                Format::General
            }
        })
    }
}

fn percent_decimals(code: &str) -> Option<usize> {
    let number = code.split(';').next()?.strip_suffix('%')?;
    let (integer, decimals) = number.split_once('.').unwrap_or((number, ""));
    let is_percentage = matches!(integer, "0" | "#,##0")
        && decimals.len() <= MAX_DECIMALS
        && decimals.bytes().all(|byte| byte == b'0');
    is_percentage.then_some(decimals.len())
}

fn elapsed(code: &str) -> Option<Format> {
    let section = code.split(';').next()?.trim().to_ascii_lowercase();
    let (letters, rest) = section.strip_prefix('[')?.split_once(']')?;
    let (unit, fields) = match (letters, rest) {
        ("h" | "hh", "") => (Unit::Hours, 0),
        ("h" | "hh", ":mm") => (Unit::Hours, 1),
        ("h" | "hh", ":mm:ss") => (Unit::Hours, 2),
        ("m" | "mm", "") => (Unit::Minutes, 0),
        ("m" | "mm", ":ss") => (Unit::Minutes, 1),
        ("s" | "ss", "") => (Unit::Seconds, 0),
        _ => return None,
    };
    Some(Format::Elapsed {
        unit,
        width: letters.len(),
        fields,
    })
}

fn date_letters(code: &str) -> String {
    let mut letters = String::new();
    let mut chars = code.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ';' => break,
            '"' => drop(chars.by_ref().find(|&ch| ch == '"')),
            '[' => drop(chars.by_ref().find(|&ch| ch == ']')),
            '\\' | '_' | '*' => drop(chars.next()),
            ch => letters.push(ch.to_ascii_lowercase()),
        }
    }
    letters
}

#[derive(Debug, Default)]
pub(super) struct NumberFormats {
    pub(super) date_1904: bool,
    pub(super) cell_formats: Vec<u16>,
    defined: Kept<BTreeMap<u16, Format>>,
}

impl NumberFormats {
    pub(super) fn define(&mut self, id: u16, code: &str) -> Result<(), Failure> {
        const UNITS_PER_BYTE: u64 = 100;
        check_fuel(code.len() as u64 * UNITS_PER_BYTE)?;
        self.defined.insert(id, Format::from_code(code));
        Ok(())
    }

    pub(super) fn text(&self, xf: u16, number: f64) -> String {
        let id = self.cell_formats.get(usize::from(xf)).copied();
        let format = id.map_or(Format::General, |id| {
            let defined = self.defined.get(&id).copied();
            defined.unwrap_or_else(|| Format::built_in(id))
        });
        self.formatted(format, number)
            .unwrap_or_else(|| general(number))
    }

    fn formatted(&self, format: Format, number: f64) -> Option<String> {
        if !number.is_finite() {
            return None;
        }
        let is_serial = (0.0..=LAST_SERIAL).contains(&number);
        match format {
            Format::General => None,
            Format::ZeroPadded { width } => {
                let rounded = number.round() + 0.0;
                let width = width + usize::from(rounded < 0.0);
                Some(format!("{rounded:0width$.0}"))
            }
            Format::Percent { decimals } => percent(number, decimals),
            Format::Moment { date, time } => is_serial.then(|| self.moment(number, date, time)),
            Format::Elapsed {
                unit,
                width,
                fields,
            } => is_serial.then(|| duration(number, unit, width, fields)),
        }
    }

    fn moment(&self, serial: f64, date: bool, time: Option<Clock>) -> String {
        let seconds = (serial.fract() * SECONDS_PER_DAY as f64).round() as i64;
        let days = serial.floor() as i64 + seconds / SECONDS_PER_DAY;
        let seconds = seconds % SECONDS_PER_DAY;
        let date = date.then(|| {
            let (year, month, day) = self.date(days);
            format!("{year:04}-{month:02}-{day:02}")
        });
        let time = time.map(|clock| {
            let (hour, minute) = (seconds / 3600, seconds / 60 % 60);
            match clock {
                Clock::Minutes => format!("{hour:02}:{minute:02}"),
                Clock::Seconds => format!("{hour:02}:{minute:02}:{:02}", seconds % 60),
            }
        });
        let parts: Vec<String> = date.into_iter().chain(time).collect();
        parts.join(" ")
    }

    /// The date of a serial number. The 1900 system counts 1900-02-29, a
    /// day that does not exist, as day 60.
    fn date(&self, days: i64) -> (i64, u8, u8) {
        const EPOCH_1904: i64 = 24_107;
        const EPOCH_1900: i64 = 25_569;
        match days {
            _ if self.date_1904 => civil_date(days - EPOCH_1904),
            60 => (1900, 2, 29),
            ..60 => civil_date(days - EPOCH_1900 + 1),
            _ => civil_date(days - EPOCH_1900),
        }
    }
}

/// A half rounds away from zero, as in Excel.
fn percent(number: f64, decimals: usize) -> Option<String> {
    const LAST_FRACTION: f64 = (1_u64 << 52) as f64;
    let scale = 10_f64.powi(i32::try_from(decimals).ok()?);
    // The product of a decimal fraction and 100 can be below the exact value.
    // Rust writes 15 significant digits here, the precision of Excel.
    let percent: f64 = format!("{:.14e}", number * 100.0).parse().ok()?;
    let scaled: f64 = format!("{:.14e}", percent * scale).parse().ok()?;
    let rounded = if scaled.abs() < LAST_FRACTION {
        scaled.round() / scale + 0.0
    } else {
        percent
    };
    rounded
        .is_finite()
        .then(|| format!("{rounded:.decimals$}%"))
}

fn duration(serial: f64, unit: Unit, width: usize, fields: usize) -> String {
    let seconds = (serial * SECONDS_PER_DAY as f64).round() as i64;
    let (first, rest) = match unit {
        Unit::Hours => (seconds / 3600, [seconds / 60 % 60, seconds % 60]),
        Unit::Minutes => (seconds / 60, [seconds % 60, 0]),
        Unit::Seconds => (seconds, [0, 0]),
    };
    let mut text = format!("{first:0width$}");
    for field in rest.iter().take(fields) {
        text.push_str(&format!(":{field:02}"));
    }
    text
}

/// The number in the format `General`, with an exponent when the number has
/// more digits than a cell shows.
fn general(number: f64) -> String {
    if number == 0.0 {
        return "0".to_owned();
    }
    if number.fract() == 0.0 && number.abs() < 1e11 {
        return (number as i64).to_string();
    }
    if !number.is_finite() || (1e-9..1e11).contains(&number.abs()) {
        return number.to_string();
    }
    let text = format!("{number:.10E}");
    let Some((mantissa, exponent)) = text.split_once('E') else {
        return text;
    };
    let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
    let (sign, digits) = exponent
        .strip_prefix('-')
        .map_or(('+', exponent), |digits| ('-', digits));
    format!("{mantissa}E{sign}{digits:0>2}")
}
