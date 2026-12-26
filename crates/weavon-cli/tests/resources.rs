//! Replays the resource matrix of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> (`tests/data/resources.json`,
//! made by `tools/resource_matrix.py`): include files, templates, the
//! resource path as a list, the search for a defaults file, named files that
//! are missing, the order of the reads, `--sandbox` and the log.

#![allow(
    clippy::expect_used,
    reason = "a broken fixture of the replay stops the test"
)]

mod fixtures;

use serde_json::Value;

const DOC: &str = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}"#;

fn text(record: &Value, key: &str) -> Option<String> {
    record.get(key).and_then(Value::as_str).map(str::to_owned)
}

const DEV_NULL_AS_HEX: &str = "2f6465762f6e756c6c";

#[test]
fn resource_reads_follow_the_matrix_of_pandoc() {
    replay(include_str!("data/resources.json"), "resources", 276);
}

/// Each defaults file and metadata file text of the cases and the matrix
/// tools (`tools/yaml_texts.py`), read through `weavon-yaml`.
#[test]
fn defaults_and_metadata_texts_give_the_result_of_pandoc() {
    replay(include_str!("data/yaml-texts.json"), "yaml", 7);
}

#[test]
fn utf8_errors_in_include_files_name_the_byte_of_pandoc() {
    replay(include_str!("data/utf8-offsets.json"), "utf8", 0);
}

/// Runs each recorded case and compares exit code, standard output,
/// standard error and the log bytes with the record of Pandoc.
///
/// The cases with the same files share one folder: each file is slow on the
/// exFAT drive of the project. A case writes only the log, and the replay
/// removes the log after each case.
fn replay(data: &str, name: &str, windows_skips: usize) {
    let records: Vec<Value> = serde_json::from_str(data).expect("the matrix is JSON");
    let mut by_files: std::collections::BTreeMap<String, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        by_files
            .entry(record["files"].to_string())
            .or_default()
            .push(index);
    }
    let groups: Vec<Vec<usize>> = by_files.into_values().collect();
    let base = std::env::temp_dir().join(format!("weavon-cli-{name}-{}", std::process::id()));
    #[cfg(target_os = "macos")]
    let base = {
        std::fs::create_dir_all(&base).expect("the replay folder is made");
        std::fs::canonicalize(&base).unwrap_or(base)
    };
    let home = base.join("home");
    std::fs::create_dir_all(&home).expect("the home folder is made");
    let base = canonical_plain(&base);
    let home = base.join("home");
    let workers = 4;
    // A wrong rule fails many cases. The replay stops after this number of
    // differences, so that a failure does not need the time of a full run.
    let limit = 15;
    let found = std::sync::atomic::AtomicUsize::new(0);
    let skipped = std::sync::atomic::AtomicUsize::new(0);
    let differences: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let (records, groups, base, home, found, skipped) =
                    (&records, &groups, &base, &home, &found, &skipped);
                scope.spawn(move || {
                    use std::sync::atomic::Ordering;
                    let mut differences = Vec::new();
                    for group in groups.iter().skip(worker).step_by(workers) {
                        // LIM-299: a `{root}` file copies an absolute name under the
                        // data folder. NTFS refuses the `:` of the drive in a name.
                        // LIM-282: a defaults file that names the Unix device
                        // `/dev/null` reads it as an empty file. Windows has no such
                        // device.
                        if cfg!(windows)
                            && records[group[0]]["files"].as_object().is_some_and(|files| {
                                files.iter().any(|(k, v)| {
                                    k.contains("{root}")
                                        || k.ends_with(".yaml")
                                            && v.as_str().is_some_and(|hex| {
                                                hex.to_ascii_lowercase().contains(DEV_NULL_AS_HEX)
                                            })
                                })
                            })
                        {
                            skipped.fetch_add(group.len(), Ordering::Relaxed);
                            continue;
                        }
                        let root = base.join(group[0].to_string());
                        make_files(&root, &records[group[0]]["files"]);
                        for &index in group {
                            if found.load(Ordering::Relaxed) >= limit {
                                break;
                            }
                            // A record with `known` names the row of `docs/ISSUES.md`
                            // that records its difference; the replay does not judge it.
                            if records[index].get("known").is_some() {
                                continue;
                            }
                            // LIM-281: Windows cannot start a `#!` shell script as a
                            // filter program (os error 193).
                            if cfg!(windows) && invokes_posix_shell_filter(&records[index]) {
                                skipped.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            // Issue #127: Windows drops an empty entry of the resource
                            // path, as Pandoc on Windows does, so these cases find
                            // other files than the Unix record.
                            if cfg!(windows) && has_empty_resource_path_entry(&records[index]) {
                                skipped.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            if let Some(text) = difference(index, &records[index], &root, home) {
                                found.fetch_add(1, Ordering::Relaxed);
                                differences.push(text);
                            }
                            let _ = std::fs::remove_file(root.join("log.json"));
                        }
                        let _ = std::fs::remove_dir_all(&root);
                    }
                    differences
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("a replay worker ends"))
            .collect()
    });
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        differences.is_empty(),
        "{} of {} cases differ (the replay stops after {limit}):\n{}",
        differences.len(),
        records.len(),
        differences.join("\n")
    );
    if cfg!(windows) {
        assert_eq!(
            skipped.into_inner(),
            windows_skips,
            "cases skipped on Windows"
        );
    }
}

