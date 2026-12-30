#![forbid(unsafe_code)]
//! Produce and replay RFC 7 v1.1 glyph mapping evidence from PDF drawing operations.
mod certificate;
mod font;
mod optics;
mod pdf;
mod raster;
mod type1;
#[path = "../../wire.rs"]
mod wire;
use optics::{Match, Row};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{self, Write},
    rc::Rc,
};
use weavon_base::{
    Fuel,
    hash::{Digest32 as D, Sha256},
    json::JsonRef as J,
};
use weavon_proof_check::{self as proof, glyph};
use wire::*;
pub use wire::{Error, Result, serve};

const PEER: &str = "proof";
const CONTINUE_AFTER_FAILURE: bool = true;
const MAX_BODY: u64 = 256 << 20;
const MAX_BYTES: u64 = 2 << 30;
const MAX_OUT: u64 = 32 << 20;
const PROFILE: &str = "pdf.glyph-v1";

/// Without references there is nothing to compare, so the operation stays off.
fn operations(config: Option<J<'_>>) -> Result<Vec<&'static str>> {
    let Some(config) = config else {
        return Ok(Vec::new());
    };
    Catalog::load(config, &mut Fuel::new(64 << 20, 1 << 30, 32))?;
    Ok(vec!["pdf.glyphs"])
}
impl From<proof::Error> for Error {
    fn from(e: proof::Error) -> Self {
        if matches!(e, proof::Error::Budget(_)) {
            Self::Limit
        } else {
            Self::Invalid
        }
    }
}

/// Find the text behind a key in a sorted table of `key`, tab and text.
fn row<'a>(table: &'a str, key: &str) -> Option<&'a str> {
    let (mut low, mut high) = (0, table.len());
    while low < high {
        let middle = &table.as_bytes()[low..(low + high) / 2];
        let start = middle.iter().rposition(|&b| b == b'\n');
        let start = start.map_or(low, |n| low + n + 1);
        let line = table[start..].split('\n').next()?;
        let (name, text) = line.split_once('\t')?;
        match name.cmp(key) {
            std::cmp::Ordering::Equal => return Some(text),
            std::cmp::Ordering::Less => low = start + line.len() + 1,
            std::cmp::Ordering::Greater => high = start,
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Drawing {
    /// The place in [`Observation::outlines`].
    Outline(u32),
    Unavailable(&'static str),
}

/// One distinct way in which the document shows a glyph.
#[derive(Clone, Debug)]
struct Occurrence {
    code: u16,
    width: u8,
    text: Rc<str>,
    leader: bool,
    starts_page: bool,
    vertical: bool,
    /// A layer of a colour glyph whose text `/ActualText` replaces.
    replaced: bool,
    drawing: Drawing,
}

/// What the document shows, without any byte of the document.
#[derive(Default)]
struct Observation {
    kinds: Vec<Occurrence>,
    shown: Vec<u32>,
    outlines: Vec<(D, Rc<str>)>,
}

impl Observation {
    fn occurrences(&self) -> impl Iterator<Item = &Occurrence> {
        self.shown.iter().map(|&kind| &self.kinds[kind as usize])
    }

    /// Two readings of one source agree exactly when their digests do.
    fn digest(&self) -> D {
        let mut hash = Sha256::new();
        for (key, _) in &self.outlines {
            hash.update(key.as_bytes());
        }
        for kind in &self.kinds {
            hash.update(format!("{kind:?}").as_bytes());
        }
        for kind in &self.shown {
            hash.update(&kind.to_le_bytes());
        }
        hash.finalize()
    }

    fn inventory(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(b"[")?;
        for (i, o) in self.occurrences().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            write!(
                out,
                r#"{{"code":"{:0digits$x}","occurrence_id":"g{i}","text":{}}}"#,
                o.code,
                quote(&o.text),
                digits = usize::from(o.width) * 2
            )?;
        }
        out.write_all(b"]")
    }
}

#[derive(Default)]
struct Outlines(BTreeMap<D, (u32, Rc<str>)>);

impl Outlines {
    /// Fonts repeat most outlines, so only a new one needs a search for ink.
    fn add(&mut self, outline: String, f: &mut Fuel) -> Result<Drawing> {
        let next = self.0.len() as u32;
        let key = sha(&outline);
        if let Some((found, _)) = self.0.get(&key) {
            return Ok(Drawing::Outline(*found));
        }
        match raster::Shape::is_visible(outline.as_bytes(), f)? {
            Some(true) => {}
            // A hairline is too thin for the pixels of a comparison.
            Some(false) => return Ok(Drawing::Unavailable("unsupported_program")),
            None => return Ok(Drawing::Unavailable("empty_outline")),
        }
        f.reserve(outline.len() + 64)?;
        self.0.insert(key, (next, outline.into()));
        Ok(Drawing::Outline(next))
    }

    /// Order the outlines by digest, as the evidence lists them.
    fn finish(self, mut kinds: Vec<Occurrence>, shown: Vec<u32>) -> Observation {
        let mut places = vec![0; self.0.len()];
        for (place, (found, _)) in (0..).zip(self.0.values()) {
            places[*found as usize] = place;
        }
        for kind in &mut kinds {
            if let Drawing::Outline(found) = &mut kind.drawing {
                *found = places[*found as usize];
            }
        }
        let outlines = self.0.into_iter().map(|(key, (_, outline))| (key, outline));
        Observation {
            kinds,
            shown,
            outlines: outlines.collect(),
        }
    }
}

#[derive(Clone, Copy)]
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
        let mut rows = Vec::new();
        for row in items(field(config, "references")?)? {
            shape(row, 5)?;
            if rows.len() == 4096 {
                return Err(Error::Invalid);
            }
            rows.push(Reference {
                id: string(row, "reference_id")?,
                text: string(row, "text")?,
                class: string(row, "class")?,
                family: string(row, "family")?,
                outline: string(row, "outline")?,
            });
        }
        check(!rows.is_empty())?;
        let catalog = Self::of(rows, string(config, "normalization")?, f)?;
        let mut empty = Vec::new();
        optics::evidence(
            &mut empty,
            sha(""),
            sha("[]"),
            &Observation::default(),
            &catalog,
            &[],
        )?;
        check(glyph::tally(&empty, catalog.files(b"[]"), f)? == (0, 0))?;
        Ok(catalog)
    }

    fn of(rows: Vec<Reference<'a>>, policy: &'a str, f: &mut Fuel) -> Result<Self> {
        let mut manifest = String::from("[");
        for (i, r) in rows.iter().enumerate() {
            if i > 0 {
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
        }
        manifest.push(']');
        f.reserve(manifest.len())?;
        Ok(Self {
            rows,
            manifest,
            policy,
        })
    }

    fn pins(&self) -> (D, D) {
        (sha(self.policy), sha(&self.manifest))
    }

    fn files<'b>(&'b self, inventory: &'b [u8]) -> glyph::Files<'b> {
        glyph::Files {
            inventory,
            references: self.manifest.as_bytes(),
            normalization: self.policy.as_bytes(),
        }
    }
}

fn sha(s: &str) -> D {
    Sha256::digest(s.as_bytes())
}

/// The digest and the length of a file that nobody needs to hold.
#[derive(Clone, Copy)]
struct Blob {
    digest: D,
    len: u64,
}
impl Blob {
    fn of(bytes: &[u8]) -> Self {
        Self {
            digest: Sha256::digest(bytes),
            len: bytes.len() as u64,
        }
    }
    /// Hash and count what `write` writes, and stop above the output limit.
    fn measure(write: impl FnOnce(&mut Meter) -> io::Result<()>, f: &mut Fuel) -> Result<Self> {
        let mut meter = Meter {
            hash: Sha256::new(),
            len: 0,
        };
        match write(&mut meter) {
            Err(e) if e.kind() == io::ErrorKind::FileTooLarge => return Err(Error::Limit),
            result => result?,
        }
        f.step(meter.len as usize)?;
        Ok(Self {
            digest: meter.hash.finalize(),
            len: meter.len,
        })
    }
}

struct Meter {
    hash: Sha256,
    len: u64,
}
impl Write for Meter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.len += bytes.len() as u64;
        if self.len > MAX_OUT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.hash.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The complete output for one document, in memory.
#[derive(Debug, PartialEq, Eq)]
pub struct Bundle {
    pub certificate: String,
    pub evidence: String,
    pub inventory: String,
    pub findings: String,
}

/// The output for one document. The two large files exist only while they are written.
pub struct Report<'a> {
    catalog: Catalog<'a>,
    observed: Observation,
    rows: Vec<Row>,
    matches: Vec<Match>,
    covered: u64,
    source: Blob,
    inventory: Blob,
    evidence: Blob,
    certificate: String,
    findings: String,
}

