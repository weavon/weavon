//! The native subcommands (ADR 34 items 5 to 9).
//!
//! Only native mode dispatches them. In compat mode, a word such as `lint`
//! is an input file name, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

mod args;
mod assets;
mod audit;
pub mod batch;
pub(crate) mod check;
mod chunk;
mod completions;
mod diff;
mod doctor;
pub(crate) mod document;
mod docx_parts;
#[cfg(feature = "office-edit")]
mod edit;
#[cfg(not(feature = "office-edit"))]
mod edit {
    pub(super) fn run(_: &[String], _: crate::JsonMode) -> crate::Result<i32> {
        Err(crate::opt_err(super::Subcommand::Edit.usage()))
    }
}
pub(crate) mod extract;
mod fmt;
mod font_archive;
mod git_setup;
mod index;
mod init;
mod inspect;
mod lint;
mod lsp;
mod mcp;
mod merge;
pub(crate) mod output_record;
mod pdf;
mod preview;
#[cfg(any(feature = "office-edit", feature = "pdf-edit"))]
mod publish;
pub mod redact;
mod setup;
mod trust;
mod watch;

use crate::Result;
mod registry;
pub(crate) use completions::complete;
pub use registry::Subcommand;
pub(crate) use registry::{
    command_args, complete_path, enabled_words, has_help, legacy_name, normalize, policy,
    takes_value, topic, words,
};

/// Runs a subcommand with the arguments after its word and returns the
/// exit code.
///
/// # Errors
///
/// A bad option gives [`weavon::Error::Option`]. A read, conversion or
/// write error stops the subcommand.
pub fn run(command: Subcommand, arguments: &[String]) -> weavon::Result<i32> {
    Ok(run_with_mode(command, arguments, crate::JsonMode::Off)?)
}

/// Run an Office edit with a calculator supplied by the embedding host.
/// The step limit applies to the whole command, including multiple operations.
///
/// # Errors
///
/// Returns an error for an invalid edit, failed verification or failed publication.
#[cfg(feature = "office-edit")]
pub fn edit_with_calculator(
    arguments: &[String],
    service: &dyn weavon::edit::calculation::Calculator,
    max_steps: u64,
) -> weavon::Result<i32> {
    let calculation = weavon::edit::calculation::Calculation::new(Some(service), false, max_steps);
    Ok(edit::run_calculated(
        arguments,
        crate::JsonMode::Off,
        calculation,
    )?)
}

fn excerpt(text: &str) -> String {
    let text = crate::terminal::line_text(text);
    match text.char_indices().nth(60) {
        Some((end, _)) => format!("{}...", text.get(..end).unwrap_or_default()),
        None => text,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Predicate {
    Clean,
    Finding,
    Incomplete,
}

impl Predicate {
    pub(super) fn completed(finding: bool) -> Self {
        if finding { Self::Finding } else { Self::Clean }
    }
    pub(super) fn status(self) -> i32 {
        self as i32
    }
}

pub(crate) fn run_with_mode(
    command: Subcommand,
    arguments: &[String],
    json: crate::JsonMode,
) -> Result<i32> {
    let job = index::option_job(command, arguments);
    if has_help(command.name(), arguments) {
        if json == crate::JsonMode::Output {
            return crate::help::json(Some(command.name()));
        }
        let usage = job.map_or_else(|| command.usage(), index::usage);
        crate::write_output(usage.as_bytes())?;
        return Ok(0);
    }
    if command != Subcommand::Extract {
        extract::use_installed_ocr();
    }
    if let Some(job) = job {
        return index::run(job, arguments);
    }
    let result = match command {
        Subcommand::Init => init::run(arguments),
        Subcommand::Setup => setup::run(arguments),
        Subcommand::Chunk => chunk::run(arguments),
        Subcommand::Diff => diff::run(arguments, json),
        Subcommand::Lint => lint::run(arguments),
        Subcommand::Fmt => fmt::run(arguments, json == crate::JsonMode::Output),
        Subcommand::Inspect => inspect::run(arguments),
        Subcommand::Doctor => doctor::run(arguments),
        Subcommand::Build => batch::run(arguments, json),
        Subcommand::Watch => watch::run(arguments),
        Subcommand::Completions => completions::run(arguments),
        Subcommand::Mcp => mcp::run(arguments),
        Subcommand::Lsp => lsp::run(arguments),
        Subcommand::Preview => preview::run(arguments),
        Subcommand::Extract => extract::run(arguments, json),
        Subcommand::Redact => {
            redact::run(arguments, json).map_err(|e| redact::private_error(e, json.enabled()))
        }
        Subcommand::GitSetup => git_setup::run(arguments),
        Subcommand::Merge => merge::run(arguments, json),
        Subcommand::Audit => audit::run(arguments),
        Subcommand::Check => check::run_all(arguments, json == crate::JsonMode::Output),
        Subcommand::Trust => trust::run(arguments),
        Subcommand::Pdf => pdf::run(arguments, json),
        Subcommand::Index => index::run(index::Job::Index, arguments),
        Subcommand::Grep => index::run(index::Job::Grep, arguments),
        Subcommand::Read => index::run(index::Job::Read, arguments),
        Subcommand::Edit => edit::run(arguments, json),
    };
    let predicate = matches!(command, Subcommand::Check | Subcommand::Grep)
        || command == Subcommand::Diff
            && arguments
                .iter()
                .take_while(|s| s.as_str() != "--")
                .any(|s| s == "--exit-code");
    match result {
        Err(error) if predicate && !matches!(&*error, weavon::Error::Option(_)) => {
            if json.enabled() {
                crate::report::exit(&error);
            } else {
                crate::exit_code(Err(error), Some(arguments));
            }
            Ok(Predicate::Incomplete.status())
        }
        other => other,
    }
}
