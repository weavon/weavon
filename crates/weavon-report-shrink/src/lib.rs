//! In-memory reduction for local bug reports.
//!
//! Only a verified synthetic bundle crosses the output boundary through
//! [`VerifiedBundle::into_bytes`].

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

extern crate alloc;

use alloc::vec::Vec;
pub use weavon_base::Fuel;
use weavon_base::{BudgetError, deflate::DeflateError};
pub use weavon_opc_kernel::Codec;
use weavon_opc_kernel::{Error as PackageError, Session, Source, zip};

mod archive;
mod opc;
mod pdf;
mod privacy;
mod text;
mod tree;
mod xml;
mod zlib;
use privacy::Inventory;
use tree::{Output, Tree};

/// Maximum oracle trials permitted for one reduction job.
pub const MAX_TRIALS: usize = 2048;
/// Maximum input size in bytes permitted for one reduction job.
pub const MAX_INPUT: usize = 64 << 20;
const MAX_DECODED: usize = 256 << 20;

/// Execution context of the caller invoking [`shrink`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvocationContext {
    /// Local command-line invocation.
    LocalCli,
    /// Direct Model Context Protocol tool call.
    McpDirect,
    /// Nested call originating from an MCP server or worker.
    McpNested,
}

/// Supported document formats for synthetic reduction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Markdown document.
    Markdown,
    /// LaTeX document.
    Latex,
    /// HTML document.
    Html,
    /// Plain text document.
    Plain,
    /// JSON document.
    Json,
    /// Comma-separated values document.
    Csv,
    /// Office Open XML Word document.
    Docx,
    /// Office Open XML spreadsheet workbook.
    Xlsx,
    /// Office Open XML presentation.
    Pptx,
    /// Portable Document Format file.
    Pdf,
}

impl Format {
    /// Canonical file extension used for the reduced `case.<ext>` entry.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Latex => "tex",
            Self::Html => "html",
            Self::Plain => "txt",
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
        }
    }
}

/// Public failure classification recorded in `report.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultCode {
    /// Input parse error.
    Parse,
    /// Format specification or structure error.
    Format,
    /// Conversion error.
    Convert,
    /// Page layout error.
    Layout,
    /// Verification or compliance check error.
    Check,
    /// Internal panic.
    Panic,
    /// Directed behavioral difference.
    Difference,
}

impl FaultCode {
    /// Stable error code name written into `report.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "E_PARSE",
            Self::Format => "E_FORMAT",
            Self::Convert => "E_CONVERT",
            Self::Layout => "E_LAYOUT",
            Self::Check => "E_CHECK",
            Self::Panic => "E_PANIC",
            Self::Difference => "E_DIFFERENCE",
        }
    }
}

/// Pipeline stage where the pinned failure occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Input reading stage.
    Read,
    /// AST or document transformation stage.
    Transform,
    /// Page layout stage.
    Layout,
    /// Output writing stage.
    Write,
    /// Validation or compliance checking stage.
    Check,
}

/// Build-local fault signature pinned across original, rebuilt, and reduced runs.
///
/// The caller pins the build, input format, and conversion options for the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    /// Target output format of the pinned conversion.
    pub target: Format,
    /// Pipeline stage where the fault fired.
    pub stage: Stage,
    /// Public fault classification.
    pub code: FaultCode,
    /// Build-local fault class identifier.
    pub class: u32,
    /// Build-local fault site identifier.
    pub site: u64,
}

/// Outcome of one supervised oracle trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPredicate {
    /// Candidate succeeded without reproducing the fault.
    Clean,
    /// Candidate reproduced a pinned failure signature.
    Reproduced(Signature),
    /// Trial ended without a deterministic classification.
    Inconclusive,
    /// Trial hit a timeout, cancellation, or memory ceiling.
    Limit,
}

/// Host oracle that replays one candidate in an isolated child process.
///
/// Return [`FaultPredicate::Limit`] on deadline, cancellation, or memory stops.
pub trait FaultOracle {
    /// Runs one candidate document and classifies the outcome.
    fn run(&mut self, candidate: &[u8]) -> FaultPredicate;
    /// Checks the host monotonic deadline, including after the final replay.
    fn expired(&mut self) -> bool;
}

/// Redaction counts reported by [`RedactVerifier::scan`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Redactions {
    /// Total replacements, metadata removals, and image or comment removals.
    pub count: usize,
    /// Matched sensitive token count.
    pub matched_tokens: usize,
}

/// Independent privacy scanner backed by the all-profile document redactor.
pub trait RedactVerifier {
    /// Scans one decoded text segment and returns replacement and token counts.
    fn scan(&mut self, decoded: &str) -> core::result::Result<Redactions, ShrinkError>;
}

