#![forbid(unsafe_code)]
//! Produce and replay RFC 7 v1.1 glyph mapping evidence from PDF drawing operations.
mod certificate;
mod dispatch;
mod font;
mod optics;
mod pdf;
mod raster;
mod type1;
#[path = "../../wire.rs"]
mod wire;
use font::Drawing;
use std::{collections::BTreeMap, rc::Rc};
use weavon_base::{
    Fuel,
    hash::{Digest32 as D, Sha256},
    json::JsonRef as J,
};
use weavon_proof_check::{self as proof, glyph};
use wire::*;
pub use wire::{Error, Result, serve};

const PEER: &str = "proof";
const MAX_BODY: usize = 256 << 20;
const MAX_BYTES: u64 = 2 << 30;
const PROFILE: &str = "pdf.glyph-v1";
impl From<proof::Error> for Error {
    fn from(e: proof::Error) -> Self {
        if matches!(e, proof::Error::Budget(_)) {
            Self::Limit
        } else {
            Self::Invalid
        }
    }
}

#[derive(PartialEq)]
struct Occurrence {
    code: u16,
    width: usize,
    text: Rc<str>,
    leader: bool,
    drawing: Drawing,
}
#[derive(Default)]
struct Observation {
    shown: Vec<Rc<Occurrence>>,
    outlines: BTreeMap<D, Rc<str>>,
}
impl Observation {
    fn inventory(&self, f: &mut Fuel) -> Result<String> {
        let mut s = String::with_capacity(2 + self.shown.len() * 52);
        s.push('[');
        for (i, o) in self.shown.iter().enumerate() {
            if i > 0 {
                s.push(',')
            }
            s.push_str(&format!(
                r#"{{"code":"{:0digits$x}","occurrence_id":"g{i}","text":{}}}"#,
                o.code,
                quote(&o.text),
                digits = o.width * 2
            ));
            if s.len() > 32 << 20 {
                return Err(Error::Limit);
            }
        }
        s.push(']');
        f.reserve(s.len())?;
        Ok(s)
    }
}

struct Reference<'a> {
    id: &'a str,
    text: &'a str,
    class: &'a str,
    family: &'a str,
    outline: &'a str,
}
struct Catalog<'a> {
    rows: Vec<Reference<'a>>,
    manifest: String,
    policy: &'a str,
}
impl<'a> Catalog<'a> {
    fn load(config: J<'a>, f: &mut Fuel) -> Result<Self> {
        let policy = string(config, "normalization")?;
        let mut manifest = String::from("[");
        let mut rows = Vec::new();
        for row in items(field(config, "references")?)? {
            shape(row, 5)?;
            let r = Reference {
                id: string(row, "reference_id")?,
                text: string(row, "text")?,
                class: string(row, "class")?,
                family: string(row, "family")?,
                outline: string(row, "outline")?,
            };
            if !rows.is_empty() {
                manifest.push(',')
            }
            manifest.push_str(&format!(
                r#"{{"class":{},"family":{},"outline_sha256":"{}","reference_id":{},"text":{}}}"#,
                quote(r.class),
                quote(r.family),
                sha(r.outline),
                quote(r.id),
                quote(r.text)
            ));
            rows.push(r);
        }
        check(!rows.is_empty() && rows.len() <= 4096)?;
        manifest.push(']');
        f.reserve(manifest.len())?;
        let catalog = Self {
            rows,
            manifest,
            policy,
        };
        let validation = optics::evidence(
            b"",
            &Observation::default(),
            "[]",
            &catalog,
            &optics::Rows::new(),
            f,
        )?;
        check(glyph::tally(validation.as_bytes(), catalog.files("[]"), f)? == (0, 0))?;
        Ok(catalog)
    }
    fn files<'b>(&'b self, inventory: &'b str) -> glyph::Files<'b> {
        glyph::Files {
            inventory: inventory.as_bytes(),
            references: self.manifest.as_bytes(),
            normalization: self.policy.as_bytes(),
        }
    }
}

