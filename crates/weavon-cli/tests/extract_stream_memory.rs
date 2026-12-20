//! The peak memory of `weavon extract --stream --overlay` for a long PDF.
//!
//! Each test file is a separate program, so the peak of the children of
//! this program is the peak of the one child that the test starts.
#![cfg(all(unix, feature = "pdf-edit"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

#[path = "extract_stream/book.rs"]
mod book;

use std::process::Command;

use nix::sys::resource::{UsageWho, getrusage};

const PAGES: usize = 1000;
const LIMIT: u64 = 64 << 20;

#[test]
fn a_thousand_pages_stream_in_the_memory_of_a_few_pages() {
    let folder = std::env::temp_dir().join(format!(
        "weavon-extract-stream-memory-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("book.pdf"), book::pdf(PAGES)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&folder)
        .args(["extract", "book.pdf", "--stream", "--overlay", "boxes"])
        .output()
        .expect("run weavon");
    let drawings = std::fs::read_dir(folder.join("boxes")).map(Iterator::count);
    let usage = getrusage(UsageWho::RUSAGE_CHILDREN).expect("usage of the children");
    std::fs::remove_dir_all(&folder).unwrap();

    assert!(output.status.success(), "{output:?}");
    assert_eq!(drawings.unwrap(), PAGES);
    let pages = output
        .stdout
        .split(|&byte| byte == b'\n')
        .filter(|line| line.windows(15).any(|part| part == b"\"record\":\"page\""))
        .count();
    assert_eq!(pages, PAGES);
    let max_rss = u64::try_from(usage.max_rss()).unwrap_or(u64::MAX);
    let peak = if cfg!(target_vendor = "apple") {
        max_rss
    } else {
        max_rss * 1024
    };
    println!("peak memory {peak} bytes");
    assert!(
        peak < LIMIT,
        "peak memory {peak} bytes, limit {LIMIT} bytes"
    );
}