impl<'a> Report<'a> {
    fn new(
        source: Blob,
        observed: Observation,
        catalog: Catalog<'a>,
        rows: Vec<Row>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let matches = optics::decide(&observed, &catalog, &rows, f)?;
        let findings = optics::findings(&observed, &matches, f)?;
        let decisive = |&&kind: &&u32| matches[kind as usize] != Match::Abstain;
        let covered = observed.shown.iter().filter(decisive).count() as u64;
        let counts = (covered, observed.shown.len() as u64);
        let inventory = Blob::measure(|out| observed.inventory(out), f)?;
        let evidence = Blob::measure(
            |out| {
                optics::evidence(
                    out,
                    source.digest,
                    inventory.digest,
                    &observed,
                    &catalog,
                    &rows,
                )
            },
            f,
        )?;
        let certificate = certificate::encode(source, &catalog, inventory, evidence, counts, f)?;
        let report = Self {
            catalog,
            observed,
            rows,
            matches,
            covered,
            source,
            inventory,
            evidence,
            certificate,
            findings,
        };
        if report.len() > MAX_OUT {
            return Err(Error::Limit);
        }
        Ok(report)
    }

    /// The exact number of bytes that [`Self::write_to`] writes.
    #[allow(
        clippy::len_without_is_empty,
        reason = "A report always contains the JSON envelope"
    )]
    pub fn len(&self) -> u64 {
        let small = LABELS.concat().len() + self.certificate.len() + self.findings.len();
        small as u64 + self.evidence.len + self.inventory.len
    }

    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        let [certificate, evidence, findings, inventory, end] = LABELS;
        write!(out, "{certificate}{}{evidence}", self.certificate)?;
        self.write_evidence(out)?;
        write!(out, "{findings}{}{inventory}", self.findings)?;
        self.observed.inventory(out)?;
        out.write_all(end.as_bytes())
    }

    fn write_evidence(&self, out: &mut impl Write) -> io::Result<()> {
        let (source, inventory) = (self.source.digest, self.inventory.digest);
        optics::evidence(
            out,
            source,
            inventory,
            &self.observed,
            &self.catalog,
            &self.rows,
        )
    }

    fn bundle(self, f: &mut Fuel) -> Result<Bundle> {
        f.reserve(self.len() as usize)?;
        let mut evidence = Vec::with_capacity(self.evidence.len as usize);
        self.write_evidence(&mut evidence)?;
        let mut inventory = Vec::with_capacity(self.inventory.len as usize);
        self.observed.inventory(&mut inventory)?;
        let text = |bytes| String::from_utf8(bytes).map_err(|_| Error::Invalid);
        Ok(Bundle {
            certificate: self.certificate,
            evidence: text(evidence)?,
            inventory: text(inventory)?,
            findings: self.findings,
        })
    }
}

