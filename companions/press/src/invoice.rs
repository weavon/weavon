use crate::wire::{Error::*, *};
use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
    json::JsonRef as J,
};
use weavon_companion_ipc::records::{InvoiceDescriptor, InvoiceMeta, MAX_XML};
use weavon_einvoice_eval::{
    self as eval, Descriptor, Disposition, Edition, Profile, Report, Request, Severity, Stage,
    Syntax,
};

/// Validate against the host's authenticated descriptor and verify the returned pins.
pub fn validate_invoice<'a>(
    request: Request<'a>,
    body: &[u8],
    meta: InvoiceMeta<'_>,
    grant: u64,
    f: &mut Fuel,
) -> eval::Result<Report<'a>> {
    let report = eval::validate(request, body, meta, grant, f)?;
    let n = body
        .len()
        .checked_sub(usize::try_from(meta.closure_bytes).map_err(|_| eval::Error::Mismatch)?)
        .ok_or(eval::Error::Mismatch)?;
    report.verify(request, &body[..n], f)?;
    Ok(report)
}

/// Bind the exact authenticated configuration and each body boundary before transmission.
pub fn invoice_binding_sha256(
    config: &str,
    outer_bytes: u64,
    xmp_bytes: u64,
    body: &[u8],
) -> Digest32 {
    let mut h = binding(config, outer_bytes, xmp_bytes);
    h.update(body);
    h.finalize()
}
fn binding(config: &str, outer_bytes: u64, xmp_bytes: u64) -> Sha256 {
    let mut h = Sha256::new();
    h.update(b"weavon-invoice-v1\0");
    h.update(Sha256::digest(config.as_bytes()).as_bytes());
    h.update(&outer_bytes.to_le_bytes());
    h.update(&xmp_bytes.to_le_bytes());
    h
}

/// Replay a complete wire report using the host's original request and closure.
pub fn verify_invoice_response(
    request: Request<'_>,
    body: &[u8],
    meta: InvoiceMeta<'_>,
    grant: u64,
    response: &[u8],
    f: &mut Fuel,
) -> eval::Result<Disposition> {
    if response.len() > 8 << 20 {
        return Err(eval::Error::Mismatch);
    }
    let report = validate_invoice(request, body, meta, grant, f)?;
    let expected = encode(&report, request.descriptor.edition, response.len())
        .map_err(|_| eval::Error::Mismatch)?;
    if expected.as_bytes() != response {
        return Err(eval::Error::Mismatch);
    }
    Ok(report.disposition())
}

