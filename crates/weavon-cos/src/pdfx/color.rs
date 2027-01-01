use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use weavon_core::SortColdFn as _;

use super::intent::{IccHeader, Process, Target, WRONG_CHANNEL_COUNT, has_wrong_channel_count};
use super::{PdfXProfile, PdfXRuleId, dict_of, follow, show};
use crate::doc::CosDoc;
use crate::error::{Result, skip_damage};
use crate::map::CosMap;
use crate::object::{Dict, Indirect, ObjRef, Object, StreamRef};

/// The deepest valid color space is a pattern, a separation, a default space
/// and an ICC profile.
const MAX_NESTING: usize = 8;
/// The check does not compare a spot color with more values or levels.
const MAX_SPOT_VALUES: usize = 4096;
const MAX_SPOT_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Violation {
    pub(super) rule: PdfXRuleId,
    pub(super) object: Option<ObjRef>,
    pub(super) message: String,
}

pub(super) struct Colors<'a, 's> {
    pub(super) doc: &'a CosDoc<'s>,
    pub(super) profile: PdfXProfile,
    pub(super) target: Rc<Target>,
    spots: CosMap<Vec<u8>, u64>,
}

impl<'a, 's> Colors<'a, 's> {
    pub(super) fn new(doc: &'a CosDoc<'s>, profile: PdfXProfile) -> Self {
        Colors {
            doc,
            profile,
            target: Rc::default(),
            spots: CosMap::new(),
        }
    }

    pub(super) fn check(&mut self, space: &Object, spaces: &Dict) -> Result<Vec<Violation>> {
        let mut found = Vec::new();
        self.space(space, Some(spaces), 0, &mut found)?;
        Ok(found)
    }

    pub(super) fn device(&mut self, process: Process, spaces: &Dict) -> Result<Vec<Violation>> {
        let mut found = Vec::new();
        self.process(process, None, Some(spaces), 0, &mut found)?;
        Ok(found)
    }

    fn space(
        &mut self,
        space: &Object,
        defaults: Option<&Dict>,
        depth: usize,
        out: &mut Vec<Violation>,
    ) -> Result<()> {
        let unreadable = |object, reason: &str| Violation {
            rule: PdfXRuleId::Unreadable,
            object,
            message: say!("a color space cannot be read ({})", reason),
        };
        if depth == MAX_NESTING {
            out.push(unreadable(space.as_reference(), "it has too many levels"));
            return Ok(());
        }
        let Some((object, Indirect::Object(found))) = follow(self.doc, Some(space))? else {
            out.push(unreadable(space.as_reference(), "it has no value"));
            return Ok(());
        };
        let (family, items) = match &found {
            Object::Name(name) => (Some(name), &[][..]),
            Object::Array(items) => (items.first().and_then(Object::as_name), items.as_slice()),
            _ => (None, &[][..]),
        };
        let family = family.map(|name| name.as_bytes()).unwrap_or_default();
        if let Some(process) = Process::of_space(family) {
            return self.process(process, object, defaults, depth, out);
        }
        let nested = match family {
            b"CalGray" | b"CalRGB" | b"Lab" => {
                self.managed(family, object, out);
                return Ok(());
            }
            b"ICCBased" => return self.icc_based(items.get(1), object, out),
            b"Pattern" if items.len() < 2 => return Ok(()),
            b"Pattern" | b"Indexed" | b"I" => items.get(1),
            b"Separation" => {
                self.spot(items, object, out)?;
                items.get(2)
            }
            b"DeviceN" => items.get(2),
            _ => None,
        };
        match nested {
            Some(nested) => self.space(nested, defaults, depth + 1, out),
            None => {
                let reason = say!("{} is not a color space", show(family));
                out.push(unreadable(object, &reason));
                Ok(())
            }
        }
    }

    fn process(
        &mut self,
        process: Process,
        object: Option<ObjRef>,
        defaults: Option<&Dict>,
        depth: usize,
        out: &mut Vec<Violation>,
    ) -> Result<()> {
        let key = process.default_space();
        if let Some(space) = defaults.and_then(|spaces| spaces.get(key)) {
            if self.profile.is_unmanaged() {
                let message = say!(
                    "{} gives {} another color space",
                    show(key),
                    process.space()
                );
                out.push(Violation {
                    rule: PdfXRuleId::ManagedColor,
                    object,
                    message,
                });
                return Ok(());
            }
            return self.space(space, None, depth + 1, out);
        }
        let rule = match (process, self.target.process) {
            (Process::Rgb, _) if self.profile.is_unmanaged() => PdfXRuleId::DeviceColor,
            (_, None) => return Ok(()),
            (Process::Gray, Some(Process::Rgb)) if self.profile != PdfXProfile::X6 => {
                PdfXRuleId::DeviceGray
            }
            (Process::Gray, _) => return Ok(()),
            (_, Some(target)) if target == process => return Ok(()),
            _ => PdfXRuleId::DeviceColor,
        };
        let message = if rule == PdfXRuleId::DeviceColor && self.profile.is_unmanaged() {
            say!("{} does not permit {}", self.profile, process.space())
        } else {
            say!("{} does not match the output intent", process.space())
        };
        out.push(Violation {
            rule,
            object,
            message,
        });
        Ok(())
    }

