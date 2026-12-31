#![no_std]
#![forbid(unsafe_code)]

//! Validate one invoice against an authenticated, in-memory rule closure.
//! The host supplies the signed descriptor, verified engine identity and policy date.
//! Check [Report::verify] against those inputs before accepting an upstream report.

extern crate alloc;

use alloc::string::String;
use weavon_base::{BoundedVec, BudgetError, Fuel};
use weavon_companion_ipc::Error as IpcError;
mod binding;
mod decimal;
pub mod descriptor;
mod regex;
mod schematron;
mod validate;
mod xml;
mod xpath;
mod xsd;

pub use binding::{BoundValidation, Request};
pub use descriptor::{Descriptor, Edition, Profile, Stage, Syntax};
pub use validate::{Report, StageOutcome, validate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    UnsafeXml,
    Budget(BudgetError),
    Ipc(IpcError),
    Mismatch,
    Schema,
    Schematron,
    XPath,
    Arithmetic,
}
pub type Result<T> = core::result::Result<T, Error>;

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<IpcError> for Error {
    fn from(e: IpcError) -> Self {
        Self::Ipc(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Accepted,
    Rejected,
    Incomplete,
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnsafeXml
            | Self::Budget(_)
            | Self::Ipc(IpcError::BodyLimit | IpcError::InvalidName | IpcError::Budget(_)) => {
                "E_XML_UNSAFE"
            }
            Self::Ipc(_) | Self::Mismatch => "E_FOR_UPSTREAM_MISMATCH",
            Self::Schema => "E_XSD",
            Self::Schematron => "E_SCHEMATRON",
            Self::XPath => "E_XPATH",
            Self::Arithmetic => "E_DECIMAL",
        }
    }
    pub fn disposition(self) -> Disposition {
        Disposition::Incomplete
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub stage: usize,
    pub rule_id: String,
    pub message: String,
    pub severity: Severity,
    pub location: String,
}

fn copy(s: &str, f: &mut Fuel) -> Result<String> {
    f.step(s.len())?;
    f.reserve(s.len())?;
    let mut out = String::new();
    out.try_reserve_exact(s.len())
        .map_err(|_| BudgetError::BytesExhausted)?;
    out.push_str(s);
    Ok(out)
}

fn nested<T>(f: &mut Fuel, run: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    if f.depth() >= 48 {
        return Err(BudgetError::DepthExceeded.into());
    }
    f.step(1)?;
    f.enter()?;
    let r = run(f);
    f.leave()?;
    r
}

struct Findings<'a> {
    doc: &'a xml::Doc,
    stage: usize,
    items: BoundedVec<Finding>,
}
impl Findings<'_> {
    fn emit(
        &mut self,
        id: usize,
        rule: &str,
        message: &str,
        severity: Severity,
        f: &mut Fuel,
    ) -> Result<()> {
        self.items.push(
            Finding {
                stage: self.stage,
                rule_id: copy(rule, f)?,
                message: copy(message, f)?,
                severity,
                location: self.doc.path(id, f)?,
            },
            f,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_base::hash::Sha256;
    use weavon_companion_ipc::records::InvoiceDescriptor;
    #[test]
    fn xml_faults_are_unsafe() {
        for bad in [
            "<!DOCTYPE x><x/>",
            "<!ENTITY x 'y'><x/>",
            "<!DOCTYPE x [<!ENTITY % x SYSTEM 'file:///a'>%x;]><x/>",
            "<!DOCTYPE x [<!ENTITY a 'xx'><!ENTITY b '&a;&a;'>]><x>&b;</x>",
            "<x>&external;</x>",
            "<x a='1' a='2'/>",
            "<x xmlns:a='x' xmlns:b='x' a:i='1' b:i='1'/>",
            "<x></y>",
            "<x><u:b/></x>",
            "<x xmlns:xml='y'/>",
            "<x><y:1/></x>",
        ] {
            assert_eq!(
                xml::Doc::parse(bad.as_bytes(), &mut Fuel::new(100000, 100000, 16))
                    .err()
                    .map(Error::code),
                Some("E_XML_UNSAFE"),
                "{bad}"
            );
        }
        for (data, mut f) in [
            (b"<x>\xff</x>".as_slice(), Fuel::new(10000, 10000, 2)),
            (b"<x><y/></x>", Fuel::new(10000, 10000, 1)),
            (b"<x/>", Fuel::new(1, 10000, 2)),
            (b"<x/>", Fuel::new(10000, 1, 2)),
        ] {
            assert_eq!(
                xml::Doc::parse(data, &mut f).err().map(Error::code),
                Some("E_XML_UNSAFE")
            );
        }
    }

    #[test]
    fn verify_recomputes_every_pin() -> Result<()> {
        let mut f = Fuel::new(100000, 100000, 16);
        let descriptor = Descriptor {
            ipc: InvoiceDescriptor {
                scenario: "FX-1",
                declared_closure_bytes: 123,
                closure_sha256: Sha256::digest(b"manifest"),
            },
            edition: Edition::FacturX(Profile::Basic),
            syntax: Syntax::CiiD25A1,
            stages: &[
                Stage::Xsd("x"),
                Stage::Schematron {
                    member: "s",
                    phase: "main",
                },
                Stage::Schematron {
                    member: "s",
                    phase: "extra",
                },
            ],
        };
        let r = Request {
            descriptor,
            policy_date: "2027-01-04",
            outer: Some(b"pdf"),
            xmp: Some(b"xmp"),
            engine_build: Sha256::digest(b"engine"),
        };
        let valid = r.bind(b"xml", &mut f)?;
        valid.verify(r, b"xml", &mut f)?;
        let other = Sha256::digest(b"other");
        for b in [
            BoundValidation {
                outer_sha256: other,
                ..valid
            },
            BoundValidation {
                xml_sha256: other,
                ..valid
            },
            BoundValidation {
                declared_profile: "EXTENDED",
                ..valid
            },
            BoundValidation {
                policy_date: "2027-01-05",
                ..valid
            },
            BoundValidation {
                edition_id: "old",
                ..valid
            },
            BoundValidation {
                closure_sha256: other,
                ..valid
            },
            BoundValidation {
                engine_build: other,
                ..valid
            },
            BoundValidation {
                stages: &[valid.stages[0], valid.stages[2], valid.stages[1]],
                ..valid
            },
            BoundValidation {
                stages: &valid.stages[..2],
                ..valid
            },
            BoundValidation {
                scenario: "FX-2",
                ..valid
            },
            BoundValidation {
                syntax: Syntax::CiiD16B,
                ..valid
            },
            BoundValidation {
                xmp_sha256: None,
                ..valid
            },
        ] {
            let e = b.verify(r, b"xml", &mut f).err().ok_or(Error::Schema)?;
            assert_eq!(
                (e.code(), e.disposition()),
                ("E_FOR_UPSTREAM_MISMATCH", Disposition::Incomplete)
            );
        }
        assert_eq!(valid.verify(r, b"other", &mut f), Err(Error::Mismatch));
        for policy_date in ["2026-12-08", "2027-01-03", "2027-02-29"] {
            assert_eq!(
                Request { policy_date, ..r }.bind(b"xml", &mut f),
                Err(Error::Mismatch)
            )
        }
        let raw = Request {
            outer: None,
            xmp: None,
            ..r
        }
        .bind(b"xml", &mut f)?;
        assert_eq!(raw.outer_sha256, raw.xml_sha256);
        Ok(())
    }
}