fn edition(cfg: J<'_>) -> Result<Edition> {
    let id = string(cfg, "edition")?;
    let label = string(cfg, "profile")?;
    let profile = || {
        Profile::ALL
            .into_iter()
            .find(|p| p.label() == label)
            .ok_or(Invalid)
    };
    let e = match id {
        "EN16931-1.3.17" => Edition::Cen,
        "XRechnung-3.0.2/KoSIT-2026-08-31" => Edition::XRechnung,
        "Factur-X-1.10" => Edition::FacturX(profile()?),
        "ZUGFeRD-2.6" => Edition::Zugferd(profile()?),
        _ => return Err(Invalid),
    };
    let m = e.metadata();
    check(
        e.profile() == label
            && m.id == id
            && m.published_date == string(cfg, "published")?
            && m.applies_from == string(cfg, "applies_from")?,
    )?;
    Ok(e)
}
const MISMATCH: &str = "E_FOR_UPSTREAM_MISMATCH";
fn incomplete(code: &str) -> String {
    format!(r#"{{"disposition":"incomplete","code":"{code}"}}"#)
}

fn encode(report: &Report<'_>, e: Edition, cap: usize) -> Result<String> {
    let b = report.binding;
    let m = e.metadata();
    let status = match report.disposition() {
        Disposition::Accepted => "accepted",
        Disposition::Rejected => "rejected",
        Disposition::Incomplete => "incomplete",
    };
    let xmp = b
        .xmp_sha256
        .map(|d| format!("\"{d}\""))
        .unwrap_or_else(|| "null".into());
    let mut out = format!(
        r#"{{"disposition":"{status}","policy":"applicable","edition":{},"profile":{},"published":"{}","applies_from":"{}","policy_date":"{}","scenario":{},"syntax":"{:?}","outer_sha256":"{}","xml_sha256":"{}","closure_sha256":"{}","engine_build":"{}","xmp_sha256":{xmp},"stages":["#,
        quote(b.edition_id),
        quote(b.declared_profile),
        m.published_date,
        m.applies_from,
        b.policy_date,
        quote(b.scenario),
        b.syntax,
        b.outer_sha256,
        b.xml_sha256,
        b.closure_sha256,
        b.engine_build
    );
    for (i, (s, o)) in b.stages.iter().zip(&report.outcomes).enumerate() {
        if i > 0 {
            out.push(',')
        }
        let phase = match s {
            Stage::Xsd(_) => "null".into(),
            Stage::Schematron { phase, .. } => quote(phase),
        };
        out.push_str(&format!(
            r#"{{"member":{},"phase":{phase},"outcome":"{o:?}"}}"#,
            quote(s.member())
        ));
    }
    for (label, level) in [
        ("errors", Severity::Error),
        ("warnings", Severity::Warning),
        ("info", Severity::Info),
    ] {
        out.push_str(&format!("],\"{label}\":["));
        for (i, x) in report.by_severity(level).enumerate() {
            if i > 0 {
                out.push(',')
            }
            out.push_str(&format!(
                r#"{{"stage":{},"rule":{},"location":{}}}"#,
                x.stage,
                quote(&x.rule_id),
                quote(&x.location)
            ));
            if out.len() > cap {
                return Err(Limit);
            }
        }
    }
    out.push_str("]}");
    Ok(out)
}

struct Invoice<'a> {
    meta: InvoiceMeta<'a>,
    ipc: InvoiceDescriptor<'a>,
    edition: Edition,
    syntax: Syntax,
    stages: Vec<Stage<'a>>,
    policy_date: &'a str,
    engine_build: Digest32,
    binding: Option<(Sha256, Digest32)>,
    outer: usize,
    xmp: usize,
    oversized: bool,
}

impl<'a> Invoice<'a> {
    fn parse(j: &Job<'a>, f: &mut Fuel) -> Result<Self> {
        let extended = j.op == "invoice.validate";
        shape(j.meta, if extended { 7 } else { 3 })?;
        let meta = InvoiceMeta {
            scenario: string(j.meta, "scenario")?,
            closure_bytes: number(j.meta, "closure_bytes")?,
            closure_sha256: digest(j.meta, "closure_sha256")?,
        };
        let cfg = field(j.config.ok_or(Invalid)?.0, "invoice")?;
        shape(cfg, 11)?;
        let edition = edition(cfg)?;
        let syntax = match string(cfg, "syntax")? {
            "UblInvoice" => Syntax::UblInvoice,
            "UblCreditNote" => Syntax::UblCreditNote,
            "CiiD16B" => Syntax::CiiD16B,
            "CiiD25A1" => Syntax::CiiD25A1,
            _ => return Err(Invalid),
        };
        let ipc = InvoiceDescriptor {
            scenario: string(cfg, "scenario")?,
            closure_sha256: digest(cfg, "closure_sha256")?,
            declared_closure_bytes: number(cfg, "closure_bytes")?,
        };
        check(
            ipc.declared_closure_bytes == meta.closure_bytes
                && meta.closure_bytes > 0
                && meta.closure_sha256 == ipc.closure_sha256
                && meta.scenario == ipc.scenario,
        )?;
        let mut stages = Vec::new();
        for s in items(field(cfg, "stages")?)? {
            let member = string(s, "member")?;
            stages.push(if stages.is_empty() {
                shape(s, 1)?;
                Stage::Xsd(member)
            } else {
                shape(s, 2)?;
                Stage::Schematron {
                    member,
                    phase: string(s, "phase")?,
                }
            });
        }
        let policy_date = string(cfg, "policy_date")?;
        if policy_date < edition.metadata().applies_from {
            weavon_current_engine::Date::new(policy_date).map_err(|_| Invalid)?;
        }
        let (outer, xmp, binding) = if extended {
            let outer = number(j.meta, "outer_bytes")?;
            let xmp = number(j.meta, "xmp_bytes")?;
            check((outer == 0) == (xmp == 0))?;
            let expected = digest(j.meta, "binding_sha256")?;
            let config = j.config.ok_or(Invalid)?.1;
            f.step(config.len() + j.body.len)?;
            (outer, xmp, Some((binding(config, outer, xmp), expected)))
        } else {
            (0, 0, None)
        };
        let xml = [outer, xmp, meta.closure_bytes]
            .into_iter()
            .try_fold(j.body.len as u64, u64::checked_sub)
            .ok_or(Invalid)?;
        Ok(Self {
            meta,
            ipc,
            edition,
            syntax,
            stages,
            policy_date,
            engine_build: digest(cfg, "engine_build")?,
            binding,
            outer: outer as usize,
            xmp: xmp as usize,
            oversized: xml > MAX_XML,
        })
    }