/// True when a `--resource-path` argument of the record has an empty entry
/// between its `:` separators, such as `--resource-path=:r1` or `--resource-path=`.
fn has_empty_resource_path_entry(record: &Value) -> bool {
    record["args"].as_array().is_some_and(|args| {
        args.iter()
            .filter_map(Value::as_str)
            .filter_map(|arg| arg.strip_prefix("--resource-path="))
            .any(|path| path.split(':').any(str::is_empty))
    })
}

fn invokes_posix_shell_filter(record: &Value) -> bool {
    let Some(args) = record["args"].as_array() else {
        return false;
    };
    let mut next_is_filter = false;
    for arg in args.iter().filter_map(Value::as_str) {
        if next_is_filter {
            if arg.ends_with(".sh") {
                return true;
            }
            next_is_filter = false;
            continue;
        }
        if arg == "-F" || arg == "--filter" {
            next_is_filter = true;
        } else if let Some(val) = arg
            .strip_prefix("--filter=")
            .or_else(|| arg.strip_prefix("-F"))
            && val.ends_with(".sh")
        {
            return true;
        }
    }
    false
}

/// Canonicalizes `path` and strips any Windows `\\?\` drive prefix so
/// `root_text` matches `${.}` expansion without 8.3 short-name drift.
fn canonical_plain(path: &std::path::Path) -> std::path::PathBuf {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(windows) {
        let text = canon.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            let b = rest.as_bytes();
            if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
                return std::path::PathBuf::from(rest);
            }
        }
    }
    canon
}

/// Scrubs `root_text` (including JSON-escaped backslashes on Windows) back to `{root}`.
fn scrub_root(text: &str, root_text: &str) -> String {
    let escaped = root_text.replace('\\', "\\\\");
    let out = text
        .replace(&escaped, "{root}")
        .replace(root_text, "{root}");
    if cfg!(windows) {
        out.replace("{root}\\\\", "{root}/")
            .replace("{root}\\", "{root}/")
    } else {
        out
    }
}

/// Makes the files of a case in the folder `root`.
fn make_files(root: &std::path::Path, files: &Value) {
    std::fs::create_dir_all(root).expect("the case folder is made");
    // A file path that holds `{root}` names the case folder without its
    // leading `/`: a copy of an absolute name under the user data folder.
    let inner = root
        .to_str()
        .expect("a UTF-8 folder name")
        .trim_start_matches('/');
    for (path, bytes) in files.as_object().expect("files") {
        let full = root.join(path.replace("{root}", inner));
        std::fs::create_dir_all(full.parent().expect("a parent")).expect("a folder");
        // A file `keep` only makes its folder exist. The folder is sufficient.
        if full.file_name().is_some_and(|name| name == "keep") {
            continue;
        }
        fixtures::write_hex_file(&full, bytes.as_str().expect("hex"));
    }
}

/// Runs one recorded case in the folder `root`, which holds the files of the
/// case, and describes how the result of Weavon differs.
fn difference(
    index: usize,
    record: &Value,
    root: &std::path::Path,
    home: &std::path::Path,
) -> Option<String> {
    let root_text = root.to_str().expect("a UTF-8 folder name").to_owned();
    let args: Vec<String> = record["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|a| {
            let raw = a.as_str().expect("text");
            // Recorded Unix `--resource-path=` arguments join entries with `:`;
            // translate to `;` on Windows before substituting `{root}` (which adds `C:\`).
            if cfg!(windows)
                && let Some(rp) = raw.strip_prefix("--resource-path=")
            {
                let win_rp = rp.replace(':', ";").replace("{root}", &root_text);
                format!("--resource-path={win_rp}")
            } else {
                raw.replace("{root}", &root_text)
            }
        })
        .collect();
    let uses_stdin = !args
        .iter()
        .any(|a| a.ends_with(".json") && !a.starts_with('-'));
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"));
    command
        .args(&args)
        .current_dir(root)
        .env_clear()
        // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("share"));
    // A case can name its own variables, for example a user data folder in the case folder.
    for (key, value) in record["env"].as_object().into_iter().flatten() {
        command.env(
            key,
            value.as_str().expect("text").replace("{root}", &root_text),
        );
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the program starts");
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("standard input");
        // A program that stops before it reads its input closes the pipe;
        // the comparison of the results judges that case.
        if uses_stdin {
            let _ = stdin.write_all(DOC.as_bytes());
        }
    }
    let output = child.wait_with_output().expect("the program ends");
    let log = std::fs::read(root.join("log.json"))
        .ok()
        .map(|bytes| scrub_root(&String::from_utf8_lossy(&bytes), &root_text));
    let stderr = scrub_root(&String::from_utf8_lossy(&output.stderr), &root_text);
    let expected_stdout = text(record, "stdout").unwrap_or_default();
    let raw_stdout = String::from_utf8_lossy(&output.stdout);
    let stdout = if cfg!(windows) && !expected_stdout.contains("\r\n") {
        scrub_root(&raw_stdout.replace("\r\n", "\n"), &root_text)
    } else {
        scrub_root(&raw_stdout, &root_text)
    };
    let got = (output.status.code().map(i64::from), stdout, stderr, log);
    let expected = (
        record["exit"].as_i64(),
        expected_stdout,
        text(record, "stderr").unwrap_or_default(),
        text(record, "log"),
    );
    (got != expected).then(|| {
        format!(
            "case {index}: {args:?}\n  files {:?}\n  expected {expected:?}\n  got      {got:?}",
            record["files"]
                .as_object()
                .map(|f| f.keys().collect::<Vec<_>>())
        )
    })
}
