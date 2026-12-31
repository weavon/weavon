use crate::{
    BookInput, Error, History, Result,
    proof::{
        self, CERTIFICATE, Encoding, FRAME, HISTORY, LAYOUT, NAMES, Publication, SOURCE, Stamp,
    },
    source,
};
use alloc::{string::String, vec::Vec};
use core::fmt::Write as _;
use weavon_base::{BudgetError, Fuel, hash::Sha256};
use weavon_change_set::{
    self as g, Attempt, Disk, Gate, Managed, Outcome, ReadSet, Readback, Refusal, Snapshot, Source,
    Stage, Store, Write,
};
use weavon_flow::{FlowError, IncrementalBook, TimingTelemetry, WireError};

pub(crate) const ABSENT: &[&str] = &["references.json", "style.json"];

pub(crate) fn bootstrap<D: Disk>(disk: D, project: &str, f: &mut Fuel) -> Result<Managed<D>> {
    let files = NAMES.map(|source_id| Source {
        source_id,
        bytes: &[],
        segmentation_version: "book.1",
        fingerprint: None,
    });
    Ok(Managed::create(disk, project, "empty", 0, &files, f)?)
}

fn reads(s: &Snapshot, f: &mut Fuel) -> g::R<String> {
    let cap = (s.present().len() + s.absent().len() + 1).saturating_mul(640);
    f.reserve(cap)?;
    f.step(cap)?;
    let mut out = String::with_capacity(cap);
    out.push_str("{\"absent\":[");
    for (i, id) in s.absent().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write!(out, "\"{id}\"").map_err(|_| g::Error::Invalid)?;
    }
    write!(
        out,
        "],\"project_id\":\"{}\",\"revisions\":[",
        s.project_id()
    )
    .map_err(|_| g::Error::Invalid)?;
    for (i, id) in s.present().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let r = s.revision(id)?;
        out.push_str("{\"analysis\":{");
        if let Some(x) = r.fingerprint {
            write!(out, "\"fingerprint\":\"{x}\",").map_err(|_| g::Error::Invalid)?;
        }
        write!(
            out,
            "\"segmentation_version\":\"{}\"}},\"digest\":\"{}\",\"source_id\":\"{id}\"}}",
            r.segmentation_version, r.digest
        )
        .map_err(|_| g::Error::Invalid)?;
    }
    out.push_str("]}");
    Ok(out)
}

pub(crate) fn bind(s: &Snapshot, f: &mut Fuel) -> g::R<ReadSet> {
    s.bind(reads(s, f)?.as_bytes(), f)
}

pub(crate) struct Model {
    pub book: IncrementalBook,
    pub radius: u64,
}

impl Model {
    pub fn solve(input: BookInput, f: &mut Fuel) -> Result<Self> {
        let radius = input.window_radius.max(1);
        Ok(Self {
            book: IncrementalBook::new(input.chapters, input.style, radius, f)?,
            radius,
        })
    }

    pub fn fork(&self, f: &mut Fuel) -> Result<Self> {
        Ok(Self {
            book: self.book.clone_metered(f)?,
            radius: self.radius,
        })
    }
}

/// A verified generation in the store, with the byte offset of each page in its frame.
pub(crate) struct Published {
    pub reads: ReadSet,
    pub history: History,
    pub offsets: Vec<usize>,
}

fn reopen(s: &Snapshot, f: &mut Fuel) -> Result<(Model, Published)> {
    let model = Model::solve(source::input(s.bytes(SOURCE)?, f)?, f)?;
    let history = source::history(s.bytes(HISTORY)?, f)?;
    if s.bytes(HISTORY)? != history.bytes(f)? {
        return Err(Error::Invalid);
    }
    let stamp = Stamp {
        generation: s.generation(),
        ticket: history.ticket,
        timing: proof::read_layout(s.bytes(LAYOUT)?, f)?.timing,
        encoding: Encoding::stored(s.bytes(FRAME)?)?,
    };
    let p = Publication::build(&model, stamp, f)?;
    p.verify(
        s.bytes(LAYOUT)?,
        s.bytes(CERTIFICATE)?,
        s.bytes(SOURCE)?,
        s.bytes(FRAME)?,
        f,
    )?;
    let published = Published {
        reads: bind(s, f)?,
        history,
        offsets: p.offsets,
    };
    Ok((model, published))
}

fn refusal(e: Error) -> g::Error {
    match e {
        Error::Budget(b)
        | Error::Store(g::Error::Budget(b))
        | Error::Proof(weavon_proof_check::Error::Budget(b))
        | Error::Flow(FlowError::Budget(b))
        | Error::Wire(WireError::Budget(b)) => g::Error::Budget(b),
        _ => g::Error::Reanalyze,
    }
}

