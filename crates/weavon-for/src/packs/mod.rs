use std::sync::LazyLock;

use crate::check::Check;
use crate::extension::ExtensionCheck;
use crate::facts::FactKey;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Case, Condition, Limit, Operator, Rule, RuleValue, Severity};
use crate::scope::{Element, FileKind, Scope};
use crate::unit::Unit;
use crate::vocabulary::CheckType;

const COMPRESSED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/packs.lzma"));

/// The destinations that the crate knows.
pub static BUILTIN_PACKS: LazyLock<&'static [DestinationPack<'static>]> = LazyLock::new(load_packs);

/// The destination with this name, for example `kdp`.
#[must_use]
pub fn builtin_pack(id: &str) -> Option<&'static DestinationPack<'static>> {
    BUILTIN_PACKS.iter().find(|pack| pack.id == id)
}

struct Decoder<'a> {
    strings: &'a [&'static str],
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Decoder<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn f64(&mut self) -> Option<f64> {
        let b = self.take(8)?;
        Some(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn str(&mut self) -> Option<&'static str> {
        let id = usize::from(self.u16()?);
        self.strings.get(id).copied()
    }

    fn opt_str(&mut self) -> Option<Option<&'static str>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.str()?)),
            _ => None,
        }
    }

    fn pick<T: Copy>(&mut self, all: &'static [T]) -> Option<T> {
        all.get(usize::from(self.u8()?)).copied()
    }

    fn check(&mut self) -> Option<Check> {
        match self.u8()? {
            0 => self.pick(CheckType::ALL).map(Check::Vocabulary),
            1 => self.pick(ExtensionCheck::ALL).map(Check::Extension),
            _ => None,
        }
    }

    fn limit(&mut self) -> Option<Limit<'static>> {
        let operator = self.pick(Operator::ALL)?;
        let unit = self.pick(Unit::ALL)?;
        let value = match self.u8()? {
            0 => RuleValue::Present,
            1 => RuleValue::Number(self.f64()?),
            2 => RuleValue::Range(self.f64()?, self.f64()?),
            3 => RuleValue::Token(self.str()?),
            4 => {
                let count = usize::from(self.u16()?);
                let mut tokens = Vec::with_capacity(count);
                for _ in 0..count {
                    tokens.push(self.str()?);
                }
                RuleValue::Set(Box::leak(tokens.into_boxed_slice()))
            }
            5 => {
                let count = usize::from(self.u16()?);
                let mut cases = Vec::with_capacity(count);
                for _ in 0..count {
                    let when = self.condition()?;
                    let value = self.f64()?;
                    cases.push(Case { when, value });
                }
                RuleValue::Cases(Box::leak(cases.into_boxed_slice()))
            }
            _ => return None,
        };
        Some(Limit {
            operator,
            unit,
            value,
        })
    }

    fn condition(&mut self) -> Option<Condition<'static>> {
        match self.u8()? {
            0 => Some(Condition::NotType(self.str()?)),
            1 => {
                let check = self.check()?;
                let element = self.pick(Element::ALL)?;
                let file_kind = self.pick(FileKind::ALL)?;
                let limit = self.limit()?;
                Some(Condition::Measured(
                    FactKey {
                        check,
                        element,
                        file_kind,
                    },
                    limit,
                ))
            }
            _ => None,
        }
    }

    fn rule(&mut self) -> Option<Rule<'static>> {
        let id = self.str()?;
        let check_type = self.check()?;
        let document_subclass = self.str()?;
        let element = self.pick(Element::ALL)?;
        let file_kind = self.pick(FileKind::ALL)?;
        let limit = self.limit()?;
        let clause_quote = self.str()?;
        let source_url = self.str()?;
        let severity = self.pick(Severity::ALL)?;
        let remediation = self.str()?;
        let applies_when = match self.u8()? {
            0 => None,
            1 => Some(self.condition()?),
            _ => return None,
        };
        let any_of = self.opt_str()?;
        Some(Rule {
            id,
            check_type,
            scope: Scope {
                document_subclass,
                element,
                file_kind,
            },
            operator: limit.operator,
            unit: limit.unit,
            value: limit.value,
            clause_quote,
            source_url,
            severity,
            remediation,
            applies_when,
            any_of,
        })
    }

    fn pack(&mut self) -> Option<DestinationPack<'static>> {
        let id = self.str()?;
        let title = self.str()?;
        let src_count = usize::from(self.u16()?);
        let mut sources = Vec::with_capacity(src_count);
        for _ in 0..src_count {
            sources.push(Source {
                title: self.str()?,
                url: self.str()?,
                publication_date: self.opt_str()?,
                effective_date: self.opt_str()?,
            });
        }
        let verified_date = self.str()?;
        let backing = match self.u8()? {
            0 => {
                let rule_count = usize::from(self.u16()?);
                let mut rules = Vec::with_capacity(rule_count);
                for _ in 0..rule_count {
                    rules.push(self.rule()?);
                }
                let choice_count = usize::from(self.u16()?);
                let mut choices: Vec<&'static [&'static str]> = Vec::with_capacity(choice_count);
                for _ in 0..choice_count {
                    let n = usize::from(self.u16()?);
                    let mut group = Vec::with_capacity(n);
                    for _ in 0..n {
                        group.push(self.str()?);
                    }
                    choices.push(Box::leak(group.into_boxed_slice()));
                }
                PackBacking::SpecOnly {
                    rules: Box::leak(rules.into_boxed_slice()),
                    type_choices: Box::leak(choices.into_boxed_slice()),
                }
            }
            1 => PackBacking::UpstreamValidator {
                upstream_tool: self.str()?,
                schema_uri: self.str()?,
                edition: self.str()?,
            },
            _ => return None,
        };
        Some(DestinationPack {
            id,
            title,
            sources: Box::leak(sources.into_boxed_slice()),
            verified_date,
            backing,
        })
    }
}

fn load_packs() -> &'static [DestinationPack<'static>] {
    let raw: &'static [u8] = Box::leak(
        weavon_data::lzma_decompress_prefix(COMPRESSED, usize::MAX)
            .unwrap_or_default()
            .into_boxed_slice(),
    );
    let Some((count_bytes, mut rest)) = raw.split_first_chunk::<2>() else {
        return &[];
    };
    let str_count = usize::from(u16::from_le_bytes(*count_bytes));
    let mut strings: Vec<&'static str> = Vec::with_capacity(str_count);
    for _ in 0..str_count {
        let Some((len_bytes, after_len)) = rest.split_first_chunk::<2>() else {
            return &[];
        };
        let len = usize::from(u16::from_le_bytes(*len_bytes));
        let Some((slice, tail)) = after_len.split_at_checked(len) else {
            return &[];
        };
        let Ok(s) = std::str::from_utf8(slice) else {
            return &[];
        };
        strings.push(s);
        rest = tail;
    }
    let mut dec = Decoder {
        strings: &strings,
        bytes: rest,
        at: 0,
    };
    let Some(pack_count) = dec.u16().map(usize::from) else {
        return &[];
    };
    let mut packs = Vec::with_capacity(pack_count);
    for _ in 0..pack_count {
        let Some(pack) = dec.pack() else {
            return &[];
        };
        packs.push(pack);
    }
    Box::leak(packs.into_boxed_slice())
}
