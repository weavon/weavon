use super::{Capture, Composite, Meaning, Occurrence, Record, StomachTap};
use crate::origins::{Frame, Interner, Origin, Origins, ResourceInventory};
use crate::{
    Digest32, Error, Files, Fuel, Result, Sha256, bibliography, charge, field, file_hash, path,
    quote, scoped,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct Job {
    pub name: String,
    pub format: Digest32,
    pub fonts: BTreeMap<String, Digest32>,
    pub clock: i64,
    pub files: Files,
    pub resources: ResourceInventory,
    pub max_passes: u32,
    pub operators: BTreeMap<Origin, Composite>,
    pub figure_alts: BTreeMap<Origin, String>,
}

impl Job {
    /// The ID of a job file or a package file, for use in an [`Origin`]. A
    /// definition in [`Job::operators`] needs it before the first pass.
    pub fn file_id(&self, name: &str) -> Option<u32> {
        let mut names = self.files.keys().chain(self.resources.members.keys());
        let at = names.position(|file| file == name)?;
        u32::try_from(at).ok()
    }

    fn pin(&self, f: &mut Fuel) -> Result<Digest32> {
        path(&self.name)?;
        if self.name.contains('/')
            || self.files.is_empty()
            || self.fonts.is_empty()
            || self.format.as_bytes() == &[0; 32]
        {
            return Err(Error::Resource);
        }
        let mut h = Sha256::new();
        field(&mut h, self.name.as_bytes(), f)?;
        field(&mut h, self.format.as_bytes(), f)?;
        field(&mut h, &self.clock.to_be_bytes(), f)?;
        field(&mut h, file_hash(&self.files, f)?.as_bytes(), f)?;
        field(&mut h, self.resources.validate(f)?.as_bytes(), f)?;
        for name in self.files.keys() {
            f.step(512)?;
            path(name)?;
            if self.resources.members.contains_key(name) {
                return Err(Error::Resource);
            }
        }
        for (name, digest) in &self.fonts {
            path(name)?;
            if digest.as_bytes() == &[0; 32] {
                return Err(Error::Resource);
            }
            field(&mut h, name.as_bytes(), f)?;
            field(&mut h, digest.as_bytes(), f)?;
        }
        field(&mut h, b"registry-1", f)?;
        for (o, op) in &self.operators {
            charge(f, 1, 256)?;
            field(&mut h, format!("{o:?} {op:?}").as_bytes(), f)?;
        }
        field(&mut h, b"authorized-alts", f)?;
        for (o, text) in &self.figure_alts {
            charge(f, 1, 256)?;
            field(&mut h, format!("{o:?}").as_bytes(), f)?;
            field(&mut h, text.as_bytes(), f)?;
        }
        Ok(h.finalize())
    }
}

#[derive(Debug, Default)]
pub struct Auxiliary {
    pub files: Files,
    pub labels: Files,
    pub page_refs: Files,
}

impl Auxiliary {
    fn digest(&self, f: &mut Fuel) -> Result<Digest32> {
        let mut hash = Sha256::new();
        for files in [&self.files, &self.labels, &self.page_refs] {
            hash.update(file_hash(files, f)?.as_bytes());
        }
        Ok(hash.finalize())
    }
    /// Replaces `<jobname>.bbl` with the one that BibTeX or Biber would write.
    ///
    /// A supplied file stays in use when the job asks for no bibliography, and
    /// when an input that the generator needs is absent.
    fn regenerate(&mut self, job: &Job, f: &mut Fuel) -> Result<Vec<String>> {
        let key = format!("{}.bbl", job.name);
        for name in self.files.keys() {
            f.step(512)?;
            path(name)?;
            if *name != key && job.files.contains_key(name)
                || job.resources.members.contains_key(name)
            {
                return Err(Error::InvalidPath);
            }
        }
        if job.resources.members.contains_key(&key) {
            return Err(Error::InvalidPath);
        }
        charge(f, 1, 4096)?;
        let supplied = self.files.contains_key(&key) || job.files.contains_key(&key);
        let inputs = bibliography::Inputs {
            written: &self.files,
            given: &job.files,
            resources: &job.resources.members,
        };
        match inputs.generate(&job.name, f) {
            Ok(None) => Ok(Vec::new()),
            Ok(Some(output)) => {
                let mut warnings = output.warnings.into_vec();
                if supplied {
                    warnings.push(format!("The generated {key} replaces the supplied file"));
                }
                self.files.insert(key, output.bbl);
                Ok(warnings)
            }
            Err(e) if supplied && bibliography::lacks_input(&e) => Ok(vec![format!(
                "The supplied {key} stays in use because the job cannot generate one: {e:?}"
            )]),
            Err(e) => Err(e),
        }
    }
}

#[derive(Debug)]
pub struct PassOutput {
    pub pdf: Vec<u8>,
    pub writes: Auxiliary,
}

pub trait TeXPassRunner {
    fn run(&mut self, job: &Job, previous: &Auxiliary, pass: &mut Pass<'_>) -> Result<PassOutput>;
}

pub struct Pass<'a> {
    job: &'a Job,
    capture: Option<Capture<'a>>,
    fuel: &'a mut Fuel,
}

impl Pass<'_> {
    pub fn tapping(&self) -> bool {
        self.capture.is_some()
    }
    pub fn fuel(&mut self) -> &mut Fuel {
        self.fuel
    }
    /// The ID of a file that this pass reads, for use in an [`Origin`]. An
    /// auxiliary file hides a job file with the same name.
    pub fn file_id(&self, name: &str) -> Option<u32> {
        self.capture.as_ref()?.interner.file_id(name)
    }
    pub fn intern(&mut self, frame: Frame) -> Result<u64> {
        let c = self.capture.as_mut().ok_or(Error::Origin)?;
        let result = c.interner.intern(frame, self.fuel);
        if let Err(e) = &result {
            c.failed = Some(e.clone());
        }
        result
    }
}

