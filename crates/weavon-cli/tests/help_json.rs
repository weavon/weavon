//! Checks the JSON help contract against the installed command list.

use std::collections::BTreeSet;
use std::process::{Command, Output};

use serde_json::Value;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const INFORMATION_OPTIONS: &[&str] = &[
    "--bash-completion",
    "--completion",
    "--help-all",
    "--list-extensions",
    "--list-highlight-languages",
    "--list-highlight-styles",
    "--list-input-formats",
    "--list-output-formats",
    "--print-default-data-file",
    "--print-default-template",
    "-D",
    "--print-highlight-style",
    "--version",
    "-v",
];

fn run(args: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(args)
        .env_remove("WEAVON_COMPAT")
        .output()
}

fn help(args: &[&str]) -> std::result::Result<Value, Box<dyn std::error::Error>> {
    let out = run(args)?;
    assert!(out.status.success(), "{args:?} {out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let root: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(root["schema_version"], 1);
    assert_eq!(root["version"], weavon::WEAVON_VERSION);
    Ok(root)
}

fn validate_command(command: &Value) -> Result {
    for key in ["name", "summary", "usage"] {
        assert!(!command[key].as_str().ok_or(key)?.is_empty());
    }
    for key in ["arguments", "options", "examples"] {
        for value in command[key].as_array().ok_or(key)? {
            assert!(!value.as_str().ok_or(key)?.is_empty());
        }
    }
    assert!(
        command["examples"][0]
            .as_str()
            .is_some_and(|line| line.starts_with("weavon "))
    );
    let options = command["options"].as_array().ok_or("options")?;
    let mut unique = BTreeSet::new();
    for option in options {
        let flag = option.as_str().ok_or("option")?;
        assert!(flag.starts_with('-') && unique.insert(flag), "{flag}");
    }
    assert!(unique.contains("--json") && unique.contains("--error-format"));
    Ok(())
}

#[test]
fn help_json_matches_the_screen_and_every_topic() -> Result {
    let screen = String::from_utf8(run(&["help", "all"])?.stdout)?;
    let root = help(&["--help", "--json"])?;
    let mut names = BTreeSet::new();
    for command in root["commands"].as_array().ok_or("commands")? {
        validate_command(command)?;
        let name = command["name"].as_str().ok_or("name")?;
        assert!(names.insert(name), "{name}");
        assert!(
            !command["examples"][0]
                .as_str()
                .ok_or("example")?
                .ends_with(' ')
        );
        if name == "server" {
            assert!(
                command["options"]
                    .as_array()
                    .ok_or("options")?
                    .iter()
                    .any(|flag| flag == "--ui")
            );
        }
        let single = help(&["help", name, "--json"])?;
        assert_eq!(single["commands"], serde_json::json!([command]));
        let usage = run(&["help", name])?;
        assert_eq!(
            command["usage"],
            String::from_utf8(usage.stdout)?.trim_end()
        );
        if matches!(name, "convert" | "build" | "watch") {
            let flags = command["options"].as_array().ok_or("options")?;
            let refused: &[&str] = match name {
                "watch" => &["--output-dir", "--depfile", "--jobs", "-j"],
                _ => &[],
            };
            let shown = |flag: &str| {
                let listed = flags.iter().any(|option| option == flag);
                let takes = name == "convert"
                    || !refused.contains(&flag) && !INFORMATION_OPTIONS.contains(&flag);
                assert_eq!(listed, takes, "{name} {flag}");
            };
            for def in weavon_cli::opts::OPTIONS {
                def.id.spellings().split('/').for_each(shown);
            }
            for def in weavon_cli::native::native_options() {
                shown(&format!("--{}", def.long));
                if let Some(c) = def.short {
                    shown(&format!("-{c}"));
                }
            }
        }
    }
    let tree = root["tree"].as_array().ok_or("tree")?;
    let paths: BTreeSet<_> = tree.iter().filter_map(|row| row["path"].as_str()).collect();
    assert_eq!(paths.len(), tree.len());
    assert!(paths.contains("convert") && paths.contains("inspect"));
    for path in paths {
        assert!(
            screen
                .lines()
                .any(|s| s.strip_prefix("    ").is_some_and(|s| s.starts_with(path))),
            "{path}"
        );
    }
    for name in ["index", "grep", "read"] {
        assert_eq!(names.contains(name), cfg!(feature = "index"), "{name}");
    }
    assert_eq!(names.contains("edit"), cfg!(feature = "office-edit"));
    assert!(names.contains("pdf"));
    assert_eq!(names.contains("server"), cfg!(feature = "server"));
    assert!(!names.contains("scan"));
    let check = &help(&["help", "check", "--json"])?["commands"][0];
    assert_eq!(check["name"], "check");
    let options = check["options"].as_array().ok_or("options")?;
    for flag in ["--evidence", "--signing-key", "--verify-key"] {
        assert!(options.iter().any(|option| option == flag), "{flag}");
    }
    Ok(())
}

#[cfg(feature = "server")]
#[test]
fn native_server_help_uses_lf_in_each_form() -> Result {
    let json = help(&["help", "server", "--json"])?;
    let usage = json["commands"][0]["usage"].as_str().ok_or("usage")?;
    assert!(!usage.contains('\r'));
    for args in [["help", "server"], ["help", "serve"], ["server", "--help"]] {
        let out = run(&args)?;
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(String::from_utf8(out.stdout)?.trim_end_matches('\n'), usage);
    }
    Ok(())
}

#[test]
fn exit_codes_match_the_json_table() -> Result {
    let root = help(&["--help", "--json"])?;
    let topic = help(&["help", "exit-codes", "--json"])?;
    let codes = &topic["exit_codes"];
    assert_eq!(*codes, root["exit_codes"]);
    let screen = String::from_utf8(run(&["help", "exit-codes"])?.stdout)?;
    assert!(screen.contains("--compat=pandoc") && screen.contains(weavon::PANDOC_VERSION));
    for (name, value) in [
        ("ok", 0),
        ("usage", 6),
        ("input", 1),
        ("output", 1),
        ("permission", 1),
        ("check", 1),
        ("partial", 1),
        ("cancelled", 4),
    ] {
        assert_eq!(codes[name], value);
        assert!(screen.contains(name));
    }
    assert_eq!(codes["pandoc"]["E_UNKNOWN_WRITER"], 22);
    Ok(())
}

#[test]
fn bad_topic_is_a_usage_error() -> Result {
    let out = run(&["help", "missing-command", "--json"])?;
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
    let error: Value = serde_json::from_slice(&out.stderr)?;
    assert_eq!(error["schema_version"], 1);
    assert_eq!(error["code"], "E_USAGE");
    assert_eq!(error["fix"], "weavon --help");
    assert!(
        error["message"]
            .as_str()
            .ok_or("message")?
            .contains("missing-command")
    );
    assert!(error.get("address").is_some_and(Value::is_null));
    Ok(())
}

#[test]
fn each_command_gives_json_help_after_its_name() -> Result {
    let root = help(&["--help", "--json"])?;
    for command in root["commands"].as_array().ok_or("commands")? {
        let name = command["name"].as_str().ok_or("name")?;
        let entry = serde_json::json!([command]);
        for args in [
            [name, "--help", "--json"],
            ["--json", name, "--help"],
            [name, "-h", "--json"],
        ] {
            assert_eq!(help(&args)?["commands"], entry, "{args:?}");
        }
    }
    let check = help(&["help", "check", "--json"])?["commands"].clone();
    for alias in ["preflight", "scan"] {
        assert_eq!(help(&[alias, "--help", "--json"])?["commands"], check);
        assert_eq!(help(&["help", alias, "--json"])?["commands"], check);
    }
    let edit = help(&["edit", "--help", "--json"])?;
    assert_eq!(edit["commands"][0]["name"], "edit");
    let mut flags = vec![
        ("extract", "--format"),
        ("redact", "--case-insensitive"),
        ("setup", "--as-pandoc"),
        ("setup", "--unlink"),
    ];
    if cfg!(feature = "server") {
        flags.push(("server", "--bind"));
    }
    for (name, flag) in flags {
        let options = help(&["help", name, "--json"])?["commands"][0]["options"].clone();
        let options = options.as_array().ok_or("options")?;
        assert!(options.iter().any(|option| option == flag), "{name} {flag}");
    }
    Ok(())
}

fn listed(command: &str) -> std::result::Result<BTreeSet<String>, Box<dyn std::error::Error>> {
    let root = help(&["help", command, "--json"])?;
    let options = root["commands"][0]["options"].as_array().ok_or("options")?;
    Ok(options
        .iter()
        .filter_map(|option| option.as_str().map(str::to_owned))
        .collect())
}

#[test]
fn the_option_list_of_a_command_holds_the_options_it_takes() -> Result {
    let mut cases: Vec<(&str, &[&str])> = Vec::new();
    if cfg!(feature = "office-edit") {
        cases.push((
            "edit",
            &[
                "--find",
                "--replace",
                "--at",
                "--value",
                "--sheet",
                "--slide",
                "--in-place",
                "--expect-sha256",
                "-o",
                "--output",
                "--ops",
                "--track-changes",
                "--author",
                "--date",
            ],
        ));
    }
    if cfg!(feature = "pdf-edit") {
        cases.push((
            "pdf",
            &["-o", "--output", "--in-place", "--expect-sha256", "--pages"],
        ));
    }
    if cfg!(feature = "index") {
        cases.push(("extract", &["--schema"]));
        cases.push(("inspect", &["--citations", "--to"]));
        cases.push(("build", &["--to", "--title"]));
    }
    for (command, flags) in cases {
        let options = listed(command)?;
        for flag in flags {
            assert!(options.contains(*flag), "{command} {flag}");
        }
    }
    let root = help(&["--help", "--json"])?;
    for command in root["commands"].as_array().ok_or("commands")? {
        for option in command["options"].as_array().ok_or("options")? {
            let flag = option.as_str().ok_or("option")?;
            assert!(
                flag.len() == 2 || !flag.contains(|c: char| c.is_ascii_uppercase()),
                "{flag} is a placeholder"
            );
        }
    }
    Ok(())
}

#[test]
fn the_help_names_each_form_of_a_command_that_this_build_has() -> Result {
    let text = |args: &[&str]| -> std::result::Result<String, Box<dyn std::error::Error>> {
        Ok(String::from_utf8(run(args)?.stdout)?)
    };
    for (command, form) in [
        ("extract", "--schema SCHEMA"),
        ("inspect", "--citations"),
        ("build", "--to vault"),
    ] {
        let usage = text(&[command, "--help"])?;
        assert_eq!(usage.contains(form), cfg!(feature = "index"), "{usage}");
        assert_eq!(usage, text(&["help", command])?);
    }
    let all = text(&["--help-all"])?;
    for line in ["  --json ", "  --error-format=text|json "] {
        assert!(all.contains(line), "{line}");
    }
    Ok(())
}

#[test]
fn each_native_error_gives_the_code_of_its_kind() -> Result {
    let dir = std::env::temp_dir().join(format!("weavon-exit-codes-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("a.md"), "a\n")?;
    std::fs::write(dir.join("main.md"), "# M\n\n!include main.md\n")?;
    std::fs::write(dir.join("bad.ipynb"), "{bad")?;
    std::fs::write(dir.join("fake.pdf"), "junk")?;
    let codes = help(&["help", "exit-codes", "--json"])?["exit_codes"].clone();
    for (args, kind) in [
        (&["-t", "nosuchwriter", "a.md"][..], "E_UNKNOWN_WRITER"),
        (&["-f", "nosuchreader", "a.md"], "E_UNKNOWN_READER"),
        (&["bad.ipynb", "-t", "plain"], "E_IPYNB_DECODING"),
        (&["fake.pdf", "-t", "plain"], "E_PARSE"),
        (
            &["-f", "markdown+x_include", "main.md", "-t", "plain"],
            "E_APP",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .arg("--json")
            .current_dir(&dir)
            .env_remove("WEAVON_COMPAT")
            .output()?;
        let record: Value = serde_json::from_slice(&out.stderr)?;
        assert_eq!(record["code"], kind, "{args:?}");
        assert_eq!(
            out.status.code().map(i64::from),
            codes["pandoc"][kind].as_i64(),
            "{args:?}"
        );
    }
    assert_eq!(codes["refused"], codes["pandoc"]["E_APP"]);
    let screen = String::from_utf8(run(&["help", "exit-codes"])?.stdout)?;
    assert!(screen.contains("4 refused"), "{screen}");
    assert!(screen.contains("Other errors"), "{screen}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const SKILL: &str = include_str!("../../../skills/weavon/SKILL.md");

#[test]
fn offline_agent_help_matches_the_skill() -> Result {
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["help", "agent"])
        .env("WEAVON_OFFLINE", "1")
        .env_remove("WEAVON_COMPAT")
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout)?.replace("\r\n", "\n"),
        SKILL.replace("\r\n", "\n")
    );
    assert!(String::from_utf8(run(&["help"])?.stdout)?.contains("weavon help agent"));
    Ok(())
}

#[cfg(all(feature = "server", feature = "pdf-edit"))]
#[test]
fn agent_skill_flags_exist_in_json_help() -> Result {
    let root = help(&["--help", "--json"])?;
    let flags: BTreeSet<_> = root["commands"]
        .as_array()
        .ok_or("commands")?
        .iter()
        .flat_map(|command| command["options"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    for word in SKILL.split(|c: char| c.is_whitespace() || c == '`') {
        let flag = word.split('=').next().unwrap_or_default();
        if flag.starts_with('-') && flag.chars().any(|c| c.is_ascii_alphabetic()) {
            assert!(flags.contains(flag), "unknown option {flag}");
        }
    }
    Ok(())
}
