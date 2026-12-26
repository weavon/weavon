//! Commands of the siunitx package (`\num`, `\si`, `\unit`, `\SI`, `\qty`,
//! `\ang`, `\numrange`, `\SIrange`, `\qtyrange`, `\numlist`) matching the
//! Pandoc oracle.

use weavon_ast::Text;

use super::commands::{ITALIC, MEDIUM};
use super::failure::{Expect, Follow, NumberPart, Parsed};
use super::text::padded_text;
use super::{Parser, Stop, single};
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
        let pre = self.optional_bracket_arg()?;
        self.require_brace()?;
        let unit = self.unit_braced()?;
        let mut out = Vec::with_capacity(5);
        if let Some(pre) = pre {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(num);
        out.push(Exp::Space(MEDIUM));
        out.push(unit);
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
        let pre1 = self.optional_bracket_arg()?;
        self.require_brace()?;
        let second = self.num_braced()?;
        let pre2 = self.optional_bracket_arg()?;
        self.require_brace()?;
        let unit_pos = self.pos;
        let unit1 = self.unit_braced()?;
        self.pos = unit_pos;
        let unit2 = self.unit_braced()?;
        let mut out = Vec::with_capacity(9);
        if let Some(pre) = pre1 {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(first);
        out.push(Exp::Space(MEDIUM));
        out.push(unit1);
        out.push(Exp::Text(None, Text::const_new("\u{2013}")));
        if let Some(pre) = pre2 {
            out.push(pre);
            out.push(Exp::Space(MEDIUM));
        }
        out.push(second);
        out.push(Exp::Space(MEDIUM));
        out.push(unit2);
        Ok(Some(Exp::Group(out)))
    }

    /// `\numlist[OPT]{A;B;C}`.
    pub(super) fn numlist_command(&mut self, name: &str) -> Parsed<Option<Exp>> {
        self.skip_si_options(name)?;
        let parts = self.num_list_braced()?;
        let non_empty: Vec<Vec<Exp>> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        let count = non_empty.len();
        let mut out = Vec::with_capacity(count.saturating_mul(2));
        for (idx, part) in non_empty.into_iter().enumerate() {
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

    fn optional_bracket_arg(&mut self) -> Parsed<Option<Exp>> {
        self.skip_space()?;
        if self.peek() != Some('[') {
            return Ok(None);
        }
        self.pos += 1;
        let items = self.list(Stop::Bracket)?;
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
                Some('\\') => {
                    let cmd_start = self.pos;
                    self.pos += 1;
                    let name = self.control_name()?;
                    match name.as_str() {
                        "squared" | "cubed" | "tothe" => {
                            let Some(base) = items.pop() else {
                                self.pos = cmd_start;
                                return self.unexpected();
                            };
                            let sup = match name.as_str() {
                                "squared" => Exp::Num(Text::const_new("2")),
                                "cubed" => Exp::Num(Text::const_new("3")),
                                _ => self.argument()?,
                            };
                            items.push(Exp::Scripts {
                                base: Box::new(base),
                                sub: None,
                                sup: Some(Box::new(sup)),
                                limits: None,
                            });
                        }
                        "square" | "cubic" | "raisetothe" => {
                            let sup = match name.as_str() {
                                "square" => Exp::Num(Text::const_new("2")),
                                "cubic" => Exp::Num(Text::const_new("3")),
                                _ => self.argument()?,
                            };
                            self.skip_space()?;
                            if matches!(self.peek(), None | Some('}')) {
                                self.pos = cmd_start;
                                items.push(self.item(Stop::Brace)?);
                                continue;
                            }
                            let base = self.unit_atom()?;
                            items.push(Exp::Scripts {
                                base: Box::new(base),
                                sub: None,
                                sup: Some(Box::new(sup)),
                                limits: None,
                            });
                        }
                        _ => {
                            if let Some(unit) = si_unit_macro(&name) {
                                items.push(unit);
                            } else {
                                self.pos = cmd_start;
                                items.push(self.item(Stop::Brace)?);
                            }
                        }
                    }
                }
                _ => items.push(self.item(Stop::Brace)?),
            }
        }
    }

    fn unit_atom(&mut self) -> Parsed<Exp> {
        if self.peek() == Some('\\') {
            let cmd_start = self.pos;
            self.pos += 1;
            let name = self.control_name()?;
            if let Some(unit) = si_unit_macro(&name) {
                return Ok(unit);
            }
            self.pos = cmd_start;
        }
        self.item(Stop::Brace)
    }
}