impl StomachTap for Pass<'_> {
    fn emit(&mut self, event: Meaning<'_>) -> Result<()> {
        let Some(c) = &mut self.capture else {
            return Ok(());
        };
        if let Some(e) = &c.failed {
            return Err(e.clone());
        }
        let result = c.record(event, self.job, self.fuel);
        if let Err(e) = &result {
            c.failed = Some(e.clone());
        }
        result
    }
}

#[derive(Debug)]
pub struct Converged {
    pub(crate) records: Vec<Record>,
    pub(crate) discarded: BTreeSet<u64>,
    pub(crate) origins: Origins,
    pub(crate) placements: Vec<Occurrence>,
    pub(crate) execution: Vec<u8>,
    pub(crate) sources: Vec<u8>,
    pin: Digest32,
    pub(crate) pdf: Vec<u8>,
    pub(crate) auxiliary: Auxiliary,
    pub(crate) passes: u32,
    pub(crate) warnings: Vec<String>,
}
impl Converged {
    pub fn passes(&self) -> u32 {
        self.passes
    }
    pub fn pdf(&self) -> &[u8] {
        &self.pdf
    }
    pub fn auxiliary(&self) -> &Auxiliary {
        &self.auxiliary
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn placements(&self) -> &[Occurrence] {
        &self.placements
    }
    /// The canonical JSON record of the job and its last pass. The certificates
    /// name its digest as the input `execution`.
    pub fn execution(&self) -> &[u8] {
        &self.execution
    }
    /// The canonical JSON list of the job files with their sizes and digests.
    /// The certificates name its digest as the source tree.
    pub fn sources(&self) -> &[u8] {
        &self.sources
    }
}

/// The PDF of a pass that ran with the tap off, under the pins of one converged run.
///
/// Only [`tap_off`] makes this value, so the PDF of the tapped pass cannot take
/// its place.
///
/// ```compile_fail
/// use weavon_tex_semantic::{Fuel, Result, alignment::*, html::Options, tap::Converged};
/// fn tapped_pdf_as_reference(
///     run: &Converged,
///     options: Options<'_>,
///     reader: &mut dyn PdfReader,
///     fuel: &mut Fuel,
/// ) -> Result<Pair> {
///     publish(run, options, run.pdf(), reader, fuel)
/// }
/// ```
///
/// ```
/// use weavon_tex_semantic::{Fuel, Result, alignment::*, html::Options, tap::*};
/// fn separate_pass_as_reference(
///     run: &Converged,
///     options: Options<'_>,
///     off: &TapOff,
///     reader: &mut dyn PdfReader,
///     fuel: &mut Fuel,
/// ) -> Result<Pair> {
///     publish(run, options, off, reader, fuel)
/// }
/// ```
#[derive(Debug)]
pub struct TapOff {
    pin: Digest32,
    pdf: Vec<u8>,
}

impl TapOff {
    pub fn pdf(&self) -> &[u8] {
        &self.pdf
    }
    pub(crate) fn belongs_to(&self, run: &Converged) -> bool {
        self.pin == run.pin
    }
}

/// Runs the converged pass again with the tap off.
///
/// The pass must write the same auxiliary files as the tapped pass.
pub fn tap_off(
    job: &Job,
    run: &Converged,
    runner: &mut dyn TeXPassRunner,
    f: &mut Fuel,
) -> Result<TapOff> {
    scoped(f, |f| {
        let (mut output, _) = execute(job, &run.auxiliary, runner, false, f)?;
        output.writes.regenerate(job, f)?;
        let pin = state_pin(job.pin(f)?, output.writes.digest(f)?);
        if pin != run.pin {
            return Err(Error::Drift);
        }
        Ok(TapOff {
            pin,
            pdf: output.pdf,
        })
    })
}

fn state_pin(job: Digest32, auxiliary: Digest32) -> Digest32 {
    let mut h = Sha256::new();
    h.update(job.as_bytes());
    h.update(auxiliary.as_bytes());
    h.finalize()
}

pub fn run_pass(
    job: &Job,
    previous: &Auxiliary,
    runner: &mut dyn TeXPassRunner,
    tapping: bool,
    f: &mut Fuel,
) -> Result<PassOutput> {
    scoped(f, |f| {
        job.pin(f)?;
        Ok(execute(job, previous, runner, tapping, f)?.0)
    })
}

struct Executed {
    records: Vec<Record>,
    discarded: BTreeSet<u64>,
    origins: Origins,
    placements: Vec<Occurrence>,
    pending: bool,
}

fn execute(
    job: &Job,
    previous: &Auxiliary,
    runner: &mut dyn TeXPassRunner,
    tapping: bool,
    f: &mut Fuel,
) -> Result<(PassOutput, Option<Executed>)> {
    let capture = if tapping {
        Some(Capture {
            interner: Interner::pin(&job.files, &job.resources, &previous.files, f)?,
            ..Default::default()
        })
    } else {
        None
    };
    let mut pass = Pass {
        job,
        capture,
        fuel: f,
    };
    let result = runner.run(job, previous, &mut pass);
    if let Some(c) = &mut pass.capture {
        if let Some(error) = c.failed.take() {
            return Err(error);
        }
        if result.is_ok() && !c.stack.is_empty() {
            return Err(Error::UnbalancedGroup);
        }
    }
    let output = result?;
    if !output.pdf.starts_with(b"%PDF-") {
        return Err(Error::Drift);
    }
    let executed = pass.capture.map(|c| Executed {
        records: c.records,
        discarded: c.discarded,
        origins: c.interner.origins,
        placements: c.placements,
        pending: c.interner.pending,
    });
    Ok((output, executed))
}

pub fn converge_job(job: &Job, runner: &mut dyn TeXPassRunner, f: &mut Fuel) -> Result<Converged> {
    scoped(f, |f| {
        let job_pin = job.pin(f)?;
        let mut previous = Auxiliary::default();
        let mut digest = previous.digest(f)?;
        let mut seen = BTreeSet::new();
        charge(f, 1, 512)?;
        seen.insert(digest);
        for passes in 1..=job.max_passes {
            charge(f, 1, 512)?;
            let (mut output, executed) = execute(job, &previous, runner, true, f)?;
            let warnings = output.writes.regenerate(job, f)?;
            let next = output.writes.digest(f)?;
            if next == digest {
                let e = executed.ok_or(Error::InvalidStructure)?;
                if e.pending {
                    return Err(Error::Origin);
                }
                let last = LastPass {
                    pdf: &output.pdf,
                    auxiliary: &output.writes,
                    records: &e.records,
                    warnings: &warnings,
                    passes,
                };
                return Ok(Converged {
                    execution: job.execution(&last, f)?,
                    sources: listing(&job.files, f)?.into_bytes(),
                    pin: state_pin(job_pin, next),
                    records: e.records,
                    discarded: e.discarded,
                    origins: e.origins,
                    placements: e.placements,
                    pdf: output.pdf,
                    auxiliary: output.writes,
                    passes,
                    warnings,
                });
            }
            if !seen.insert(next) {
                return Err(Error::Cycle);
            }
            previous = output.writes;
            digest = next;
        }
        Err(Error::NonConvergent)
    })
}

struct LastPass<'a> {
    pdf: &'a [u8],
    auxiliary: &'a Auxiliary,
    records: &'a [Record],
    warnings: &'a [String],
    passes: u32,
}

