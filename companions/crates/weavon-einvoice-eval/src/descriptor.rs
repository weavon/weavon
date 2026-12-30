use crate::{
    Error, Result, Severity, copy,
    xml::{Doc, El, SCH, XS, XSI, space},
};
use alloc::string::String;
use weavon_base::{BoundedVec, Fuel};
use weavon_companion_ipc::records::{InvoiceDescriptor, InvoiceXml};

pub const CII: &str = "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100";
pub const RAM: &str =
    "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100";
pub const UBL: &str = "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2";
pub const CREDIT: &str = "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2";
pub const CBC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2";
pub const XR_GUIDELINE: &str =
    "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Minimum,
    BasicWl,
    Basic,
    En16931,
    Extended,
}
impl Profile {
    pub const ALL: [Self; 5] = [
        Self::Minimum,
        Self::BasicWl,
        Self::Basic,
        Self::En16931,
        Self::Extended,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Minimum => "MINIMUM",
            Self::BasicWl => "BASIC WL",
            Self::Basic => "BASIC",
            Self::En16931 => "EN 16931",
            Self::Extended => "EXTENDED",
        }
    }
    pub const fn guideline(self) -> &'static str {
        match self {
            Self::Minimum => "urn:factur-x.eu:1p0:minimum",
            Self::BasicWl => "urn:factur-x.eu:1p0:basicwl",
            Self::Basic => "urn:cen.eu:en16931:2017#compliant#urn:factur-x.eu:1p0:basic",
            Self::En16931 => "urn:cen.eu:en16931:2017",
            Self::Extended => "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    UblInvoice,
    UblCreditNote,
    CiiD16B,
    CiiD25A1,
}
impl Syntax {
    pub fn root(self) -> (&'static str, &'static str) {
        match self {
            Self::UblInvoice => (UBL, "Invoice"),
            Self::UblCreditNote => (CREDIT, "CreditNote"),
            Self::CiiD16B | Self::CiiD25A1 => (CII, "CrossIndustryInvoice"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Cen,
    XRechnung,
    FacturX(Profile),
    Zugferd(Profile),
}
#[derive(Debug, Clone, Copy)]
pub struct Metadata {
    pub id: &'static str,
    pub publisher_url: &'static str,
    pub published_date: &'static str,
    pub applies_from: &'static str,
    pub cen_version: Option<&'static str>,
    pub rules: Option<&'static str>,
    pub oracle: Option<&'static str>,
    pub notice: &'static str,
}
impl Edition {
    pub fn metadata(self) -> Metadata {
        match self {
            Self::Cen => Metadata {
                id: "EN16931-1.3.17",
                publisher_url: "https://github.com/ConnectingEurope/eInvoicing-EN16931/releases/tag/validation-1.3.17",
                published_date: "2026-10-12",
                applies_from: "2026-10-12",
                cen_version: Some("1.3.17"),
                rules: None,
                oracle: None,
                notice: "EUPL-1.2",
            },
            Self::XRechnung => Metadata {
                id: "XRechnung-3.0.2/KoSIT-2026-08-31",
                publisher_url: "https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/tag/v2026-08-31",
                published_date: "2026-08-31",
                applies_from: "2026-08-31",
                cen_version: Some("1.3.16"),
                rules: Some("xrechnung-schematron 2.6.0"),
                oracle: Some("KoSIT 1.6.3"),
                notice: "Check each member",
            },
            Self::FacturX(_) | Self::Zugferd(_) => {
                let (id, publisher_url) = if matches!(self, Self::FacturX(_)) {
                    (
                        "Factur-X-1.10",
                        "https://fnfe-mpe.org/factur-x/factur-x_en/",
                    )
                } else {
                    (
                        "ZUGFeRD-2.6",
                        "https://www.ferd-net.de/en/downloads/publications/details/zugferd-26-english",
                    )
                };
                Metadata {
                    id,
                    publisher_url,
                    published_date: "2026-12-08",
                    applies_from: "2027-01-04",
                    cen_version: None,
                    rules: None,
                    oracle: None,
                    notice: "Check each member",
                }
            }
        }
    }
    pub fn supports(self, syntax: Syntax) -> bool {
        match self {
            Self::Cen | Self::XRechnung => matches!(
                syntax,
                Syntax::CiiD16B | Syntax::UblInvoice | Syntax::UblCreditNote
            ),
            Self::FacturX(_) | Self::Zugferd(_) => syntax == Syntax::CiiD25A1,
        }
    }
    pub fn profile(self) -> &'static str {
        match self {
            Self::Cen => "EN 16931",
            Self::XRechnung => "XRECHNUNG",
            Self::FacturX(p) | Self::Zugferd(p) => p.label(),
        }
    }
    pub fn guideline(self) -> &'static str {
        match self {
            Self::Cen => Profile::En16931.guideline(),
            Self::XRechnung => XR_GUIDELINE,
            Self::FacturX(p) | Self::Zugferd(p) => p.guideline(),
        }
    }
}
pub const KOSIT_CII_OVERRIDES: [(&str, Severity); 4] = [
    ("CII-SR-465", Severity::Error),
    ("CII-SR-466", Severity::Error),
    ("CII-SR-475", Severity::Info),
    ("CII-SR-476", Severity::Info),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage<'a> {
    Xsd(&'a str),
    Schematron { member: &'a str, phase: &'a str },
}
impl<'a> Stage<'a> {
    pub fn member(self) -> &'a str {
        match self {
            Self::Xsd(m) | Self::Schematron { member: m, .. } => m,
        }
    }
}
#[derive(Clone, Copy, Debug)]
/// A verified scenario selects one XSD entry followed by one or more rule phases.
/// Member names are relative to the root of the authenticated manifest.
pub struct Descriptor<'a> {
    pub ipc: InvoiceDescriptor<'a>,
    pub edition: Edition,
    pub syntax: Syntax,
    pub stages: &'a [Stage<'a>],
}
impl Descriptor<'_> {
    pub fn severity(self, id: &str, original: Severity) -> Severity {
        if self.edition != Edition::XRechnung || self.syntax != Syntax::CiiD16B {
            return original;
        }
        KOSIT_CII_OVERRIDES
            .iter()
            .find(|(name, _)| *name == id)
            .map_or(original, |(_, s)| *s)
    }
    pub(crate) fn check(self, date: &str) -> Result<()> {
        if !self.edition.supports(self.syntax)
            || date.len() != 10
            || !crate::decimal::date(date)
            || date < self.edition.metadata().applies_from
            || self.ipc.scenario.is_empty()
            || !matches!(self.stages, [Stage::Xsd(_), _, ..])
            || self.stages[1..]
                .iter()
                .any(|s| !matches!(s,Stage::Schematron{phase,..} if !phase.is_empty()))
        {
            return Err(Error::Mismatch);
        }
        Ok(())
    }
}

