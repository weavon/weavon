//! `weavon check --citations`.
//!
//! The lint rules W008 and W009 find a cross-reference with no target and a
//! citation that the bibliography does not have. With `--source`, the quotes
//! of the document must have the text of their source.

use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use std::collections::BTreeSet;
use std::path::Path;

use weavon::ast::walk::{Visitor, query};
use weavon::ast::{Inline, MetaValue, Pandoc};
use weavon::crossref::CrossrefKind;
use weavon::locator::Part;
use weavon::parts::{block_text, pdf_blocks};
use weavon::shared::stringify_meta;
use weavon::{Context, Diagnostic, Host as _, Severity};
use weavon_align::citations::{
    Quote, QuoteCheck, QuoteOptions, Source, Verdict, quotes_of, to_json, verify,
};

use super::Detail;
use crate::native::{NativeSettings, config};
use crate::subcommands::args::Args;
use crate::subcommands::document::{LoadOptions, is_stdin, load_bytes, read_input, run_context};
use crate::subcommands::excerpt;
use crate::terminal::line_text;

#[derive(Default)]
pub(super) struct CitationCheck<'a> {
    pub(super) wanted: bool,
    /// The citation key and the file of each `--source`.
    sources: Vec<(&'a str, &'a str)>,
}

impl<'a> CitationCheck<'a> {
    /// Reads an option of this check. Returns `false` for another option.
    pub(super) fn option(
        &mut self,
        args: &mut Args<'a>,
        name: &str,
        value: Option<&'a str>,
    ) -> Result<bool> {
        match name {
            "--citations" => {
                args.flag(name, value)?;
                self.wanted = true;
            }
            "--source" => {
                let value = args.text(name, value)?;
                let stem = || Path::new(value).file_stem()?.to_str();
                let source = value.split_once('=');
                self.sources
                    .push(source.unwrap_or((stem().unwrap_or(value), value)));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn source_files(&self) -> impl Iterator<Item = &'a str> {
        self.sources.iter().map(|(_, path)| *path)
    }

    pub(super) fn names(&self) -> Result<Vec<&'static str>> {
        match (self.wanted, self.sources.is_empty()) {
            (false, false) => Err(opt_err!("--source needs --citations.")),
            (wanted, _) => Ok(wanted.then_some("citations").into_iter().collect_vec()),
        }
    }

    /// Makes the citation findings of the lint rules errors. Without the lint
    /// check, removes the findings of the other rules.
    pub(super) fn keep_findings(&self, with_lint: bool, diagnostics: &mut Vec<Diagnostic>) {
        let is_citation = |diagnostic: &Diagnostic| matches!(&*diagnostic.code, "W008" | "W009");
        diagnostics.retain(|diagnostic| {
            with_lint || is_citation(diagnostic) || diagnostic.code.starts_with("E_")
        });
        for diagnostic in diagnostics.iter_mut().filter(|one| is_citation(one)) {
            diagnostic.severity = Severity::Error;
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn run(
        &self,
        bytes: &[u8],
        input: &str,
        from: Option<&str>,
        sandbox: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<Option<Detail>> {
        if !self.wanted {
            return Ok(None);
        }
        let (mut quotes, mut checks) = (Vec::new(), Vec::new());
        if !diagnostics.iter().any(|one| one.code == "E_PARSE") {
            let mut context = run_context(sandbox);
            context.set_show_messages(false);
            let name = if is_stdin(Some(input)) { "" } else { input };
            let options = LoadOptions {
                from,
                ..LoadOptions::default()
            };
            let doc = load_bytes(bytes, name, &options, &mut context)?.doc;
            self.check_keys(&doc, input, sandbox, diagnostics)?;
            if !self.sources.is_empty() {
                (quotes, checks) = self.check_quotes(&doc, &context, sandbox, diagnostics)?;
            }
        }
        let text = match checks.len() {
            0 => String::new(),
            count => say!("Quotes checked against their sources: {}\n", display: count),
        };
        Ok(Some(Detail {
            name: "citations",
            json: to_json(&quotes, &checks, None),
            text,
        }))
    }

    /// W009 does not run for a document with no bibliography.
    #[cold]
    #[inline(never)]
    fn check_keys(
        &self,
        doc: &Pandoc,
        input: &str,
        sandbox: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let mut keys = Keys(BTreeSet::new());
        query(doc, &mut keys);
        keys.0.retain(|key| !self.has_source(key));
        if keys.0.is_empty() || diagnostics.iter().any(|one| one.code == "E_BIBLIOGRAPHY") {
            return Ok(());
        }
        let names_references = |field: &str| match doc.meta.get(field) {
            Some(MetaValue::MetaList(items)) => !items.is_empty(),
            Some(value) => !stringify_meta(value).trim().is_empty(),
            None => false,
        };
        let names_file = names_references("bibliography");
        if names_file && !sandbox || !names_file && names_references("references") {
            return Ok(());
        }
        if sandbox {
            diagnostics.push(Diagnostic::new(
                "W_CITATION_BIBLIOGRAPHY",
                Severity::Warning,
                cold!("The citation keys have no check because the sandbox reads no bibliography."),
            ));
            return Ok(());
        }
        let project = config::load(
            &NativeSettings::default(),
            false,
            &[input.to_owned()],
            None,
            weavon::NativeHost.as_dyn(),
        )?;
        let has_project_file = project.is_some_and(|project| {
            project.trust.is_trusted() && !project.config.base.bibliography.is_empty()
        });
        if !has_project_file {
            let message = say!("The document names no bibliography for {}.", cited(&keys.0));
            diagnostics.push(
                Diagnostic::new("W_CITATION_BIBLIOGRAPHY", Severity::Error, message).with_help(
                    cold!("add a bibliography field to the metadata of the document"),
                ),
            );
        }
        Ok(())
    }

    fn has_source(&self, key: &str) -> bool {
        self.sources.iter().any(|(id, _)| *id == key)
    }

    #[cold]
    #[inline(never)]
    fn check_quotes(
        &self,
        doc: &Pandoc,
        context: &Context,
        sandbox: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<(Vec<Quote>, Vec<QuoteCheck>)> {
        let mut sources = Vec::with_capacity(self.sources.len());
        for (key, path) in &self.sources {
            sources.push(read_source(key, path, sandbox, diagnostics)?);
        }
        let mut quotes = quotes_of(doc);
        let mut missing = BTreeSet::new();
        quotes.retain(|quote| {
            let mut unknown = quote.sources.iter().filter(|key| !self.has_source(key));
            if quote.text.is_empty() {
                return unknown.next().is_none();
            }
            let before = missing.len();
            missing.extend(unknown.cloned());
            missing.len() == before
        });
        if !missing.is_empty() {
            diagnostics.push(Diagnostic::new(
                "W_QUOTE_UNCHECKED",
                Severity::Info,
                say!(
                    "The quotes of {} have no check because no --source has their text.",
                    cited(&missing)
                ),
            ));
        }
        let options = QuoteOptions {
            limits: (&context.limits).into(),
            ..QuoteOptions::default()
        };
        let checks = verify(&sources, &quotes, &options, &mut || true)
            .map_err(|error| opt_err!("weavon check: {}", display: error))?;
        let pairs = quotes.iter().zip(&checks);
        diagnostics.push_all(pairs.filter_map(|(quote, check)| finding(quote, check)));
        Ok((quotes, checks))
    }
}

/// The citation keys of a document, without the cross-references.
struct Keys(BTreeSet<String>);

impl Visitor for Keys {
    fn inline(&mut self, inline: &Inline) {
        let Inline::Cite(cite) = inline else {
            return;
        };
        for citation in &cite.0 {
            let is_crossref = citation.id.split_once(':').is_some_and(|(prefix, _)| {
                CrossrefKind::from_prefix(&prefix.to_ascii_lowercase()).is_some()
            });
            if !is_crossref {
                self.0.insert(citation.id.to_string());
            }
        }
    }
}

#[cold]
#[inline(never)]
fn read_source(
    key: &str,
    path: &str,
    sandbox: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Source> {
    let bytes = read_input(path, sandbox)?;
    let mut context = run_context(sandbox);
    context.set_show_messages(false);
    if !bytes.starts_with(b"%PDF-") {
        let doc = load_bytes(&bytes, path, &LoadOptions::default(), &mut context)?.doc;
        return Ok(Source::of_document(key, &doc));
    }
    let (parts, blocks, warnings) = pdf_blocks(&bytes, &context)?;
    diagnostics.extend(warnings);
    let mut source = Source::new(key);
    for (part, block) in parts.iter().zip(&blocks) {
        if let Part::Block { page, .. } = part {
            source.push_page(page.get(), block_text(block));
        }
    }
    Ok(source)
}

fn cited<'k>(keys: impl IntoIterator<Item = &'k String>) -> String {
    let keys: Vec<String> = keys.into_iter().map(|key| format!("@{key}")).collect_vec();
    line_text(&keys.join(", "))
}

#[cold]
#[inline(never)]
fn finding(quote: &Quote, check: &QuoteCheck) -> Option<Diagnostic> {
    let text = excerpt(&quote.text);
    let sources = cited(&quote.sources);
    let passage = check.passage.as_ref();
    let source = passage.map_or_else(String::new, |found| cited([&found.source]));
    let (code, severity, message) = match check.verdict {
        Verdict::Altered => {
            let mut message = say!("The quote \"{}\" is not the text of {}.", text, source);
            for change in check.changes.iter().take(3) {
                let (new, old) = (excerpt(&change.quote), excerpt(&change.source));
                message.push_str(&match (new.is_empty(), old.is_empty()) {
                    (true, _) => say!(" It leaves out \"{}\".", old),
                    (_, true) => say!(" It adds \"{}\".", new),
                    _ => say!(" It has \"{}\" and the source has \"{}\".", new, old),
                });
            }
            ("W_QUOTE_ALTERED", Severity::Error, message)
        }
        Verdict::Misattributed => (
            "W_QUOTE_SOURCE",
            Severity::Error,
            say!(
                "The quote \"{}\" is in {} and not in {}.",
                text,
                source,
                sources
            ),
        ),
        Verdict::NotFound if quote.sources.is_empty() => (
            "W_QUOTE_NOT_FOUND",
            Severity::Warning,
            say!(
                "The quote \"{}\" has no citation and is in no source.",
                text
            ),
        ),
        Verdict::NotFound => (
            "W_QUOTE_NOT_FOUND",
            Severity::Error,
            say!("The quote \"{}\" is not in {}.", text, sources),
        ),
        // A printed page number can differ from the number of the page in the
        // file, so this is no error.
        Verdict::WrongPlace => {
            let page = passage.and_then(|found| Some(*found.place.pages.as_ref()?.start()));
            let message = match page {
                Some(page) => {
                    say!(
                        "The quote \"{}\" is on page {} of the file of {}.",
                        display: text,
                        page,
                        source
                    )
                }
                None => say!("The cited place is not in the file of {}.", sources),
            };
            ("W_QUOTE_PLACE", Severity::Warning, message)
        }
        Verdict::Unchecked => (
            "W_QUOTE_UNCHECKED",
            Severity::Warning,
            say!("The quote \"{}\" is too long for the check.", text),
        ),
        _ => return None,
    };
    Some(Diagnostic::new(code, severity, message))
}
