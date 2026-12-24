//! Ichitaro documents. JustSystems does not publish the format. The reader
//! follows the public descriptions that the notice of the plugin names.

mod lines;
mod store;

use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_sdk::{Failure, Output};

use crate::container::Container;
use crate::{Budget, MAX_TEXT_CHARS, summary};

pub(crate) const TEXT: &str = "DocumentText";
const SUMMARY: &str = "\u{5}SummaryInformation";

pub(crate) fn write(container: &Container<'_>, output: &mut Output) -> Result<(), Failure> {
    let work = container.work();
    let text = store::read(&container.stream(TEXT)?, MAX_TEXT_CHARS, work)?;
    let mut meta = summary::read(container, SUMMARY)?;
    // Ichitaro writes its own name and version in this field.
    meta.0.remove("description");
    let mut doc = DocumentWriter::start(output, &meta)?;
    lines::write(&text, &mut Budget::new(work), &mut doc)?;
    doc.finish()
}