/// Writes a JSON array or object from its already encoded parts.
fn join<T>(
    out: &mut String,
    [open, close]: [char; 2],
    items: impl IntoIterator<Item = T>,
    f: &mut Fuel,
    mut write: impl FnMut(&mut String, T, &mut Fuel) -> Result<()>,
) -> Result<()> {
    charge(f, 1, 64)?;
    out.push(open);
    for (n, item) in items.into_iter().enumerate() {
        charge(f, 1, 1024)?;
        if n > 0 {
            out.push(',');
        }
        write(out, item, f)?;
    }
    out.push(close);
    Ok(())
}

fn pinned(out: &mut String, bytes: &[u8], f: &mut Fuel) -> Result<()> {
    f.step(bytes.len())?;
    out.push_str(&format!(
        "{{\"byte_size\":{},\"digest_sha256\":\"{:x}\"",
        bytes.len(),
        Sha256::digest(bytes)
    ));
    Ok(())
}

fn listing(files: &Files, f: &mut Fuel) -> Result<String> {
    let mut out = String::new();
    join(&mut out, ['[', ']'], files, f, |out, (name, text), f| {
        pinned(out, text.as_bytes(), f)?;
        out.push_str(",\"path\":");
        quote(out, name, f)?;
        out.push('}');
        Ok(())
    })?;
    Ok(out)
}