impl WireOutput for Report<'_> {
    fn byte_len(&self) -> u64 {
        self.len()
    }

    fn write_bytes(&self, out: &mut impl Write) -> io::Result<()> {
        self.write_to(out)
    }
}

const LABELS: [&str; 5] = [
    "{\"certificate\":",
    ",\"evidence\":",
    ",\"findings\":",
    ",\"inventory\":",
    "}",
];

pub fn pins(config: J<'_>, f: &mut Fuel) -> Result<(D, D)> {
    Ok(Catalog::load(config, f)?.pins())
}

/// Reuse only rows that independent pixel replay has already verified.
/// The cache belongs to a single caller and is invalidated by a catalogue change.
#[derive(Default)]
pub struct Batch {
    manifest: Option<D>,
    verified: BTreeMap<D, Row>,
    recent: VecDeque<D>,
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
        self.report(body, suffix, config, f)?.bundle(f)
    }

    /// Like [`Self::check`], but keep neither the body nor the output in memory.
    pub fn report<'a>(
        &mut self,
        body: impl AsRef<[u8]>,
        suffix: u64,
        config: J<'a>,
        f: &mut Fuel,
    ) -> Result<Report<'a>> {
        let catalog = Catalog::load(config, f)?;
        self.run(body, suffix, config, catalog, f)
    }

    fn run<'a>(
        &mut self,
        body: impl AsRef<[u8]>,
        suffix: u64,
        config: J<'a>,
        catalog: Catalog<'a>,
        f: &mut Fuel,
    ) -> Result<Report<'a>> {
        let digest = sha(&catalog.manifest);
        if self.manifest != Some(digest) {
            self.verified.clear();
            self.recent.clear();
            self.manifest = Some(digest);
        }
        let first = pdf::read(body.as_ref(), suffix, config, f)?.1.digest();
        let (source, observed) = pdf::read(body.as_ref(), suffix, config, f)?;
        check(observed.digest() == first)?;
        let source = Blob::of(source);
        let literal = self.verified.is_empty()
            && observed.outlines.len() * catalog.rows.len() <= 12000
            && observed.shown.len() <= 1024;
        // The rest needs the source only for the complete certificate of a small document.
        let body = literal.then_some(body);
        let rows = optics::measure(&observed, &catalog, &self.verified, f)?;
        let report = Report::new(source, observed, catalog, rows, f)?;
        match &body {
            Some(body) => {
                let source = &body.as_ref()[..source.len as usize];
                certificate::check_literal(source, &report, f)?
            }
            None => certificate::check_parts(&report, &self.verified, f)?,
        }
        self.keep(&report);
        Ok(report)
    }

    fn keep(&mut self, report: &Report<'_>) {
        let cap = (6 << 20) / (report.catalog.rows.len() * 8 + 128);
        let outlines = &report.observed.outlines;
        let fresh = |key: &D| outlines.binary_search_by_key(key, |x| x.0).is_err();
        self.recent.retain(fresh);
        for (&(key, _), row) in outlines.iter().zip(&report.rows) {
            if self.recent.len() >= cap
                && let Some(old) = self.recent.pop_front()
            {
                self.verified.remove(&old);
            }
            self.recent.push_back(key);
            self.verified.insert(key, row.clone());
        }
    }
}