fn format_uncertainty(num: &str, unc: &str) -> String {
    let Some(dot) = num.find('.') else {
        return format!("{num}\u{a0}\u{b1}\u{a0}{unc}");
    };
    let frac_len = num.len() - dot - 1;
    if unc.len() < frac_len {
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
        base: Box::new(Exp::Text(Some(&ITALIC), Text::const_new(base))),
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
                Exp::Text(Some(&ITALIC), Text::const_new("e")),
            ));
        }
        "elementarycharge" => return Some(Exp::Text(Some(&ITALIC), Text::const_new("e"))),
        "hartree" => {
            return Some(italic_sup(
                "E",
                Exp::Text(Some(&ITALIC), Text::const_new("h")),
            ));
        }
        "planckbar" => return Some(Exp::Text(Some(&ITALIC), Text::const_new("\u{210f}"))),
        _ => {}
    }
    let text = weavon_ast::match_name! { name,
        "per" => "/",
        "yocto" => "y",
        "zepto" => "z",
        "atto" => "a",
        "femto" => "f",
        "pico" => "p",
        "nano" => "n",
        "micro" => "\u{3bc}",
        "milli" => "m",
        "centi" => "c",
        "deci" | "deca" | "deka" => "d",
        "hecto" => "h",
        "kilo" => "k",
        "mega" => "M",
        "giga" => "G",
        "tera" => "T",
        "peta" => "P",
        "exa" => "E",
        "zetta" => "Z",
        "yotta" => "Y",
        "ampere" | "A" => "A",
        "candela" => "cd",
        "kelvin" | "K" => "K",
        "kilogram" | "kg" => "kg",
        "gram" | "g" => "g",
        "meter" | "metre" | "m" => "m",
        "mole" | "mol" => "mol",
        "second" | "s" => "s",
        "becquerel" => "Bq",
        "degreeCelsius" | "celsius" => "\u{b0}C",
        "coulomb" => "C",
        "farad" | "F" => "F",
        "gray" => "Gy",
        "hertz" | "Hz" => "Hz",
        "henry" => "H",
        "joule" | "J" => "J",
        "katal" => "kat",
        "lumen" => "lm",
        "lux" => "lx",
        "newton" | "N" => "N",
        "ohm" => "\u{3a9}",
        "pascal" | "Pa" => "Pa",
        "radian" => "rad",
        "siemens" => "S",
        "sievert" => "Sv",
        "steradian" => "sr",
        "tesla" => "T",
        "volt" | "V" => "V",
        "watt" | "W" => "W",
        "weber" => "Wb",
        "astronomicalunit" => "ua",
        "atomicmassunit" | "amu" => "u",
        "bar" => "bar",
        "barn" => "b",
        "bel" => "B",
        "dalton" => "Da",
        "day" => "d",
        "decibel" => "db",
        "degree" => "\u{b0}",
        "electronvolt" | "eV" => "eV",
        "hectare" => "ha",
        "hour" => "h",
        "knot" => "kn",
        "liter" | "L" => "L",
        "litre" | "l" => "l",
        "minute" => "min",
        "nauticalmile" => "M",
        "neper" => "Np",
        "percent" => "%",
        "tonne" => "t",
        "angstrom" => "\u{c5}",
        "arcminute" | "arcmin" => "\u{2032}",
        "arcsecond" => "\u{2033}",
        "mmHg" => "mmHg",
        "fg" => "fg",
        "pg" => "pg",
        "ng" => "ng",
        "ug" => "\u{3bc}g",
        "mg" => "mg",
        "pm" => "pm",
        "nm" => "nm",
        "um" => "\u{3bc}m",
        "mm" => "mm",
        "cm" => "cm",
        "dm" => "dm",
        "km" => "km",
        "as" => "as",
        "fs" => "fs",
        "ps" => "ps",
        "ns" => "ns",
        "us" => "\u{3bc}s",
        "ms" => "ms",
        "fmol" => "fmol",
        "pmol" => "pmol",
        "nmol" => "nmol",
        "umol" => "\u{3bc}mol",
        "mmol" => "mmol",
        "kmol" => "kmol",
        "pA" => "pA",
        "nA" => "nA",
        "uA" => "\u{3bc}A",
        "mA" => "mA",
        "kA" => "kA",
        "ul" => "\u{3bc}l",
        "ml" => "ml",
        "hl" => "hl",
        "uL" => "\u{3bc}L",
        "mL" => "mL",
        "hL" => "hL",
        "mHz" => "mHz",
        "kHz" => "kHz",
        "MHz" => "MHz",
        "GHz" => "GHz",
        "THz" => "THz",
        "mN" => "mN",
        "MN" => "MN",
        "kPa" => "kPa",
        "MPa" => "MPa",
        "GPa" => "GPa",
        "mohm" => "m\u{3a9}",
        "kohm" => "k\u{3a9}",
        "Mohm" => "M\u{3a9}",
        "pV" => "pV",
        "nV" => "nV",
        "uV" => "\u{3bc}V",
        "mV" => "mV",
        "kV" => "kV",
        "uW" => "\u{3bc}W",
        "mW" => "mW",
        "kW" => "kW",
        "MW" => "MW",
        "GW" => "GW",
        "uJ" => "\u{3bc}J",
        "mJ" => "mJ",
        "kJ" => "kJ",
        "meV" => "meV",
        "keV" => "keV",
        "MeV" => "MeV",
        "GeV" => "GeV",
        "TeV" => "TeV",
        "fF" => "fF",
        "pF" => "pF",
        "dB" => "dB",
        "kWh" => "kWh",
        _ => return None,
    };
    Some(Exp::Text(None, Text::const_new(text)))
}

/// The product sign of `x` and `e`.
fn times() -> Exp {
    Exp::Sym(Class::Rel, Text::const_new("\u{a0}\u{d7}\u{a0}"))
}