fn origin(out: &mut String, o: &Origin) {
    let caller = o.caller.map_or("null".to_owned(), |n| n.to_string());
    out.push_str(&format!(
        "{{\"caller\":{caller},\"file\":{},\"hi\":{},\"lo\":{}}}",
        o.file, o.hi, o.lo
    ));
}

fn strings(out: &mut String, map: &Files, f: &mut Fuel) -> Result<()> {
    join(out, ['{', '}'], map, f, |out, (key, value), f| {
        quote(out, key, f)?;
        out.push(':');
        quote(out, value, f)
    })
}

impl Job {
    /// Canonical JSON with sorted keys and no white space.
    fn execution(&self, last: &LastPass<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
        charge(f, 1, 2048)?;
        let mut out = String::from("{\"auxiliary\":");
        out.push_str(&listing(&last.auxiliary.files, f)?);
        out.push_str(&format!(
            ",\"clock\":{},\"figure_alternatives\":",
            self.clock
        ));
        join(
            &mut out,
            ['[', ']'],
            &self.figure_alts,
            f,
            |out, (o, alt), f| {
                out.push_str("{\"origin\":");
                origin(out, o);
                out.push_str(",\"text\":");
                quote(out, alt, f)?;
                out.push('}');
                Ok(())
            },
        )?;
        out.push_str(",\"fonts\":");
        join(
            &mut out,
            ['{', '}'],
            &self.fonts,
            f,
            |out, (name, digest), f| {
                quote(out, name, f)?;
                out.push_str(&format!(":\"{digest:x}\""));
                Ok(())
            },
        )?;
        out.push_str(&format!(
            ",\"format_sha256\":\"{:x}\",\"images\":",
            self.format
        ));
        let images = last.records.iter().filter_map(|r| match r {
            Record::Image(id, image) => Some((id, image)),
            _ => None,
        });
        join(&mut out, ['[', ']'], images, f, |out, (id, image), f| {
            out.push_str(&format!(
                "{{\"byte_size\":{},\"digest_sha256\":\"{:x}\",\"media_type\":\"{}\",\"path\":",
                image.byte_size, image.digest, image.media_type
            ));
            quote(out, &image.path, f)?;
            out.push_str(&format!(",\"token\":{id}}}"));
            Ok(())
        })?;
        out.push_str(",\"job\":");
        quote(&mut out, &self.name, f)?;
        out.push_str(",\"labels\":");
        strings(&mut out, &last.auxiliary.labels, f)?;
        out.push_str(",\"operators\":");
        join(
            &mut out,
            ['[', ']'],
            &self.operators,
            f,
            |out, (o, op), _| {
                out.push_str("{\"definition\":");
                origin(out, o);
                out.push_str(&format!(",\"operator\":\"{op:?}\"}}"));
                Ok(())
            },
        )?;
        out.push_str(",\"page_refs\":");
        strings(&mut out, &last.auxiliary.page_refs, f)?;
        out.push_str(&format!(",\"passes\":{},\"pdf\":", last.passes));
        pinned(&mut out, last.pdf, f)?;
        out.push_str(&format!(
            "}},\"resource_manifest_sha256\":\"{:x}\",\"resources\":",
            self.resources.manifest(f)?
        ));
        join(
            &mut out,
            ['[', ']'],
            &self.resources.members,
            f,
            |out, (name, m), f| {
                pinned(out, &m.data, f)?;
                out.push_str(",\"path\":");
                quote(out, name, f)?;
                out.push_str(",\"version\":");
                quote(out, &m.version, f)?;
                out.push_str(",\"work\":");
                quote(out, &m.work, f)?;
                out.push('}');
                Ok(())
            },
        )?;
        out.push_str(",\"schema\":\"weavon.tex_execution/1\",\"sources\":");
        out.push_str(&listing(&self.files, f)?);
        out.push_str(",\"warnings\":");
        join(&mut out, ['[', ']'], last.warnings, f, |out, s, f| {
            quote(out, s, f)
        })?;
        out.push('}');
        Ok(out.into_bytes())
    }
}
