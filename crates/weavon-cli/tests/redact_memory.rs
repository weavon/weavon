//! Run alone because the operating system reports one peak across all child processes.

#![cfg(unix)]

mod child_stdin;

use nix::sys::resource::{UsageWho, getrusage};
use std::process::{Command, Stdio};

#[test]
fn one_escape_or_space_does_not_need_a_position_for_every_byte() -> std::io::Result<()> {
    let half = "A".repeat(2_000_000);
    let mut limit = 0;
    for middle in ["", "\u{a0}", "%40"] {
        let line = format!("{half}{middle}{half}");
        let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args([
                "redact",
                "-",
                "-f",
                "markdown",
                "-t",
                "markdown",
                "--verify",
                "--term",
                "NeverMatches",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = format!("```\n{line}\n```\n");
        if let Some(stdin) = child.stdin.take() {
            child_stdin::write(stdin, input.as_bytes());
        }
        let output = child.wait_with_output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout == format!("    {line}\n").as_bytes());
        let peak = getrusage(UsageWho::RUSAGE_CHILDREN)?.max_rss();
        if middle.is_empty() {
            limit = peak + peak / 2;
        }
        assert!(peak < limit, "{middle:?}: peak {peak}, limit {limit}");
    }
    Ok(())
}
