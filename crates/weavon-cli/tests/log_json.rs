//! End-to-end tests of the `--log` file for issue #3: the records, their
//! order and their JSON form must be the same as the log of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

#![allow(clippy::expect_used, reason = "test fixtures panic on broken setup")]

use std::path::{Path, PathBuf};
use std::process::Command;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

/// The input of issue #3.
const INPUT: &str =
    "![](i.png)\n\n```{=latex}\n\\vspace{1em}\n```\n\nInline `\\x`{=latex}.\n\n$\\foo$\n";

/// A valid 1x1 grayscale PNG image.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x3a, 0x7e, 0x9b,
    0x55, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x48, 0xaf, 0xa4, 0x71, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

fn json_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Builds the expected `--log` JSON of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for `in.md`, optionally
/// including the `NoTitleElement` record after `NoLangSpecified`.
fn expected_pandoc_log(include_no_title: bool) -> String {
    let no_lang = json_escape(&weavon::LogMessage::NoLangSpecified.text());
    let no_title_entry = if include_no_title {
        let pretty = json_escape(&weavon::LogMessage::NoTitleElement("in".into()).text());
        format!(
            "    {{\n        \"type\": \"NoTitleElement\",\n        \"verbosity\": \"INFO\",\n        \"fallback\": \"in\",\n        \"pretty\": \"{pretty}\"\n    }},\n"
        )
    } else {
        String::new()
    };
    let math_msg = r#"\\foo\n    ^\nunexpected control sequence \\foo\nexpecting \"%\", \"\\\\label\", \"\\\\tag\", \"\\\\nonumber\", whitespace or \"\\\\allowbreak\""#;
    format!(
        r#"[
    {{
        "type": "BlockNotRendered",
        "verbosity": "INFO",
        "contents": {{
            "c": [
                "latex",
                "\\vspace{{1em}}"
            ],
            "t": "RawBlock"
        }},
        "pretty": "Not rendering RawBlock (Format \"latex\") \"\\\\vspace{{1em}}\""
    }},
    {{
        "type": "InlineNotRendered",
        "verbosity": "INFO",
        "contents": {{
            "c": [
                "latex",
                "\\x"
            ],
            "t": "RawInline"
        }},
        "pretty": "Not rendering RawInline (Format \"latex\") \"\\\\x\""
    }},
    {{
        "type": "CouldNotConvertTeXMath",
        "verbosity": "WARNING",
        "contents": "\\foo",
        "message": "{math_msg}",
        "pretty": "Could not convert TeX math \\foo, rendering as TeX:\n{math_msg}"
    }},
    {{
        "type": "NoLangSpecified",
        "verbosity": "INFO",
        "pretty": "{no_lang}"
    }},
{no_title_entry}    {{
        "type": "LoadedResource",
        "verbosity": "INFO",
        "for": "i.png",
        "from": "i.png",
        "pretty": "Loaded i.png from i.png"
    }}
]"#
    )
}

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-log-json-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".home")).expect("work dir created");
        std::fs::write(dir.join("in.md"), INPUT).expect("input written");
        std::fs::write(dir.join("i.png"), TINY_PNG).expect("image written");
        Work(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Runs `weavon` and returns the log file and the standard error.
    fn log(&self, extra: &[&str]) -> (String, String) {
        let mut args = vec![
            "in.md",
            "-t",
            "html5",
            "--standalone",
            "--embed-resources",
            "--math-method=mathml",
            "-o",
            "out.html",
            "--log",
            "log.json",
        ];
        args.extend_from_slice(extra);
        let output = Command::new(WEAVON)
            .args(&args)
            .current_dir(self.path())
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.path().join(".home"))
            .output()
            .expect("weavon runs");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "stderr={stderr}");
        let log = std::fs::read_to_string(self.path().join("log.json")).expect("log file");
        (log, stderr)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn issue_3_log_is_the_log_of_pandoc() {
    let work = Work::new("title");
    let (log, _) = work.log(&["--metadata", "title=t"]);
    assert_eq!(log, expected_pandoc_log(false));
}

#[test]
fn issue_3_log_without_title_is_the_log_of_pandoc() {
    let work = Work::new("no-title");
    let (log, _) = work.log(&[]);
    assert_eq!(log, expected_pandoc_log(true));
}

#[test]
fn issue_3_verbose_messages_have_the_order_of_the_log() {
    let work = Work::new("verbose");
    let (_, stderr) = work.log(&["--verbose"]);
    let lines = [
        "[INFO] Not rendering RawBlock",
        "[INFO] Not rendering RawInline",
        "[WARNING] Could not convert TeX math",
        "[INFO] No value for 'lang' was specified",
        "requires a nonempty <title> element",
        "[INFO] Loaded i.png from i.png",
    ];
    let positions: Vec<usize> = lines
        .iter()
        .map(|line| {
            stderr
                .find(line)
                .unwrap_or_else(|| panic!("{line:?} in {stderr}"))
        })
        .collect();
    assert!(positions.is_sorted(), "stderr={stderr}");
}
