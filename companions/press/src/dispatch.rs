use super::*;

const EXTENDED: &[&str] = &[
    "pdf.brotli.decode",
    "xlsx.calculate",
    "current.consolidate",
    "chart.extract",
    "report.rollover",
    "extract.chart",
    "update.rollover",
];

pub(super) fn operations(config: Option<JsonRef<'_>>) -> Result<Vec<&'static str>> {
    let extended = match config.and_then(|c| c.get("extended")).map(JsonRef::kind) {
        None | Some(JsonKind::Bool(false)) => false,
        Some(JsonKind::Bool(true)) => true,
        _ => return Err(Error::Invalid),
    };
    let mut ops = vec!["pdf.brotli"];
    if let Some(descriptor) = config.and_then(|c| c.get("invoice")) {
        shape(descriptor, 11)?;
        ops.push("invoice.xml");
        if extended {
            ops.push("invoice.validate");
        }
    }
    if extended {
        ops.extend_from_slice(EXTENDED);
        if let Some(project) = config.and_then(|c| c.get("living")) {
            living::settings(project)?;
            ops.extend_from_slice(living::OPS);
        }
    }
    Ok(ops)
}

pub(super) fn run(j: Job<'_, '_>, f: &mut Fuel) -> Result<Vec<u8>> {
    if living::OPS.contains(&j.op) {
        return living::dispatch(j, f);
    }
    if !j.host_mode && !matches!(j.op, "pdf.brotli" | "invoice.xml") {
        check(number(j.meta, "version")? == 1)?;
    }
    match j.op {
        "pdf.brotli" => {
            shape(j.meta, 0)?;
            stages::one(&j.body.read_capped(16 << 20)?, j.grant.max_out, f)
        }
        "pdf.brotli.decode" => {
            shape(j.meta, 4)?;
            let suffix = number(j.meta, "transcript_bytes")?;
            let window = number(j.meta, "window_bits")?
                .try_into()
                .map_err(|_| Error::Invalid)?;
            let remaining = number(j.meta, "remaining")?;
            let body = j.body.read_capped(MAX_BODY as usize)?;
            transcript(&body, suffix, window, remaining, j.grant.max_out, f)
        }
        "invoice.validate" | "invoice.xml" => invoice::run(j, f),
        "xlsx.calculate" => {
            shape(j.meta, 2)?;
            let (request, dates) = if j.host_mode {
                (
                    digest(j.meta, "changes_sha256")?,
                    Some(number(j.meta, "date_system")?),
                )
            } else {
                (digest(j.meta, "request_sha256")?, None)
            };
            let body = j.body.read_capped(16 << 20)?;
            check(request == Sha256::digest(&body))?;
            calc::run(&body, j.grant, dates, f)
        }
        "chart.extract" | "extract.chart" => hooks::chart(j, f),
        "current.consolidate" | "report.rollover" | "update.rollover" => {
            let current = j.op == "current.consolidate";
            shape(j.meta, if j.host_mode && !current { 2 } else { 1 })?;
            let body = j.body.read_capped(1 << 20)?;
            f.reserve(body.len() * 8)?;
            f.step(body.len() * 4)?;
            let doc = JsonValue::parse_bytes(&body, f)?;
            if j.host_mode {
                if current {
                    check(string(j.meta, "as_of")? == string(doc.root(), "as_of")?)?;
                } else {
                    check(digest(j.meta, "workbook_sha256")? == Sha256::digest(&body))?;
                    check(
                        string(j.meta, "period")?
                            == string(field(doc.root(), "current")?, "period")?,
                    )?;
                }
            }
            let result = if current {
                hooks::current(doc.root())?
            } else {
                hooks::rollover(doc.root())?
            };
            f.reserve(result.len())?;
            Ok(result.into_bytes())
        }
        _ => Err(Error::Unsupported),
    }
}
