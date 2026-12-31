use crate::{
    BoundValidation, Disposition, Error, Finding, Findings, Request, Result, Severity, Stage,
    binding,
    descriptor::{Closure, inspect},
    schematron,
    xml::Doc,
    xsd,
};
use alloc::vec::Vec;
use weavon_base::{BoundedVec, Fuel};
use weavon_companion_ipc::records::{InvoiceMeta, RecordLimits, verify_invoice_xml};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageOutcome {
    Passed,
    Failed,
    PrerequisiteFailed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report<'a> {
    pub binding: BoundValidation<'a>,
    pub findings: Vec<Finding>,
    pub outcomes: Vec<StageOutcome>,
}
impl Report<'_> {
    pub fn disposition(&self) -> Disposition {
        if self.findings.iter().any(|x| x.severity == Severity::Error) {
            Disposition::Rejected
        } else {
            Disposition::Accepted
        }
    }
    pub fn by_severity(&self, level: Severity) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(move |x| x.severity == level)
    }
    /// Recompute input pins and reject missing or contradictory stage outcomes.
    pub fn verify(&self, request: Request<'_>, xml: &[u8], f: &mut Fuel) -> Result<()> {
        self.binding.verify(request, xml, f)?;
        if self.outcomes.len() != self.binding.stages.len()
            || self.findings.iter().any(|x| x.stage >= self.outcomes.len())
        {
            return Err(Error::Mismatch);
        }
        for (i, &status) in self.outcomes.iter().enumerate() {
            f.step(self.findings.len() + 1)?;
            let expected = if i != 0 && self.outcomes[0] == StageOutcome::Failed {
                if self.findings.iter().any(|x| x.stage == i) {
                    return Err(Error::Mismatch);
                }
                StageOutcome::PrerequisiteFailed
            } else if self
                .findings
                .iter()
                .any(|x| x.stage == i && x.severity == Severity::Error)
            {
                StageOutcome::Failed
            } else {
                StageOutcome::Passed
            };
            if status != expected {
                return Err(Error::Mismatch);
            }
        }
        Ok(())
    }
}

/// Consume a complete invoice.xml body after the host authenticates the IPC session.
/// A rejected invoice produces a report. A failure to evaluate produces an incomplete error.
pub fn validate<'a>(
    request: Request<'a>,
    body: &[u8],
    meta: InvoiceMeta<'_>,
    host_grant: u64,
    f: &mut Fuel,
) -> Result<Report<'a>> {
    let d = request.descriptor;
    if body.len() as u64 > d.ipc.body_grant(host_grant)? {
        return Err(weavon_companion_ipc::Error::BodyLimit.into());
    }
    let cap = usize::try_from(d.ipc.declared_closure_bytes).map_err(|_| Error::Mismatch)?;
    let payload = verify_invoice_xml(
        body,
        meta,
        d.ipc,
        RecordLimits {
            max_record: cap,
            max_suffix: cap,
        },
        f,
    )?;
    let binding = request.bind(payload.xml, f)?;
    let doc = Doc::parse(payload.xml, f)?;
    inspect(&doc, "", &payload, f)?;
    let xmp = request.xmp.map(|bytes| Doc::parse(bytes, f)).transpose()?;
    if let Some(x) = &xmp {
        inspect(x, "", &payload, f)?
    }
    let mut out = Findings {
        doc: &doc,
        stage: 0,
        items: BoundedVec::new(),
    };
    binding::profile(d, xmp.as_ref(), &mut out, f)?;
    let mut outcomes = BoundedVec::new();
    for (i, &stage) in d.stages.iter().enumerate() {
        let files = Closure::load(&payload, stage.member(), f)?;
        let before = if i == 0 { 0 } else { out.items.len() };
        out.stage = i;
        match stage {
            Stage::Xsd(_) => xsd::validate(&files, &mut out, f)?,
            Stage::Schematron { phase, .. } => {
                if outcomes.first() == Some(&StageOutcome::Failed) {
                    outcomes.push(StageOutcome::PrerequisiteFailed, f)?;
                    continue;
                }
                schematron::validate(&files, phase, d, &mut out, f)?;
            }
        }
        outcomes.push(
            if out.items[before..]
                .iter()
                .any(|x| x.severity == Severity::Error)
            {
                StageOutcome::Failed
            } else {
                StageOutcome::Passed
            },
            f,
        )?;
    }
    Ok(Report {
        binding,
        findings: out.items.into_vec(),
        outcomes: outcomes.into_vec(),
    })
}
