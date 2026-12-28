//! The peak memory of a large PDF conversion with the arena and without it.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failed program start stops the test")]

use std::fmt::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use nix::sys::resource::{UsageWho, getrusage};

fn document() -> String {
    let mut text = String::new();
    for section in 0..750 {
        write!(text, "# Section {section}\n\n").unwrap();
        for word in 0..160 {
            write!(text, "word{} ", (section * 31 + word * 7) % 997).unwrap();
        }
        text.push_str("\n\n- *first* item\n- **second** item with `code`\n\n");
        write!(
            text,
            "| Part | Value |\n|---|---:|\n| pump | {section} |\n| valve | 2 |\n\n"
        )
        .unwrap();
    }
    text
}

fn peak(name: &str, input: &Path, output: &Path) -> u64 {
    let status = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .arg0(name)
        .arg(input)
        .arg("-o")
        .arg(output)
        .env("SOURCE_DATE_EPOCH", "0")
        .status()
        .unwrap();
    assert!(status.success());
    let usage = getrusage(UsageWho::RUSAGE_CHILDREN).unwrap();
    let unit = if cfg!(target_vendor = "apple") {
        1
    } else {
        1024
    };
    u64::try_from(usage.max_rss()).unwrap() * unit
}

#[test]
fn the_arena_adds_little_memory_to_a_large_pdf_conversion() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("arena-memory");
    std::fs::create_dir_all(&folder).unwrap();
    let input = folder.join("large.md");
    std::fs::write(&input, document()).unwrap();
    let (plain, arena) = (folder.join("plain.pdf"), folder.join("arena.pdf"));
    // The peak is the largest one of all children, so the program without the arena is first.
    let without = peak("weavon-without-arena", &input, &plain);
    let with = peak("weavon", &input, &arena);
    assert_eq!(std::fs::read(plain).unwrap(), std::fs::read(arena).unwrap());
    assert!(
        with <= without / 100 * 115 && with < 200_000_000,
        "peak {} MiB with the arena, {} MiB without it",
        with >> 20,
        without >> 20
    );
}
