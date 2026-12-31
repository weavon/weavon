mod common;
use common::{book, clock, fuel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use weavon_base::{Fuel, hash::Sha256, json::JsonValue};
use weavon_book::*;
use weavon_change_set::{self as g, Disk, Found, Managed, Store};
use weavon_flow::{CrossRefSpec, FlowBlock, Freshness, LayoutDocument, PageModelConfig};
use weavon_proof_check::wire::{CheckerResult, replay_certificate};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    Stage,
    Swap,
    Interrupt,
}

struct Drive<D> {
    disk: Rc<RefCell<D>>,
    fault: Rc<Cell<Fault>>,
}

impl<D> Drive<D> {
    fn new(disk: D) -> Self {
        Self {
            disk: Rc::new(RefCell::new(disk)),
            fault: Rc::default(),
        }
    }
    fn writer(&self) -> Self {
        Self {
            disk: self.disk.clone(),
            fault: self.fault.clone(),
        }
    }
}
impl<D: Disk> Disk for Drive<D> {
    fn read(&mut self, path: &str, f: &mut Fuel) -> g::R<Option<Found>> {
        self.disk.borrow_mut().read(path, f)
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> g::R<g::V<String>> {
        self.disk.borrow_mut().list(path, limit, f)
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> g::R<bool> {
        self.disk.borrow_mut().make_dir(path, f)
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> g::R<bool> {
        if path.ends_with("/files/layout.json") {
            match self.fault.get() {
                Fault::Stage => return Err(g::Error::Io),
                Fault::Interrupt => std::panic::resume_unwind(Box::new("cut")),
                _ => {}
            }
        }
        self.disk.borrow_mut().create(path, bytes, f)
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> g::R<bool> {
        if self.fault.get() == Fault::Swap && to.starts_with("heads/") {
            return Err(g::Error::Io);
        }
        self.disk.borrow_mut().link(from, to, f)
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> g::R<()> {
        self.disk.borrow_mut().rename(from, to, f)
    }
    fn flush(&mut self, path: &str) -> g::R<()> {
        self.disk.borrow_mut().flush(path)
    }
    fn lock(&mut self) -> g::R<()> {
        self.disk.borrow_mut().lock()
    }
    fn unlock(&mut self) {
        self.disk.borrow_mut().unlock()
    }
}

fn parity<S: Store>(s: &BookSession<S>) {
    let snapshot = s.snapshot();
    assert_eq!(snapshot.absent(), ["references.json", "style.json"]);
    let cold = s.book().solve_cold_reference(&mut fuel()).unwrap();
    assert_eq!(&cold, s.book().committed_solution());
    let read = |id| snapshot.bytes(id).unwrap();
    s.verify(
        read(LAYOUT),
        read(CERTIFICATE),
        read(SOURCE),
        read(FRAME),
        &mut fuel(),
    )
    .unwrap();
    for id in [SOURCE, HISTORY] {
        assert_eq!(
            JsonValue::parse_bytes(read(id), &mut fuel())
                .unwrap()
                .canonical(&mut fuel())
                .unwrap()
                .as_bytes(),
            read(id)
        );
    }
}

fn exercise<D: Disk>(disk: D) {
    let drive = Drive::new(disk);
    let open = || {
        BookSession::recover(
            Managed::open(drive.writer(), &mut fuel()).unwrap(),
            "book",
            clock,
            &mut fuel(),
        )
        .unwrap()
    };
    let mut input = book(3, 5);
    input.chapters[0].blocks[0].cross_refs.push(CrossRefSpec {
        target_id: 4,
        extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
    });
    input.chapters[2].blocks[2].target_id = Some(4);
    input.chapters[1].blocks[3].floats.bottom = 1;
    input.chapters[1].blocks[4].note_lines = 18;
    let mut s = BookSession::create(drive.writer(), "book", input, clock, &mut fuel()).unwrap();
    parity(&s);
    let mut rival = open();
    let first = s.snapshot().clone();
    let edit = |s: &mut BookSession<Managed<Drive<D>>>| {
        s.edit_block(1, 0, FlowBlock::plain(5, 31), None, &mut fuel())
    };
    for fault in [Fault::Stage, Fault::Swap] {
        drive.fault.set(fault);
        let result = edit(&mut s);
        if fault == Fault::Stage {
            assert_eq!(
                result,
                Err(Error::Unpublished(g::Outcome::StageFailure {
                    failed_file: LAYOUT.into()
                }))
            );
        } else {
            assert_eq!(result, Err(Error::Unpublished(g::Outcome::SwapFailure)));
        }
        drive.fault.set(Fault::None);
        assert_eq!(&first, s.snapshot());
        assert_eq!(&first, open().snapshot());
    }
    drive.fault.set(Fault::Interrupt);
    let stopped =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| edit(&mut s))).unwrap_err();
    assert_eq!(stopped.downcast_ref::<&str>(), Some(&"cut"));
    drop(s);
    drive.fault.set(Fault::None);
    let mut s = open();
    assert_eq!(s.snapshot(), &first);
    s.set_style(
        PageModelConfig {
            recto_capacity_lines: 48,
            ..Default::default()
        },
        Some(1),
        &mut fuel(),
    )
    .unwrap();
    assert_eq!(open().snapshot(), &first);
    s.jump_to_page(10, &mut fuel()).unwrap();
    parity(&s);
    let second = s.snapshot().clone();
    assert_eq!(edit(&mut rival), Err(Error::StaleRead));
    assert_eq!(rival.snapshot(), &first);
    let mut restored = open();
    assert_eq!(restored.snapshot(), &second);
    restored.undo(&mut fuel()).unwrap();
    parity(&restored);
    assert_eq!(restored.snapshot().bytes(SOURCE), first.bytes(SOURCE));
    let mut again = open();
    again.redo(&mut fuel()).unwrap();
    parity(&again);
    assert_eq!(again.generation(), 4);
    assert_eq!(again.snapshot().bytes(FRAME), second.bytes(FRAME));
    assert_eq!(open().snapshot(), again.snapshot());
}

#[test]
fn memory_races_and_interruptions() {
    exercise(MemDisk::default());
}

#[cfg(all(feature = "std", unix))]
#[test]
fn filesystem_races_and_interruptions() {
    let root = std::env::temp_dir().join(format!("book-{}-{}", std::process::id(), clock()));
    std::fs::create_dir(&root).unwrap();
    exercise(FsDisk::new(&root).unwrap());
    let reopened = FsStore::open(FsDisk::new(&root).unwrap(), &mut fuel()).unwrap();
    let s = BookSession::recover(reopened, "book", clock, &mut fuel()).unwrap();
    assert_eq!(s.generation(), 4);
    parity(&s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn exact_bytes_and_rehashed_forgery_are_checked() {
    let s =
        BookSession::create(MemDisk::default(), "book", book(2, 3), clock, &mut fuel()).unwrap();
    let read = |id| s.snapshot().bytes(id).unwrap();
    let (l, c, b, p) = (read(LAYOUT), read(CERTIFICATE), read(SOURCE), read(FRAME));
    assert_eq!(
        replay_certificate(c, &mut fuel()),
        Ok(CheckerResult::Verified)
    );
    s.verify(l, c, b, p, &mut fuel()).unwrap();
    let mut accepted = 0;
    for i in 0..1000 {
        let mut corrupt = c.to_vec();
        corrupt[i * c.len() / 1000] ^= 1;
        accepted += usize::from(s.verify(l, &corrupt, b, p, &mut fuel()).is_ok());
    }
    assert_eq!(accepted, 0);
    assert!(s.verify(l, c, &b[..b.len() - 1], p, &mut fuel()).is_err());
    assert!(s.verify(l, c, b, &p[1..], &mut fuel()).is_err());
    let mut doc =
        LayoutDocument::from_json_verified(std::str::from_utf8(l).unwrap(), &mut fuel()).unwrap();
    let mut forged = std::str::from_utf8(c).unwrap().to_owned();
    let pos =
        forged.find("\"table_digest_sha256\":\"").unwrap() + "\"table_digest_sha256\":\"".len();
    let digit = if forged.as_bytes()[pos] == b'0' {
        "1"
    } else {
        "0"
    };
    forged.replace_range(pos..pos + 1, digit);
    doc.optimum_certificate_digest_sha256 = Some(Sha256::digest(forged.as_bytes()));
    let layout = doc.to_json(&mut fuel()).unwrap();
    assert!(
        s.verify(layout.as_bytes(), forged.as_bytes(), b, p, &mut fuel())
            .is_err()
    );
}

#[test]
fn adoption_of_an_absent_input_invalidates_pending_work() {
    let drive = Drive::new(MemDisk::default());
    let mut s =
        BookSession::create(drive.writer(), "book", book(2, 3), clock, &mut fuel()).unwrap();
    let before = s.snapshot().clone();
    s.edit_block(1, 1, FlowBlock::plain(4, 30), Some(0), &mut fuel())
        .unwrap();
    let mut rival = Managed::open(drive.writer(), &mut fuel()).unwrap();
    let mut files: Vec<_> = before
        .present()
        .iter()
        .map(|id| g::Source {
            source_id: id,
            bytes: before.bytes(id).unwrap(),
            segmentation_version: "book.1",
            fingerprint: None,
        })
        .collect();
    files.push(g::Source {
        source_id: "style.json",
        bytes: b"{}",
        segmentation_version: "book.1",
        fingerprint: None,
    });
    rival
        .admit(&before, "external", &files, &mut fuel())
        .unwrap();
    assert_eq!(
        s.continue_pending(100_000, &mut fuel()),
        Err(Error::StaleRead)
    );
    assert_eq!(s.snapshot(), &before);
    assert_eq!(
        rival
            .pin("book", &[], &mut fuel())
            .unwrap()
            .bytes("style.json")
            .unwrap(),
        b"{}"
    );
}

#[test]
fn a_self_consistent_wrong_optimum_fails_grounded_replay() {
    use weavon_flow::{
        OptimumCandidate, OptimumCertificateInput, WireRational, build_optimum_certificate,
    };
    let s =
        BookSession::create(MemDisk::default(), "book", book(2, 3), clock, &mut fuel()).unwrap();
    let read = |id| s.snapshot().bytes(id).unwrap();
    let mut doc =
        LayoutDocument::from_json_verified(std::str::from_utf8(read(LAYOUT)).unwrap(), &mut fuel())
            .unwrap();
    let zero = WireRational::from_int(0);
    let chosen = OptimumCandidate {
        state_in: "start.flushed.1".into(),
        state_out: "wrong".into(),
        prefix_cost: zero,
        span_cost: zero,
        suffix_cost: zero,
        total_cost: zero,
        breaks: vec![2, 4, 6, 8, 10, 12],
    };
    let cert = build_optimum_certificate(
        &OptimumCertificateInput {
            cert_id: "cert_00000000000000010000000000000001",
            policy_id: doc.policy_id.as_deref().unwrap(),
            policy_version: "1.0.0",
            revision_id: &doc.revision_id,
            generation: doc.generation,
            source_bytes: read(SOURCE),
            frame_bytes: read(FRAME),
            page_count: doc.page_count,
            prefix_cut: 0,
            suffix_cut: 12,
            chosen: chosen.clone(),
            candidates: vec![chosen],
            least_outside_window: None,
        },
        &mut fuel(),
    )
    .unwrap();
    let raw = cert.certificate_json.as_bytes();
    doc.optimum_certificate_digest_sha256 = Some(cert.certificate_digest_sha256);
    let forged = doc.to_json(&mut fuel()).unwrap();
    assert_eq!(
        replay_certificate(raw, &mut fuel()),
        Ok(CheckerResult::Verified)
    );
    assert_eq!(
        s.verify(
            forged.as_bytes(),
            raw,
            read(SOURCE),
            read(FRAME),
            &mut fuel()
        ),
        Err(Error::Proof(weavon_proof_check::Error::Mismatch))
    );
}

struct AlteredAttempt {
    store: MemStore,
    file: &'static str,
    whitespace: bool,
}

impl Store for AlteredAttempt {
    fn pin(&mut self, project: &str, absent: &[&str], f: &mut Fuel) -> g::R<g::Snapshot> {
        self.store.pin(project, absent, f)
    }
    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> g::R<g::Snapshot> {
        self.store.pin_generation(project, generation, absent, f)
    }
    fn history(&mut self, project: &str, f: &mut Fuel) -> g::R<g::V<g::GenerationSummary>> {
        self.store.history(project, f)
    }
    fn recover(&mut self, project: &str, binding: g::D, f: &mut Fuel) -> g::R<Option<g::Commit>> {
        self.store.recover(project, binding, f)
    }
    fn commit(
        &mut self,
        a: g::Attempt<'_>,
        check: &mut dyn g::Readback,
        f: &mut Fuel,
    ) -> g::R<g::Commit> {
        let mut writes = a.writes.to_vec();
        let item = writes
            .iter_mut()
            .find(|w| w.source_id == self.file)
            .unwrap();
        let mut bytes = item.bytes.to_vec();
        if self.whitespace {
            bytes.push(b' ');
            LayoutDocument::from_json_verified(std::str::from_utf8(&bytes).unwrap(), &mut fuel())
                .unwrap();
        } else {
            bytes[0] ^= 1;
        }
        item.bytes = &bytes;
        self.store.commit(
            g::Attempt {
                writes: &writes,
                ..a
            },
            check,
            f,
        )
    }
}

#[test]
fn readback_refuses_every_altered_stage_before_the_swap() {
    let s =
        BookSession::create(MemDisk::default(), "book", book(2, 3), clock, &mut fuel()).unwrap();
    let base = s.snapshot().clone();
    let mut store = s.into_store();
    for (file, whitespace) in [
        (SOURCE, false),
        (FRAME, false),
        (LAYOUT, false),
        (LAYOUT, true),
        (CERTIFICATE, false),
        (HISTORY, false),
    ] {
        let mut s = BookSession::recover(
            AlteredAttempt {
                store,
                file,
                whitespace,
            },
            "book",
            clock,
            &mut fuel(),
        )
        .unwrap();
        let result = s.edit_block(1, 1, FlowBlock::plain(4, 30), None, &mut fuel());
        assert_eq!(result, Err(Error::Store(g::Error::Reanalyze)), "{file}");
        assert_eq!(s.snapshot(), &base);
        store = s.into_store().store;
        assert_eq!(
            store
                .pin("book", &["references.json", "style.json"], &mut fuel())
                .unwrap(),
            base
        );
    }
    let recovered = BookSession::recover(store, "book", clock, &mut fuel()).unwrap();
    assert_eq!(recovered.snapshot(), &base);
    parity(&recovered);
}

fn drive_and_session() -> (Drive<MemDisk>, BookSession<Managed<Drive<MemDisk>>>) {
    let drive = Drive::new(MemDisk::default());
    let s = BookSession::create(drive.writer(), "book", book(3, 5), clock, &mut fuel()).unwrap();
    (drive, s)
}

fn reopen(drive: &Drive<MemDisk>) -> Result<BookSession<Managed<Drive<MemDisk>>>> {
    let store = Managed::open(drive.writer(), &mut fuel()).unwrap();
    BookSession::recover(store, "book", clock, &mut fuel())
}

#[test]
fn a_failed_publication_keeps_the_resolved_job_for_a_retry() {
    for fault in [Fault::Stage, Fault::Swap] {
        let (drive, mut s) = drive_and_session();
        let first = s.snapshot().clone();
        let p = s.move_chapter(2, 0, Some(0), &mut fuel()).unwrap();
        let planned = s.pending_view(&mut fuel()).unwrap().source;
        drive.fault.set(fault);
        for _ in 0..2 {
            assert!(matches!(
                s.continue_job(p.id, 100_000, &mut fuel()),
                Err(Error::Unpublished(_))
            ));
            assert!(matches!(
                s.jump_to_page(5, &mut fuel()).err(),
                Some(Error::Unpublished(_))
            ));
            assert_eq!(s.pending(), Some(p));
            assert_eq!(s.pending_view(&mut fuel()).unwrap().source, planned);
            assert_eq!(s.snapshot(), &first);
        }
        drive.fault.set(Fault::None);
        let done = s.jump_to_page(5, &mut fuel()).unwrap().completed.unwrap();
        assert_eq!((done.id, done.freshness), (p.id, Freshness::Exact));
        assert_eq!(s.snapshot().bytes(SOURCE).unwrap(), planned);
        parity(&s);
        assert_eq!(reopen(&drive).unwrap().snapshot(), s.snapshot());
        s.undo(&mut fuel()).unwrap();
        assert_eq!(s.snapshot().bytes(SOURCE), first.bytes(SOURCE));
    }
}

#[test]
fn a_failed_second_edit_leaves_the_first_one_alone() {
    let (drive, mut s) = drive_and_session();
    let p = s
        .edit_block(0, 0, FlowBlock::plain(0, 30), Some(0), &mut fuel())
        .unwrap();
    let planned = s.pending_view(&mut fuel()).unwrap().source;
    drive.fault.set(Fault::Stage);
    let second =
        |s: &mut BookSession<_>| s.jump_and_edit(6, 0, FlowBlock::plain(5, 31), &mut fuel());
    assert!(matches!(second(&mut s), Err(Error::Unpublished(_))));
    drive.fault.set(Fault::None);
    let too_tall = s.jump_and_edit(6, 0, FlowBlock::plain(5, 500), &mut fuel());
    assert!(matches!(too_tall, Err(Error::Flow(_))));
    assert_eq!(s.pending(), Some(p));
    assert_eq!(s.pending_view(&mut fuel()).unwrap().source, planned);
    s.continue_job(p.id, 100_000, &mut fuel()).unwrap();
    assert_eq!(s.snapshot().bytes(SOURCE).unwrap(), planned);
    parity(&s);
}

#[test]
fn a_pending_edit_with_no_legal_layout_is_dropped() {
    let (_, mut s) = drive_and_session();
    let first = s.snapshot().clone();
    let p = s
        .edit_block(0, 0, FlowBlock::plain(0, 500), Some(0), &mut fuel())
        .unwrap();
    assert_eq!(p.freshness, Freshness::Pending);
    assert!(matches!(
        s.jump_to_page(5, &mut fuel()).err(),
        Some(Error::Flow(_))
    ));
    assert_eq!(s.pending(), None);
    assert_eq!(s.snapshot(), &first);
    assert_eq!(s.jump_to_page(5, &mut fuel()).unwrap().generation, 1);
}

#[test]
fn recovery_refuses_an_admitted_generation_and_keeps_its_files() {
    let (drive, s) = drive_and_session();
    let base = s.snapshot().clone();
    let mut rival = Managed::open(drive.writer(), &mut fuel()).unwrap();
    let files: Vec<_> = base
        .present()
        .iter()
        .map(|id| g::Source {
            source_id: id,
            bytes: base.bytes(id).unwrap(),
            segmentation_version: "book.1",
            fingerprint: None,
        })
        .collect();
    rival.admit(&base, "external", &files, &mut fuel()).unwrap();
    assert_eq!(reopen(&drive).err(), Some(Error::Invalid));
    let kept = rival.pin("book", &[], &mut fuel()).unwrap();
    assert_eq!(kept.generation(), 2);
    for id in base.present() {
        assert_eq!(kept.bytes(id), base.bytes(id));
    }
}

const V1: [(&str, &[u8]); 5] = [
    (CERTIFICATE, include_bytes!("fixtures/v1/certificate.json")),
    (FRAME, include_bytes!("fixtures/v1/frame.bin")),
    (HISTORY, include_bytes!("fixtures/v1/history.json")),
    (LAYOUT, include_bytes!("fixtures/v1/layout.json")),
    (SOURCE, include_bytes!("fixtures/v1/source.json")),
];

struct Accept;

impl g::Readback for Accept {
    fn validate(&mut self, _: &g::Snapshot, _: &[g::Stage], _: &mut Fuel) -> g::R<()> {
        Ok(())
    }
    fn reanalyze(&mut self, _: &g::Snapshot, _: &mut Fuel) -> g::R<String> {
        Err(g::Error::Reanalyze)
    }
}

fn v1_store() -> MemStore {
    let empty = V1.map(|(source_id, _)| g::Source {
        source_id,
        bytes: &[],
        segmentation_version: "book.1",
        fingerprint: None,
    });
    let mut store =
        Managed::create(MemDisk::default(), "book", "empty", 0, &empty, &mut fuel()).unwrap();
    let absent = ["references.json", "style.json"];
    let base = store.pin("book", &absent, &mut fuel()).unwrap();
    let rows = V1.map(|(id, _)| {
        let digest = base.revision(id).unwrap().digest;
        format!(
            r#"{{"analysis":{{"segmentation_version":"book.1"}},"digest":"{digest}","source_id":"{id}"}}"#
        )
    });
    let reads = format!(
        r#"{{"absent":["references.json","style.json"],"project_id":"book","revisions":[{}]}}"#,
        rows.join(",")
    );
    let receipt = Sha256::digest(V1[0].1);
    let writes = V1.map(|(source_id, bytes)| g::Write {
        source_id,
        before: base.revision(source_id).unwrap().digest,
        bytes,
        receipt,
    });
    let attempt = g::Attempt {
        base: &base.bind(reads.as_bytes(), &mut fuel()).unwrap(),
        writes: &writes,
        gate: g::Gate::Ready,
        plan_digest: receipt,
    };
    let commit = store.commit(attempt, &mut Accept, &mut fuel()).unwrap();
    assert_eq!(commit.outcome, g::Outcome::Published);
    store
}

#[test]
fn a_version_1_book_recovers_and_its_next_revision_is_version_2() {
    let policy = |layout: &[u8]| {
        LayoutDocument::from_json_verified(std::str::from_utf8(layout).unwrap(), &mut fuel())
            .unwrap()
            .policy_id
            .unwrap()
    };
    let mut s = BookSession::recover(v1_store(), "book", clock, &mut fuel()).unwrap();
    let first = s.snapshot().clone();
    for (id, bytes) in V1 {
        assert_eq!(first.bytes(id).unwrap(), bytes);
    }
    parity(&s);
    s.edit_block(0, 0, FlowBlock::plain(0, 30), Some(0), &mut fuel())
        .unwrap();
    let view = s.pending_view(&mut fuel()).unwrap();
    assert_eq!(policy(view.layout.as_bytes()), "book.frame_v2");
    s.continue_pending(100_000, &mut fuel()).unwrap();
    assert_eq!(s.snapshot().bytes(SOURCE).unwrap(), view.source);
    let mut s = BookSession::recover(s.into_store(), "book", clock, &mut fuel()).unwrap();
    parity(&s);
    s.undo(&mut fuel()).unwrap();
    parity(&s);
    let read = |id| s.snapshot().bytes(id).unwrap();
    assert_eq!(policy(read(LAYOUT)), "book.frame_v2");
    assert!(read(FRAME).starts_with(b"WBK\x02"));
    assert_eq!(s.book().chapter_blocks(0).unwrap()[0].base_lines, 28);
    let [(_, c), (_, p), _, (_, l), (_, b)] = V1;
    assert_eq!(verify_revision(l, c, b, p, &mut fuel()), Ok(()));
}

#[test]
fn each_revision_verifies_alone_in_both_layout_forms() {
    let (_, mut s) = drive_and_session();
    let mut kept = Vec::new();
    for lines in [29, 30, 31] {
        s.edit_block(1, 2, FlowBlock::plain(7, lines), None, &mut fuel())
            .unwrap();
        let full = s.full_layout(&mut fuel()).unwrap();
        kept.push((s.snapshot().clone(), full.to_json(&mut fuel()).unwrap()));
    }
    for (snapshot, full) in &kept {
        let read = |id| snapshot.bytes(id).unwrap();
        let (c, b, p) = (read(CERTIFICATE), read(SOURCE), read(FRAME));
        for layout in [read(LAYOUT), full.as_bytes()] {
            assert_eq!(s.verify(layout, c, b, p, &mut fuel()), Ok(()));
            assert_eq!(verify_revision(layout, c, b, p, &mut fuel()), Ok(()));
        }
    }
    let read = |i: usize, id| kept[i].0.bytes(id).unwrap();
    for mixed in [SOURCE, FRAME, LAYOUT, CERTIFICATE] {
        let pick = |id| read(usize::from(id == mixed), id);
        let result = verify_revision(
            pick(LAYOUT),
            pick(CERTIFICATE),
            pick(SOURCE),
            pick(FRAME),
            &mut fuel(),
        );
        assert!(result.is_err(), "{mixed}");
    }
}

/// A forced chapter break gives the frame of the two-page layout that the one-chapter book may
/// also use. The forged pins all agree, so only a new solve can refuse it.
#[test]
fn a_legal_layout_that_is_not_the_optimum_is_refused() {
    use weavon_flow::{
        OptimumCandidate, OptimumCertificateInput, WireRational, build_optimum_certificate,
    };
    let mut input = book(1, 2);
    for b in &mut input.chapters[0].blocks {
        b.base_lines = 20;
    }
    let open = |input: BookInput| {
        BookSession::create(MemDisk::default(), "book", input, clock, &mut fuel()).unwrap()
    };
    let optimum = open(input.clone());
    let second = input.chapters[0].blocks.split_off(1);
    input.chapters.push(weavon_flow::ChapterInput {
        island_id: "isl_1".into(),
        chapter_ref: "1".into(),
        blocks: second,
    });
    let loose = open(input);
    assert_eq!(optimum.book().committed_solution().total_cost, 116);
    assert_eq!(loose.book().committed_solution().total_cost, 4072);
    let source = optimum.snapshot().bytes(SOURCE).unwrap();
    let frame = loose.snapshot().bytes(FRAME).unwrap();
    let mut doc = loose.full_layout(&mut fuel()).unwrap();
    let zero = WireRational::from_int(0);
    let total = WireRational::from_int(4072);
    let chosen = OptimumCandidate {
        state_in: "start.flushed.1".into(),
        state_out: "end.flushed.3".into(),
        prefix_cost: zero,
        span_cost: total,
        suffix_cost: zero,
        total_cost: total,
        breaks: vec![2, 4],
    };
    let cert = build_optimum_certificate(
        &OptimumCertificateInput {
            cert_id: "cert_00000000000000010000000000000001",
            policy_id: "book.frame_v2",
            policy_version: "1.0.0",
            revision_id: "book.1.1",
            generation: 1,
            source_bytes: source,
            frame_bytes: frame,
            page_count: 2,
            prefix_cut: 0,
            suffix_cut: 4,
            chosen: chosen.clone(),
            candidates: vec![chosen],
            least_outside_window: None,
        },
        &mut fuel(),
    )
    .unwrap();
    doc.source_digest_sha256 = cert.source_digest_sha256;
    doc.optimum_certificate_digest_sha256 = Some(cert.certificate_digest_sha256);
    let layout = doc.to_json(&mut fuel()).unwrap();
    let raw = cert.certificate_json.as_bytes();
    assert_eq!(
        replay_certificate(raw, &mut fuel()),
        Ok(CheckerResult::Verified)
    );
    assert_eq!(
        verify_revision(layout.as_bytes(), raw, source, frame, &mut fuel()),
        Err(Error::Proof(weavon_proof_check::Error::Mismatch))
    );
}
