#[cfg(any(feature = "format-html", feature = "format-office"))]
mod docx;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod epub;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod odf;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod package;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod pptx;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod xlsx;

#[cfg(any(feature = "format-html", feature = "format-office"))]
pub(crate) use package::scan;

#[cfg(not(any(feature = "format-html", feature = "format-office")))]
pub(crate) fn scan(sink: &mut super::Sink<'_>, _bytes: &[u8]) {
    sink.incomplete(
        &super::Site::default(),
        "This build has no ZIP reader, so the scan did not read the package.".to_owned(),
    );
}
