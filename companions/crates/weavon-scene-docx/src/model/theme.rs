//! The theme of a reference document.

use crate::xml_read::{Event, Ns, Reader, XmlError};

/// The part `word/theme/theme1.xml` of a reference document.
///
/// The XML is well formed and refers to no other part, so a file can have it as it
/// is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePart(String);

impl ThemePart {
    /// Checks a theme part.
    ///
    /// # Errors
    ///
    /// Gives an error for XML that is not well formed, for a different root
    /// element, and for a theme that refers to an image.
    pub fn new(xml: impl Into<String>) -> Result<Self, XmlError> {
        let xml = xml.into();
        let mut reader = Reader::new(&xml);
        let mut is_root = true;
        while let Some(event) = reader.next_event()? {
            if let Event::Start(element) = event {
                if is_root && !(element.ns == Ns::Drawing && element.local == "theme") {
                    return Err(reader.error("the part is not a theme"));
                }
                is_root = false;
                let mut attributes = element.attributes.iter();
                if attributes.any(|attribute| attribute.ns == Ns::Relationships) {
                    return Err(reader.error("the theme refers to a different part"));
                }
            }
        }
        Ok(Self(xml))
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}
