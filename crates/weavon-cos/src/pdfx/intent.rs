use crate::gather::Put as _;
use std::rc::Rc;

use super::{Check, Generation, PdfXRuleId, Place, follow, text_of, value_of};
use crate::doc::CosDoc;
use crate::error::{Result, skip_damage};
use crate::object::{Dict, Indirect, Object, StreamRef};

const ICC_REGISTRY: &str = "http://www.color.org";
pub(super) const WRONG_CHANNEL_COUNT: &str =
    "the /N value is not the number of channels of the ICC profile";
const HEADER_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Process {
    Gray,
    Rgb,
    Cmyk,
}

impl Process {
    pub(super) fn of_space(name: &[u8]) -> Option<Process> {
        Some(match name {
            b"DeviceGray" | b"G" => Process::Gray,
            b"DeviceRGB" | b"RGB" => Process::Rgb,
            b"DeviceCMYK" | b"CMYK" => Process::Cmyk,
            _ => return None,
        })
    }

    pub(super) fn space(self) -> &'static str {
        match self {
            Process::Gray => "DeviceGray",
            Process::Rgb => "DeviceRGB",
            Process::Cmyk => "DeviceCMYK",
        }
    }

    pub(super) fn default_space(self) -> &'static [u8] {
        match self {
            Process::Gray => b"DefaultGray",
            Process::Rgb => b"DefaultRGB",
            Process::Cmyk => b"DefaultCMYK",
        }
    }
}

/// ICC.1, clause 7.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IccHeader {
    pub(super) class: [u8; 4],
    space: [u8; 4],
}

impl IccHeader {
    pub(crate) fn parse(profile: &[u8]) -> Option<IccHeader> {
        let header = profile.get(..HEADER_LEN)?;
        let field = |at: usize| header.get(at..at + 4)?.try_into().ok();
        (field(36)? == *b"acsp").then_some(IccHeader {
            class: field(12)?,
            space: field(16)?,
        })
    }

    pub(crate) fn process(self) -> Option<Process> {
        Some(match &self.space {
            b"GRAY" => Process::Gray,
            b"RGB " => Process::Rgb,
            b"CMYK" => Process::Cmyk,
            _ => return None,
        })
    }

    pub(super) fn channels(self) -> Option<i64> {
        Some(match &self.space {
            b"GRAY" => 1,
            b"RGB " | b"Lab " => 3,
            b"CMYK" => 4,
            _ => return None,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Target {
    /// `None` after a finding about the output intent, so that each color does
    /// not give one more finding.
    pub(super) process: Option<Process>,
    pub(super) profile: Option<Rc<[u8]>>,
}

pub(super) fn target_of(
    check: &mut Check<'_, '_>,
    holder: &Dict,
    page: Option<usize>,
) -> Result<Option<Target>> {
    let doc = check.doc;
    let mut intents = Vec::new();
    for item in super::list_of(doc, holder, b"OutputIntents")? {
        if let Some((object, Indirect::Object(Object::Dict(intent)))) = follow(doc, Some(&item))?
            && intent.has_name(b"S", b"GTS_PDFX")
        {
            intents.put((object, intent));
        }
    }
    let count = intents.len();
    let Some((object, intent)) = intents.into_iter().next() else {
        return Ok(None);
    };
    let place = Place { page, object };
    if count > 1 {
        let message = cold!("there is more than one output intent with /S /GTS_PDFX");
        check.report(PdfXRuleId::OutputIntent, place, message);
    }
    if text_of(doc, &intent, b"OutputConditionIdentifier")?
        .is_none_or(|text| text.trim().is_empty())
    {
        let message = cold!("the output intent has no /OutputConditionIdentifier");
        check.report(PdfXRuleId::OutputCondition, place, message);
    }
    let Some((object, found)) = follow(doc, intent.get(b"DestOutputProfile"))? else {
        let registry = text_of(doc, &intent, b"RegistryName")?;
        let is_registered = registry.is_some_and(|name| name.trim_end_matches('/') == ICC_REGISTRY);
        if check.profile.generation() == Generation::Opaque && is_registered {
            // The check does not read the registry. It assumes a CMYK printing
            // condition.
            return Ok(Some(Target {
                process: Some(Process::Cmyk),
                profile: None,
            }));
        }
        let message = cold!("the output intent has no /DestOutputProfile");
        check.report(PdfXRuleId::OutputProfile, place, message);
        return Ok(Some(Target::default()));
    };
    let place = Place { page, object };
    let bytes = match &found {
        Indirect::Stream(stream) => skip_damage(doc.stream_data(stream))?,
        Indirect::Object(_) => None,
    };
    let Some((bytes, header)) =
        bytes.and_then(|bytes| IccHeader::parse(&bytes).map(|header| (bytes, header)))
    else {
        let message = cold!("the output profile is not an ICC profile");
        check.report(PdfXRuleId::OutputProfile, place, message);
        return Ok(Some(Target::default()));
    };
    if header.class != *b"prtr" {
        let message = cold!("the output profile is not a printer profile");
        check.report(PdfXRuleId::OutputProfile, place, message);
    }
    let process = header
        .process()
        .filter(|process| !(check.profile.is_unmanaged() && *process == Process::Rgb));
    if process.is_none() {
        let message = format!(
            "the output profile has the color space {:?}, which {} does not permit",
            String::from_utf8_lossy(&header.space).trim_end(),
            check.profile
        );
        check.report(PdfXRuleId::OutputProfile, place, message);
    }
    if let Indirect::Stream(stream) = &found
        && has_wrong_channel_count(doc, stream, header)?
    {
        check.report(PdfXRuleId::OutputProfile, place, WRONG_CHANNEL_COUNT);
    }
    Ok(Some(Target {
        process,
        profile: Some(bytes.into()),
    }))
}

/// ISO 32000-1, Table 66.
pub(super) fn has_wrong_channel_count(
    doc: &CosDoc<'_>,
    stream: &StreamRef,
    header: IccHeader,
) -> Result<bool> {
    let count = value_of(doc, &stream.dict, b"N")?.and_then(|count| count.as_int());
    let expected = header.channels();
    Ok(expected.is_some() && count != expected)
}
