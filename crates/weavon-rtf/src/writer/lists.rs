use std::fmt::Write as _;

use crate::CrateResult as Result;
use weavon_ast::{Block, ListAttributes, ListNumberDelim, ListNumberStyle};

use super::{Paragraph, Renderer};

pub(super) const HANGING: &str = "\\fi-360";

impl Renderer<'_> {
    pub(super) fn list(
        &mut self,
        out: &mut String,
        items: &[Vec<Block>],
        attrs: Option<ListAttributes>,
        p: Paragraph<'_>,
    ) -> Result<()> {
        let level = p.list_level;
        let id = if p.simple_list {
            0
        } else {
            self.lists.push((level, attrs));
            self.lists.len()
        };
        let start = out.len();
        let outer = p.lead;
        let mut rest = String::new();
        if id != 0 {
            weavon_data::push_wrap_u64(&mut rest, "\\ls", id as u64, "\\ilvl");
            weavon_data::push_usize(&mut rest, level);
        }
        let p = Paragraph {
            list_level: level + 1,
            indent: p.indent + 360,
            ..p
        };
        for (index, item) in items.iter().enumerate() {
            let text = match attrs {
                Some(attrs) => list_marker(attrs, index, level),
                None => bullet(level).to_owned(),
            };
            let marker = if id == 0 {
                weavon_data::concat3(" ", &text, "\\tx360\\tab")
            } else {
                weavon_data::concat4(&rest, "\\tx360 {\\listtext\\tab ", &text, "\\tab}")
            };
            // Pandoc also starts the first text in a list with the code of the
            // lists around it.
            let pending = |out: &str| if out.len() > start { "" } else { outer };
            let mut hanging = pending(out).to_owned();
            if !hanging.contains(HANGING) {
                hanging.push_str(HANGING);
            }
            if let Some((first, others)) = item.split_first() {
                let lead = weavon_data::concat2(&hanging, &marker);
                self.block(out, first, Paragraph { lead: &lead, ..p })?;
                for block in others {
                    let nested = matches!(block, Block::BulletList(_) | Block::OrderedList(_));
                    let own = if nested { "" } else { rest.as_str() };
                    let lead = weavon_data::concat2(own, pending(out));
                    self.block(out, block, Paragraph { lead: &lead, ..p })?;
                }
            } else {
                self.paragraph_prefix(out, p, true);
                let (before, after) = if id == 0 { ("", " ") } else { (" ", "") };
                weavon_data::push3(out, &hanging, before, &marker);
                out.push_str(after);
                out.push_str("\\par}\n");
            }
        }
        add_spacing(out, start);
        Ok(())
    }

    pub(super) fn list_table(&self) -> String {
        let mut table = String::from("{\\*\\listtable");
        for (index, &(level, attrs)) in self.lists.iter().enumerate() {
            let id = index + 1;
            let kind = match attrs.map(|attrs| attrs.style) {
                None => 23,
                Some(ListNumberStyle::UpperRoman) => 1,
                Some(ListNumberStyle::LowerRoman) => 2,
                Some(ListNumberStyle::UpperAlpha) => 3,
                Some(ListNumberStyle::LowerAlpha) => 4,
                Some(_) => 0,
            };
            let start = attrs.map_or(1, |attrs| attrs.start);
            weavon_data::push_prefix_u64(&mut table, "{\\list\\listtemplateid", (id) as u64);
            for level in 0..=level {
                let indent = (level + 1) * 360;
                let _ = write!(
                    table,
                    "{{\\listlevel\\levelnfc{kind}\\levelnfcn{kind}\\leveljc0\\leveljcn0\\levelfollow0\\levelstartat{start}\\levelindent0{{\\leveltext\\'01\\u8226 ?;}}{{\\levelnumbers;}}\\fi-360\\li{indent}\\lin{indent} }}"
                );
            }
            weavon_data::push_wrap_u64(&mut table, "{\\listname ;}\\listid", (id) as u64, "}\n");
        }
        table.push_str("}\n{\\*\\listoverridetable");
        for id in 1..=self.lists.len() {
            {
                weavon_data::push_wrap_u64(
                    &mut table,
                    "{\\listoverride\\listid",
                    (id) as u64,
                    "\\listoverridecount0\\ls",
                );
                weavon_data::push_usize(&mut table, id);
                table.push('}');
            }
        }
        table.push('}');
        table
    }
}

pub(super) fn add_spacing(out: &mut String, start: usize) {
    if out.len() > start && out.ends_with("\\par}\n") {
        out.insert_str(out.len() - "\\par}\n".len(), "\\sa180");
    }
}

pub(super) fn bullet(level: usize) -> &'static str {
    if level.is_multiple_of(2) {
        "\\bullet "
    } else {
        "\\endash "
    }
}

fn list_marker(attrs: ListAttributes, index: usize, level: usize) -> String {
    let number = attrs
        .start
        .saturating_add(i64::try_from(index).unwrap_or(i64::MAX));
    let default = attrs.style == ListNumberStyle::DefaultStyle
        && attrs.delim == ListNumberDelim::DefaultDelim;
    let style = if default && !level.is_multiple_of(2) {
        ListNumberStyle::LowerAlpha
    } else {
        attrs.style
    };
    let value = match style {
        ListNumberStyle::UpperRoman => roman(number),
        ListNumberStyle::LowerRoman => roman(number).to_ascii_lowercase(),
        ListNumberStyle::UpperAlpha | ListNumberStyle::LowerAlpha if number > 0 => {
            let base = if style == ListNumberStyle::UpperAlpha {
                b'A'
            } else {
                b'a'
            };
            char::from(base + ((number - 1) % 26) as u8).to_string()
        }
        _ => number.to_string(),
    };
    delimited_marker(attrs.delim, &value)
}

#[inline(never)]
fn delimited_marker(delim: ListNumberDelim, value: &str) -> String {
    let (open, close) = match delim {
        ListNumberDelim::OneParen => ("", ")"),
        ListNumberDelim::TwoParens => ("(", ")"),
        _ => ("", "."),
    };
    weavon_data::concat3(open, value, close)
}

/// Returns a number from 1 to 3999 as a Roman numeral, and all others as digits.
#[inline(never)]
fn roman(mut number: i64) -> String {
    if !(1..=3999).contains(&number) {
        return number.to_string();
    }
    let mut result = String::new();
    for &(value, digit) in &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while number >= value {
            result.push_str(digit);
            number -= value;
        }
    }
    result
}
