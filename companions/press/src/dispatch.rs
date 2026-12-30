use super::*;
pub(crate) fn finite(s: &str) -> Result<f64> {
    let n: f64 = s.parse().map_err(|_| Error::Invalid)?;
    check(n.is_finite())?;
    Ok(n)
}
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
    }
    Ok(ops)
}

pub(super) fn run(j: Job<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
    if !matches!(j.op, "pdf.brotli" | "invoice.xml") {
        check(number(j.meta, "version")? == 1)?;
    }
    match j.op {
        "pdf.brotli" => {
            shape(j.meta, 0)?;
            stages::one(&j.body.read(16 << 20)?, j.grant.max_out, f)
        }
        "pdf.brotli.decode" => {
            shape(j.meta, 4)?;
            let suffix = number(j.meta, "transcript_bytes")?;
            let window = number(j.meta, "window_bits")?
                .try_into()
                .map_err(|_| Error::Invalid)?;
            let remaining = number(j.meta, "remaining")?;
            let body = j.body.read(MAX_BODY)?;
            transcript(&body, suffix, window, remaining, j.grant.max_out, f)
        }
        "invoice.validate" | "invoice.xml" => invoice::run(j, f),
        "xlsx.calculate" => {
            shape(j.meta, 2)?;
            let request = digest(j.meta, "request_sha256")?;
            let body = j.body.read(16 << 20)?;
            check(request == Sha256::digest(&body))?;
            calc::run(&body, j.grant, f)
        }
        "chart.extract" | "extract.chart" => hooks::chart(j, f),
        "current.consolidate" | "report.rollover" | "update.rollover" => {
            shape(j.meta, 1)?;
            let body = j.body.read(1 << 20)?;
            f.reserve(body.len() * 8)?;
            f.step(body.len() * 4)?;
            let doc = JsonValue::parse_bytes(&body, f)?;
            let result = if j.op == "current.consolidate" {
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
