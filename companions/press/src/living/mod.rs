#![forbid(unsafe_code)]
//! A local Press endpoint. The caller owns the project root and reviewer identity.
mod endpoint;
mod graph;
pub(crate) use endpoint::{OPS, dispatch, settings};
use graph::{DIRECTIONS, Graph, directions, field, number, string};
pub use graph::{LegacyTexPdfExport, PdfExportPort, verify_no_pptx_note_leaks};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime},
};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_change_set::{self as cs, Store};
use weavon_living as live;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Invalid,
    Limit,
    Unlinked,
    Unsupported,
    Review,
    Stale,
    /// The project folder is a symbolic link.
    Alias,
    Io(std::io::Error),
    Storage(cs::Error),
    Graph(live::Error),
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<std::io::ErrorKind> for Error {
    fn from(e: std::io::ErrorKind) -> Self {
        Self::Io(e.into())
    }
}
impl From<cs::Error> for Error {
    fn from(e: cs::Error) -> Self {
        Self::Storage(e)
    }
}
impl From<live::Error> for Error {
    fn from(e: live::Error) -> Self {
        Self::Graph(e)
    }
}
impl From<weavon_base::BudgetError> for Error {
    fn from(_: weavon_base::BudgetError) -> Self {
        Self::Limit
    }
}

/// The name of the managed store. Each project has its own identity inside it.
pub const PROJECT: &str = "press";
const IDENTITY: &str = "project-id.txt";
const AUTHOR: &str = "link-author.txt";
const LINKS: &str = "links.json";
const PROOF: &str = "living.json";
const UNDO_JOURNAL: &str = "undo-journal.json";
const VERSION: &str = "seg.1";
pub const MAX_BODY: usize = 1 << 20;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn nonce_identity(hex: &str) -> Result<String> {
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid);
    }
    Ok(format!("press-{}", hex.to_ascii_lowercase()))
}

fn identity(root: &Path, files: &BTreeMap<String, Vec<u8>>, nonce: Option<&str>) -> Result<String> {
    if let Some(hex) = nonce {
        return nonce_identity(hex);
    }
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    let mut seed = Vec::new();
    seed.extend_from_slice(&process::id().to_le_bytes());
    seed.extend_from_slice(&seq.to_le_bytes());
    seed.extend_from_slice(&now.as_nanos().to_le_bytes());
    seed.extend_from_slice(root.to_string_lossy().as_bytes());
    for (name, bytes) in files {
        seed.extend_from_slice(name.as_bytes());
        seed.extend_from_slice(Sha256::digest(bytes).as_bytes());
    }
    let digest = Sha256::digest(&seed);
    let hex = digest.to_string();
    Ok(format!("press-{}", &hex[..32]))
}

/// Open the folder itself. A symbolic link could name another project later.
#[cfg(unix)]
fn disk(root: &Path) -> Result<cs::FsDisk> {
    use std::os::unix::fs::MetadataExt as _;
    let root: PathBuf = root.components().collect();
    let id = || {
        let at = fs::symlink_metadata(&root)?;
        if at.is_symlink() {
            return Err(Error::Alias);
        }
        Ok((at.dev(), at.ino()))
    };
    let named = id()?;
    let disk = cs::FsDisk::new(&root)?;
    if id()? != named {
        return Err(Error::Alias);
    }
    Ok(disk)
}

#[cfg(not(unix))]
fn disk(root: &Path) -> Result<cs::FsDisk> {
    let root: PathBuf = root.components().collect();
    let check = || {
        let at = fs::symlink_metadata(&root)?;
        if at.is_symlink() {
            return Err(Error::Alias);
        }
        if !at.is_dir() {
            return Err(Error::Invalid);
        }
        Ok(fs::canonicalize(&root)?)
    };
    let before = check()?;
    let disk = cs::FsDisk::new(&root)?;
    if check()? != before {
        return Err(Error::Alias);
    }
    Ok(disk)
}

