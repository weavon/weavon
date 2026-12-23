//! A model of the in-place edit of `weavon edit`, with a search of all its states.
//!
//! [`PROTOCOL`] has the steps of `run` in
//! `crates/weavon-cli/src/subcommands/edit.rs` and of `Wording::publish` in
//! `crates/weavon-cli/src/subcommands/publish.rs`. No test compares this list
//! with the two files, so change them together.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Content {
    Original,
    Edited,
    Foreign,
    Broken,
}
use Content::{Broken, Edited, Foreign, Original};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct File {
    content: Content,
    synced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct NamedFiles {
    source: Option<Content>,
    undo: Option<Content>,
    lock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Folder {
    source: Option<File>,
    undo: Option<File>,
    lock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Change {
    Source(Option<File>),
    Undo(Option<File>),
    Lock(bool),
}

impl Folder {
    fn apply(&mut self, change: Change) {
        match change {
            Change::Source(file) => self.source = file,
            Change::Undo(file) => self.undo = file,
            Change::Lock(present) => self.lock = present,
        }
    }

    fn image(&self, content: fn(File) -> Content) -> NamedFiles {
        NamedFiles {
            source: self.source.map(content),
            undo: self.undo.map(content),
            lock: self.lock,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Disk {
    live: Folder,
    last_synced: Folder,
    unsynced: Vec<Change>,
}

impl Disk {
    fn from_image(image: NamedFiles) -> Disk {
        let file = |content| File {
            content,
            synced: true,
        };
        let folder = Folder {
            source: image.source.map(file),
            undo: image.undo.map(file),
            lock: image.lock,
        };
        Disk {
            live: folder,
            last_synced: folder,
            unsynced: Vec::new(),
        }
    }

    fn change(&mut self, change: Change) {
        self.live.apply(change);
        self.unsynced.push(change);
    }

    fn sync_folder(&mut self) {
        self.last_synced = self.live;
        self.unsynced.clear();
    }

    fn live(&self) -> NamedFiles {
        self.live.image(|file| file.content)
    }

    /// The model takes the worst case. A power cut keeps any subset of the
    /// changes since the last folder sync, and breaks each file with no sync.
    fn after_power_cut(&self) -> impl Iterator<Item = NamedFiles> {
        (0u32..1 << self.unsynced.len()).map(|kept| {
            let mut folder = self.last_synced;
            for (at, &change) in self.unsynced.iter().enumerate() {
                if kept & (1 << at) != 0 {
                    folder.apply(change);
                }
            }
            folder.image(|file| if file.synced { file.content } else { Broken })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Temp {
    Draft,
    UndoCopy,
}
use Temp::{Draft, UndoCopy};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Step {
    CheckSource,
    Write(Temp),
    Sync(Temp),
    Reread(Temp),
    TakeLock,
    LinkUndo,
    SyncFolder,
    Rename,
    RemoveUndoCopy,
    RemoveLock,
    RemoveDraft,
}
use Step::{CheckSource, LinkUndo, Rename, Reread, Sync, SyncFolder, TakeLock, Write};

const PROTOCOL: [Step; 14] = [
    CheckSource,
    Write(Draft),
    Sync(Draft),
    Reread(Draft),
    CheckSource,
    TakeLock,
    Write(UndoCopy),
    Sync(UndoCopy),
    Reread(UndoCopy),
    LinkUndo,
    SyncFolder,
    CheckSource,
    Rename,
    SyncFolder,
];

const CLEANUP: [Step; 3] = [Step::RemoveUndoCopy, Step::RemoveLock, Step::RemoveDraft];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum State {
    Running { next: usize },
    Published { next_cleanup: usize },
    Refused { next_cleanup: usize },
    Killed,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Editor {
    state: State,
    draft: Option<File>,
    undo_copy: Option<File>,
    has_lock: bool,
}

impl Editor {
    fn new() -> Editor {
        Editor {
            state: State::Running { next: 0 },
            draft: None,
            undo_copy: None,
            has_lock: false,
        }
    }

    fn next_step(&self, protocol: &[Step]) -> Option<Step> {
        match self.state {
            State::Running { next } => protocol.get(next).copied(),
            State::Published { next_cleanup } | State::Refused { next_cleanup } => {
                CLEANUP.get(next_cleanup).copied()
            }
            State::Killed => None,
        }
    }

    fn temp(&mut self, temp: Temp) -> &mut Option<File> {
        match temp {
            Draft => &mut self.draft,
            UndoCopy => &mut self.undo_copy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct World {
    disk: Disk,
    editors: Vec<Editor>,
    foreign_saves: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Done(usize, Step),
    Failed(usize, Step),
    WroteWrongBytes(usize, Temp),
    Kill(usize),
    ForeignSave,
    PowerCut,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Done(editor, step) => write!(f, "{editor}:{step:?}"),
            Event::Failed(editor, step) => write!(f, "{editor}:{step:?} fails"),
            Event::WroteWrongBytes(editor, temp) => {
                write!(f, "{editor}:Write({temp:?}) writes wrong bytes")
            }
            Event::Kill(editor) => write!(f, "{editor} is killed"),
            Event::ForeignSave => f.write_str("foreign save"),
            Event::PowerCut => f.write_str("power cut"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Violation {
    SourceBroken,
    OriginalLost,
    ChangeOverwritten,
    EditLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForeignSaves {
    Always,
    ExceptBetweenTheLastCheckAndTheRename,
}

#[derive(Debug, Default)]
struct Search {
    states: usize,
    images: BTreeSet<NamedFiles>,
    failures_after_the_rename: BTreeSet<usize>,
    violation: Option<(Violation, Vec<String>)>,
}

enum Stop {
    Refused,
    Violated(Violation),
}

fn run_step(world: &mut World, editor: usize, step: Step) -> Result<(), Stop> {
    let disk = &mut world.disk;
    let editor = &mut world.editors[editor];
    let live = disk.live();
    let ensure = |holds: bool| if holds { Ok(()) } else { Err(Stop::Refused) };
    let intended = |temp| match temp {
        Draft => Edited,
        UndoCopy => Original,
    };
    match step {
        CheckSource => ensure(live.source == Some(Original))?,
        Write(temp) => {
            *editor.temp(temp) = Some(File {
                content: intended(temp),
                synced: false,
            });
        }
        Sync(temp) => {
            if let Some(file) = editor.temp(temp) {
                file.synced = true;
            }
        }
        Reread(temp) => {
            ensure(editor.temp(temp).map(|file| file.content) == Some(intended(temp)))?;
        }
        TakeLock => {
            ensure(!live.lock)?;
            editor.has_lock = true;
            disk.change(Change::Lock(true));
        }
        LinkUndo if live.undo.is_none() => disk.change(Change::Undo(editor.undo_copy)),
        LinkUndo => ensure(live.undo == Some(Original))?,
        SyncFolder => disk.sync_folder(),
        Rename => {
            disk.change(Change::Source(editor.draft.take()));
            if live.source != Some(Original) {
                return Err(Stop::Violated(Violation::ChangeOverwritten));
            }
        }
        Step::RemoveUndoCopy => editor.undo_copy = None,
        Step::RemoveLock if editor.has_lock => {
            editor.has_lock = false;
            disk.change(Change::Lock(false));
        }
        Step::RemoveLock => {}
        Step::RemoveDraft => editor.draft = None,
    }
    Ok(())
}

fn advance(editor: &mut Editor, protocol: &[Step]) {
    match &mut editor.state {
        State::Running { next } if *next + 1 == protocol.len() => {
            editor.state = State::Published { next_cleanup: 0 };
        }
        State::Running { next } => *next += 1,
        State::Published { next_cleanup } | State::Refused { next_cleanup } => *next_cleanup += 1,
        State::Killed => {}
    }
}

fn refuse(editor: &mut Editor) {
    editor.state = State::Refused { next_cleanup: 0 };
}

impl State {
    fn is_published(self) -> bool {
        matches!(self, State::Published { .. })
    }
}

fn check_image(world: &World, image: NamedFiles) -> Result<(), Violation> {
    let published = world
        .editors
        .iter()
        .any(|editor| editor.state.is_published());
    match image.source {
        None | Some(Broken) => Err(Violation::SourceBroken),
        Some(Edited) if image.undo != Some(Original) => Err(Violation::OriginalLost),
        _ if published && image.undo != Some(Original) => Err(Violation::OriginalLost),
        Some(Original) if published => Err(Violation::EditLost),
        _ => Ok(()),
    }
}

fn successors(
    world: &World,
    protocol: &[Step],
    saves: ForeignSaves,
    search: &mut Search,
) -> Vec<(Event, Result<World, Violation>)> {
    let mut found = Vec::new();
    for at in 0..world.editors.len() {
        let Some(step) = world.editors[at].next_step(protocol) else {
            continue;
        };

        let mut done = world.clone();
        match run_step(&mut done, at, step) {
            Ok(()) => {
                advance(&mut done.editors[at], protocol);
                found.push((Event::Done(at, step), Ok(done)));
            }
            Err(Stop::Refused) => {
                refuse(&mut done.editors[at]);
                found.push((Event::Failed(at, step), Ok(done)));
            }
            Err(Stop::Violated(violation)) => found.push((Event::Done(at, step), Err(violation))),
        }

        if let Write(temp) = step {
            let mut wrong = world.clone();
            *wrong.editors[at].temp(temp) = Some(File {
                content: Broken,
                synced: false,
            });
            advance(&mut wrong.editors[at], protocol);
            found.push((Event::WroteWrongBytes(at, temp), Ok(wrong)));
        }

        let mut failed = world.clone();
        if let State::Running { next } = world.editors[at].state {
            if failed.disk.live().source == Some(Edited) {
                search.failures_after_the_rename.insert(next);
            }
            refuse(&mut failed.editors[at]);
        } else {
            advance(&mut failed.editors[at], protocol);
        }
        found.push((Event::Failed(at, step), Ok(failed)));

        let mut killed = world.clone();
        killed.editors[at] = Editor {
            state: State::Killed,
            ..Editor::new()
        };
        found.push((Event::Kill(at), Ok(killed)));
    }
    let in_window = world
        .editors
        .iter()
        .any(|editor| editor.next_step(protocol) == Some(Rename));
    if world.foreign_saves > 0 && !(in_window && saves != ForeignSaves::Always) {
        let mut saved = world.clone();
        saved.foreign_saves -= 1;
        saved.disk.change(Change::Source(Some(File {
            content: Foreign,
            synced: true,
        })));
        found.push((Event::ForeignSave, Ok(saved)));
    }
    found
}

fn breadth_first_search(start: World, protocol: &[Step], saves: ForeignSaves) -> Search {
    let mut search = Search::default();
    let mut seen = HashSet::from([start.clone()]);
    let mut queue: Vec<(World, Option<(usize, Event)>)> = vec![(start, None)];
    let mut at = 0;
    while at < queue.len() {
        let world = queue[at].0.clone();
        let mut violation = check_image(&world, world.disk.live())
            .err()
            .map(|violation| (violation, None));
        for image in world.disk.after_power_cut() {
            search.images.insert(image);
            if let (None, Err(found)) = (violation, check_image(&world, image)) {
                violation = Some((found, Some(Event::PowerCut)));
            }
        }
        if world.editors.iter().all(|e| e.state == State::Killed) {
            search.images.insert(world.disk.live());
        }
        if violation.is_none() {
            for (event, next) in successors(&world, protocol, saves, &mut search) {
                match next {
                    Ok(next) => {
                        if seen.insert(next.clone()) {
                            queue.push((next, Some((at, event))));
                        }
                    }
                    Err(found) if violation.is_none() => violation = Some((found, Some(event))),
                    Err(_) => {}
                }
            }
        }
        if let Some((violation, last)) = violation {
            let mut trace: Vec<String> = last.iter().map(Event::to_string).collect();
            let mut from = queue[at].1;
            while let Some((parent, event)) = from {
                trace.push(event.to_string());
                from = queue[parent].1;
            }
            trace.reverse();
            search.violation = Some((violation, trace));
            break;
        }
        at += 1;
    }
    search.states = seen.len();
    search
}

fn world(image: NamedFiles, editors: usize, foreign_saves: u8) -> World {
    World {
        disk: Disk::from_image(image),
        editors: vec![Editor::new(); editors],
        foreign_saves,
    }
}

fn unedited(undo: Option<Content>) -> NamedFiles {
    NamedFiles {
        source: Some(Original),
        undo,
        lock: false,
    }
}

/// Gives whether an edit with no failure publishes, and the files after it.
fn undisturbed_edit(image: NamedFiles) -> (bool, NamedFiles) {
    let mut world = world(image, 1, 0);
    while let Some(step) = world.editors[0].next_step(&PROTOCOL) {
        match run_step(&mut world, 0, step) {
            Ok(()) => advance(&mut world.editors[0], &PROTOCOL),
            Err(_) => refuse(&mut world.editors[0]),
        }
    }
    (world.editors[0].state.is_published(), world.disk.live())
}

const UNDO_COPIES: [Option<Content>; 3] = [None, Some(Original), Some(Foreign)];
const NOT_IN_THE_WINDOW: ForeignSaves = ForeignSaves::ExceptBetweenTheLastCheckAndTheRename;

#[test]
fn an_edit_publishes_with_an_undo_copy_or_changes_nothing() {
    for undo in UNDO_COPIES {
        for lock in [false, true] {
            let before = NamedFiles {
                lock,
                ..unedited(undo)
            };
            let expected = if lock || undo == Some(Foreign) {
                (false, before)
            } else {
                let after = NamedFiles {
                    source: Some(Edited),
                    ..unedited(Some(Original))
                };
                (true, after)
            };
            assert_eq!(undisturbed_edit(before), expected);
        }
    }
}

#[test]
fn no_failure_stop_or_save_before_the_last_check_loses_bytes() {
    for undo in UNDO_COPIES {
        for (editors, foreign_saves) in [(1, 2), (2, 1)] {
            let start = world(unedited(undo), editors, foreign_saves);
            let search = breadth_first_search(start, &PROTOCOL, NOT_IN_THE_WINDOW);
            assert_eq!(search.violation, None, "{undo:?} {editors}");
        }
    }
}

#[test]
fn after_each_stop_the_undo_copy_restores_the_original_and_a_new_edit_is_safe() {
    for undo in UNDO_COPIES {
        let start = world(unedited(undo), 1, 1);
        let stopped = breadth_first_search(start, &PROTOCOL, NOT_IN_THE_WINDOW).images;
        assert!(stopped.iter().any(|image| image.lock));
        for image in stopped {
            if image.source == Some(Edited) {
                assert_eq!(image.undo, Some(Original), "{image:?}");
            }
            if image.lock {
                assert_eq!(undisturbed_edit(image), (false, image));
            }
            let unlocked = NamedFiles {
                lock: false,
                ..image
            };
            let (published, after) = undisturbed_edit(unlocked);
            if image.source == Some(Original) && undo != Some(Foreign) {
                assert!(published, "{image:?}");
            } else {
                assert_eq!((published, after), (false, unlocked));
            }
            let again = breadth_first_search(world(unlocked, 1, 1), &PROTOCOL, NOT_IN_THE_WINDOW);
            assert_eq!(again.violation, None, "{image:?}");
        }
    }
}

#[test]
fn only_the_last_folder_sync_can_fail_after_the_source_has_the_edit() {
    let start = world(unedited(None), 1, 1);
    let search = breadth_first_search(start, &PROTOCOL, NOT_IN_THE_WINDOW);
    assert_eq!(
        search.failures_after_the_rename,
        BTreeSet::from([PROTOCOL.len() - 1])
    );
}

/// The known limit of the protocol. No POSIX call renames a file only while
/// the target has given bytes, so the search finds this trace.
#[test]
fn a_save_between_the_last_check_and_the_rename_is_overwritten() {
    let start = world(unedited(None), 1, 1);
    let (violation, trace) = breadth_first_search(start, &PROTOCOL, ForeignSaves::Always)
        .violation
        .unwrap();
    assert_eq!(violation, Violation::ChangeOverwritten);
    assert_eq!(trace.len(), PROTOCOL.len());
    assert!(trace.ends_with(&["0:CheckSource", "foreign save", "0:Rename"].map(String::from)));
}

fn without(at: usize) -> Vec<Step> {
    let mut protocol = PROTOCOL.to_vec();
    protocol.remove(at);
    protocol
}

fn with_step_moved(from: usize, to: usize) -> Vec<Step> {
    let mut protocol = without(from);
    protocol.insert(to, PROTOCOL[from]);
    protocol
}

#[test]
fn each_planted_fault_gives_a_shortest_trace_to_the_loss() {
    use Violation::{ChangeOverwritten, EditLost, OriginalLost, SourceBroken};
    let faults: [(&str, Vec<Step>, usize, Violation, &str); 11] = [
        (
            "no sync of the draft",
            without(2),
            1,
            SourceBroken,
            "0:CheckSource > 0:Rename > power cut",
        ),
        (
            "no second read of the draft",
            without(3),
            1,
            SourceBroken,
            "0:SyncFolder > 0:CheckSource > 0:Rename",
        ),
        (
            "no lock",
            without(5),
            2,
            ChangeOverwritten,
            "1:CheckSource > 0:Rename > 1:Rename",
        ),
        (
            "no sync of the undo copy",
            without(7),
            1,
            OriginalLost,
            "0:CheckSource > 0:Rename > power cut",
        ),
        (
            "no second read of the undo copy",
            without(8),
            1,
            OriginalLost,
            "0:SyncFolder > 0:CheckSource > 0:Rename",
        ),
        (
            "no undo copy",
            without(9),
            1,
            OriginalLost,
            "0:SyncFolder > 0:CheckSource > 0:Rename",
        ),
        (
            "no folder sync before the rename",
            without(10),
            1,
            OriginalLost,
            "0:LinkUndo > 0:CheckSource > 0:Rename > power cut",
        ),
        (
            "no last check of the source",
            without(11),
            1,
            ChangeOverwritten,
            "0:LinkUndo > foreign save > 0:SyncFolder > 0:Rename",
        ),
        (
            "no folder sync after the rename",
            without(13),
            1,
            EditLost,
            "0:CheckSource > 0:Rename > power cut",
        ),
        (
            "last check before the undo copy, as in rule 20 of docs/adr/0012-revisions-and-anchors.md",
            with_step_moved(11, 6),
            1,
            ChangeOverwritten,
            "0:LinkUndo > foreign save > 0:SyncFolder > 0:Rename",
        ),
        (
            "rename before the undo copy",
            with_step_moved(12, 6),
            1,
            OriginalLost,
            "0:TakeLock > 0:Rename",
        ),
    ];
    for (fault, protocol, editors, violation, end) in faults {
        let start = world(unedited(None), editors, 1);
        let Some((found, trace)) =
            breadth_first_search(start, &protocol, NOT_IN_THE_WINDOW).violation
        else {
            panic!("{fault}: the search finds no loss");
        };
        let trace = trace.join(" > ");
        assert_eq!(found, violation, "{fault}: {trace}");
        assert!(trace.ends_with(end), "{fault}: {trace}");
    }
}
