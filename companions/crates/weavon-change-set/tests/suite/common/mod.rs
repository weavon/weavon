#![forbid(unsafe_code)]

mod model;
mod probe;
pub use model::Model;
pub use probe::{Act, Probe, When};

use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use weavon_base::{Fuel, hash::Sha256};
use weavon_change_set::*;

pub const PROJECT: &str = "project.growth";
pub const NAMES: [&str; 5] = [
    "data.xlsx",
    "deck.pptx",
    "paper.pdf",
    "paper.tex",
    "report.docx",
];
/// The files that `edit` changes. The other files stay pinned.
pub const WRITES: [&str; 3] = ["data.xlsx", "paper.pdf", "paper.tex"];

/// The disk operations of [`Managed::open`] on a project with one generation.
pub const OPEN: usize = 3;

pub fn fuel() -> Fuel {
    Fuel::new(1 << 30, usize::MAX, 32)
}
pub fn sha(bytes: &[u8]) -> D {
    Sha256::digest(bytes)
}

/// Storage that several stores can open at the same time.
#[derive(Clone)]
pub enum World {
    Mem(Arc<Mutex<MemDisk>>),
    #[cfg(unix)]
    Fs(Arc<TempRoot>),
    Model(Arc<Mutex<Model>>),
}

/// One world for each store of this platform.
#[cfg(unix)]
pub const WORLDS: [fn() -> World; 2] = [World::mem, World::fs];
#[cfg(not(unix))]
pub const WORLDS: [fn() -> World; 1] = [World::mem];

