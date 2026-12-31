use crate::Error;

/// An exact value equal to the signed amount times ten to the power of the scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decimal {
    pub(crate) amount: i128,
    pub(crate) scale: i8,
}

impl Decimal {
    /// Construct an RFC 2 decimal.
    pub fn new(amount: i128, scale: i8) -> Result<Self, Error> {
        if !(-30..=30).contains(&scale) {
            return Err(Error::Overflow);
        }
        Ok(Self { amount, scale })
    }
    /// Return the signed significand.
    pub fn amount(self) -> i128 {
        self.amount
    }
    /// Return the decimal exponent.
    pub fn scale(self) -> i8 {
        self.scale
    }
    /// Subtract without rounding.
    pub fn difference(self, other: Self) -> Result<Self, Error> {
        if other.amount == 0 {
            return Ok(self);
        }
        if self.amount == 0 {
            return Self::new(
                other.amount.checked_neg().ok_or(Error::Overflow)?,
                other.scale,
            );
        }
        let (mut fine, coarse) = if self.scale < other.scale {
            (self, other)
        } else {
            (other, self)
        };
        loop {
            if let Ok(aligned) = coarse.round(fine.scale, Rounding::Truncate) {
                let (a, b) = if self.scale < other.scale {
                    (fine, aligned)
                } else {
                    (aligned, fine)
                };
                return Self::new(
                    a.amount.checked_sub(b.amount).ok_or(Error::Overflow)?,
                    fine.scale,
                );
            }
            if fine.amount % 10 != 0 {
                return Err(Error::Overflow);
            }
            fine.amount /= 10;
            fine.scale += 1;
        }
    }
    /// Round once to the specified decimal exponent.
    pub fn round(self, scale: i8, mode: Rounding) -> Result<Self, Error> {
        let places = self.scale.abs_diff(scale);
        let amount = if self.amount == 0 {
            0
        } else if self.scale >= scale {
            let factor = 10i128.checked_pow(places.into()).ok_or(Error::Overflow)?;
            self.amount.checked_mul(factor).ok_or(Error::Overflow)?
        } else if places > 38 {
            0
        } else {
            let factor = 10i128.pow(places.into());
            let q = self.amount / factor;
            let r = (self.amount % factor).abs();
            let bump = mode != Rounding::Truncate
                && (r > factor / 2
                    || (r == factor / 2 && (mode == Rounding::HalfAway || q % 2 != 0)));
            if bump { q + self.amount.signum() } else { q }
        };
        Self::new(amount, scale)
    }
}

/// Rule for values between two display increments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rounding {
    /// Round a tie away from zero.
    HalfAway,
    /// Round a tie to the even digit.
    HalfEven,
    /// Drop extra digits toward zero.
    Truncate,
}

