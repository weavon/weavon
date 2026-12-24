//! The options of `pdf_file.rs` in a build without the `pdf-edit` feature.

use crate::Result;
use std::marker::PhantomData;

use weavon::Diagnostic;

use super::Detail;
use crate::subcommands::args::Args;

#[derive(Default)]
pub(super) struct PdfChecks<'a>(PhantomData<&'a str>);

impl<'a> PdfChecks<'a> {
    pub(super) fn option(&mut self, _: &mut Args<'_>, name: &str, _: Option<&str>) -> Result<bool> {
        match name {
            "--signatures" | "--trust" | "--pdfx" | "--facturx" => Err(crate::opt_err_fmt(
                format_args!("weavon check: {name} needs a build with the pdf-edit feature."),
            )),
            _ => Ok(false),
        }
    }

    pub(super) fn trusted_file(&self) -> Option<&'a str> {
        None
    }

    pub(super) fn names(&self) -> Result<Vec<&'static str>> {
        Ok(Vec::new())
    }

    pub(super) fn run(
        &self,
        _: &[u8],
        _: bool,
        _: &mut Vec<Detail>,
        _: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        Ok(())
    }
}