#[cfg(unix)]
pub struct TempRoot(pub PathBuf);
#[cfg(unix)]
impl Drop for TempRoot {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(unix)]
pub fn temp_root() -> TempRoot {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent =
        std::env::var_os("CHANGE_SET_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = parent.join(format!("change-set-{}-{n}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    TempRoot(root)
}

impl World {
    pub fn mem() -> Self {
        Self::Mem(Arc::default())
    }
    #[cfg(unix)]
    pub fn fs() -> Self {
        Self::Fs(Arc::new(temp_root()))
    }
    pub fn model() -> Self {
        Self::Model(Arc::default())
    }
    pub fn disk(&self) -> Box<dyn Disk + Send> {
        match self {
            Self::Mem(disk) => Box::new(probe::Shared(disk.clone())),
            Self::Model(disk) => Box::new(probe::Shared(disk.clone())),
            #[cfg(unix)]
            Self::Fs(root) => {
                let disk = FsDisk::new(&root.0).unwrap();
                Box::new(disk.with_lease(Duration::from_millis(20)))
            }
        }
    }
    /// A disk that calls `step` before and after each operation.
    pub fn probe(&self, step: impl FnMut(When, &str) -> Act + Send + 'static) -> Probe {
        Probe {
            inner: self.disk(),
            step: Box::new(step),
        }
    }
    pub fn plain(&self) -> Probe {
        self.probe(|_, _| Act::Go)
    }
    pub fn open(&self) -> Managed<Probe> {
        Managed::open(self.plain(), &mut fuel()).unwrap()
    }
    pub fn create_at(&self, generation: u64) -> Managed<Probe> {
        create(self.plain(), generation).unwrap()
    }
    pub fn pin(&self) -> Snapshot {
        pin(&mut self.open())
    }
    /// The entry names of one directory, sorted.
    pub fn list(&self, path: &str) -> Vec<String> {
        let mut names = self
            .disk()
            .list(path, usize::MAX, &mut fuel())
            .unwrap()
            .into_vec();
        names.sort();
        names
    }
}

pub fn content(name: &str, tag: &str) -> Vec<u8> {
    format!("{name} {tag} ").repeat(20).into_bytes()
}

pub fn sources<'a>(files: &'a [(&'a str, Vec<u8>)]) -> Vec<Source<'a>> {
    let source = |(source_id, bytes): &'a (&'a str, Vec<u8>)| Source {
        source_id,
        bytes,
        segmentation_version: "seg.1",
        fingerprint: None,
    };
    files.iter().map(source).collect()
}

pub fn files(tag: &str) -> Vec<(&'static str, Vec<u8>)> {
    NAMES.iter().map(|n| (*n, content(n, tag))).collect()
}

pub fn create<T: Disk>(disk: T, generation: u64) -> R<Managed<T>> {
    let files = files("base");
    Managed::create(
        disk,
        PROJECT,
        "growth",
        generation,
        &sources(&files),
        &mut fuel(),
    )
}

pub fn pin<T: Disk>(store: &mut Managed<T>) -> Snapshot {
    store.pin(PROJECT, &["optional.tex"], &mut fuel()).unwrap()
}

pub fn revision_row(r: Revision<'_>) -> String {
    let fingerprint = r
        .fingerprint
        .map_or(String::new(), |d| format!(r#""fingerprint":"{d}","#));
    format!(
        r#"{{"analysis":{{{fingerprint}"segmentation_version":"{}"}},"digest":"{}","source_id":"{}"}}"#,
        r.segmentation_version, r.digest, r.source_id
    )
}

/// The canonical RFC 11 read set of a snapshot, from its public view.
pub fn read_set(s: &Snapshot) -> String {
    let rows: Vec<_> = s
        .present()
        .iter()
        .map(|id| revision_row(s.revision(id).unwrap()))
        .collect();
    let absent: Vec<_> = s.absent().iter().map(|x| format!("\"{x}\"")).collect();
    format!(
        r#"{{"absent":[{}],"dependent_ids":["delta"],"derivations":[{{"derived_id":"paper.pdf","source_id":"paper.tex"}}],"number_graph_sha256":"{}","project_id":"{}","revisions":[{}],"text_inventory":[]}}"#,
        absent.join(","),
        sha(b"graph"),
        s.project_id(),
        rows.join(",")
    )
}

/// What the host reads when it runs its analysis on another generation. A PDF
/// that is gone has no source.
pub fn analysis(s: &Snapshot) -> String {
    let reads = read_set(s);
    if s.revision("paper.pdf").is_ok() {
        return reads;
    }
    let pair = r#"{"derived_id":"paper.pdf","source_id":"paper.tex"}"#;
    assert!(reads.contains(pair));
    reads.replace(pair, "")
}

pub fn bind(s: &Snapshot) -> ReadSet {
    s.bind(read_set(s).as_bytes(), &mut fuel()).unwrap()
}

/// New bytes for the files in `WRITES`, and everything that an attempt borrows.
pub struct Edit {
    pub base: ReadSet,
    pub tag: String,
    outputs: Vec<(&'static str, Vec<u8>)>,
}

impl Edit {
    pub fn new(base: &Snapshot, tag: &str) -> Self {
        Self {
            base: bind(base),
            tag: tag.into(),
            outputs: WRITES.iter().map(|n| (*n, content(n, tag))).collect(),
        }
    }
    pub fn writes(&self) -> Vec<Write<'_>> {
        let write = |(source_id, bytes)| Write {
            source_id,
            before: self.base.snapshot().revision(source_id).unwrap().digest,
            bytes,
            receipt: sha(&[b"receipt ", bytes].concat()),
        };
        let outputs = self.outputs.iter().map(|(id, x)| (*id, x.as_slice()));
        outputs.map(write).collect()
    }
    pub fn attempt<'a>(&'a self, writes: &'a [Write<'a>]) -> Attempt<'a> {
        Attempt {
            base: &self.base,
            writes,
            gate: Gate::Ready,
            plan_digest: sha(self.tag.as_bytes()),
        }
    }
    pub fn binding(&self) -> D {
        self.attempt(&self.writes()).binding(&mut fuel()).unwrap()
    }
    pub fn commit<T: Disk>(&self, store: &mut Managed<T>) -> R<Commit> {
        store.commit(
            self.attempt(&self.writes()),
            &mut Independent(self),
            &mut fuel(),
        )
    }
    /// What the requirement says about the published commit.
    pub fn expected(&self) -> Commit {
        let base = self.base.snapshot();
        let f = &mut fuel();
        let (mut staged, mut visible) = (V::new(), V::new());
        for w in self.writes() {
            let stage = Stage {
                source_id: w.source_id.into(),
                before: w.before,
                after: sha(w.bytes),
                receipt: w.receipt,
            };
            staged.push(stage, f).unwrap();
        }
        for id in base.present() {
            visible.push((id.clone(), sha(self.after(id))), f).unwrap();
        }
        Commit {
            outcome: Outcome::Published,
            rechecked_tree: self.base.digest(),
            staged,
            visible_generation: base.generation() + 1,
            visible,
        }
    }
    /// The bytes of a file after this edit.
    pub fn after(&self, id: &str) -> &[u8] {
        match self.outputs.iter().find(|(name, _)| *name == id) {
            Some((_, bytes)) => bytes,
            None => self.base.snapshot().bytes(id).unwrap(),
        }
    }
    pub fn assert_visible(&self, s: &Snapshot) {
        assert_eq!(s.generation(), self.base.snapshot().generation() + 1);
        assert_eq!(s.present(), self.base.snapshot().present());
        for id in s.present() {
            assert_eq!(s.bytes(id).unwrap(), self.after(id), "{id}");
            assert_eq!(s.revision(id).unwrap().digest, sha(self.after(id)));
        }
    }
}

/// Compares every byte of a candidate with the edit.
pub struct Independent<'a>(pub &'a Edit);
impl Readback for Independent<'_> {
    fn validate(&mut self, candidate: &Snapshot, stages: &[Stage], _: &mut Fuel) -> R<()> {
        self.0.assert_visible(candidate);
        assert_eq!(stages, &*self.0.expected().staged);
        Ok(())
    }
    fn reanalyze(&mut self, now: &Snapshot, _: &mut Fuel) -> R<String> {
        Ok(analysis(now))
    }
}