pub fn produce(body: &[u8], suffix: u64, config: J<'_>, f: &mut Fuel) -> Result<Bundle> {
    let catalog = Catalog::load(config, f)?;
    let (source, observed) = pdf::read(body, suffix, config, f)?;
    let rows = optics::measure(&observed, &catalog, &BTreeMap::new(), f)?;
    Report::new(Blob::of(source), observed, catalog, rows, f)?.bundle(f)
}

/// Read the source again and check the complete canonical bundle, including findings.
pub fn replay(
    body: &[u8],
    suffix: u64,
    config: J<'_>,
    bundle: &Bundle,
    f: &mut Fuel,
) -> Result<()> {
    let report = Batch::default().report(body, suffix, config, f)?;
    f.step(bundle.evidence.len() + bundle.inventory.len())?;
    check(
        report.certificate == bundle.certificate
            && report.findings == bundle.findings
            && report.evidence.digest == sha(&bundle.evidence)
            && report.inventory.digest == sha(&bundle.inventory),
    )
}

/// Check everything that the header states before the first byte of the body.
fn dispatch<'a>(j: Job<'a, '_>, f: &mut Fuel) -> Result<Report<'a>> {
    check(j.op == "pdf.glyphs")?;
    shape(j.meta, 3)?;
    if j.grant.max_out > MAX_OUT {
        return Err(Error::Limit);
    }
    let suffix = number(j.meta, "transcript_bytes")?;
    check(suffix <= j.body.len as u64)?;
    let config = j.config.ok_or(Error::Unsupported)?;
    let catalog = Catalog::load(config, f)?;
    let claimed = (
        digest(j.meta, "policy_sha256")?,
        digest(j.meta, "references_sha256")?,
    );
    check(catalog.pins() == claimed)?;
    Batch::default().run(
        j.body.read_capped(MAX_BODY as usize)?,
        suffix,
        config,
        catalog,
        f,
    )
}
