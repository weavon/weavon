//! Equations.

use crate::xml_read::{Event, Ns, Reader, XmlError};

/// An equation in the Office Math form (`m:oMath` or `m:oMathPara`).
///
/// The text is well formed, and it has only elements of Office Math and of
/// WordprocessingML with the prefixes `m` and `w`. So it can go into a document
/// as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omml(String);

impl Omml {
    /// Checks one `m:oMath` or `m:oMathPara` element.
    ///
    /// # Errors
    ///
    /// Gives an error for XML that is not well formed, for a different root
    /// element, and for an element or a prefix that the document cannot have.
    pub fn new(xml: impl Into<String>) -> Result<Self, XmlError> {
        let xml = xml.into();
        let mut reader = Reader::fragment(&xml);
        let mut roots = 0_u32;
        let mut depth = 0_u32;
        while let Some(event) = reader.next_event()? {
            match event {
                Event::Start(element) => {
                    let root = matches!(element.local, "oMath" | "oMathPara");
                    let known = matches!(element.ns, Ns::Math | Ns::Word);
                    if !known
                        || (depth == 0 && !(element.ns == Ns::Math && root))
                        || element
                            .attributes
                            .iter()
                            .any(|attribute| attribute.ns == Ns::Relationships)
                    {
                        return Err(reader.error("this element cannot be in an equation"));
                    }
                    if depth == 0 {
                        roots += 1;
                    }
                    depth += 1;
                }
                Event::End => depth = depth.saturating_sub(1),
                Event::Text(text) => {
                    if depth == 0 && !text.trim().is_empty() {
                        return Err(reader.error("text is outside of the equation"));
                    }
                }
            }
        }
        if roots != 1 {
            return Err(reader.error("the text must have one equation"));
        }
        Ok(Self(xml))
    }

    /// The XML.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
