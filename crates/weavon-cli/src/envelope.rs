use std::collections::HashSet;
use std::fmt::Write as _;
use weavon::shared::{IntoText, Sha256Hasher};

use weavon::revision::Sha256Digest;
use weavon::shield::{
    EnvelopeMeta, ShieldInput, ShieldOptions, ShieldVerdict, UntrustedEnvelope, scan,
};
use weavon::{Context, Error, Result};

use crate::convert::Depfile;

/// The facts of the inputs of one run and of the files that they include.
pub(crate) struct Facts {
    meta: EnvelopeMeta,
    files: HashSet<String>,
}

impl Facts {
    /// Scans each input, in order.
    pub(crate) fn of_inputs<'a>(inputs: impl IntoIterator<Item = (&'a [u8], &'a str)>) -> Self {
        let mut facts = Facts {
            meta: EnvelopeMeta::unscanned(&[]),
            files: HashSet::new(),
        };
        facts.meta.verdict = ShieldVerdict::Clean;
        facts.meta.complete = true;
        let mut digest = Sha256Hasher::new();
        for (bytes, name) in inputs {
            digest.update(bytes);
            facts.add(bytes, name);
        }
        facts.meta.source_sha256 = Sha256Digest::from_bytes(digest.finish());
        facts
    }

    fn add(&mut self, bytes: &[u8], name: &str) {
        let report = scan(
            &ShieldInput::new(bytes).with_source_name(name),
            &ShieldOptions::default(),
        );
        self.meta.complete &= report.complete();
        self.meta.finding_count += report.findings().len();
        self.meta.verdict = if report.verdict() == ShieldVerdict::Suspicious
            || self.meta.verdict == ShieldVerdict::Suspicious
        {
            ShieldVerdict::Suspicious
        } else if self.meta.complete {
            ShieldVerdict::Clean
        } else {
            ShieldVerdict::Incomplete
        };
    }

    pub(crate) fn into_meta(self) -> EnvelopeMeta {
        self.meta
    }
}

/// Runs `convert`. With `facts`, it also scans each file that `convert` reads,
/// because the text of such a file goes into the document.
pub(crate) fn scan_reads<T>(
    facts: Option<&mut Facts>,
    context: &mut Context,
    convert: impl FnOnce(&mut Context) -> Result<T>,
) -> Result<T> {
    let Some(facts) = facts else {
        return convert(context);
    };
    let reads = Depfile::with_contents();
    let converted = context.with_host_layer(|lent| reads.layer(lent), convert)?;
    for (name, bytes) in reads.take_contents() {
        if facts.files.insert(name.clone()) {
            facts.add(&bytes, &name);
        }
    }
    Ok(converted)
}

pub(crate) fn wrap(text: &str, meta: EnvelopeMeta, source: Option<&str>) -> Result<String> {
    let mut meta = meta.with_boundary_token(random_boundary_token()?);
    meta.source = source.map(str::to_owned);
    let mut wrapped = UntrustedEnvelope::wrap_text(text, meta);
    wrapped.push('\n');
    Ok(wrapped)
}

fn random_boundary_token() -> Result<String> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|error| {
        Error::Io(
            weavon::ast::join_text!(
                "weavon: --envelope needs random bytes, and the operating system gave none (",
                error,
                ")."
            )
            .into_text(),
        )
    })?;
    let mut token = String::with_capacity(16);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}