pub fn no_check() -> impl Readback {
    struct Skip;
    impl Readback for Skip {
        fn validate(&mut self, _: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
            Ok(())
        }
    }
    Skip
}

/// Put another revision with these files in place of the only generation.
pub fn replace_head(world: &World, generation: u64, sources: &[Source<'_>]) {
    let f = &mut fuel();
    let other = World::mem();
    Managed::create(other.plain(), PROJECT, "other", generation, sources, f).unwrap();
    let parent = format!("generations/{generation:020}");
    let dir = format!("{parent}/{}", other.list(&parent)[0]);
    let (mut from, mut to) = (other.disk(), world.disk());
    for dir in [dir.clone(), format!("{dir}/files")] {
        assert!(to.make_dir(&dir, f).unwrap());
    }
    let mut copy = |path: &str| {
        let bytes = from.read(path, f).unwrap().unwrap().bytes;
        assert!(to.create(path, &bytes, f).unwrap());
    };
    copy(&format!("{dir}/manifest.json"));
    copy(&format!("{dir}/pointer.json"));
    for file in sources {
        copy(&format!("{dir}/files/{}", file.source_id));
    }
    assert!(to.link(&format!("{dir}/pointer.json"), "new", f).unwrap());
    to.rename("new", "heads/first", f).unwrap();
}

/// The base after a commit that did not publish.
pub fn assert_kept(commit: &Commit, base: &Snapshot) {
    assert_eq!(commit.visible_generation, base.generation());
    let digests = |id: &String| (id.clone(), base.revision(id).unwrap().digest);
    let expected: Vec<_> = base.present().iter().map(digests).collect();
    assert_eq!(*commit.visible, *expected);
}