fn sha(s: &str) -> D {
    Sha256::digest(s.as_bytes())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Bundle {
    pub certificate: String,
    pub evidence: String,
    pub inventory: String,
    pub findings: String,
}
impl Bundle {
    pub fn encode(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(self.length()?);
        self.write_to(&mut bytes, f)?;
        Ok(bytes)
    }
    fn length(&self) -> Result<usize> {
        let n = self.certificate.len()
            + self.evidence.len()
            + self.inventory.len()
            + self.findings.len()
            + 64;
        if n > 32 << 20 {
            return Err(Error::Limit);
        }
        Ok(n)
    }
    pub fn write_to(&self, mut out: impl std::io::Write, f: &mut Fuel) -> Result<usize> {
        f.reserve(self.length()?)?;
        let mut bytes = 0;
        for part in [
            "{\"certificate\":",
            &self.certificate,
            ",\"evidence\":",
            &self.evidence,
            ",\"findings\":",
            &self.findings,
            ",\"inventory\":",
            &self.inventory,
            "}",
        ] {
            out.write_all(part.as_bytes())?;
            bytes += part.len();
        }
        Ok(bytes)
    }
}

pub fn pins(config: J<'_>, f: &mut Fuel) -> Result<(D, D)> {
    let c = Catalog::load(config, f)?;
    Ok((sha(c.policy), sha(&c.manifest)))
}

/// Reuse only rows that independent pixel replay has already verified.
/// The cache belongs to a single caller and is invalidated by a catalogue change.
#[derive(Default)]
pub struct Batch {
    manifest: Option<D>,
    verified: optics::Rows,
    recent: std::collections::VecDeque<D>,
}

impl Batch {
    /// Produce one bundle and independently check it against a fresh PDF inventory.
    pub fn check(
        &mut self,
        body: &[u8],
        suffix: u64,
        config: J<'_>,
        f: &mut Fuel,
    ) -> Result<Bundle> {
        let catalog = Catalog::load(config, f)?;
        let digest = sha(&catalog.manifest);
        if self.manifest != Some(digest) {
            self.verified.clear();
            self.recent.clear();
            self.manifest = Some(digest);
        }
        let (source, observed) = pdf::read(body, suffix, config, f)?;
        let rows = optics::measure(&observed, &catalog, &self.verified, f)?;
        let (_, reread) = pdf::read(body, suffix, config, f)?;
        check(observed.shown == reread.shown)?;
        drop(observed);
        let bundle = render(source, &reread, &catalog, &rows, Some(&self.verified), f)?;
        let cap = (6 << 20) / (catalog.rows.len() * 8 + 128);
        self.recent.retain(|k| !rows.contains_key(k));
        for (key, row) in rows {
            if self.recent.len() >= cap
                && let Some(old) = self.recent.pop_front()
            {
                self.verified.remove(&old);
            }
            self.recent.push_back(key);
            self.verified.insert(key, row);
        }
        Ok(bundle)
    }
}

fn render(
    source: &[u8],
    observed: &Observation,
    catalog: &Catalog<'_>,
    rows: &optics::Rows,
    verified: Option<&optics::Rows>,
    f: &mut Fuel,
) -> Result<Bundle> {
    let mut decisions = optics::Decisions::new();
    let (findings, covered) = optics::findings(observed, catalog, rows, &mut decisions, f)?;
    let direct = observed.outlines.len() * catalog.rows.len() <= 12000
        && observed.shown.len() <= 1024
        && verified.is_some_and(optics::Rows::is_empty);
    if let Some(previous) = verified
        && !direct
        && !observed.outlines.is_empty()
    {
        certificate::check_rows(source, catalog, observed, rows, previous, &decisions, f)?;
    }
    drop(decisions);
    let inventory = observed.inventory(f)?;
    let evidence = optics::evidence(source, observed, &inventory, catalog, rows, f)?;
    let counts = (covered, observed.shown.len() as u64);
    let certificate = certificate::encode(source, catalog, &inventory, &evidence, counts, f)?;
    let bundle = Bundle {
        certificate,
        evidence,
        inventory,
        findings,
    };
    if direct {
        certificate::credit(source, catalog, observed, &bundle, f)?;
    }
    Ok(bundle)
}

pub fn produce(body: &[u8], suffix: u64, config: J<'_>, f: &mut Fuel) -> Result<Bundle> {
    let catalog = Catalog::load(config, f)?;
    let (source, observed) = pdf::read(body, suffix, config, f)?;
    let rows = optics::measure(&observed, &catalog, &optics::Rows::new(), f)?;
    render(source, &observed, &catalog, &rows, None, f)
}

/// Read the source again and check the complete canonical bundle, including findings.
pub fn replay(
    body: &[u8],
    suffix: u64,
    config: J<'_>,
    bundle: &Bundle,
    f: &mut Fuel,
) -> Result<()> {
    check(Batch::default().check(body, suffix, config, f)? == *bundle)
}
