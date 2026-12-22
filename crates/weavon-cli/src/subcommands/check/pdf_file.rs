//! The check of a PDF file, `--signatures`.

use std::fmt::Display;

use weavon::{Diagnostic, Error, Result};
use weavon_cos::{CosLimits, Version};

use super::{Detail, signatures};
use crate::subcommands::args::Args;

#[derive(Default)]
pub(super) struct PdfChecks<'a> {
    signatures: bool,
    trusted: Option<&'a str>,
}

impl<'a> PdfChecks<'a> {
    /// Reads an option of these checks. Returns `false` for another option.
    pub(super) fn option(
        &mut self,
        args: &mut Args<'a>,
        name: &str,
        value: Option<&'a str>,
    ) -> Result<bool> {
        match name {
            "--trust" => self.trusted = Some(args.text(name, value)?),
            "--signatures" => {
                args.flag(name, value)?;
                self.signatures = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Returns the names of the wanted checks for the reports.
    pub(super) fn names(&self) -> Result<Vec<&'static str>> {
        if self.trusted.is_some() && !self.signatures {
            return Err(crate::opt_err("--trust needs --signatures."));
        }
        let mut names = Vec::new();
        names.extend(self.signatures.then_some("signatures"));
        Ok(names)
    }

    pub(super) fn run(
        &self,
        file: &[u8],
        details: &mut Vec<Detail>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let names = self.names()?;
        if !names.is_empty() && Version::from_header(file).is_none() {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon check: use --{} with a PDF file.",
                names.join(" and --")
            )));
        }
        if self.signatures {
            details.push(signatures::check(file, self.trusted, diagnostics)?);
        }
        Ok(())
    }
}

pub(super) fn limits() -> CosLimits {
    CosLimits {
        max_repair_len: 0,
        ..CosLimits::default()
    }
}

pub(super) fn failed(error: impl Display) -> Error {
    crate::pdf_err_fmt(format_args!(
        "Weavon cannot check the PDF file because {error}."
    ))
}
