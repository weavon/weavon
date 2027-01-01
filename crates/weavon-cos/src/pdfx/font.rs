use super::color::Violation;
use super::{Check, PdfXRuleId, dict_of, follow, list_of, value_of};
use crate::error::Result;
use crate::gather::{Gather as _, one};
use crate::object::{Dict, Indirect, ObjRef, Object};

#[derive(Default)]
pub(super) struct Font {
    pub(super) violations: Vec<Violation>,
    pub(super) type3: Option<Type3>,
}

pub(super) struct Type3 {
    pub(super) glyphs: Vec<ObjRef>,
    pub(super) resources: Option<Dict>,
}

impl Font {
    #[inline(never)]
    pub(super) fn read(check: &Check<'_, '_>, value: Option<&Object>) -> Result<Font> {
        let doc = check.doc;
        let Some((object, Indirect::Object(Object::Dict(font)))) = follow(doc, value)? else {
            return Ok(Font {
                violations: one(Violation {
                    rule: PdfXRuleId::Unreadable,
                    object: value.and_then(Object::as_reference),
                    message: cold!("a font that shows text is missing").to_owned(),
                }),
                type3: None,
            });
        };
        if font.has_name(b"Subtype", b"Type3") {
            let programs = dict_of(doc, &font, b"CharProcs")?.unwrap_or_default();
            return Ok(Font {
                violations: Vec::new(),
                type3: Some(Type3 {
                    glyphs: programs
                        .iter()
                        .filter_map(|(_, program)| program.as_reference())
                        .gather(),
                    resources: dict_of(doc, &font, b"Resources")?,
                }),
            });
        }
        let name = match value_of(doc, &font, b"BaseFont")? {
            Some(Object::Name(name)) => String::from_utf8_lossy(name.as_bytes()).into_owned(),
            _ => "without a name".to_owned(),
        };
        let descendants = list_of(doc, &font, b"DescendantFonts")?;
        let program = match descendants.first() {
            Some(descendant) => match follow(doc, Some(descendant))? {
                Some((_, Indirect::Object(Object::Dict(descendant)))) => {
                    program(check, &descendant)?
                }
                _ => Program::Missing,
            },
            None => program(check, &font)?,
        };
        let violation = |rule, message| Violation {
            rule,
            object,
            message,
        };
        let violations = match program {
            Program::Missing => one(violation(
                PdfXRuleId::FontEmbedding,
                say!("the font {} is not embedded", name),
            )),
            Program::OpenType if check.profile.is_opaque() => one(violation(
                PdfXRuleId::FontFormat,
                say!(
                    "the font {} is an OpenType font file, which {} does not permit",
                    name,
                    check.profile
                ),
            )),
            Program::OpenType | Program::Other => Vec::new(),
        };
        Ok(Font {
            violations,
            type3: None,
        })
    }
}

enum Program {
    Missing,
    OpenType,
    Other,
}

fn program(check: &Check<'_, '_>, font: &Dict) -> Result<Program> {
    let Some(descriptor) = dict_of(check.doc, font, b"FontDescriptor")? else {
        return Ok(Program::Missing);
    };
    for key in [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"] {
        if let Some((_, Indirect::Stream(stream))) = follow(check.doc, descriptor.get(key))?
            && stream.data_len > 0
        {
            let is_open_type = stream.dict.has_name(b"Subtype", b"OpenType");
            return Ok(if is_open_type {
                Program::OpenType
            } else {
                Program::Other
            });
        }
    }
    Ok(Program::Missing)
}