/// The normalized base unit. Percent values use 5 for 5%.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Unit {
    /// Three uppercase letters.
    Currency(String),
    /// Relative percent.
    Percent,
    /// Absolute difference between percentages.
    PercentagePoints,
    /// One hundredth of a percentage point.
    BasisPoints,
    /// A labeled count.
    Count(String),
    /// A number with no unit.
    Dimensionless,
    /// A named physical or business unit.
    Other(String),
}
impl Unit {
    /// Normalize an alphabetic currency code.
    pub fn currency(code: &str) -> Result<Self, Error> {
        let code = code.trim().to_ascii_uppercase();
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(Error::Number);
        }
        Ok(Self::Currency(code))
    }
    fn normalize(self) -> Result<Self, Error> {
        match self {
            Self::Currency(c) => Self::currency(&c),
            Self::Count(s) | Self::Other(s) if s.trim().is_empty() => Err(Error::Number),
            Self::Count(s) => Ok(Self::Count(
                s.split_whitespace().collect::<Vec<_>>().join(" "),
            )),
            Self::Other(s) => Ok(Self::Other(s.trim().into())),
            u => Ok(u),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Display {
    pub unit: Unit,
    pub scale: i8,
    pub decimals: u8,
    pub rounding: Rounding,
    pub accounting: bool,
    pub inline: bool,
    pub symbol: String,
}

/// A verbatim display, its rounding interval, and the underlying value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Number {
    pub(crate) raw: String,
    pub(crate) display: Display,
    pub(crate) value: Decimal,
    pub(crate) printed: Decimal,
    prefix: String,
    suffix: String,
    group: Option<char>,
    sign: Option<char>,
    sign_after: bool,
}

fn split_digits(whole: &str) -> Result<(String, Option<char>), Error> {
    let group = whole.chars().find(|c| !c.is_ascii_digit());
    if let Some(g) = group {
        if !matches!(g, ',' | ' ' | '\u{a0}' | '\u{202f}' | '\'') {
            return Err(Error::Number);
        }
        for (i, p) in whole.split(g).enumerate() {
            if p.is_empty()
                || (i == 0 && p.len() > 1 && p.starts_with('0'))
                || p.len() > 3
                || (i > 0 && p.len() != 3)
                || !p.bytes().all(|c| c.is_ascii_digit())
            {
                return Err(Error::Number);
            }
        }
        return Ok((whole.replace(g, ""), group));
    }
    Ok((whole.to_owned(), None))
}

fn multiplier(s: &str) -> Option<i8> {
    match s {
        "thousand" | "thousands" | "k" => Some(3),
        "million" | "millions" | "m" | "mn" => Some(6),
        "billion" | "billions" | "bn" | "b" => Some(9),
        _ => None,
    }
}

fn rate(s: &str) -> Option<Unit> {
    match s {
        "%" | "percent" => Some(Unit::Percent),
        "pp" | "percentage point" | "percentage points" => Some(Unit::PercentagePoints),
        "bp" | "bps" | "basis point" | "basis points" => Some(Unit::BasisPoints),
        _ => None,
    }
}

impl Number {
    /// Parse a decimal display. Use zero for an absent header scale.
    /// An inline multiplier must agree with a nonzero header scale.
    pub fn parse(raw: &str, unit: Unit, header_scale: i8) -> Result<Self, Error> {
        let unit = unit.normalize()?;
        if raw.trim() != raw || raw.chars().count() > 512 {
            return Err(Error::Number);
        }
        let (outside, body) = match raw.split_once('(') {
            Some((prefix, inside)) => {
                (Some(prefix), inside.strip_suffix(')').ok_or(Error::Number)?)
            }
            None => (None, raw),
        };
        let accounting = outside.is_some();
        let first = body
            .find(|c: char| c.is_ascii_digit())
            .ok_or(Error::Number)?;
        let last = body
            .rfind(|c: char| c.is_ascii_digit())
            .ok_or(Error::Number)?
            + 1;
        let pre = &body[..first];
        let sign = pre.chars().find(|c| matches!(c, '+' | '-' | '−'));
        let sign_after =
            outside.is_some_and(|s| !s.is_empty()) || sign.is_some_and(|s| !pre.starts_with(s));
        if let Some(s) = sign
            && (accounting || (sign_after && !pre.ends_with(s)))
        {
            return Err(Error::Number);
        }
        let prefix = if let Some(symbol) = outside.filter(|s| !s.is_empty()) {
            if !pre.trim().is_empty() {
                return Err(Error::Number);
            }
            symbol.to_owned()
        } else {
            sign.map_or_else(|| pre.to_owned(), |s| pre.replacen(s, "", 1))
        };
        let symbol = prefix.trim().to_owned();
        if !symbol.is_empty() {
            let Unit::Currency(ref code) = unit else {
                return Err(Error::Number);
            };
            if !(symbol == *code
                || matches!(
                    (symbol.as_str(), code.as_str()),
                    ("$", "USD" | "CAD" | "AUD" | "NZD" | "HKD" | "SGD")
                        | ("€", "EUR")
                        | ("£", "GBP")
                        | ("¥", "JPY" | "CNY")
                        | ("₹", "INR")
                        | ("₩", "KRW")
                ))
            {
                return Err(Error::Number);
            }
        }
        let suffix = &body[last..];
        let normalized = suffix.trim().to_ascii_lowercase();
        let multiplier = multiplier(&normalized);
        if (!normalized.is_empty()
            && multiplier.is_none()
            && rate(&normalized).as_ref() != Some(&unit))
            || (matches!(
                unit,
                Unit::Percent | Unit::PercentagePoints | Unit::BasisPoints
            ) && (header_scale != 0 || multiplier.is_some()))
            || multiplier.is_some_and(|s| header_scale != 0 && s != header_scale)
            || !(-30..=30).contains(&header_scale)
        {
            return Err(Error::Number);
        }
        let scale = multiplier.unwrap_or(header_scale);
        let digits = &body[first..last];
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        if fraction.len() > 30 || !fraction.bytes().all(|c| c.is_ascii_digit()) {
            return Err(Error::Number);
        }
        let (whole, group) = split_digits(whole)?;
        let negative = accounting || matches!(sign, Some('-' | '−'));
        let amount = format!("{}{whole}{fraction}", if negative { "-" } else { "" })
            .parse()
            .map_err(|_| Error::Overflow)?;
        let decimals = fraction.len() as u8;
        let printed = Decimal::new(amount, scale - decimals as i8)?;
        Ok(Self {
            raw: raw.into(),
            display: Display {
                unit,
                scale,
                decimals,
                rounding: Rounding::HalfAway,
                accounting,
                inline: multiplier.is_some(),
                symbol,
            },
            value: printed,
            printed,
            prefix,
            suffix: suffix.into(),
            group,
            sign,
            sign_after,
        })
    }
    pub(crate) fn partial_span(&self, before: &str, after: &str) -> bool {
        let left = before.trim_end();
        let right = after.trim_start();
        let currency = left
            .rsplit(|c: char| !c.is_alphabetic())
            .next()
            .unwrap_or_default();
        if left.ends_with(['+', '-', '−', '$', '€', '£', '¥', '₹', '₩'])
            || (left.ends_with('(') && right.starts_with(')'))
            || (currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase()))
            || before
                .strip_suffix(['e', 'E'])
                .is_some_and(|s| s.ends_with(|c: char| c.is_ascii_digit()))
            || after.strip_prefix(['e', 'E']).is_some_and(|s| {
                s.strip_prefix(['+', '-', '−'])
                    .unwrap_or(s)
                    .starts_with(|c: char| c.is_ascii_digit())
            })
        {
            return true;
        }
        let word = |c: char| !c.is_ascii_alphabetic();
        let (head, tail) = right.split_at(right.find(word).unwrap_or(right.len()));
        let head = head.to_ascii_lowercase();
        if multiplier(&head).is_some() {
            return true;
        }
        let suffix = if right.starts_with('%') {
            Some(Unit::Percent)
        } else if matches!(head.as_str(), "basis" | "percentage") {
            let point = tail.trim_start().split(word).next().unwrap_or_default();
            rate(&format!("{head} {}", point.to_ascii_lowercase()))
        } else {
            rate(&head)
        };
        suffix.is_some_and(|u| u != self.display.unit)
    }

    /// Set the display rule and check an exact source value against the printed interval.
    pub fn with_value(mut self, value: Decimal, mode: Rounding) -> Result<Self, Error> {
        self.display.rounding = mode;
        if !self.contains(value) {
            return Err(Error::Number);
        }
        self.value = value;
        Ok(self)
    }
    /// Record an accounting style when the observed value is positive.
    pub fn accounting(mut self) -> Result<Self, Error> {
        if self.sign.is_some() {
            return Err(Error::Number);
        }
        self.display.accounting = true;
        Ok(self)
    }
    /// Return the exact source value.
    pub fn value(&self) -> Decimal {
        self.value
    }
    /// Return the verbatim display.
    pub fn raw(&self) -> &str {
        &self.raw
    }
    /// Check the printed interval with the correct open and closed endpoints.
    pub fn contains(&self, value: Decimal) -> bool {
        value.round(self.printed.scale, self.display.rounding) == Ok(self.printed)
    }
    /// Render the value in the slot's display format.
    pub fn format(&self, value: Decimal) -> Result<String, Error> {
        let v = value
            .round(self.printed.scale, self.display.rounding)?
            .amount;
        let decimals = self.display.decimals as usize;
        let digits = format!("{:0width$}", v.unsigned_abs(), width = decimals + 1);
        let (whole, frac) = digits.split_at(digits.len() - decimals);
        let mut result = String::new();
        let parens = v < 0 && self.display.accounting;
        if self.sign_after {
            result.push_str(&self.prefix)
        }
        if parens {
            result.push('(')
        } else if v < 0 {
            result.push(if self.sign == Some('−') { '−' } else { '-' })
        } else if v > 0 && self.sign == Some('+') {
            result.push('+')
        }
        if !self.sign_after {
            result.push_str(&self.prefix)
        }
        for (i, c) in whole.chars().enumerate() {
            if let Some(g) = self.group
                && i > 0
                && (whole.len() - i) % 3 == 0
            {
                result.push(g)
            }
            result.push(c);
        }
        if decimals > 0 {
            result.push('.');
            result.push_str(frac)
        }
        result.push_str(&self.suffix);
        if parens {
            result.push(')')
        }
        Ok(result.trim().to_owned())
    }
}