struct Check<'a> {
    generation: u64,
    expected: &'a Publication,
    history: &'a [u8],
    validated: Option<ReadSet>,
}

fn files<'a>(p: &'a Publication, history: &'a [u8]) -> [(&'static str, &'a [u8]); 5] {
    [
        (CERTIFICATE, p.proof.certificate_json.as_bytes()),
        (FRAME, &p.proof.frame_bytes),
        (HISTORY, history),
        (LAYOUT, p.layout.as_bytes()),
        (SOURCE, &p.proof.source_bytes),
    ]
}

impl Check<'_> {
    /// The store hashed every file as it read it back. Those digests must be the ones that the
    /// certificate and the layout pin, so nothing here hashes the source or the frame again.
    fn verify(&self, s: &Snapshot, f: &mut Fuel) -> Result<()> {
        let p = &self.expected.proof;
        let pins = [
            (CERTIFICATE, p.certificate_digest_sha256),
            (FRAME, p.frame_digest_sha256),
            (SOURCE, p.source_digest_sha256),
        ];
        for (id, digest) in pins {
            if s.revision(id)?.digest != digest {
                return Err(Error::Invalid);
            }
        }
        for (id, bytes) in files(self.expected, self.history) {
            if s.bytes(id)? != bytes {
                return Err(Error::Invalid);
            }
        }
        if s.generation() != self.generation {
            return Err(Error::Invalid);
        }
        Publication::replay(&self.expected.document, s.bytes(CERTIFICATE)?, f)
    }
}

impl Readback for Check<'_> {
    fn validate(&mut self, candidate: &Snapshot, _: &[Stage], f: &mut Fuel) -> g::R<()> {
        self.verify(candidate, f).map_err(refusal)?;
        self.validated = Some(bind(candidate, f)?);
        Ok(())
    }
    fn reanalyze(&mut self, now: &Snapshot, f: &mut Fuel) -> g::R<String> {
        reads(now, f)
    }
}

pub(crate) fn publish<S: Store>(
    store: &mut S,
    base: &ReadSet,
    model: &Model,
    history: History,
    timing: TimingTelemetry,
    f: &mut Fuel,
) -> Result<Published> {
    let s = base.snapshot();
    let generation = s.generation().checked_add(1).ok_or(BudgetError::Overflow)?;
    let stamp = Stamp {
        generation,
        ticket: history.ticket,
        timing,
        encoding: Encoding::V2,
    };
    let p = Publication::build(model, stamp, f)?;
    let saved = history.bytes(f)?;
    let mut check = Check {
        generation,
        expected: &p,
        history: &saved,
        validated: None,
    };
    let mut writes = weavon_base::BoundedVec::new();
    for (source_id, bytes) in files(&p, &saved) {
        if s.bytes(source_id)? != bytes {
            writes.push(
                Write {
                    source_id,
                    before: s.revision(source_id)?.digest,
                    bytes,
                    receipt: p.proof.certificate_digest_sha256,
                },
                f,
            )?;
        }
    }
    let attempt = Attempt {
        base,
        writes: &writes,
        gate: Gate::Ready,
        plan_digest: Sha256::digest(&saved),
    };
    let commit = store.commit(attempt, &mut check, f)?;
    match commit.outcome {
        Outcome::Published if commit.visible_generation == generation => {
            let reads = match check.validated {
                Some(reads) => reads,
                None => {
                    let now = store.pin(s.project_id(), ABSENT, f)?;
                    if now.generation() != generation {
                        return Err(Error::StaleRead);
                    }
                    check.verify(&now, f)?;
                    bind(&now, f)?
                }
            };
            Ok(Published {
                reads,
                history,
                offsets: p.offsets,
            })
        }
        Outcome::Refused(Refusal::StaleRead) => Err(Error::StaleRead),
        outcome => Err(Error::Unpublished(outcome)),
    }
}

pub(crate) fn recover<S: Store>(
    store: &mut S,
    project: &str,
    f: &mut Fuel,
) -> Result<(Model, Published)> {
    let s = store.pin(project, ABSENT, f)?;
    let key = s.revision_id().strip_prefix("rev_").ok_or(Error::Invalid)?;
    let binding = key.parse().map_err(|_| Error::Invalid)?;
    let c = store.recover(project, binding, f)?.ok_or(Error::Invalid)?;
    if c.outcome != Outcome::Published || c.visible_generation != s.generation() {
        return Err(Error::Invalid);
    }
    reopen(&s, f)
}
