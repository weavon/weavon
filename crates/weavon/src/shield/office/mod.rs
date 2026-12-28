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
mod style;
#[cfg(any(feature = "format-html", feature = "format-office"))]
mod xlsx;

#[cfg(any(feature = "format-html", feature = "format-office"))]
pub(super) use package::scan;

#[cfg(not(any(feature = "format-html", feature = "format-office")))]
pub(super) fn scan(sink: &mut super::Sink<'_>, _: &[u8]) {
    sink.incomplete(
        &super::Site::default(),
        "This build has no ZIP reader, so the scan did not read the package.".to_owned(),
    );
}
