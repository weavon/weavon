mod executed;
mod pages;
mod proof;
mod reading;
use crate::{
    Digest32, Error, Fuel, Result, Sha256, charge,
    html::{Projection, Settings, project},
    quote, scoped,
    tap::{Converged, TapOff},
};
pub use pages::{PdfMark, PdfPage, PdfReader};
pub use proof::{EvidenceFile, POLICY};
use std::collections::BTreeMap;
use weavon_proof_check::wire::CoverageUnit;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub digest: Digest32,
    pub byte_size: u64,
}

impl Pin {
    fn of(bytes: &[u8], f: &mut Fuel) -> Result<Self> {
        f.step(bytes.len())?;
        Ok(Self {
            digest: Sha256::digest(bytes),
            byte_size: bytes.len() as u64,
        })
    }
}

/// The size and digest of each published file. `images` has one entry for each
/// path that the HTML loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultManifest {
    pub pdf: Pin,
    pub html: Pin,
    pub mathml: Pin,
    pub placements: Pin,
    pub map: Pin,
    pub page_diff: Pin,
    pub execution: Pin,
    pub sources: Pin,
    pub policy: Pin,
    pub images: BTreeMap<String, Pin>,
}

impl ResultManifest {
    /// Canonical JSON with sorted keys and no white space.
    pub fn bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        charge(f, 1, 4096)?;
        let pin = |pin: &Pin| {
            format!(
                "{{\"byte_size\":{},\"digest_sha256\":\"{:x}\"}}",
                pin.byte_size, pin.digest
            )
        };
        let mut out = format!(
            "{{\"execution\":{},\"html\":{},\"images\":{{",
            pin(&self.execution),
            pin(&self.html)
        );
        for (n, (path, image)) in self.images.iter().enumerate() {
            charge(f, 1, 512)?;
            if n > 0 {
                out.push(',');
            }
            quote(&mut out, path, f)?;
            out.push(':');
            out.push_str(&pin(image));
        }
        out.push('}');
        for (name, value) in [
            ("map", &self.map),
            ("mathml", &self.mathml),
            ("page_diff", &self.page_diff),
            ("pdf", &self.pdf),
            ("placements", &self.placements),
            ("policy", &self.policy),
            ("sources", &self.sources),
        ] {
            out.push_str(&format!(",\"{name}\":{}", pin(value)));
        }
        out.push('}');
        Ok(out.into_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub projection: Projection,
    pub manifest: ResultManifest,
    pub words: Vec<u8>,
    pub formulas: Vec<u8>,
    pub page_diff: String,
    pub owner_inventory: Vec<u8>,
    pub word_population: Vec<u8>,
    pub formula_population: Vec<u8>,
    /// The bytes of [`Converged::execution`].
    pub execution: Vec<u8>,
    /// The bytes of [`Converged::sources`].
    pub sources: Vec<u8>,
}

impl Pair {
    /// Each file that the two certificates name by digest. A resolver for
    /// `weavon_proof_check::coverage::credit` needs no other file.
    pub fn evidence(&self, f: &mut Fuel) -> Result<Vec<EvidenceFile>> {
        let manifest = self.manifest.bytes(f)?;
        proof::evidence(
            &proof::Files {
                execution: &self.execution,
                sources: &self.sources,
                diff: self.page_diff.as_bytes(),
                output: &manifest,
            },
            [
                (CoverageUnit::Word, &self.word_population),
                (CoverageUnit::Formula, &self.formula_population),
            ],
            f,
        )
    }
}

/// Projects the run, checks both outputs and issues the two certificates.
///
/// `off` comes from [`tap_off`](crate::tap::tap_off) for the same run.
pub fn publish<'a>(
    run: &Converged,
    settings: impl Into<Settings<'a>>,
    off: &TapOff,
    reader: &mut dyn PdfReader,
    f: &mut Fuel,
) -> Result<Pair> {
    let settings = settings.into();
    scoped(f, |f| {
        if !off.belongs_to(run) {
            return Err(Error::Drift);
        }
        let projection = project(run, settings, f)?;
        let inv = executed::inventory(run, f)?;
        let observed = reading::read_html(&projection, &inv, settings.speech, f)?;
        let (page_diff, owner_inventory) =
            pages::compare(run, &inv, &observed.lines, settings.speech, off, reader, f)?;
        let mut images = BTreeMap::new();
        for image in inv.images.values() {
            charge(f, image.path.len(), 8)?;
            images.insert(
                image.path.clone(),
                Pin {
                    digest: image.digest,
                    byte_size: image.byte_size,
                },
            );
        }
        let manifest = ResultManifest {
            pdf: Pin::of(&run.pdf, f)?,
            html: Pin::of(projection.html.as_bytes(), f)?,
            mathml: Pin::of(&projection.catalog_bytes(f)?, f)?,
            placements: Pin::of(&projection.map.placement_bytes(f)?, f)?,
            map: Pin::of(&projection.map.bytes(f)?, f)?,
            page_diff: Pin::of(page_diff.as_bytes(), f)?,
            execution: Pin::of(&run.execution, f)?,
            sources: Pin::of(&run.sources, f)?,
            policy: Pin::of(POLICY, f)?,
            images,
        };
        let output = manifest.bytes(f)?;
        let certify = |unit, observed: &[u64], f: &mut Fuel| {
            let files = proof::Files {
                execution: &run.execution,
                sources: &run.sources,
                diff: page_diff.as_bytes(),
                output: &output,
            };
            proof::certify(&files, &inv, run.passes(), unit, observed, f)
        };
        let (words, word_population) = certify(CoverageUnit::Word, &observed.words, f)?;
        let (formulas, formula_population) = certify(CoverageUnit::Formula, &observed.formulas, f)?;
        charge(f, run.execution.len().saturating_add(run.sources.len()), 1)?;
        Ok(Pair {
            execution: run.execution.clone(),
            sources: run.sources.clone(),
            projection,
            manifest,
            words,
            formulas,
            page_diff,
            owner_inventory,
            word_population,
            formula_population,
        })
    })
}

/// Publishes the run again and compares each output with the given pair.
pub fn verify<'a>(
    run: &Converged,
    settings: impl Into<Settings<'a>>,
    off: &TapOff,
    reader: &mut dyn PdfReader,
    pair: &Pair,
    f: &mut Fuel,
) -> Result<()> {
    let expected = publish(run, settings, off, reader, f)?;
    for n in [
        expected.projection.html.len(),
        expected.page_diff.len(),
        expected.words.len(),
        expected.formulas.len(),
    ] {
        f.step(n)?;
    }
    if &expected != pair {
        return Err(Error::Alignment);
    }
    Ok(())
}
