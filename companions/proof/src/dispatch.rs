use super::*;

pub(super) fn operations(config: Option<J<'_>>) -> Result<&'static [&'static str]> {
    let cfg = config.ok_or(Error::Unsupported)?;
    pins(cfg, &mut Fuel::new(32 << 20, 64 << 20, 96))?;
    Ok(&["pdf.glyphs"])
}

pub(super) fn run(j: Job<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
    check(j.op == "pdf.glyphs")?;
    shape(j.meta, 3)?;
    if j.grant.max_out > 32 << 20 {
        return Err(Error::Limit);
    }
    let config = j.config.ok_or(Error::Unsupported)?.0;
    check(
        pins(config, f)?
            == (
                digest(j.meta, "policy_sha256")?,
                digest(j.meta, "references_sha256")?,
            ),
    )?;
    let suffix = number(j.meta, "transcript_bytes")?;
    check(suffix <= j.body.len as u64)?;
    let body = j.body.read(MAX_BODY)?;
    let result = Batch::default().check(&body, suffix, config, f)?;
    result.encode(f)
}