/// Create a managed project in an empty folder using an optional host-supplied
/// 16-byte hex `project_nonce`.
pub fn initialize_with_nonce(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    project_nonce: Option<&str>,
    f: &mut Fuel,
) -> Result<()> {
    if files.is_empty()
        || files.keys().any(|s| match s.rsplit_once('.') {
            Some((name, "tex" | "pdf")) => name.eq_ignore_ascii_case("press-directions"),
            Some((_, "xlsx" | "docx" | "pptx" | "md")) => false,
            _ => true,
        })
    {
        return Err(Error::Invalid);
    }
    let identity = identity(root, files, project_nonce)?;
    let directions = directions(&[]);
    let list = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .chain([
            (LINKS, b"{}".as_slice()),
            (PROOF, b"{}".as_slice()),
            (UNDO_JOURNAL, b"[]".as_slice()),
            (AUTHOR, b"unlinked".as_slice()),
            (IDENTITY, identity.as_bytes()),
            (DIRECTIONS, directions.as_bytes()),
        ])
        .map(|(source_id, bytes)| cs::Source {
            source_id,
            bytes,
            segmentation_version: VERSION,
            fingerprint: None,
        })
        .collect::<Vec<_>>();
    cs::FsStore::create(disk(root)?, PROJECT, "initial", 0, &list, f)?;
    Ok(())
}

/// Create a managed project in an empty folder and give it an identity.
pub fn initialize(root: &Path, files: &BTreeMap<String, Vec<u8>>, f: &mut Fuel) -> Result<()> {
    initialize_with_nonce(root, files, None, f)
}
pub fn open(root: &Path, f: &mut Fuel) -> Result<cs::FsStore> {
    Ok(cs::FsStore::open(disk(root)?, f)?)
}

/// The linked files under the identity of this project. `directions` holds the
/// recorded directions when the graph has formulas that no claim describes.
fn documents(s: &cs::Snapshot, directions: Option<&[u8]>, f: &mut Fuel) -> Result<live::Snapshot> {
    let mut files = BTreeMap::new();
    for id in s.present() {
        let data = match (id.as_str(), directions) {
            (LINKS | PROOF | AUTHOR | IDENTITY | UNDO_JOURNAL, _) | (DIRECTIONS, None) => continue,
            (DIRECTIONS, Some(new)) => new,
            _ => s.bytes(id)?,
        };
        let r = s.revision(id)?;
        f.reserve(data.len())?;
        files.insert(
            id.clone(),
            live::File::new(data.to_vec(), r.segmentation_version, r.fingerprint, f)?,
        );
    }
    let identity = s.bytes(IDENTITY).map_err(|_| Error::Invalid)?;
    let identity = std::str::from_utf8(identity).map_err(|_| Error::Invalid)?;
    Ok(live::Snapshot::new(
        identity,
        s.revision_id(),
        s.generation(),
        files,
        vec![],
        f,
    )?)
}

struct Check<'a> {
    base: &'a cs::Snapshot,
    changes: BTreeMap<&'a str, &'a [u8]>,
    deadline: Instant,
}
impl cs::Readback for Check<'_> {
    fn validate(&mut self, c: &cs::Snapshot, _: &[cs::Stage], f: &mut Fuel) -> cs::R<()> {
        if c.present() != self.base.present()
            || self.base.generation().checked_add(1) != Some(c.generation())
        {
            return Err(cs::Error::Reanalyze);
        }
        for id in c.present() {
            let expected = self
                .changes
                .get(id.as_str())
                .copied()
                .unwrap_or(self.base.bytes(id)?);
            f.step(expected.len())?;
            if c.bytes(id)? != expected {
                return Err(cs::Error::Reanalyze);
            }
        }
        if Instant::now() >= self.deadline {
            return Err(cs::Error::Reanalyze);
        }
        Ok(())
    }
}

