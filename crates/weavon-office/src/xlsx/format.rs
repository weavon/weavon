use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum NumFmtKind {
    #[default]
    General,
    ZeroPadded {
        width: usize,
    },
    Date,
    Percent {
        decimals: usize,
    },
    Time {
        seconds: bool,
    },
    DateTime {
        seconds: bool,
    },
    Elapsed {
        unit: ElapsedUnit,
        width: usize,
        fields: u8,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ElapsedUnit {
    Hours,
    Minutes,
    Seconds,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Font {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) num_fmt: NumFmtKind,
}

#[cold]
#[inline(never)]
fn elapsed_format(code: &str) -> Option<NumFmtKind> {
    let section = code.split(';').next()?.trim().to_ascii_lowercase();
    let (unit, suffix) = section.strip_prefix('[')?.split_once(']')?;
    let fields = weavon_ast::match_name! { suffix,
        "" => 0,
        ":mm" | ":ss" => 1,
        ":mm:ss" => 2,
        _ => return None,
    };
    let kind = match unit {
        "h" | "hh" if suffix != ":ss" => ElapsedUnit::Hours,
        "m" | "mm" if suffix.is_empty() || suffix == ":ss" => ElapsedUnit::Minutes,
        "s" | "ss" if suffix.is_empty() => ElapsedUnit::Seconds,
        _ => return None,
    };
    Some(NumFmtKind::Elapsed {
        unit: kind,
        width: unit.len(),
        fields,
    })
}

#[cold]
#[inline(never)]
fn classify_format_code(code: &str) -> NumFmtKind {
    if (1..=255).contains(&code.len()) && code.bytes().all(|byte| byte == b'0') {
        return NumFmtKind::ZeroPadded { width: code.len() };
    }
    if let Some(duration) = elapsed_format(code) {
        return duration;
    }
    // Strip quoted text, escaped characters, and bracketed conditions/locales.
    let mut cleaned = String::new();
    let mut chars = code.chars().peekable();
    let mut in_quotes = false;
    let mut bracket_depth = 0usize;
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        if bracket_depth > 0 {
            if ch == ']' {
                bracket_depth -= 1;
            }
            continue;
        }
        match ch {
            ';' => break,
            '"' => in_quotes = true,
            '[' => bracket_depth += 1,
            '\\' | '_' | '*' => {
                let _ = chars.next();
            }
            other => cleaned.push(other.to_ascii_lowercase()),
        }
    }
    let has_year = cleaned.contains('y');
    let has_day = cleaned.contains('d');
    let has_hour = cleaned.contains('h');
    let has_sec = cleaned.contains('s');
    let has_m = cleaned.contains('m');
    let has_date = has_year || has_day || (has_m && !has_hour && !has_sec);
    let has_time = has_hour || has_sec;
    match (has_date, has_time) {
        (true, true) => NumFmtKind::DateTime { seconds: has_sec },
        (true, false) => NumFmtKind::Date,
        (false, true) => NumFmtKind::Time { seconds: has_sec },
        (false, false) => NumFmtKind::General,
    }
}

#[cold]
#[inline(never)]
fn built_in_format(id: usize) -> NumFmtKind {
    match id {
        9 => NumFmtKind::Percent { decimals: 0 },
        10 => NumFmtKind::Percent { decimals: 2 },
        14..=17 => NumFmtKind::Date,
        18 | 20 => NumFmtKind::Time { seconds: false },
        19 | 21 | 45 | 47 => NumFmtKind::Time { seconds: true },
        46 => NumFmtKind::Elapsed {
            unit: ElapsedUnit::Hours,
            width: 1,
            fields: 2,
        },
        22 => NumFmtKind::DateTime { seconds: false },
        _ => NumFmtKind::General,
    }
}

#[cold]
#[inline(never)]
pub(super) fn font_styles(root: &XmlElement, ns: &str) -> Vec<Font> {
    let mut custom_formats: Vec<(usize, NumFmtKind)> = Vec::new();
    if let Some(formats) = root.child(ns, "numFmts") {
        for format in formats.children_ns(ns, "numFmt") {
            if let (Some(id), Some(code)) = (
                index(format, "numFmtId"),
                format.attr_unqualified("formatCode"),
            ) {
                custom_formats.push((id, classify_format_code(code)));
            }
        }
    }
    custom_formats.sort_cold_by_key(|&(id, _)| id);
    let mut fonts: Vec<(bool, bool)> = Vec::new();
    if let Some(font_list) = root.child(ns, "fonts") {
        for font in font_list.children_ns(ns, "font") {
            let bold = font.child(ns, "b").is_some_and(|b| {
                b.attr_unqualified("val") != Some("0") && b.attr_unqualified("val") != Some("false")
            });
            let italic = font.child(ns, "i").is_some_and(|i| {
                i.attr_unqualified("val") != Some("0") && i.attr_unqualified("val") != Some("false")
            });
            fonts.push((bold, italic));
        }
    }
    let mut xfs: Vec<Font> = Vec::new();
    if let Some(xf_list) = root.child(ns, "cellXfs") {
        for xf in xf_list.children_ns(ns, "xf") {
            let (bold, italic) = index(xf, "fontId")
                .and_then(|id| fonts.get(id).copied())
                .unwrap_or((false, false));
            let num_fmt = index(xf, "numFmtId")
                .map(|id| {
                    let end = custom_formats.partition_point(|&(other, _)| other <= id);
                    match custom_formats.at(..end).last() {
                        Some(&(last, kind)) if last == id => kind,
                        _ => built_in_format(id),
                    }
                })
                .unwrap_or_default();
            xfs.push(Font {
                bold,
                italic,
                num_fmt,
            });
        }
    }
    if xfs.is_empty() {
        fonts
            .into_iter()
            .map(|(bold, italic)| Font {
                bold,
                italic,
                num_fmt: NumFmtKind::General,
            })
            .collect()
    } else {
        xfs
    }
}

#[cold]
#[inline(never)]
pub(super) fn format_excel_styled_number(
    serial: f64,
    kind: NumFmtKind,
    date1904: bool,
    native: bool,
) -> Option<String> {
    if let NumFmtKind::ZeroPadded { width } = kind {
        return (native && serial.is_finite()).then(|| {
            let rounded = serial.round() + 0.0;
            let width = width + usize::from(rounded < 0.0);
            format!("{rounded:0width$.0}")
        });
    }
    if let NumFmtKind::Percent { decimals } = kind {
        let precision = if decimals == 0 { 1.0 } else { 100.0 };
        let factor = 100.0 * precision;
        let scaled = serial.abs() * factor;
        if !native || !scaled.is_finite() {
            return None;
        }
        let lower = scaled.floor();
        // Compare in the original scale so a decimal midpoint does not round down.
        let rounded = if serial.abs() >= (lower + 0.5) / factor {
            scaled.ceil()
        } else {
            lower
        };
        let percent = if rounded == 0.0 {
            0.0
        } else {
            (rounded / precision).copysign(serial)
        };
        return Some(format!("{percent:.decimals$}%"));
    }
    // The last day is 9999-12-31. Pandoc has no last day, so compat mode stops
    // at the largest integer that `f64` holds exactly.
    let last_day = if native {
        2_958_465.0
    } else {
        9_007_199_254_740_992.0
    };
    if matches!(kind, NumFmtKind::General)
        || !serial.is_finite()
        || !(0.0..=last_day).contains(&serial)
    {
        return None;
    }
    if let NumFmtKind::Elapsed {
        unit,
        width,
        fields,
    } = kind
    {
        return native.then(|| format_elapsed(serial, unit, width, fields));
    }
    let whole_days = serial.floor() as i64;
    let mut total_secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    let extra_days = total_secs / 86_400;
    total_secs %= 86_400;
    let hh = total_secs / 3600;
    let mm = (total_secs % 3600) / 60;
    let ss = total_secs % 60;
    let days = whole_days + extra_days;
    // Pandoc keeps the number of a day that the 1900 calendar does not have.
    if !native
        && !date1904
        && matches!(days, 0 | 60)
        && matches!(kind, NumFmtKind::Date | NumFmtKind::DateTime { .. })
    {
        return None;
    }
    // Unix epoch (1970-01-01) is serial 25569 in 1900 system and 24107 in 1904 system.
    let unix_days = if date1904 {
        days - 24_107
    } else if days < 60 {
        days - 25_568
    } else {
        days - 25_569
    };
    let (y, m, d) = if !date1904 && days == 60 {
        (1900, 2, 29)
    } else {
        weavon_core::shared::civil_date(unix_days)
    };
    let hms_secs = (hh as u64) * 3600 + (mm as u64) * 60 + (ss as u64);
    Some(match kind {
        NumFmtKind::Date => weavon_data::iso_date(y, m, d),
        NumFmtKind::Time { seconds } => weavon_data::iso_hms(hms_secs, seconds),
        NumFmtKind::DateTime { seconds } => {
            let mut out = weavon_data::iso_date(y, m, d);
            out.push(' ');
            out.push_str(&weavon_data::iso_hms(hms_secs, seconds));
            out
        }
        NumFmtKind::General
        | NumFmtKind::ZeroPadded { .. }
        | NumFmtKind::Percent { .. }
        | NumFmtKind::Elapsed { .. } => {
            return None;
        }
    })
}

#[cold]
#[inline(never)]
fn format_elapsed(serial: f64, unit: ElapsedUnit, width: usize, fields: u8) -> String {
    let seconds = (serial * 86_400.0).round() as u64;
    let (total, remainder) = match unit {
        ElapsedUnit::Hours => (seconds / 3600, seconds / 60 % 60),
        ElapsedUnit::Minutes => (seconds / 60, seconds % 60),
        ElapsedUnit::Seconds => (seconds, 0),
    };
    let mut out = String::new();
    weavon_data::push_u64_padded(&mut out, total, width);
    if fields != 0 {
        out.push(':');
        weavon_data::push_u64_padded(&mut out, remainder, 2);
    }
    if fields == 2 {
        out.push(':');
        weavon_data::push_u64_padded(&mut out, seconds % 60, 2);
    }
    out
}

/// Formats a number as the `General` format of a spreadsheet program does, with
/// at most 15 significant digits.
#[cold]
#[inline(never)]
pub(super) fn format_excel_general(number: f64) -> String {
    if !number.is_finite() {
        return show_double(number);
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    let shortest = format!("{:e}", number.abs());
    let (mantissa, exponent) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let mut exponent = weavon_data::parse_i32(exponent).unwrap_or(0);
    let mut digits: u64 = 0;
    for byte in mantissa.bytes().filter(u8::is_ascii_digit) {
        digits = digits * 10 + u64::from(byte - b'0');
    }
    let count = mantissa.len() - usize::from(mantissa.len() > 1);
    if count > 15 {
        let unit = 10u64.pow(count as u32 - 15);
        digits = (digits + unit / 2) / unit;
        exponent += i32::from(digits == 1_000_000_000_000_000);
    }
    while digits.is_multiple_of(10) {
        digits /= 10;
    }
    let digits = weavon_data::u64_str(digits);
    let mut out = String::with_capacity(24);
    if number < 0.0 {
        out.push('-');
    }
    if (-9..11).contains(&exponent) {
        let whole = exponent + 1;
        if whole <= 0 {
            out.push_str("0.");
            out.extend(std::iter::repeat_n('0', whole.unsigned_abs() as usize));
            out.push_str(&digits);
        } else if digits.len() <= whole as usize {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', whole as usize - digits.len()));
        } else {
            let (whole, fraction) = digits.split_at(whole as usize);
            out.push_str(whole);
            out.push('.');
            out.push_str(fraction);
        }
        return out;
    }
    let (first, rest) = digits.split_at(1);
    out.push_str(first);
    if !rest.is_empty() {
        out.push('.');
        out.push_str(rest);
    }
    out.push_str(if exponent >= 0 { "E+" } else { "E-" });
    weavon_data::push_u64_padded(&mut out, u64::from(exponent.unsigned_abs()), 2);
    out
}
