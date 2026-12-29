//! Local checks for the destination of an output file.
mod wiring;

use weavon_for::{DestinationPack, DocumentFacts, PackBacking, Status, builtin_pack, evaluate};
use weavon_for_inspect::{FileKind, Limits, inspect};

/// A policy in the compiled destination registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Destination(&'static str);

/// Result of checking one staged file.
pub struct Check {
    /// Machine-readable report.
    pub json: String,
    /// Predicate exit status.
    pub status: i32,
}

impl Destination {
    /// Accepts a registered identifier. No file or URL is opened.
    pub fn parse(id: &str) -> Option<Self> {
        builtin_pack(id).map(|pack| Self(pack.id))
    }

    /// Measures the supplied bytes. Missing facts stay unknown.
    pub fn check(self, name: &str, bytes: &[u8]) -> Result<Check, String> {
        let pack: &DestinationPack<'_> = builtin_pack(self.0).ok_or("Unknown destination")?;
        let facts = match pack.backing {
            PackBacking::UpstreamValidator { .. } => DocumentFacts::new(name),
            PackBacking::SpecOnly { .. } => {
                match inspect(bytes, FileKind::Document, Limits::default()) {
                    Ok(measured) => wiring::document_facts(pack, &[(name, measured)])
                        .map_err(|e| e.to_string())?,
                    Err(_) => DocumentFacts::new(name),
                }
            }
        };
        let report = evaluate(pack, &facts).map_err(|e| e.to_string())?;
        let status = match report.status {
            Status::Pass | Status::PassWithWarnings => 0,
            Status::Fail => 1,
            Status::Incomplete => 2,
        };
        Ok(Check {
            json: report.to_json(),
            status,
        })
    }
}