fn commit(
    store: &mut dyn Store,
    mut check: Check<'_>,
    receipt: &[u8],
    f: &mut Fuel,
) -> Result<cs::Outcome> {
    let base = check.base;
    let mut rows = Vec::new();
    let mut writes = Vec::new();
    f.step(receipt.len())?;
    let digest = Sha256::digest(receipt);
    for id in base.present() {
        let r = base.revision(id)?;
        if r.segmentation_version != VERSION || r.fingerprint.is_some() {
            return Err(Error::Invalid);
        }
        rows.push(format!(r#"{{"analysis":{{"segmentation_version":"{VERSION}"}},"digest":"{}","source_id":"{id}"}}"#,r.digest));
        if let Some(bytes) = check.changes.get(id.as_str())
            && *bytes != base.bytes(id)?
        {
            writes.push(cs::Write {
                source_id: id,
                before: r.digest,
                bytes,
                receipt: digest,
            });
        }
    }
    if writes.is_empty() {
        return Ok(cs::Outcome::Unchanged);
    }
    let reads = format!(
        r#"{{"absent":[],"project_id":"{PROJECT}","revisions":[{}]}}"#,
        rows.join(",")
    );
    let bound = base.bind(reads.as_bytes(), f)?;
    let attempt = cs::Attempt {
        base: &bound,
        writes: &writes,
        gate: cs::Gate::Ready,
        plan_digest: digest,
    };
    let binding = attempt.binding(f)?;
    let result = match store.commit(attempt, &mut check, f) {
        Err(cs::Error::Indeterminate) => store
            .recover(PROJECT, binding, f)?
            .ok_or(Error::Storage(cs::Error::Indeterminate))?,
        other => other?,
    };
    if result.outcome != cs::Outcome::Published
        || Some(result.visible_generation) != base.generation().checked_add(1)
    {
        return Err(Error::Stale);
    }
    Ok(result.outcome)
}

/// Values supplied by the trusted parent, outside the job body.
pub struct Access<'a> {
    pub reviewer: &'a str,
    pub approval: Option<&'a str>,
}
pub struct Job<'a> {
    pub op: &'a str,
    pub body: &'a [u8],
    pub max_out: usize,
    pub deadline: Instant,
}
impl Job<'_> {
    fn check(&self, body: &[u8], f: &mut Fuel) -> Result<()> {
        if body.len() > self.max_out || Instant::now() >= self.deadline {
            return Err(Error::Limit);
        }
        f.reserve(body.len())?;
        f.step(body.len())?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct JournalEntry {
    generation: u64,
    restored_from: Option<u64>,
}

fn read_journal(base: &cs::Snapshot, f: &mut Fuel) -> Result<Vec<JournalEntry>> {
    let Ok(bytes) = base.bytes(UNDO_JOURNAL) else {
        return Ok(Vec::new());
    };
    let doc = JsonValue::parse_bytes(bytes, f).map_err(|_| Error::Invalid)?;
    let JsonKind::Array(count) = doc.root().kind() else {
        return Err(Error::Invalid);
    };
    let mut out = Vec::with_capacity(count);
    let mut previous = 0;
    for i in 0..count {
        let item = doc.root().element(i).ok_or(Error::Invalid)?;
        let generation = number::<u64>(field(item, "generation")?)?;
        let parent = number::<u64>(field(item, "parent_generation")?)?;
        if generation <= previous
            || generation > base.generation()
            || parent.checked_add(1) != Some(generation)
        {
            return Err(Error::Invalid);
        }
        let restored = field(item, "restored_from")?;
        let restored_from = match (string(field(item, "kind")?)?, restored.kind()) {
            ("update", JsonKind::Null) => None,
            ("undo", JsonKind::Number(_)) => {
                let target = number::<u64>(restored)?;
                if target >= parent {
                    return Err(Error::Invalid);
                }
                Some(target)
            }
            _ => return Err(Error::Invalid),
        };
        out.push(JournalEntry {
            generation,
            restored_from,
        });
        previous = generation;
    }
    Ok(out)
}

fn encode_journal(entries: &[JournalEntry], f: &mut Fuel) -> Result<Vec<u8>> {
    let mut raw = String::from("[");
    for (i, e) in entries.iter().enumerate() {
        if i > 0 {
            raw.push(',');
        }
        let (kind, restored) = match e.restored_from {
            Some(g) => ("undo", g.to_string()),
            None => ("update", String::from("null")),
        };
        raw.push_str(&format!(
            r#"{{"generation":{},"kind":"{}","parent_generation":{},"restored_from":{restored}}}"#,
            e.generation,
            kind,
            e.generation - 1
        ));
    }
    raw.push(']');
    let doc = JsonValue::parse(&raw, f).map_err(|_| Error::Invalid)?;
    Ok(doc.canonical(f).map_err(|_| Error::Invalid)?.into_bytes())
}

fn undo_target(entries: &[JournalEntry], mut cursor: u64) -> Result<u64> {
    for entry in entries.iter().rev() {
        if entry.generation > cursor {
            continue;
        }
        match entry.restored_from {
            Some(target) => cursor = target,
            None => return Ok(entry.generation - 1),
        }
    }
    Err(Error::Invalid)
}

pub fn handle(
    store: &mut dyn Store,
    access: &Access<'_>,
    job: Job<'_>,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut pdf = LegacyTexPdfExport;
    handle_with_pdf(store, access, job, &mut pdf, f)
}

pub fn handle_with_pdf(
    store: &mut dyn Store,
    access: &Access<'_>,
    job: Job<'_>,
    pdf: &mut dyn PdfExportPort,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    handle_bound(store, access, job, pdf, Binding::default(), f)
}

#[derive(Default)]
struct Binding<'a> {
    nonce: Option<&'a str>,
    tree: Option<cs::D>,
    summary: bool,
}

