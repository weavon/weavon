//! The page count that Word stored in a file.

use weavon_archive::xml::{XmlBudget, XmlLimits, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::Context;

/// Returns the page count that Word stored in `docProps/app.xml` of a DOCX
/// file, or `None` when the file has none.
pub fn stored_page_count(bytes: &[u8], context: &Context) -> Option<u32> {
    let limits = context.conversion_limits();
    let mut archive = Archive::open(bytes, ArchiveLimits::from_limits(&limits.limits)).ok()?;
    let text = String::from_utf8(archive.read("docProps/app.xml").ok()??).ok()?;
    let budget = XmlBudget::new(XmlLimits::from_conversion_limits(&limits));
    let app = budget.parse(&text, XmlOptions::default()).ok()?;
    app.root.child_local("Pages")?.text().trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use weavon_archive::zip::ArchiveWriter;
    use weavon_core::PureHost;

    use super::*;

    fn count(bytes: &[u8]) -> Option<u32> {
        stored_page_count(bytes, &Context::new(Box::new(PureHost::default())))
    }

    fn stored(part: &str, text: &str) -> Option<u32> {
        let mut zip = ArchiveWriter::new();
        zip.write_deflated(part, text.as_bytes()).unwrap();
        count(&zip.finish().unwrap())
    }

    #[test]
    fn the_page_count_comes_from_the_properties_of_the_file() {
        let app = r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Pages> 12 </Pages></Properties>"#;
        assert_eq!(stored("docProps/app.xml", app), Some(12));
        assert_eq!(stored("docProps/app.xml", "<Properties/>"), None);
        assert_eq!(stored("word/document.xml", "<Pages>12</Pages>"), None);
        assert_eq!(count(b"not a zip"), None);
    }
}
