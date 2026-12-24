use crate::Result;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use weavon::shared::{IntoText, Sha256Hasher};

use weavon::revision::Sha256Digest;
use weavon::shield::{
    EnvelopeMeta, ShieldInput, ShieldOptions, ShieldVerdict, UntrustedEnvelope, scan,
};
use weavon::{Context, Error};

use crate::convert::{Depfile, real_path};

pub(crate) struct Facts {
    meta: EnvelopeMeta,
    digest: Sha256Hasher,
    files: HashSet<PathBuf>,
}

impl Facts {
    pub(crate) fn new() -> Self {
        let mut meta = EnvelopeMeta::unscanned(&[]);
        meta.verdict = ShieldVerdict::Clean;
        meta.complete = true;
        Facts {
            meta,
            digest: Sha256Hasher::new(),
            files: HashSet::new(),
        }
    }

    #[inline(never)]
    pub(crate) fn of_input(bytes: &[u8], name: &str) -> Self {
        let mut facts = Facts::new();
        facts.add_input(bytes, name);
        facts
    }

    pub(crate) fn add_input(&mut self, bytes: &[u8], name: &str) {
        self.digest.update(bytes);
        self.add(bytes, name);
    }

    pub(crate) fn add(&mut self, bytes: &[u8], name: &str) {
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

    pub(crate) fn into_meta(mut self) -> EnvelopeMeta {
        self.meta.source_sha256 = Sha256Digest::from_bytes(self.digest.finish());
        self.meta
    }
}

/// The text of a file that `convert` reads can go into the document, so the
/// facts also cover each such file.
pub(crate) fn scan_reads(
    facts: Option<&mut Facts>,
    context: &mut Context,
    convert: &mut dyn FnMut(&mut Context) -> Result<()>,
) -> Result<()> {
    let Some(facts) = facts else {
        return convert(context);
    };
    let reads = Depfile::with_contents();
    context.with_host_layer(|lent| reads.layer(lent), convert)?;
    for (name, bytes) in reads.take_contents() {
        if facts.files.insert(real_path(Path::new(&name), true)) {
            facts.add(&bytes, &name);
        }
    }
    Ok(())
}

/// Wraps `text` in the envelope. JSON or JSON Lines `text` gets the one-line
/// JSON form, so that the output stays valid JSON and JSON Lines.
pub(crate) fn wrap(
    text: &str,
    meta: &EnvelopeMeta,
    source: Option<&str>,
    json: bool,
) -> Result<String> {
    let mut meta = meta.clone().with_boundary_token(random_boundary_token()?);
    meta.source = source.map(str::to_owned);
    let mut wrapped = if json {
        UntrustedEnvelope::wrap(text, meta).json().to_owned()
    } else {
        UntrustedEnvelope::wrap_text(text, meta)
    };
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
    Ok(format!("{:016x}", u64::from_be_bytes(bytes)))
}