fn document_hashes(base: &cs::Snapshot) -> Result<String> {
    let mut files = Vec::new();
    for id in base.present() {
        if !matches!(
            id.as_str(),
            LINKS | PROOF | AUTHOR | IDENTITY | UNDO_JOURNAL | DIRECTIONS
        ) {
            let name = crate::wire::quote(id);
            let digest = base.revision(id)?.digest;
            files.push(format!(r#"{name}:"{digest}""#));
        }
    }
    Ok(format!("{{{}}}", files.join(",")))
}

fn summary(store: &mut dyn Store, base: &cs::Snapshot, f: &mut Fuel) -> Result<Vec<u8>> {
    let links = std::str::from_utf8(base.bytes(LINKS)?).map_err(|_| Error::Invalid)?;
    let files = document_hashes(base)?;
    let tree = Sha256::digest(files.as_bytes());
    let history = store.history(PROJECT, f)?;
    if history.last().map(|g| g.generation) != Some(base.generation()) {
        return Err(Error::Stale);
    }
    let mut entries = Vec::new();
    for g in history.iter() {
        entries.push(format!(
            r#"{{"generation":{},"revision_id":{},"manifest_digest":"{}","staged_files":{}}}"#,
            g.generation,
            crate::wire::quote(&g.revision_id),
            g.manifest_digest,
            g.staged_files
        ));
    }
    Ok(format!(
        r#"{{"links":{links},"files":{files},"workspace_tree_sha256":"{tree}","history":[{}]}}"#,
        entries.join(",")
    )
    .into_bytes())
}

fn valid_reviewer(reviewer: &str) -> bool {
    (1..=128).contains(&reviewer.len())
        && reviewer.as_bytes()[0].is_ascii_alphanumeric()
        && reviewer
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
}

fn handle_bound(
    store: &mut dyn Store,
    access: &Access<'_>,
    job: Job<'_>,
    pdf: &mut dyn PdfExportPort,
    binding: Binding<'_>,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    if !OPS.contains(&job.op) {
        return Err(Error::Unsupported);
    }
    if job.body.len() > MAX_BODY {
        return Err(Error::Limit);
    }
    if !valid_reviewer(access.reviewer) {
        return Err(Error::Review);
    }
    let base = store.pin(PROJECT, &[], f)?;
    if let Some(nonce) = binding.nonce
        && base.bytes(IDENTITY)? != nonce_identity(nonce)?.as_bytes()
    {
        return Err(Error::Invalid);
    }
    if let Some(tree) = binding.tree
        && Sha256::digest(document_hashes(&base)?.as_bytes()) != tree
    {
        return Err(Error::Stale);
    }
    let saved = base.bytes(LINKS)?;
    let mut check = Check {
        base: &base,
        changes: BTreeMap::new(),
        deadline: job.deadline,
    };
    let no_overrides = BTreeMap::new();
    match job.op {
        "living.list" if job.body.is_empty() => {
            let reply = if binding.summary {
                summary(store, &base, f)?
            } else {
                saved.to_vec()
            };
            job.check(&reply, f)?;
            Ok(reply)
        }
        "living.link" | "living.remove" => {
            let mut bytes = b"{}".to_vec();
            let mut recorded = directions(&[]);
            if job.op == "living.link" {
                let mut graph = Graph::read_with_pdf(job.body, access.reviewer, pdf, f)?;
                let plan = graph.plan(&documents(&base, None, f)?, None, &no_overrides, f)?;
                if !plan.evaluation().alerts.is_empty() {
                    return Err(Error::Review);
                }
                if !graph.unwatched().is_empty() {
                    recorded = directions(&graph.statements(plan.evaluation())?);
                    drop(plan);
                    graph.watch();
                    graph.plan(
                        &documents(&base, Some(recorded.as_bytes()), f)?,
                        None,
                        &no_overrides,
                        f,
                    )?;
                }
                bytes = JsonValue::parse_bytes(job.body, f)
                    .map_err(|_| Error::Invalid)?
                    .canonical(f)
                    .map_err(|_| Error::Invalid)?
                    .into_bytes();
            } else if !job.body.is_empty() {
                return Err(Error::Invalid);
            }
            let reply = if binding.summary && job.op == "living.remove" {
                Some(br#"{"removed":true,"links":{}}"#.as_slice())
            } else {
                None
            };
            job.check(reply.unwrap_or(&bytes), f)?;
            let author = if job.op == "living.link" {
                access.reviewer
            } else {
                "unlinked"
            };
            check.changes.insert(AUTHOR, author.as_bytes());
            check.changes.insert(LINKS, &bytes);
            check.changes.insert(DIRECTIONS, recorded.as_bytes());
            commit(store, check, &bytes, f)?;
            Ok(reply.map_or(bytes, <[u8]>::to_vec))
        }
        "living.update" => {
            if saved == b"{}" {
                return Err(Error::Unlinked);
            }
            let doc = JsonValue::parse_bytes(job.body, f).map_err(|_| Error::Invalid)?;
            let v = doc.root();
            let mut claim_overrides = BTreeMap::new();
            match v.kind() {
                JsonKind::Object(2) => {}
                JsonKind::Object(3) => {
                    let claims_obj = field(v, "claims")?;
                    let JsonKind::Object(count) = claims_obj.kind() else {
                        return Err(Error::Invalid);
                    };
                    for i in 0..count {
                        let (k, val) = claims_obj.field(i).ok_or(Error::Invalid)?;
                        let text = string(val)?;
                        if claim_overrides
                            .insert(k.to_owned(), text.to_owned())
                            .is_some()
                        {
                            return Err(Error::Invalid);
                        }
                    }
                }
                _ => return Err(Error::Invalid),
            }
            let update = (string(field(v, "cell")?)?, number(field(v, "value")?)?);
            let author = std::str::from_utf8(base.bytes(AUTHOR)?).map_err(|_| Error::Invalid)?;
            let mut graph = Graph::read_with_pdf(saved, author, pdf, f)?;
            let recorded = if graph.unwatched().is_empty() {
                None
            } else {
                graph.watch();
                Some(base.bytes(DIRECTIONS)?)
            };
            let input = documents(&base, recorded, f)?;
            let mut plan = graph.plan(&input, Some(update), &claim_overrides, f)?;
            let review = review(input.project_id(), access.reviewer, plan.review_bytes());
            if let Some(approved) = access.approval {
                if approved != review {
                    return Err(Error::Review);
                }
                for (id, alert) in plan.evaluation().alerts.clone() {
                    let d = plan.decision(&id, alert, access.reviewer, f)?;
                    graph.io.host_mut().authorized.insert(d.clone());
                    plan.approve(&id, alert, d, f)?;
                }
            }
            let mut preview = live::MemoryStore::new(input);
            let record = live::publish(&plan, &mut preview, &mut graph.io, f)?;
            live::verify(&record, &plan, preview.visible(), &mut graph.io, f)?;
            let len = plan.number_graph().len() + record.wire.len() + 128;
            let mut response = Vec::with_capacity(len);
            response
                .extend_from_slice(format!(r#"{{"review":"{review}","number_graph":"#).as_bytes());
            response.extend_from_slice(plan.number_graph());
            response.extend_from_slice(br#","record":"#);
            response.extend_from_slice(&record.wire);
            if let Some(code) = record.commit.outcome.resolution_code() {
                response.extend_from_slice(format!(r#","resolution_code":"{code}""#).as_bytes());
            }
            response.push(b'}');
            drop(plan);
            drop(graph);
            job.check(&response, f)?;
            if record.commit.outcome == live::Outcome::Published {
                let mut journal_bytes = None;
                if base.revision(UNDO_JOURNAL).is_ok() {
                    let mut entries = read_journal(&base, f)?;
                    let next_gen = base.generation().checked_add(1).ok_or(Error::Invalid)?;
                    entries.push(JournalEntry {
                        generation: next_gen,
                        restored_from: None,
                    });
                    journal_bytes = Some(encode_journal(&entries, f)?);
                }
                for stage in &record.commit.staged {
                    check
                        .changes
                        .insert(&stage.source_id, preview.visible().bytes(&stage.source_id)?);
                }
                check.changes.insert(PROOF, &response);
                if let Some(ref jb) = journal_bytes {
                    check.changes.insert(UNDO_JOURNAL, jb.as_slice());
                }
                commit(store, check, &record.wire, f)?;
            }
            Ok(response)
        }
        "living.undo" => {
            let requested = if job.body.is_empty() {
                None
            } else {
                let doc = JsonValue::parse_bytes(job.body, f).map_err(|_| Error::Invalid)?;
                let v = doc.root();
                match v.kind() {
                    JsonKind::Object(0) => None,
                    JsonKind::Object(1) => Some(number::<u64>(field(v, "generation")?)?),
                    _ => return Err(Error::Invalid),
                }
            };
            let base_gen = base.generation();
            let mut entries = read_journal(&base, f)?;
            let target_gen = match requested {
                Some(g) if g < base_gen => g,
                Some(_) => return Err(Error::Invalid),
                None => undo_target(&entries, base_gen)?,
            };
            let target = store.pin_generation(PROJECT, target_gen, &[], f)?;
            if base.present() != target.present() {
                return Err(Error::Invalid);
            }
            let next_gen = base_gen.checked_add(1).ok_or(Error::Invalid)?;
            let mut journal_bytes = None;
            if base.revision(UNDO_JOURNAL).is_ok() {
                entries.push(JournalEntry {
                    generation: next_gen,
                    restored_from: Some(target_gen),
                });
                journal_bytes = Some(encode_journal(&entries, f)?);
            }
            for id in target.present() {
                if id == UNDO_JOURNAL {
                    continue;
                }
                check.changes.insert(id.as_str(), target.bytes(id)?);
            }
            if let Some(ref jb) = journal_bytes {
                check.changes.insert(UNDO_JOURNAL, jb.as_slice());
            }
            let receipt = format!(r#"["living.undo",{base_gen},{next_gen},{target_gen}]"#);
            let mut visible = String::from("{");
            for (i, id) in target.present().iter().enumerate() {
                if i > 0 {
                    visible.push(',');
                }
                let digest = match check.changes.get(id.as_str()) {
                    Some(bytes) => Sha256::digest(bytes),
                    None => target.revision(id)?.digest,
                };
                visible.push_str(&format!(r#""{id}":"{digest}""#));
            }
            visible.push('}');
            let raw = format!(
                r#"{{"outcome":"published","base_generation":{base_gen},"published_generation":{},"restored_from_generation":{target_gen},"visible":{visible}}}"#,
                next_gen
            );
            let response = JsonValue::parse(&raw, f)
                .map_err(|_| Error::Invalid)?
                .canonical(f)
                .map_err(|_| Error::Invalid)?
                .into_bytes();
            job.check(&response, f)?;
            if commit(store, check, receipt.as_bytes(), f)? != cs::Outcome::Published {
                return Err(Error::Invalid);
            }
            Ok(response)
        }
        _ => Err(Error::Invalid),
    }
}

/// An approval holds for one plan, in one project, from one reviewer.
fn review(project: &str, reviewer: &str, plan: &[u8]) -> String {
    let plan = Sha256::digest(plan);
    Sha256::digest(format!(r#"["press-review","{project}","{reviewer}","{plan}"]"#).as_bytes())
        .to_string()
}
