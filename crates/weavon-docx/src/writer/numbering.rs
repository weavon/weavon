use crate::Result;
use weavon_archive::xml::XmlDoc;
use weavon_ast::{ListAttributes, ListNumberDelim, ListNumberStyle};

use super::xml::{Arg, Budget, DECL, W, Xml, end_tag, start_tag, write_elements};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Marker {
    None,
    Bullet,
    Task(bool),
    Ordered(ListAttributes),
}

pub(super) struct Numbering {
    definitions: Vec<(i64, Marker)>,
    index: Vec<(Marker, i64)>,
    instances: Vec<(i64, i64, Option<i64>)>,
    native_offsets: Option<(i64, i64)>,
}

impl Numbering {
    pub(super) fn new(reference: Option<&XmlDoc>) -> Self {
        let native_offsets = reference.map(|reference| {
            let next = |tag, attr| {
                reference
                    .root
                    .children_ns(W, tag)
                    .filter_map(|element| element.attr(W, attr)?.parse::<i32>().ok())
                    .max()
                    .map_or(1, |id| i64::from(id).max(0) + 1)
            };
            (next("abstractNum", "abstractNumId"), next("num", "numId"))
        });
        let mut numbering = Self {
            definitions: Vec::new(),
            index: Vec::new(),
            instances: Vec::new(),
            native_offsets,
        };
        numbering.insert(Marker::None);
        numbering
    }

    pub(super) fn list(&mut self, marker: Marker, budget: &Budget) -> Result<i64> {
        budget.charge(128)?;
        Ok(self.insert(marker))
    }

    pub(super) fn has_lists(&self) -> bool {
        self.instances.len() > 1
    }

    fn insert(&mut self, marker: Marker) -> i64 {
        let abstract_id = if let Some(&(_, id)) = self.index.iter().find(|(m, _)| *m == marker) {
            id
        } else {
            let id = if let Some((base, _)) = self.native_offsets {
                base + self.definitions.len() as i64
            } else {
                match marker {
                    Marker::None => 990,
                    Marker::Bullet => 991,
                    Marker::Task(false) => 992,
                    Marker::Task(true) => 993,
                    Marker::Ordered(attr) => ordered_id(attr),
                }
            };
            self.definitions.push((id, marker));
            self.index.push((marker, id));
            id
        };
        let id = self.native_offsets.map_or(1000, |(_, base)| base) + self.instances.len() as i64;
        let start = match marker {
            Marker::Ordered(attr) => Some(attr.start),
            _ => None,
        };
        self.instances.push((id, abstract_id, start));
        id
    }

    /// Writes the numbering part. Pandoc keeps the `abstractNum` elements of
    /// the reference below 990 and the `num` elements below 1000, the ranges
    /// that it does not use, and no other child of the reference root.
    pub(super) fn finish(self, reference: Option<XmlDoc>, budget: &Budget) -> Result<String> {
        let native = self.native_offsets.is_some();
        let kept = |local: &'static str, attr: &'static str, limit: i64| {
            reference.iter().flat_map(move |reference| {
                reference.root.children_ns(W, local).filter(move |el| {
                    el.attr(W, attr)
                        .and_then(|id| id.parse::<i64>().ok())
                        .is_some_and(|id| native || id < limit)
                })
            })
        };
        let mut abstracts = kept("abstractNum", "abstractNumId", 990);
        let mut nums = kept("num", "numId", 1000);
        let mut out = budget.xml();
        out.raw(DECL);
        match &reference {
            Some(reference) => start_tag(&mut out, &reference.root),
            None => out.fill("<w:numbering xmlns:w=\"\0\"", &[Arg::Raw(W)]),
        }
        out.raw(">");
        if native && let Some(reference) = &reference {
            let mut bullets = reference.root.children_ns(W, "numPicBullet");
            write_elements(&mut out, &mut bullets);
        }
        write_elements(&mut out, &mut abstracts);
        for (id, marker) in self.definitions {
            definition(&mut out, id, marker);
        }
        write_elements(&mut out, &mut nums);
        for (id, abstract_id, start) in self.instances {
            out.fill(
                "<w:num w:numId=\"\0\"><w:abstractNumId w:val=\"\0\" />",
                &[Arg::I64(id), Arg::I64(abstract_id)],
            );
            if let Some(start) = start {
                for level in 0..9u64 {
                    out.fill(
                        "<w:lvlOverride w:ilvl=\"\0\"><w:startOverride w:val=\"\0\" /></w:lvlOverride>",
                        &[Arg::U64(level), Arg::I64(start)],
                    );
                }
            }
            out.raw("</w:num>");
        }
        match &reference {
            Some(reference) => end_tag(&mut out, &reference.root),
            None => out.raw("</w:numbering>"),
        }
        out.into_string()
    }
}

