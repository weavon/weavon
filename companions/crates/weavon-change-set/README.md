# weavon-change-set

This crate replaces several files of a project in one step. A reader sees all of the new files or none of them. A crash, a full disk or a second writer cannot leave a mixture.

Each published state is an immutable generation. `FsStore` keeps the generations in a directory. `MemStore` keeps them in memory. It needs no `std` and builds for WebAssembly.

## Example

```rust
use weavon_base::{Fuel, hash::Sha256};
use weavon_change_set::*;

/// The paper must end with the total from the data file.
struct SameTotal;
impl Readback for SameTotal {
    fn validate(&mut self, candidate: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
        let total = candidate.bytes("total.csv")?;
        if candidate.bytes("paper.tex")?.ends_with(total) {
            Ok(())
        } else {
            Err(Error::Reanalyze)
        }
    }
}

fn main() -> R<()> {
    let f = &mut Fuel::new(1 << 20, 1 << 20, 32);
    let file = |source_id, bytes| Source {
        source_id,
        bytes,
        segmentation_version: "seg.1",
        fingerprint: None,
    };
    let files = [file("paper.tex", b"Total 41"), file("total.csv", b"41")];
    let mut store = MemStore::create(MemDisk::default(), "project.demo", "start", 0, &files, f)?;

    // Pin one generation. The analysis also looked for `notes.md`.
    let base = store.pin("project.demo", &["notes.md"], f)?;
    let row = |id: &str| -> R<String> {
        let digest = base.revision(id)?.digest;
        Ok(format!(
            r#"{{"analysis":{{"segmentation_version":"seg.1"}},"digest":"{digest}","source_id":"{id}"}}"#
        ))
    };
    let reads = format!(
        r#"{{"absent":["notes.md"],"project_id":"project.demo","revisions":[{},{}]}}"#,
        row("paper.tex")?,
        row("total.csv")?
    );
    let reads = base.bind(reads.as_bytes(), f)?;

    let write = |source_id, bytes| -> R<Write<'_>> {
        Ok(Write {
            source_id,
            before: base.revision(source_id)?.digest,
            bytes,
            receipt: Sha256::digest(b"the record of this edit"),
        })
    };
    let writes = [write("paper.tex", b"Total 42")?, write("total.csv", b"42")?];
    let attempt = Attempt {
        base: &reads,
        writes: &writes,
        gate: Gate::Ready,
        plan_digest: Sha256::digest(b"the plan"),
    };
    let binding = attempt.binding(f)?;

    let commit = store.commit(attempt, &mut SameTotal, f)?;
    assert_eq!(commit.outcome, Outcome::Published);
    assert_eq!(store.pin("project.demo", &[], f)?.bytes("total.csv")?, b"42");
    assert_eq!(base.bytes("total.csv")?, b"41");

    // After a crash, the binding finds the commit again.
    assert_eq!(store.recover("project.demo", binding, f)?, Some(commit));
    Ok(())
}
```

For files on disk, use `FsStore::create(FsDisk::new(directory)?, ...)` one time and `FsStore::open(FsDisk::new(directory)?, f)` after that. Give each reader and each writer its own store value.

Store the binding before you call `commit`. When the process stops, call `recover` with it. `None` means that the attempt did not publish, and you can run the same attempt again.

## Outcomes

The first row that applies decides the outcome.

| Outcome | Condition | `staged` |
| --- | --- | --- |
| `Published`, from an earlier run | this binding already moved the pointer | the original stages |
| `Refused(StaleRead)` | the revision, the generation, a file, its analysis or an absent name changed | empty |
| `Refused(UnevaluatedFormula)` | the gate says so | empty |
| `Refused(ReviewRequired)` | the gate says so | empty |
| `Unchanged` | there are no writes | empty |
| `Refused(GenerationExhausted)` | the generation is `u64::MAX` | empty |
| `StageFailure` | the disk failed before the last stage was complete | the complete stages before `failed_file` |
| `SwapFailure` | the disk failed later and the pointer did not move | each stage |
| `Published` | the pointer moved | each stage |

An `Err` has no commit. `Error::Reanalyze` says that the readback refused the candidate, or that the bytes do not match the analysis. `Error::Indeterminate` is the only error after which the pointer may have moved. Call `recover` with the same binding.

A refusal for a stale read reports the read set of the new generation. When the files differ, only your analysis knows it, so implement `Readback::reanalyze`. Without it, `commit` gives `Error::Reanalyze` and publishes nothing.

## Directory

| Path | Content |
| --- | --- |
| `heads/first`, `heads/<generation>` | one pointer for each generation, never replaced |
| `generations/<generation>/<manifest digest>.<slot>/` | `files/`, `manifest.json` and `pointer.json` of one candidate |
| `attempts/<binding>` | the pointer record that belongs to a binding |
| `quarantine/` | candidates that did not publish |
| `lock` | the current writer |

A writer builds a private candidate, reads it back, runs `Readback::validate` on it and flushes it. Then it creates the next entry in `heads/` with an exclusive hard link. The file system refuses the link when the entry exists, so two writers cannot both win. The lock only prevents repeated work. When a writer crashes, the next one removes its lock after 5 seconds. `FsDisk::with_lease` changes this time.

A crashed writer can leave its candidate in `generations/`. No reader sees it. When another candidate wins that generation, `recover` moves the dead one to `quarantine/`. One call does this for all published generations. A `commit` or an `admit` moves at most 64 candidates each from its base and from the generation that it publishes.

Do not edit the managed directory. The files are read-only. The store refuses changes to file contents, symbolic links and aliases between documents in the same generation. It also refuses a pointer that is a copy. `open` refuses a project with a gap in its pointers. `commit` and `admit` check for a gap again right before they publish, so a store value that was open before the damage cannot extend it. To bring in a change from outside, call `admit` with the complete set of files.

To copy a project, use a tool that keeps hard links, such as `rsync -aH` or `tar`. The store refuses a copy from `cp -R`.

## Limits

- `FsStore` needs a local file system with hard links. Unix exposes the device, inode and link count, so the store can reject a document with a second name anywhere on the volume.
- On Windows the store checks creation and write times, length and contents. It tests whether opening one name for reading prevents an exclusive open through the other name. It retries the exclusive open after closing its reader to rule out a conflict with another reader. A persistent conflict returns an I/O error. Stable Rust does not expose Windows link counts, so the store cannot detect an extra name outside the generation.
- On Windows the store syncs the write handle before it marks each file read-only. It cannot separately sync directory entries through the standard library. Other non-Unix systems use modification times and contents to compare files.
- Each commit writes every file of the project again. A generation shares no file with another one.
- The store never deletes a generation. You can delete the content of `quarantine/` when no writer runs.
- `open`, and each `commit` or `admit` that publishes, lists the pointers of all generations.
- `recover` reads each file of the generation that it finds, so it takes about as long as `pin`. It also lists the directory of each published generation.
- A project has 1 to 4,096 names, and absent names count. A name has 1 to 126 letters, digits, `_`, `-` or `.`. It starts with a letter or a digit and does not end with a dot. Two names cannot differ only in case.
- An attempt replaces the bytes of existing files. It cannot add or remove a file, and it cannot replace an `.xhtml` filing. Use `admit` for these changes.