    fn evaluate(mut self, body: Body<'_>, cap: usize, f: &mut Fuel) -> Result<String> {
        let mut absorb = |part: &[u8]| {
            if let Some((hash, _)) = &mut self.binding {
                hash.update(part);
            }
        };
        let body = if self.oversized {
            body.drain(absorb)?;
            None
        } else {
            let bytes = body.read(crate::MAX_BODY)?;
            absorb(&bytes);
            Some(bytes)
        };
        if let Some((hash, expected)) = self.binding
            && hash.finalize() != expected
        {
            return Ok(incomplete(MISMATCH));
        }
        let (date, dates) = (self.policy_date, self.edition.metadata());
        if date < dates.applies_from {
            let policy = if date < dates.published_date {
                "unpublished"
            } else {
                "published"
            };
            return Ok(format!(
                r#"{{"disposition":"incomplete","code":"{MISMATCH}","policy":"{policy}","published":"{}","applies_from":"{}","policy_date":{}}}"#,
                dates.published_date,
                dates.applies_from,
                quote(date)
            ));
        }
        let Some(body) = body else {
            return Ok(incomplete("E_XML_UNSAFE"));
        };
        let (outer, rest) = body.split_at(self.outer);
        let (xmp, body) = rest.split_at(self.xmp);
        let request = Request {
            descriptor: Descriptor {
                ipc: self.ipc,
                edition: self.edition,
                syntax: self.syntax,
                stages: &self.stages,
            },
            policy_date: date,
            outer: (!outer.is_empty()).then_some(outer),
            xmp: (!xmp.is_empty()).then_some(xmp),
            engine_build: self.engine_build,
        };
        match validate_invoice(request, body, self.meta, crate::MAX_BODY as u64, f) {
            Ok(report) => encode(&report, self.edition, cap),
            Err(e) => Ok(incomplete(e.code())),
        }
    }
}

pub(crate) fn run(j: Job<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
    if j.grant.max_out > 8 << 20 {
        return Err(Limit);
    }
    let out = match Invoice::parse(&j, f) {
        Ok(invoice) => invoice.evaluate(j.body, j.grant.max_out as usize, f)?,
        Err(Invalid) => {
            j.body.drain(|_| ())?;
            incomplete(MISMATCH)
        }
        Err(e) => return Err(e),
    };
    f.reserve(out.len())?;
    Ok(out.into_bytes())
}

impl Body<'_> {
    pub fn drain(self, mut each: impl FnMut(&[u8])) -> Result<()> {
        let mut block = [0; 16384];
        let mut left = self.len;
        while left > 0 {
            let part = &mut block[..left.min(16384)];
            self.input.read_exact(part)?;
            each(part);
            left -= part.len();
        }
        Ok(())
    }
}