fn ordered_id(attr: ListAttributes) -> i64 {
    let style = match attr.style {
        ListNumberStyle::DefaultStyle => 2,
        ListNumberStyle::Example => 3,
        ListNumberStyle::Decimal => 4,
        ListNumberStyle::LowerRoman => 5,
        ListNumberStyle::UpperRoman => 6,
        ListNumberStyle::LowerAlpha => 7,
        ListNumberStyle::UpperAlpha => 8,
    };
    let delim = match attr.delim {
        ListNumberDelim::DefaultDelim | ListNumberDelim::Period => 1,
        ListNumberDelim::OneParen => 2,
        ListNumberDelim::TwoParens => 3,
    };
    let mut raw = String::with_capacity(16);
    weavon_data::push_u64(&mut raw, 9900 + style * 10 + delim);
    weavon_data::push_i64(&mut raw, attr.start);
    weavon_data::parse_i64(&raw).unwrap_or(100_000)
}

fn definition(out: &mut Xml, id: i64, marker: Marker) {
    let digits = weavon_data::i64_str(id);
    let mut nsid = String::with_capacity(8.max(1 + digits.len()));
    for _ in (1 + digits.len())..8 {
        nsid.push('0');
    }
    nsid.push('A');
    nsid.push_str(&digits);
    out.fill(
        "<w:abstractNum w:abstractNumId=\"\0\"><w:nsid w:val=\"\0\" /><w:multiLevelType w:val=\"multilevel\" />",
        &[Arg::I64(id), Arg::Raw(&nsid)],
    );
    for level in 0..9 {
        out.fill("<w:lvl w:ilvl=\"\0\">", &[Arg::U64(level as u64)]);
        match marker {
            Marker::None => out.raw(r#"<w:numFmt w:val="bullet" /><w:lvlText w:val=" " />"#),
            Marker::Bullet => {
                let marker = ["\u{f0b7}", "o", "\u{f0a7}"][level % 3];
                out.fill(
                    "<w:numFmt w:val=\"bullet\" /><w:lvlText w:val=\"\0\" />",
                    &[Arg::Raw(marker)],
                );
            }
            Marker::Task(checked) => {
                let marker = if checked { "☒" } else { "☐" };
                out.fill(
                    "<w:numFmt w:val=\"bullet\" /><w:lvlText w:val=\"\0\" />",
                    &[Arg::Raw(marker)],
                );
            }
            Marker::Ordered(attr) => {
                let format = match attr.style {
                    ListNumberStyle::LowerRoman => "lowerRoman",
                    ListNumberStyle::UpperRoman => "upperRoman",
                    ListNumberStyle::LowerAlpha => "lowerLetter",
                    ListNumberStyle::UpperAlpha => "upperLetter",
                    _ => "decimal",
                };
                let number = (level + 1) as u64;
                let (pre, suf) = match attr.delim {
                    ListNumberDelim::OneParen => ("%", ")"),
                    ListNumberDelim::TwoParens => ("(%", ")"),
                    _ => ("%", "."),
                };
                let label = weavon_data::wrap_u64(pre, number, suf);
                out.fill(
                    "<w:start w:val=\"\0\" /><w:numFmt w:val=\"\0\" /><w:lvlText w:val=\"\0\" />",
                    &[Arg::I64(attr.start), Arg::Raw(format), Arg::Raw(&label)],
                );
            }
        }
        out.fill(
            "<w:lvlJc w:val=\"left\" /><w:pPr><w:ind w:left=\"\0\" w:hanging=\"360\" /></w:pPr>",
            &[Arg::U64((720 * (level + 1)) as u64)],
        );
        if marker == Marker::Bullet {
            let font = ["Symbol", "Courier New", "Wingdings"][level % 3];
            out.fill(
                "<w:rPr><w:rFonts w:ascii=\"\0\" w:hAnsi=\"\0\" w:cs=\"\0\" w:hint=\"default\" /></w:rPr>",
                &[Arg::Raw(font), Arg::Raw(font), Arg::Raw(font)],
            );
        }
        out.raw("</w:lvl>");
    }
    out.raw("</w:abstractNum>");
}
