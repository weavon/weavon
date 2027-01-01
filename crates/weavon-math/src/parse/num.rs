//! Commands of the siunitx package (`\num`, `\si`, `\unit`, `\SI`, `\qty`,
//! `\ang`, `\numrange`, `\SIrange`, `\qtyrange`, `\numlist`).

use weavon_ast::Text;
use weavon_ast::keyword::Column;

use super::commands::MEDIUM;
use super::failure::{Expect, Follow, NumberPart, Parsed};
use super::text::padded_text;
use super::{Parser, Stop, single};
use crate::tree::Alphabet;
use crate::tree::{Class, Exp};

impl Parser<'_> {
    /// `\num[OPTION]{NUMBER}`. The oracle reads each option as math and drops
    /// it.
    pub(super) fn num_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        self.num_braced().map(Some)
    }

    /// `\si{UNIT}` and `\unit{UNIT}`. Unlike `\SI`, these accept no optional
    /// `[...]` argument in the oracle.
    pub(super) fn si_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.brace_after(name)?;
        self.unit_braced().map(Some)
    }

    /// `\SI[OPT]{NUM}[PRE]{UNIT}` and `\qty[OPT]{NUM}[PRE]{UNIT}`.
    pub(super) fn si_qty_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let num = self.num_braced()?;
        let pre = self.optional_bracket_arg(true)?;
        self.skip_space()?;
        let unit = if self.peek() == Some('{') {
            Some(self.unit_braced()?)
        } else {
            None
        };
        let mut out = Vec::with_capacity(5);
        if let Some(pre) = pre {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(num);
        if let Some(unit) = unit {
            out.push(Exp::Space(MEDIUM));
            out.push(unit);
        }
        Ok(Some(Exp::Group(out)))
    }

    /// `\ang[OPT]{DEG;MIN;SEC}`.
    pub(super) fn ang_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let parts = self.num_list_braced()?;
        let suffixes = ["\u{b0}", "\u{2032}", "\u{2033}"];
        let mut out = Vec::new();
        for (part, suffix) in parts.into_iter().zip(suffixes) {
            if !part.is_empty() {
                out.push(single(part));
                out.push(Exp::Text(None, Text::const_new(suffix)));
            }
        }
        Ok(Some(single(out)))
    }

    /// `\numrange[OPT]{A}{B}`.
    pub(super) fn numrange_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let first = self.num_braced()?;
        self.require_brace()?;
        let second = self.num_braced()?;
        Ok(Some(Exp::Group(vec![
            first,
            Exp::Text(None, Text::const_new("\u{2013}")),
            second,
        ])))
    }

    /// `\SIrange[OPT]{A}[PRE1]{B}[PRE2]{UNIT}` and `\qtyrange`.
    pub(super) fn sirange_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let first = self.num_braced()?;
        let pre1 = self.optional_bracket_arg(false)?;
        self.require_brace()?;
        let second = self.num_braced()?;
        let pre2 = self.optional_bracket_arg(false)?;
        self.skip_space()?;
        let (unit1, unit2) = if self.peek() == Some('{') {
            let unit_pos = self.pos;
            let unit1 = self.unit_braced()?;
            self.pos = unit_pos;
            let unit2 = self.unit_braced()?;
            (Some(unit1), Some(unit2))
        } else {
            (None, None)
        };
        let mut out = Vec::with_capacity(9);
        if let Some(pre) = pre1 {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(first);
        if let Some(unit1) = unit1 {
            out.push(Exp::Space(MEDIUM));
            out.push(unit1);
        }
        out.push(Exp::Text(None, Text::const_new("\u{2013}")));
        if let Some(pre) = pre2 {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(second);
        if let Some(unit2) = unit2 {
            out.push(Exp::Space(MEDIUM));
            out.push(unit2);
        }
        Ok(Some(Exp::Group(out)))
    }

    /// `\numlist[OPT]{A;B;C}`.
    pub(super) fn numlist_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let parts = self.num_list_braced()?;
        let count = parts.len();
        let mut out = Vec::with_capacity(count.saturating_mul(2));
        for (idx, part) in parts.into_iter().enumerate() {
            if idx > 0 {
                let sep = if idx + 1 == count { ", & " } else { ", " };
                out.push(padded_text(None, sep.into()));
            }
            out.push(single(part));
        }
        Ok(Some(single(out)))
    }

    fn skip_si_options(&mut self, name: &str) -> Parsed<()> {
        self.skip_space()?;
        if !matches!(self.peek(), Some('[' | '{')) {
            return self.fail_expect(
                &weavon_ast::join_text!("unexpected control sequence \\", name),
                Expect::Follow {
                    letter: false,
                    next: Follow::OptionOrBrace,
                },
            );
        }
        while self.peek() == Some('[') {
            self.pos += 1;
            self.list(Stop::Bracket)?;
            self.skip_space()?;
            if !matches!(self.peek(), Some('[' | '{')) {
                return self.fail_at_cursor(Expect::Bare(r#""[" or "{""#));
            }
        }
        Ok(())
    }

    fn optional_bracket_arg(&mut self, allow_empty: bool) -> Parsed<Option<Exp>> {
        self.skip_space()?;
        if self.peek() != Some('[') {
            return Ok(None);
        }
        self.pos += 1;
        let items = self.list(Stop::Bracket)?;
        if items.is_empty() {
            if allow_empty {
                return Ok(None);
            }
            return self.fail("unexpected \"]\"");
        }
        Ok(Some(single(items)))
    }

    fn require_brace(&mut self) -> Parsed<()> {
        self.skip_space()?;
        if self.peek() != Some('{') {
            return self.fail_at_cursor(Expect::Bare(r#""{""#));
        }
        Ok(())
    }

    fn num_braced(&mut self) -> Parsed<Exp> {
        self.pos += 1;
        let items = self.num_items(false)?;
        if self.peek() != Some('}') {
            return self.fail_at_cursor(Expect::Bare(r#""}""#));
        }
        self.pos += 1;
        Ok(single(items))
    }

    fn num_list_braced(&mut self) -> Parsed<Vec<Vec<Exp>>> {
        self.pos += 1;
        let mut parts = Vec::new();
        loop {
            parts.push(self.num_items(true)?);
            match self.peek() {
                Some(';') => self.pos += 1,
                Some('}') => {
                    self.pos += 1;
                    return Ok(parts);
                }
                _ => return self.fail_at_cursor(Expect::Bare(r#""}""#)),
            }
        }
    }

    fn num_items(&mut self, stop_on_semicolon: bool) -> Parsed<Vec<Exp>> {
        let start = self.pos;
        self.skip_plain_space();
        let mut part = if self.pos > start {
            NumberPart::SpacedStart
        } else {
            NumberPart::Start
        };
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(' ') => self.pos += 1,
                Some('+') if self.peek_at(1) == Some('-') => {
                    self.pos += 2;
                    items.push(Exp::Text(None, Text::const_new("\u{a0}\u{b1}\u{a0}")));
                }
                Some(',') => {
                    self.pos += 1;
                    items.push(Exp::Num(Text::const_new(".")));
                }
                Some('i') => {
                    self.pos += 1;
                    items.push(Exp::Sym(Class::Ident, Text::const_new("i")));
                }
                Some('x') => {
                    self.pos += 1;
                    items.push(times());
                }
                Some('e' | 'E') => {
                    self.pos += 1;
                    let Some(exponent) = self.signed_digits()? else {
                        return self.fail_at_cursor(Expect::Bare(r#""+" or "-""#));
                    };
                    items.push(times());
                    items.push(Exp::Scripts {
                        base: Box::new(Exp::Num(Text::const_new("10"))),
                        sub: None,
                        sup: Some(Box::new(Exp::Num(exponent))),
                        limits: None,
                    });
                }
                _ => match self.signed_digits()? {
                    Some(number) => items.push(Exp::Num(number)),
                    None => break,
                },
            }
            part = NumberPart::After;
        }
        let before = self.pos;
        self.skip_plain_space();
        let at_end = self.peek() == Some('}') || (stop_on_semicolon && self.peek() == Some(';'));
        if !at_end {
            if self.pos > before {
                part = NumberPart::Spaced;
            }
            return self.fail_at_cursor(Expect::Number(part));
        }
        Ok(items)
    }

    /// A sign and the digits and points after it, with `−` for `-` and
    /// optional `(uncertainty)` digits. `None`: no sign and no digit. After a
    /// sign a digit or a point must follow.
    fn signed_digits(&mut self) -> Parsed<Option<Text>> {
        let mut number = String::new();
        let signed = matches!(self.peek(), Some('+' | '-'));
        if self.peek() == Some('-') {
            number.push('\u{2212}');
        }
        if signed {
            self.pos += 1;
        }
        let start = self.pos;
        while let Some(c) = self.peek().filter(|&c| c.is_ascii_digit() || c == '.') {
            number.push(c);
            self.pos += 1;
        }
        if self.pos > start {
            if let Some(unc) = self.scan_uncertainty() {
                number = format_uncertainty(&number, &unc);
            }
            Ok(Some(number.into()))
        } else if signed {
            self.fail(self.found())
        } else {
            Ok(None)
        }
    }

    fn scan_uncertainty(&mut self) -> Option<String> {
        if self.peek() != Some('(') {
            return None;
        }
        let saved = self.pos;
        self.pos += 1;
        let mut unc = String::new();
        while let Some(c) = self.peek().filter(|&c| c.is_ascii_digit() || c == '.') {
            unc.push(c);
            self.pos += 1;
        }
        if !unc.is_empty() && self.peek() == Some(')') {
            self.pos += 1;
            Some(unc)
        } else {
            self.pos = saved;
            None
        }
    }

    fn unit_braced(&mut self) -> Parsed<Exp> {
        self.pos += 1;
        self.enter()?;
        let result = self.unit_list();
        self.depth -= 1;
        result.map(single)
    }

    fn unit_list(&mut self) -> Parsed<Vec<Exp>> {
        let mut items = Vec::new();
        loop {
            self.skip_space()?;
            match self.peek() {
                None => return self.fail("unexpected eof"),
                Some('}') => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => {
                    if let Some(unit) = self.si_unit_expr()? {
                        items.push(unit);
                    } else {
                        items.push(self.item(Stop::Brace)?);
                    }
                }
            }
        }
    }

    fn si_unit_expr(&mut self) -> Parsed<Option<Exp>> {
        if self.peek() != Some('\\') {
            return Ok(None);
        }
        let cmd_start = self.pos;
        self.pos += 1;
        let name = self.control_name()?;
        match name.as_str() {
            "square" | "cubic" | "raisetothe" => {
                let sup = match name.as_str() {
                    "square" => Exp::Num(Text::const_new("2")),
                    "cubic" => Exp::Num(Text::const_new("3")),
                    _ => self.argument()?,
                };
                self.skip_space()?;
                self.enter()?;
                let base = self.si_unit_expr();
                self.depth -= 1;
                if let Some(base) = base? {
                    return Ok(Some(Exp::Scripts {
                        base: Box::new(base),
                        sub: None,
                        sup: Some(Box::new(sup)),
                        limits: None,
                    }));
                }
                self.pos = cmd_start;
                Ok(None)
            }
            _ => {
                let Some(base) = si_unit_macro(&name) else {
                    self.pos = cmd_start;
                    return Ok(None);
                };
                let after_unit = self.pos;
                self.skip_space()?;
                if self.peek() == Some('\\') {
                    let suffix_start = self.pos;
                    self.pos += 1;
                    if let Ok(suffix) = self.control_name() {
                        match suffix.as_str() {
                            "squared" | "cubed" | "tothe" => {
                                let sup = match suffix.as_str() {
                                    "squared" => Exp::Num(Text::const_new("2")),
                                    "cubed" => Exp::Num(Text::const_new("3")),
                                    _ => self.argument()?,
                                };
                                return Ok(Some(Exp::Scripts {
                                    base: Box::new(base),
                                    sub: None,
                                    sup: Some(Box::new(sup)),
                                    limits: None,
                                }));
                            }
                            _ => {}
                        }
                    }
                    self.pos = suffix_start;
                } else {
                    self.pos = after_unit;
                }
                Ok(Some(base))
            }
        }
    }
}

fn format_uncertainty(num: &str, unc: &str) -> String {
    let Some(dot) = num.find('.') else {
        return format!("{num}\u{a0}\u{b1}\u{a0}{unc}");
    };
    let frac_len = num.len() - dot - 1;
    if frac_len == 0 {
        format!("{num}\u{a0}\u{b1}\u{a0}{unc}")
    } else if unc.len() < frac_len {
        format!(
            "{num}\u{a0}\u{b1}\u{a0}0.{}{unc}",
            "0".repeat(frac_len - unc.len())
        )
    } else if unc.len() == frac_len {
        format!("{num}\u{a0}\u{b1}\u{a0}.{unc}")
    } else {
        let split = unc.len() - frac_len;
        let whole = unc.get(..split).unwrap_or_default();
        let frac = unc.get(split..).unwrap_or_default();
        format!("{num}\u{a0}\u{b1}\u{a0}{whole}.{frac}")
    }
}

fn italic_sup(base: &'static str, sup: Exp) -> Exp {
    Exp::Scripts {
        base: Box::new(Exp::Text(Some(Alphabet::Italic), Text::const_new(base))),
        sub: None,
        sup: Some(Box::new(sup)),
        limits: None,
    }
}

fn si_unit_macro(name: &str) -> Option<Exp> {
    match name {
        "bohr" => return Some(italic_sup("a", Exp::Num(Text::const_new("0")))),
        "clight" => return Some(italic_sup("c", Exp::Num(Text::const_new("0")))),
        "electronmass" => {
            return Some(italic_sup(
                "m",
                Exp::Text(Some(Alphabet::Italic), Text::const_new("e")),
            ));
        }
        "elementarycharge" => {
            return Some(Exp::Text(Some(Alphabet::Italic), Text::const_new("e")));
        }
        "hartree" => {
            return Some(italic_sup(
                "E",
                Exp::Text(Some(Alphabet::Italic), Text::const_new("h")),
            ));
        }
        "planckbar" => {
            return Some(Exp::Text(
                Some(Alphabet::Italic),
                Text::const_new("\u{210f}"),
            ));
        }
        _ => {}
    }
    let index = UNIT_NAMES.find(name)?;
    Some(Exp::Text(None, Text::const_new(UNIT_SYMBOLS.get(index))))
}

const UNIT_NAMES: Column = weavon_ast::word_column!(SI_UNITS, 0);
const UNIT_SYMBOLS: Column = weavon_ast::word_column!(SI_UNITS, 1);

const SI_UNITS: &[(&str, &str)] = &[
    ("A", "A"),
    ("F", "F"),
    ("GHz", "GHz"),
    ("GPa", "GPa"),
    ("GW", "GW"),
    ("GeV", "GeV"),
    ("Hz", "Hz"),
    ("J", "J"),
    ("K", "K"),
    ("L", "L"),
    ("MHz", "MHz"),
    ("MN", "MN"),
    ("MPa", "MPa"),
    ("MW", "MW"),
    ("MeV", "MeV"),
    ("Mohm", "M\u{3a9}"),
    ("N", "N"),
    ("Pa", "Pa"),
    ("THz", "THz"),
    ("TeV", "TeV"),
    ("V", "V"),
    ("W", "W"),
    ("ampere", "A"),
    ("amu", "u"),
    ("angstrom", "\u{c5}"),
    ("arcmin", "\u{2032}"),
    ("arcminute", "\u{2032}"),
    ("arcsecond", "\u{2033}"),
    ("as", "as"),
    ("astronomicalunit", "ua"),
    ("atomicmassunit", "u"),
    ("atto", "a"),
    ("bar", "bar"),
    ("barn", "b"),
    ("becquerel", "Bq"),
    ("bel", "B"),
    ("candela", "cd"),
    ("celsius", "\u{b0}C"),
    ("centi", "c"),
    ("cm", "cm"),
    ("coulomb", "C"),
    ("dB", "dB"),
    ("dalton", "Da"),
    ("day", "d"),
    ("deca", "d"),
    ("deci", "d"),
    ("decibel", "db"),
    ("degree", "\u{b0}"),
    ("degreeCelsius", "\u{b0}C"),
    ("deka", "d"),
    ("dm", "dm"),
    ("eV", "eV"),
    ("electronvolt", "eV"),
    ("exa", "E"),
    ("fF", "fF"),
    ("farad", "F"),
    ("femto", "f"),
    ("fg", "fg"),
    ("fmol", "fmol"),
    ("fs", "fs"),
    ("g", "g"),
    ("giga", "G"),
    ("gram", "g"),
    ("gray", "Gy"),
    ("hL", "hL"),
    ("hectare", "ha"),
    ("hecto", "h"),
    ("henry", "H"),
    ("hertz", "Hz"),
    ("hl", "hl"),
    ("hour", "h"),
    ("joule", "J"),
    ("kA", "kA"),
    ("kHz", "kHz"),
    ("kJ", "kJ"),
    ("kPa", "kPa"),
    ("kV", "kV"),
    ("kW", "kW"),
    ("kWh", "kWh"),
    ("katal", "kat"),
    ("keV", "keV"),
    ("kelvin", "K"),
    ("kg", "kg"),
    ("kilo", "k"),
    ("kilogram", "kg"),
    ("km", "km"),
    ("kmol", "kmol"),
    ("knot", "kn"),
    ("kohm", "k\u{3a9}"),
    ("l", "l"),
    ("liter", "L"),
    ("litre", "l"),
    ("lumen", "lm"),
    ("lux", "lx"),
    ("m", "m"),
    ("mA", "mA"),
    ("mHz", "mHz"),
    ("mJ", "mJ"),
    ("mL", "mL"),
    ("mN", "mN"),
    ("mV", "mV"),
    ("mW", "mW"),
    ("meV", "meV"),
    ("mega", "M"),
    ("meter", "m"),
    ("metre", "m"),
    ("mg", "mg"),
    ("micro", "\u{3bc}"),
    ("milli", "m"),
    ("minute", "min"),
    ("ml", "ml"),
    ("mm", "mm"),
    ("mmHg", "mmHg"),
    ("mmol", "mmol"),
    ("mohm", "m\u{3a9}"),
    ("mol", "mol"),
    ("mole", "mol"),
    ("ms", "ms"),
    ("nA", "nA"),
    ("nV", "nV"),
    ("nano", "n"),
    ("nauticalmile", "M"),
    ("neper", "Np"),
    ("newton", "N"),
    ("ng", "ng"),
    ("nm", "nm"),
    ("nmol", "nmol"),
    ("ns", "ns"),
    ("ohm", "\u{3a9}"),
    ("pA", "pA"),
    ("pF", "pF"),
    ("pV", "pV"),
    ("pascal", "Pa"),
    ("per", "/"),
    ("percent", "%"),
    ("peta", "P"),
    ("pg", "pg"),
    ("pico", "p"),
    ("pm", "pm"),
    ("pmol", "pmol"),
    ("ps", "ps"),
    ("radian", "rad"),
    ("s", "s"),
    ("second", "s"),
    ("siemens", "S"),
    ("sievert", "Sv"),
    ("steradian", "sr"),
    ("tera", "T"),
    ("tesla", "T"),
    ("tonne", "t"),
    ("uA", "\u{3bc}A"),
    ("uJ", "\u{3bc}J"),
    ("uL", "\u{3bc}L"),
    ("uV", "\u{3bc}V"),
    ("uW", "\u{3bc}W"),
    ("ug", "\u{3bc}g"),
    ("ul", "\u{3bc}l"),
    ("um", "\u{3bc}m"),
    ("umol", "\u{3bc}mol"),
    ("us", "\u{3bc}s"),
    ("volt", "V"),
    ("watt", "W"),
    ("weber", "Wb"),
    ("yocto", "y"),
    ("yotta", "Y"),
    ("zepto", "z"),
    ("zetta", "Z"),
];

/// The product sign of `x` and `e`.
fn times() -> Exp {
    Exp::Sym(Class::Rel, Text::const_new("\u{a0}\u{d7}\u{a0}"))
}

#[cfg(test)]
mod tests {
    use super::{SI_UNITS, UNIT_NAMES, UNIT_SYMBOLS};

    #[test]
    fn si_units_table_is_strictly_sorted() {
        for (index, &(name, symbol)) in SI_UNITS.iter().enumerate() {
            assert_eq!(UNIT_NAMES.find(name), Some(index));
            assert_eq!(UNIT_SYMBOLS.get(index), symbol);
        }
        assert_eq!(UNIT_NAMES.find(""), None);
        assert_eq!(UNIT_NAMES.find("GHz!"), None);
        assert_eq!(UNIT_NAMES.find("zz"), None);
        assert!(SI_UNITS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
