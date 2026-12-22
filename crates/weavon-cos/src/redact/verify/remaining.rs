use super::Check;
use crate::content::Item;
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::object::{ObjRef, Object};
use crate::overlay::{Data, Node, Overlay, Stream};
use crate::pdfx::Xmp;
use crate::redact::names::{Names, is_shown_text};
use crate::redact::pattern::{self, Encoding, Pattern};
use crate::redact::{RedactTarget, walk};
use crate::text;

/// The result of [`remaining_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RemainingText {
    /// Each text of the file without the matches of the targets.
    pub texts: Vec<String>,
    /// `true` when the file holds a match of a target.
    pub holds_target: bool,
    /// The streams that do not decode or parse. A text can be in them.
    pub unchecked: Vec<ObjRef>,
}

pub(super) struct Reader<'p> {
    names: Names<'p>,
    texts: Vec<String>,
    holds_target: bool,
}

impl Reader<'_> {
    pub(super) fn glyphs(&mut self, glyphs: &[walk::Glyph]) {
        self.texts.push(walk::joined(glyphs));
    }

    pub(super) fn content(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Op { operands, operator } => operands
                    .iter()
                    .filter(|operand| !is_shown_text(operator, operand))
                    .for_each(|operand| self.object(operand)),
                Item::Image { dict, .. } => self.object(&Object::Dict(dict.clone())),
            }
        }
    }

    pub(super) fn object(&mut self, object: &Object) {
        match object {
            Object::Name(name) => self.holds_target |= self.names.remains(name),
            Object::String(string) => {
                let mut patterns = self.names.patterns.iter();
                self.holds_target |= patterns.any(|one| pattern::in_bytes(one, &string.bytes));
                self.texts.push(text::decode(&string.bytes));
            }
            Object::Array(items) => items.iter().for_each(|item| self.object(item)),
            Object::Dict(dict) => dict.iter().for_each(|(key, value)| {
                self.holds_target |= self.names.remains(key);
                self.object(value);
            }),
            _ => {}
        }
    }
}

/// Reads the text of the newest revision of `doc`. This is the text that the
/// pages, the forms, the annotations, the tiling patterns and the soft masks
/// show, each string of an object or of a content stream, and the text of the
/// XMP metadata. The result shows if a name that is not a word of the PDF
/// syntax holds a match, but it does not list the names.
///
/// Use this function to find text for new targets, and to check a file that
/// [`redact_pdf`](crate::redact_pdf) wrote. A target can thus be a word of the
/// PDF syntax, such as `Page`. [`verify_redaction`](crate::verify_redaction)
/// also reads the bytes of the file and each earlier revision. A
/// [`RedactTarget::Region`] has no effect.
///
/// # Errors
///
/// [`CosError::Invalid`] for a text target with no character other than
/// whitespace, and the errors of a read of the pages and of the limits.
pub fn remaining_text(doc: &CosDoc<'_>, targets: &[RedactTarget]) -> Result<RemainingText> {
    let mut patterns = Vec::new();
    for target in targets {
        if let RedactTarget::Text { text, ignore_case } = target {
            patterns.push(Pattern::new(text, *ignore_case).ok_or(CosError::Invalid(
                "a text target has no character other than whitespace",
            ))?);
        }
    }
    let overlay = Overlay::new(doc);
    let mut names = Names::new(&patterns);
    names.read(&overlay)?;
    let mut check = Check {
        patterns: &patterns,
        texts: (0..patterns.len()).collect(),
        reader: Some(Reader {
            names,
            texts: Vec::new(),
            holds_target: false,
        }),
        ..Check::default()
    };
    check.pages(doc)?;
    for r in overlay.reachable()? {
        overlay.limits().check()?;
        match overlay.get(r)? {
            Node::Object(object) => check.object(r, &object),
            Node::Stream(stream) => check.other_stream(&overlay, r, &stream)?,
        }
    }
    if let Some(info) = overlay.info() {
        check.object(ObjRef::new(0, 0), info);
    }
    let Some(mut reader) = check.reader else {
        return Ok(RemainingText::default());
    };
    let mut holds_target = reader.holds_target || !check.leaks.is_empty();
    for text in &mut reader.texts {
        let mut patterns_of_text = patterns.iter();
        if patterns_of_text.any(|pattern| pattern::contains(pattern, text)) {
            holds_target = true;
            *text = pattern::scrub(&patterns, text).unwrap_or_default();
        }
    }
    Ok(RemainingText {
        texts: reader.texts,
        holds_target,
        unchecked: check.unchecked.into_iter().collect(),
    })
}

impl Check<'_> {
    /// Reads the metadata, or content that no page draws with an operator.
    fn other_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        stream: &Stream,
    ) -> Result<()> {
        self.object(r, &Object::Dict(stream.dict.clone()));
        let is_walked =
            matches!(stream.data, Data::Source { offset, .. } if self.walked.contains(&offset));
        let resources = overlay.dict(stream.dict.get(b"Resources"))?;
        let is_metadata = stream.dict.has_name(b"Type", b"Metadata");
        if is_walked || (resources.is_none() && !is_metadata) {
            return Ok(());
        }
        let Some(data) = self.content(overlay, r, stream)? else {
            return Ok(());
        };
        if let Some(resources) = resources {
            return self.alone(overlay, r, &data, &resources);
        }
        let packet = Encoding::of_xml(&data).decode(&data);
        let xmp = skip_damage(Xmp::parse(&packet, overlay.limits()))?;
        if let Some(reader) = &mut self.reader {
            match xmp {
                Some(xmp) => reader
                    .texts
                    .extend(xmp.texts.into_iter().map(|text| text.value)),
                None => reader.texts.push(packet),
            }
        }
        Ok(())
    }
}
