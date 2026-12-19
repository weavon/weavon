use std::fmt::Write as _;
use weavon::shared::{IntoText, Sha256Hasher};

use weavon::revision::Sha256Digest;
use weavon::shield::{
    EnvelopeMeta, ShieldInput, ShieldOptions, ShieldVerdict, UntrustedEnvelope, scan,
};
use weavon::{Error, Result};

/// Scans each input, in order, and returns the facts of all of them.
pub(crate) fn meta<'a>(inputs: impl IntoIterator<Item = (&'a [u8], &'a str)>) -> EnvelopeMeta {
    let mut meta = EnvelopeMeta::unscanned(&[]);
    let mut digest = Sha256Hasher::new();
    let (mut suspicious, mut complete) = (false, true);
    for (bytes, name) in inputs {
        digest.update(bytes);
        let report = scan(
            &ShieldInput::new(bytes).with_source_name(name),
            &ShieldOptions::default(),
        );
        suspicious |= report.verdict() == ShieldVerdict::Suspicious;
        complete &= report.complete();
        meta.finding_count += report.findings().len();
    }
    meta.source_sha256 = Sha256Digest::from_bytes(digest.finish());
    meta.complete = complete;
    meta.verdict = if suspicious {
        ShieldVerdict::Suspicious
    } else if complete {
        ShieldVerdict::Clean
    } else {
        ShieldVerdict::Incomplete
    };
    meta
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