/// Refusal reason returned when no verified bundle can be published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShrinkError {
    /// Called from a direct or nested MCP route instead of the local CLI.
    LocalOnly,
    /// Synthetic rebuild lost the pinned failure signature.
    NeedsPrivateText,
    /// Input parse, provenance, reopen, or privacy verification failed.
    Unsafe,
    /// Input size, decoded budget, fuel, deadline, or trial ceiling was reached.
    Limit,
    /// Original or final replays did not agree on the pinned signature.
    NotReproducible,
}
use ShrinkError::{Limit, NeedsPrivateText, NotReproducible, Unsafe};

impl ShrinkError {
    /// Stable ADR 0011 diagnostic code.
    pub fn code(self) -> &'static str {
        match self {
            Self::LocalOnly => "E_LOCAL_ONLY",
            NeedsPrivateText => "E_REPORT_NEEDS_PRIVATE_TEXT",
            Unsafe => "E_REPORT_UNSAFE",
            Limit => "E_REPORT_LIMIT",
            NotReproducible => "E_REPORT_NOT_REPRODUCIBLE",
        }
    }

    /// Process exit status for every report refusal.
    pub const fn exit_code(self) -> u8 {
        4
    }
}

pub(crate) type Result<T, E = ShrinkError> = core::result::Result<T, E>;

impl From<BudgetError> for ShrinkError {
    fn from(_: BudgetError) -> Self {
        Limit
    }
}
impl From<PackageError> for ShrinkError {
    fn from(e: PackageError) -> Self {
        if matches!(e, PackageError::Budget(_) | PackageError::Stopped) {
            Limit
        } else {
            Unsafe
        }
    }
}
impl From<DeflateError> for ShrinkError {
    fn from(e: DeflateError) -> Self {
        if matches!(e, DeflateError::Budget(_)) {
            Limit
        } else {
            Unsafe
        }
    }
}

/// Verified ZIP archive ready for atomic local publication.
#[derive(Debug)]
pub struct VerifiedBundle {
    bytes: Vec<u8>,
    trials: usize,
}

impl VerifiedBundle {
    /// Borrows the verified ZIP bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the bundle and returns the verified ZIP bytes for publication.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Total oracle invocations executed, including original and final replays.
    pub fn trials(&self) -> usize {
        self.trials
    }
}

pub(crate) fn open_zip<'a>(
    bytes: &'a [u8],
    session: &mut Session<'_>,
) -> weavon_opc_kernel::Result<zip::Index<'a>> {
    zip::Index::open_limited(Source::Bytes(bytes), session, usize::MAX)
}

pub(crate) struct Trials<'a> {
    oracle: &'a mut dyn FaultOracle,
    used: usize,
    cap: usize,
}

impl Trials<'_> {
    pub(crate) fn check(&mut self) -> Result<()> {
        if self.oracle.expired() {
            Err(Limit)
        } else {
            Ok(())
        }
    }

    pub(crate) fn run(&mut self, bytes: &[u8], fuel: &mut Fuel) -> Result<Option<Signature>> {
        self.check()?;
        if self.used >= self.cap || bytes.len() > MAX_INPUT {
            return Err(Limit);
        }
        fuel.step(bytes.len().max(1))?;
        self.used += 1;
        let result = self.oracle.run(bytes);
        self.check()?;
        match result {
            FaultPredicate::Limit => Err(Limit),
            FaultPredicate::Reproduced(s) => Ok(Some(s)),
            FaultPredicate::Clean | FaultPredicate::Inconclusive => Ok(None),
        }
    }
}

/// Reduces a reproducible local failure to a verified synthetic ZIP bundle.
///
/// The `open` closure must enforce [`MAX_INPUT`] before allocating. Non-CLI
/// [`InvocationContext`] values return [`ShrinkError::LocalOnly`] before
/// invoking `open`, `codec`, `oracle`, or `verifier`. The trial cap includes
/// three original runs, the synthetic rebuild, every cut, and three final
/// replays.
#[allow(
    clippy::too_many_arguments,
    reason = "host ports and bounds stay explicit at the no_std boundary"
)]
pub fn shrink<B: AsRef<[u8]>>(
    context: InvocationContext,
    format: Format,
    open: impl FnOnce() -> core::result::Result<B, ShrinkError>,
    max_trials: usize,
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
    oracle: &mut dyn FaultOracle,
    verifier: &mut dyn RedactVerifier,
) -> core::result::Result<VerifiedBundle, ShrinkError> {
    if context != InvocationContext::LocalCli {
        return Err(ShrinkError::LocalOnly);
    }
    let depth = fuel.depth();
    let result = shrink_inner(format, open, max_trials, fuel, codec, oracle, verifier);
    while fuel.depth() > depth {
        fuel.leave()?;
    }
    result
}

