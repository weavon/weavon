//! `weavon help licenses` and its alias `weavon licenses`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

fn run(program: &Path, args: &[&str]) -> Output {
    Command::new(program)
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .output()
        .expect("run weavon")
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("UTF-8 output")
}

fn rows_in_each_program(kind: &str) -> Vec<(String, String, String)> {
    let table = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("licenses.tsv"))
        .expect("read licenses.tsv");
    table
        .lines()
        .skip(1)
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .filter(|fields| fields[0] == kind && fields[4].is_empty())
        .map(|fields| {
            (
                fields[1].to_owned(),
                fields[2].to_owned(),
                fields[3].to_owned(),
            )
        })
        .collect()
}

fn json(args: &[&str]) -> serde_json::Value {
    serde_json::from_str(&stdout(&run(Path::new(WEAVON), args))).expect("JSON output")
}

fn entries(report: &serde_json::Value, key: &str) -> Vec<(String, String, String)> {
    report[key]
        .as_array()
        .expect("a list")
        .iter()
        .map(|entry| {
            let field = |name: &str| entry[name].as_str().unwrap_or_default().to_owned();
            (field("name"), field("version"), field("license"))
        })
        .collect()
}

#[test]
fn alias_licenses() {
    let help = stdout(&run(Path::new(WEAVON), &["help", "licenses"]));
    assert_eq!(stdout(&run(Path::new(WEAVON), &["licenses"])), help);
    assert_eq!(stdout(&run(Path::new(WEAVON), &["licences"])), help);
    assert_eq!(stdout(&run(Path::new(WEAVON), &["help", "licences"])), help);
    assert_eq!(
        stdout(&run(Path::new(WEAVON), &["licenses", "--json"])),
        stdout(&run(Path::new(WEAVON), &["help", "licenses", "--json"]))
    );
}

#[test]
fn each_crate_and_work_of_the_table_is_listed_with_its_licence() {
    let report = json(&["help", "licenses", "--json"]);
    assert_eq!(report["license"], "MIT OR Apache-2.0");
    let crates = entries(&report, "crates");
    let works = entries(&report, "works");
    let expected_crates = rows_in_each_program("crate");
    assert!(expected_crates.len() >= 20, "{expected_crates:?}");
    for row in &expected_crates {
        assert!(crates.contains(row), "{row:?} is not in {crates:?}");
    }
    for (name, _, license) in rows_in_each_program("work") {
        assert!(
            works.contains(&(name.clone(), String::new(), license.clone())),
            "{name} {license} is not in {works:?}"
        );
    }
    let musl = works.iter().any(|(name, _, _)| name == "musl");
    assert_eq!(musl, cfg!(target_env = "musl"));
    let mut packs: Vec<(String, String, String)> = weavon_data::fonts::font_packs()
        .iter()
        .map(|pack| (pack.id.to_owned(), String::new(), pack.license.to_owned()))
        .collect();
    packs.push((
        "office".to_owned(),
        String::new(),
        "Apache-2.0 AND OFL-1.1".to_owned(),
    ));
    assert_eq!(entries(&report, "packs"), packs);
}

#[test]
fn the_text_names_the_office_font_pack_with_its_licence() {
    let text = stdout(&run(Path::new(WEAVON), &["help", "licenses"]));
    let pack = text
        .lines()
        .find(|line| line.trim_start().starts_with("office "))
        .unwrap_or_else(|| panic!("no line for the office pack in\n{text}"));
    let words: Vec<&str> = pack.split_whitespace().collect();
    assert_eq!(words, ["office", "Apache-2.0", "AND", "OFL-1.1"]);
}

#[test]
fn the_text_names_each_crate_and_where_the_licence_texts_are() {
    let text = stdout(&run(Path::new(WEAVON), &["help", "licenses"]));
    assert!(text.starts_with("Weavon "), "{text}");
    for (name, version, license) in rows_in_each_program("crate") {
        let line = text
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{name} {version} ")))
            .unwrap_or_else(|| panic!("no line for {name} {version} in\n{text}"));
        assert!(line.trim_end().ends_with(&license), "{line}");
    }
    let texts = text
        .lines()
        .find_map(|line| line.strip_prefix("Licence texts: "))
        .expect("a line for the licence texts");
    assert!(
        texts.starts_with("https://github.com/weavon/weavon/blob/v")
            && texts.ends_with("/THIRD_PARTY_NOTICES.md"),
        "{texts}"
    );
}

#[test]
fn the_licence_texts_next_to_the_program_are_named() {
    let dir = std::env::temp_dir().join(format!("weavon-licenses-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make the folder");
    let program: PathBuf = dir.join(Path::new(WEAVON).file_name().expect("a file name"));
    if fs::hard_link(WEAVON, &program).is_err() {
        fs::copy(WEAVON, &program).expect("copy the program");
    }
    fs::write(
        dir.join("THIRD_PARTY_NOTICES.md"),
        "# Third-party notices\n",
    )
    .expect("write");
    let text = stdout(&run(&program, &["help", "licenses"]));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&run(&program, &["licenses", "--json"]))).expect("JSON");
    let named = report["texts"].as_str().expect("texts").to_owned();
    let same_folder =
        fs::canonicalize(&named).ok() == Some(fs::canonicalize(&dir).expect("folder"));
    let _ = fs::remove_dir_all(&dir);
    assert!(same_folder, "{named}");
    let line = format!("Licence texts: {named}");
    assert!(text.lines().any(|found| found == line), "{text}");
}

#[test]
fn the_command_list_does_not_name_licenses_and_a_bad_option_is_refused() {
    let help = stdout(&run(Path::new(WEAVON), &["--help"]));
    assert!(!help.contains("licenses"), "{help}");
    let bad = run(Path::new(WEAVON), &["help", "licenses", "--bogus"]);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("Usage: weavon help licenses [--json]"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}