const BAD: Error = Error::UnsafeXml;
fn resolve(base: &str, href: &str, f: &mut Fuel) -> Result<String> {
    if href.is_empty()
        || href.starts_with('/')
        || href.contains(['\\', ':', '%', '?', '#'])
        || href.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(BAD);
    }
    let dir = base.rsplit_once('/').map_or("", |(d, _)| d);
    let mut name = copy(dir, f)?;
    f.step(href.len())?;
    f.reserve(1 + href.len())?;
    name.try_reserve_exact(1 + href.len()).map_err(|_| BAD)?;
    for part in href.split('/') {
        match part {
            "" => return Err(BAD),
            "." => {}
            ".." => {
                if name.is_empty() {
                    return Err(BAD);
                }
                name.truncate(name.rfind('/').unwrap_or(0));
            }
            _ => {
                if !name.is_empty() {
                    name.push('/')
                }
                name.push_str(part)
            }
        }
    }
    if name.is_empty() {
        return Err(BAD);
    }
    Ok(name)
}
fn reference(n: El<'_>) -> Result<Option<&str>> {
    if n.uri == XS && matches!(n.local(), "include" | "import" | "redefine") {
        return Ok(Some(n.attr("schemaLocation").ok_or(BAD)?));
    }
    if n.uri == SCH && matches!(n.local(), "include" | "extends") {
        if n.local() == "extends" && n.attr("rule").is_some() && n.attr("href").is_none() {
            return Ok(None);
        }
        return Ok(Some(n.attr("href").ok_or(BAD)?));
    }
    Ok(None)
}
pub(crate) fn inspect(doc: &Doc, base: &str, payload: &InvoiceXml<'_>, f: &mut Fuel) -> Result<()> {
    for (i, n) in doc.nodes.iter().enumerate() {
        f.step(1 + n.attrs.len())?;
        if let Some(href) = reference(doc.el(i))? {
            payload.member(&resolve(base, href, f)?).ok_or(BAD)?;
        }
        if !n.attribute || n.uri != XSI {
            continue;
        }
        let mut hints = doc.text(i).split(space).filter(|s| !s.is_empty());
        match n.local() {
            "schemaLocation" => {
                let mut found = false;
                while hints.next().is_some() {
                    let path = resolve(base, hints.next().ok_or(BAD)?, f)?;
                    payload.member(&path).ok_or(BAD)?;
                    found = true;
                }
                if !found {
                    return Err(BAD);
                }
            }
            "noNamespaceSchemaLocation" => {
                payload.member(&resolve(base, doc.text(i), f)?).ok_or(BAD)?;
            }
            _ => {}
        }
    }
    Ok(())
}
struct File {
    name: String,
    doc: Doc,
    links: BoundedVec<(usize, usize)>,
}
pub(crate) struct Closure(BoundedVec<File>);
impl Closure {
    pub fn load(payload: &InvoiceXml<'_>, entry: &str, f: &mut Fuel) -> Result<Self> {
        let mut files = Self(BoundedVec::new());
        files.add(payload, resolve("", entry, f)?, f)?;
        Ok(files)
    }
    fn add(&mut self, payload: &InvoiceXml<'_>, name: String, f: &mut Fuel) -> Result<usize> {
        f.step(self.0.len().saturating_mul(1 + name.len()))?;
        if let Some(i) = self.0.iter().position(|file| file.name == name) {
            return Ok(i);
        }
        let doc = Doc::parse(payload.member(&name).ok_or(BAD)?, f)?;
        inspect(&doc, &name, payload, f)?;
        let id = self.0.len();
        self.0.push(
            File {
                name,
                doc,
                links: BoundedVec::new(),
            },
            f,
        )?;
        for i in 1..self.0[id].doc.nodes.len() {
            let file = &self.0[id];
            if let Some(href) = reference(file.doc.el(i))? {
                let path = resolve(&file.name, href, f)?;
                let to = crate::nested(f, |f| self.add(payload, path, f))?;
                self.0[id].links.push((i, to), f)?;
            }
        }
        Ok(id)
    }
    pub fn root(&self) -> El<'_> {
        self.0[0].doc.root()
    }
    pub fn roots(&self) -> impl Iterator<Item = El<'_>> {
        self.0.iter().map(|file| file.doc.root())
    }
    pub fn target(&self, n: El<'_>, f: &mut Fuel) -> Result<El<'_>> {
        f.step(self.0.len())?;
        let file = self
            .0
            .iter()
            .find(|file| core::ptr::eq(&file.doc, n.doc))
            .ok_or(BAD)?;
        f.step(file.links.len())?;
        let (_, index) = file.links.iter().find(|(i, _)| *i == n.id).ok_or(BAD)?;
        Ok(self.0[*index].doc.root())
    }
}
