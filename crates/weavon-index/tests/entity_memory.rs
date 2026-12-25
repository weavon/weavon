//! The peak memory of entity extraction for a long block with one amount at
//! its end.
//!
//! The test starts this program two times as a child: one child only makes
//! the block, and the other child also reads its entities. The difference of
//! their peaks is the memory of the extraction.

#![cfg(any(target_os = "linux", target_vendor = "apple"))]
#![allow(clippy::unwrap_used, reason = "a failed step stops the test")]

use std::process::Command;

use weavon_index::{EntityKind, extract_entities};

const STEP: &str = "WEAVON_INDEX_MEMORY_STEP";
const TEST: &str = "an_amount_at_the_end_of_a_long_block_needs_no_memory_for_each_byte";
const BLOCK_BYTES: usize = 20 << 20;

fn block() -> String {
    let mut bytes = vec![b'x'; BLOCK_BYTES];
    bytes.extend_from_slice(b" $1");
    String::from_utf8(bytes).unwrap()
}

fn child(step: &str) {
    let block = block();
    if step == "extract" {
        let found: Vec<_> = extract_entities(&block)
            .into_iter()
            .map(|entity| (entity.kind, entity.key))
            .collect();
        assert_eq!(found, [(EntityKind::Amount, "usd 1".to_owned())]);
    }
    std::hint::black_box(&block);
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let kib: u64 = status
            .lines()
            .find_map(|line| line.strip_prefix("VmHWM:"))
            .and_then(|value| value.split_whitespace().next())
            .unwrap()
            .parse()
            .unwrap();
        println!("peak {}", kib * 1024);
    }
}

/// Returns the peak resident memory of a child that does `step`, in bytes.
fn peak(step: &str) -> u64 {
    let program = std::env::current_exe().unwrap();
    let mut command = if cfg!(target_vendor = "apple") {
        let mut time = Command::new("/usr/bin/time");
        time.arg("-l").arg(program);
        time
    } else {
        Command::new(program)
    };
    let output = command
        .args(["--exact", TEST, "--nocapture"])
        .env(STEP, step)
        .output()
        .unwrap();
    let (stdout, stderr) = (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    assert!(output.status.success(), "{stdout}{stderr}");
    let bytes = if cfg!(target_vendor = "apple") {
        stderr
            .lines()
            .find(|line| line.ends_with("maximum resident set size"))
            .and_then(|line| line.split_whitespace().next())
    } else {
        stdout.lines().find_map(|line| line.strip_prefix("peak "))
    };
    bytes.unwrap().parse().unwrap()
}

#[test]
fn an_amount_at_the_end_of_a_long_block_needs_no_memory_for_each_byte() {
    if let Ok(step) = std::env::var(STEP) {
        child(&step);
        return;
    }
    let extra = peak("extract").saturating_sub(peak("block"));
    // The extraction keeps one lowercase copy of the block.
    let limit = (BLOCK_BYTES + BLOCK_BYTES / 2) as u64;
    assert!(
        extra < limit,
        "the extraction raised the peak by {extra} bytes for a block of {BLOCK_BYTES} bytes"
    );
}