fn shrink_inner<B: AsRef<[u8]>>(
    format: Format,
    open: impl FnOnce() -> Result<B>,
    max_trials: usize,
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
    oracle: &mut dyn FaultOracle,
    verifier: &mut dyn RedactVerifier,
) -> Result<VerifiedBundle> {
    let mut trials = Trials {
        oracle,
        used: 0,
        cap: max_trials.min(MAX_TRIALS),
    };
    trials.check()?;
    if trials.cap < 7 {
        return Err(Limit);
    }
    let input = open()?;
    let (signature, inventory, tree) = prepare(format, input.as_ref(), &mut trials, fuel, codec)?;
    drop(input);
    finish(
        format,
        signature,
        inventory,
        tree,
        &mut trials,
        fuel,
        codec,
        verifier,
    )
}

#[inline(never)]
fn prepare(
    format: Format,
    source: &[u8],
    trials: &mut Trials<'_>,
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<(Signature, Inventory, Tree)> {
    let original = trials.run(source, fuel)?;
    let second = trials.run(source, fuel)?;
    let third = trials.run(source, fuel)?;
    let signature = original
        .filter(|_| original == second && original == third)
        .ok_or(NotReproducible)?;
    let mut inventory = Inventory::new(source, format, fuel)?;
    let mut tree = Tree::new(format);
    match format {
        Format::Docx | Format::Xlsx | Format::Pptx => {
            opc::build(source, &mut tree, &mut inventory, trials, fuel, codec)?
        }
        Format::Pdf => pdf::build(source, &mut tree, &mut inventory, fuel, codec)?,
        _ => text::build(source, &mut tree, &mut inventory, fuel)?,
    }
    Ok((signature, inventory, tree))
}

#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "internal non-generic shrink stage"
)]
fn finish(
    format: Format,
    signature: Signature,
    mut inventory: Inventory,
    mut tree: Tree,
    trials: &mut Trials<'_>,
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
    verifier: &mut dyn RedactVerifier,
) -> Result<VerifiedBundle> {
    trials.check()?;
    let rebuilt = tree.render(fuel, codec)?;
    if trials.run(&rebuilt, fuel)? != Some(signature) {
        return Err(NeedsPrivateText);
    }
    let case = tree.reduce(rebuilt, trials, signature, fuel, codec)?;
    trials.check()?;
    if trials.used + 3 > trials.cap {
        return Err(Limit);
    }
    if case.len() > MAX_INPUT || tree.render(fuel, codec)? != case {
        return Err(Unsafe);
    }
    inventory.seal(fuel)?;
    let name = inventory.case_name.as_str();
    let mut report = Output::new(fuel);
    report.push("{\"case_bytes\":");
    report.uint(case.len());
    report.push(",\"fault_code\":\"");
    report.push(signature.code.as_str());
    report.push("\",\"format\":\"");
    report.push(format.extension());
    report.push("\",\"privacy_verified\":true,\"rebuild\":\"synthetic\",\"schema_version\":1}");
    let report = report.finish()?;
    let bytes = archive::write(name, &case, &report, fuel, codec)?;
    let reopened_case = {
        let taken = core::mem::replace(fuel, Fuel::new(0, 0, 0));
        let mut session = Session::new(taken, &mut *codec);
        let reopened = (|| -> weavon_opc_kernel::Result<Vec<u8>> {
            let index = open_zip(&bytes, &mut session)?;
            let mut members = index.members();
            let (Some(file), Some(manifest), None) =
                (members.next(), members.next(), members.next())
            else {
                return Err(PackageError::Directory);
            };
            if file.name() != name || manifest.name() != "report.json" {
                return Err(PackageError::Directory);
            }
            let file_bytes = file.read(&mut session)?;
            let manifest_bytes = manifest.read(&mut session)?;
            if file_bytes != case || manifest_bytes != report {
                return Err(PackageError::Size);
            }
            Ok(file_bytes)
        })();
        *fuel = session.fuel;
        reopened?
    };
    let mut audit = privacy::Audit::new(&inventory, verifier);
    match format {
        Format::Docx | Format::Xlsx | Format::Pptx => {
            opc::verify(&reopened_case, format, &mut audit, trials, fuel, codec)?
        }
        Format::Pdf => pdf::verify(&reopened_case, &mut audit, fuel, codec)?,
        _ => text::verify(&reopened_case, format, &mut audit, trials, fuel)?,
    }
    audit.finish(fuel)?;
    for _ in 0..3 {
        if trials.run(&reopened_case, fuel)? != Some(signature) {
            return Err(NotReproducible);
        }
    }
    Ok(VerifiedBundle {
        bytes,
        trials: trials.used,
    })
}
