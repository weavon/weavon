use crate::{
    Descriptor, Error, Findings, Result, Severity, Stage, Syntax,
    descriptor::{CBC, CII, RAM},
    xml::Doc,
};
use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
};

#[derive(Clone, Copy, Debug)]
/// Host inputs independent of the invoice.xml job. A hybrid supplies both the original
/// container and the XMP packet extracted from it.
pub struct Request<'a> {
    pub descriptor: Descriptor<'a>,
    pub policy_date: &'a str,
    pub outer: Option<&'a [u8]>,
    pub xmp: Option<&'a [u8]>,
    pub engine_build: Digest32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundValidation<'a> {
    pub outer_sha256: Digest32,
    pub xml_sha256: Digest32,
    pub declared_profile: &'a str,
    pub policy_date: &'a str,
    pub edition_id: &'a str,
    pub closure_sha256: Digest32,
    pub engine_build: Digest32,
    pub stages: &'a [Stage<'a>],
    pub scenario: &'a str,
    pub syntax: Syntax,
    pub xmp_sha256: Option<Digest32>,
}
fn digest(bytes: &[u8], f: &mut Fuel) -> Result<Digest32> {
    f.step(bytes.len())?;
    Ok(Sha256::digest(bytes))
}
impl<'a> Request<'a> {
    pub fn bind(self, xml: &[u8], f: &mut Fuel) -> Result<BoundValidation<'a>> {
        let d = self.descriptor;
        f.step(d.stages.len())?;
        d.check(self.policy_date)?;
        if self.outer.is_some() != self.xmp.is_some() && d.syntax == Syntax::CiiD25A1 {
            return Err(Error::Mismatch);
        }
        let xml_sha256 = digest(xml, f)?;
        Ok(BoundValidation {
            outer_sha256: self
                .outer
                .map(|b| digest(b, f))
                .transpose()?
                .unwrap_or(xml_sha256),
            xml_sha256,
            declared_profile: d.edition.profile(),
            policy_date: self.policy_date,
            edition_id: d.edition.metadata().id,
            closure_sha256: d.ipc.closure_sha256,
            engine_build: self.engine_build,
            stages: d.stages,
            scenario: d.ipc.scenario,
            syntax: d.syntax,
            xmp_sha256: self.xmp.map(|b| digest(b, f)).transpose()?,
        })
    }
}
impl BoundValidation<'_> {
    /// Derive every expected field from the host inputs and the original XML bytes.
    pub fn verify(&self, expected: Request<'_>, xml: &[u8], f: &mut Fuel) -> Result<()> {
        if *self != expected.bind(xml, f)? {
            return Err(Error::Mismatch);
        }
        Ok(())
    }
}

fn level(uri: &str) -> bool {
    matches!(
        uri,
        "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#"
            | "urn:zugferd:pdfa:CrossIndustryDocument:invoice:2p0#"
            | "urn:ferd:pdfa:CrossIndustryDocument:invoice:1p0#"
            | "urn:zugferd:pdfa:CrossIndustryDocument:invoice:2p1#"
    )
}
pub(crate) fn profile(
    d: Descriptor<'_>,
    xmp: Option<&Doc>,
    out: &mut Findings<'_>,
    f: &mut Fuel,
) -> Result<()> {
    let doc = out.doc;
    let (uri, name) = d.syntax.root();
    if !doc.root().is(uri, name) {
        return Err(Error::Mismatch);
    }
    let mut guideline = None;
    for (i, n) in doc.nodes.iter().enumerate() {
        f.step(1)?;
        let p = &doc[n.parent];
        let is_profile = !n.attribute
            && ((n.is(RAM, "ID")
                && p.is(RAM, "GuidelineSpecifiedDocumentContextParameter")
                && doc[p.parent].is(CII, "ExchangedDocumentContext")
                && doc[p.parent].parent == 1)
                || (n.is(CBC, "CustomizationID") && n.parent == 1));
        if is_profile && (guideline.replace(i).is_some() || !n.children.is_empty()) {
            return Err(Error::Mismatch);
        }
    }
    let mut mismatch = guideline.is_none_or(|i| doc.text(i).trim() != d.edition.guideline());
    if let Some(meta) = xmp {
        let mut found = false;
        for (i, n) in meta.nodes.iter().enumerate() {
            f.step(1)?;
            if n.local() == "ConformanceLevel" && level(&n.uri) {
                mismatch |=
                    found || !n.children.is_empty() || meta.text(i).trim() != d.edition.profile();
                found = true;
            }
        }
        mismatch |= !found;
    }
    if mismatch {
        if d.syntax != Syntax::CiiD25A1 && xmp.is_none() {
            return Err(Error::Mismatch);
        }
        out.emit(
            guideline.unwrap_or(1),
            "FX-PROFILE-MISMATCH",
            "The declared profile and invoice metadata disagree.",
            Severity::Error,
            f,
        )?;
    }
    Ok(())
}