    fn managed(&self, family: &[u8], object: Option<ObjRef>, out: &mut Vec<Violation>) {
        let (rule, message) = if self.profile.is_unmanaged() {
            (
                PdfXRuleId::ManagedColor,
                say!("{} does not permit {}", self.profile, show(family)),
            )
        } else if self.target.process.is_some() && self.target.profile.is_none() {
            (
                PdfXRuleId::OutputProfile,
                say!(
                    "{} needs an output intent with an embedded profile",
                    show(family)
                ),
            )
        } else {
            return;
        };
        out.push(Violation {
            rule,
            object,
            message,
        });
    }

    fn icc_based(
        &self,
        profile: Option<&Object>,
        object: Option<ObjRef>,
        out: &mut Vec<Violation>,
    ) -> Result<()> {
        self.managed(b"ICCBased", object, out);
        if self.profile.is_unmanaged() {
            return Ok(());
        }
        let found = follow(self.doc, profile)?;
        let object = found.as_ref().and_then(|(object, _)| *object).or(object);
        let message = match found {
            Some((_, Indirect::Stream(stream))) => self.bad_profile(&stream)?,
            _ => Some(cold!("the ICC profile of a color space is missing")),
        };
        if let Some(message) = message {
            out.push(Violation {
                rule: PdfXRuleId::IccProfile,
                object,
                message: message.to_owned(),
            });
        }
        Ok(())
    }

    fn bad_profile(&self, stream: &StreamRef) -> Result<Option<&'static str>> {
        let Some(bytes) = skip_damage(self.doc.stream_data(stream))? else {
            return Ok(Some("the ICC profile of a color space is damaged"));
        };
        let Some(header) = IccHeader::parse(&bytes) else {
            return Ok(Some(cold!("the ICC profile of a color space is damaged")));
        };
        if has_wrong_channel_count(self.doc, stream, header)? {
            return Ok(Some(WRONG_CHANNEL_COUNT));
        }
        let is_the_target = self.profile == PdfXProfile::X4
            && header.process() == Some(Process::Cmyk)
            && self.target.profile.as_deref() == Some(bytes.as_slice());
        Ok(is_the_target.then_some(cold!(
            "a color space uses the CMYK profile of the output intent"
        )))
    }

    fn spot(
        &mut self,
        items: &[Object],
        object: Option<ObjRef>,
        out: &mut Vec<Violation>,
    ) -> Result<()> {
        let Some((_, Indirect::Object(Object::Name(name)))) = follow(self.doc, items.get(1))?
        else {
            return Ok(());
        };
        if matches!(name.as_bytes(), b"All" | b"None") {
            return Ok(());
        }
        let mut print = Fingerprint {
            doc: self.doc,
            hasher: DefaultHasher::new(),
            values_left: MAX_SPOT_VALUES,
        };
        for item in items.iter().skip(2).take(2) {
            print.add(item, 0)?;
        }
        if print.values_left == 0 {
            return Ok(());
        }
        let print = print.hasher.finish();
        let first = *self.spots.get_or_insert(name.as_bytes().to_vec(), print);
        if first != print {
            out.push(Violation {
                rule: PdfXRuleId::SpotAlternate,
                object,
                message: say!(
                    "the spot color {} has two alternate colors",
                    show(name.as_bytes())
                ),
            });
        }
        Ok(())
    }

    pub(super) fn spaces_of(&self, resources: &Dict) -> Result<Dict> {
        Ok(dict_of(self.doc, resources, b"ColorSpace")?.unwrap_or_default())
    }
}

/// Hashes the objects behind references, so equal copies have one hash.
struct Fingerprint<'a, 's> {
    doc: &'a CosDoc<'s>,
    hasher: DefaultHasher,
    values_left: usize,
}

impl Fingerprint<'_, '_> {
    fn add(&mut self, value: &Object, depth: usize) -> Result<()> {
        if self.values_left == 0 || depth == MAX_SPOT_DEPTH {
            self.values_left = 0;
            return Ok(());
        }
        self.values_left -= 1;
        match follow(self.doc, Some(value))? {
            Some((_, Indirect::Object(object))) => self.add_object(&object, depth),
            Some((_, Indirect::Stream(stream))) => {
                for (key, item) in stream.dict.iter() {
                    if !matches!(key.as_bytes(), b"Length" | b"Filter" | b"DecodeParms") {
                        key.as_bytes().hash(&mut self.hasher);
                        self.add(item, depth + 1)?;
                    }
                }
                skip_damage(self.doc.stream_data(&stream))?.hash(&mut self.hasher);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn add_object(&mut self, object: &Object, depth: usize) -> Result<()> {
        match object {
            Object::Array(items) => {
                items.len().hash(&mut self.hasher);
                for item in items {
                    self.add(item, depth + 1)?;
                }
            }
            Object::Dict(dict) => {
                let mut entries: Vec<_> = dict.iter().collect();
                entries.sort_cold_fn(|a, b| a.0.cmp(b.0));
                for (key, item) in entries {
                    key.as_bytes().hash(&mut self.hasher);
                    self.add(item, depth + 1)?;
                }
            }
            Object::Int(_) | Object::Real(_) => {
                object.as_number().map(f64::to_bits).hash(&mut self.hasher);
            }
            Object::Name(name) => name.as_bytes().hash(&mut self.hasher),
            Object::String(text) => text.bytes.hash(&mut self.hasher),
            Object::Bool(value) => value.hash(&mut self.hasher),
            Object::Null | Object::Ref(_) => {}
        }
        Ok(())
    }
}
