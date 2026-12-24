//! The checks of a PDF file, `--signatures`, `--pdfx` and `--facturx`.

use crate::BoxError;
use crate::Result;
use std::fmt::Display;

use weavon::Diagnostic;
use weavon_cos::{CosLimits, Version};

use super::standards::{self, Profile};
use super::{Detail, signatures};
use crate::subcommands::args::Args;

#[derive(Default)]
pub(super) struct PdfChecks<'a> {
    signatures: bool,
    trusted: Option<&'a str>,
    profile: Option<Profile>,
    facturx: bool,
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
            "--pdfx" => self.profile = Some(Profile::parse(value)?),
            "--signatures" => {
                args.flag(name, value)?;
                self.signatures = true;
            }
            "--facturx" => {
                args.flag(name, value)?;
                self.facturx = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn trusted_file(&self) -> Option<&'a str> {
        self.trusted
    }

    pub(super) fn names(&self) -> Result<Vec<&'static str>> {
        if self.trusted.is_some() && !self.signatures {
            return Err(crate::opt_err("--trust needs --signatures."));
        }
        let mut names = Vec::new();
        names.extend(self.signatures.then_some("signatures"));
        names.extend(self.profile.is_some().then_some("pdfx"));
        names.extend(self.facturx.then_some("facturx"));
        Ok(names)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn run(
        &self,
        file: &[u8],
        sandbox: bool,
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
            details.push(signatures::check(file, self.trusted, sandbox, diagnostics)?);
        }
        if let Some(profile) = &self.profile {
            details.push(standards::pdfx(file, profile, diagnostics)?);
        }
        if self.facturx {
            details.push(standards::facturx(file, diagnostics)?);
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

pub(super) fn failed(error: impl Display) -> BoxError {
    crate::pdf_err_fmt(format_args!(
        "Weavon cannot check the PDF file because {error}."
    ))
}
