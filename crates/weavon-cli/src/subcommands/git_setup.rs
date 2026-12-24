//! Installs the Git text conversion, the document merge and the Markdown
//! check.

#![forbid(unsafe_code)]

mod merge;

use crate::BoxError;
use crate::Result;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use super::args::{Arg, Args};

const START: &str = "# weavon git-setup";
const END: &str = "# end weavon git-setup";
/// The Git attribute that each file pattern gets.
const RULES: &[(&str, &str)] = &[
    ("*.docx", "diff"),
    ("*.docx", "merge"),
    ("*.pptx", "diff"),
    ("*.xlsx", "diff"),
    ("*.pdf", "diff"),
    ("*.odt", "diff"),
    ("*.epub", "diff"),
];
const TEXTCONV_KEY: &str = "diff.weavon.textconv";
const CACHE_KEY: &str = "diff.weavon.cachetextconv";
const MERGE_NAME_KEY: &str = "merge.weavon.name";
const MERGE_DRIVER_KEY: &str = "merge.weavon.driver";

pub(super) fn option_lines() -> &'static str {
    cold!(
        "\
\x20     --merge BASE OURS THEIRS PATH
                      The command that Git runs to merge a .docx file. Writes the
                      result to OURS. A conflict gives exit code 1, and the document
                      then has the texts of both sides as tracked changes.
"
    )
}
pub(super) fn setup_command() -> &'static str {
    cold!(
        "\
\x20 git              Let Git show the changes of documents, and merge Word files.
                   See weavon setup git --help.
"
    )
}

fn check_script() -> &'static str {
    crate::cold_text::get(crate::cold_text::GIT_SETUP_CHECK)
}
const ORIGINAL: &str = "pre-commit.weavon-original";

/// Returns the shell word that starts this program.
fn program() -> String {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    match std::env::current_exe() {
        Ok(exe) if super::doctor::find_program("weavon", &path_var).is_none() => {
            super::setup::quote(&exe)
        }
        _ => "weavon".to_owned(),
    }
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new(
        "git-setup",
        const { text_id!("global pre-commit dry-run dir merge help") },
        arguments,
    );
    let (mut global, mut hook, mut dry, mut merges) = (false, false, false, false);
    let mut files = Vec::new();
    let mut dir = PathBuf::from(".");
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) => files.push(path),
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "--dir" => dir = PathBuf::from(args.text(name, value)?),
                "--global" | "--pre-commit" | "--dry-run" | "--merge" => {
                    args.flag(name, value)?;
                    match name {
                        "--global" => global = true,
                        "--pre-commit" => hook = true,
                        "--merge" => merges = true,
                        _ => dry = true,
                    }
                },
                _ => return Err(args.unknown(name)),
            },
        }
    }
    if merges {
        return merge::run(&files);
    }
    if let Some(extra) = files.first() {
        return Err(args.extra(extra));
    }
    let scope = if global { "--global" } else { "--local" };
    let attributes = if global {
        global_attributes(&dir)?
    } else {
        PathBuf::from(git_text(&dir, &["rev-parse", "--show-toplevel"], false)?.unwrap_or_default())
            .join(".gitattributes")
    };
    let hook_path = if hook {
        Some(PathBuf::from(
            git_text(
                &dir,
                &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
                false,
            )?
            .unwrap_or_default(),
        ))
    } else {
        None
    };
    let attributes_changed = attributes_file(&attributes, dry)?;
    let program = program();
    let textconv = say!("{} extract --format markdown --", program);
    // Git reads `%%` in the command of a merge driver as `%`.
    let driver = say!(
        "{} git-setup --merge -- %O %A %B %P",
        program.replace('%', "%%")
    );
    let settings = [
        (TEXTCONV_KEY, textconv.as_str()),
        (CACHE_KEY, "true"),
        (MERGE_NAME_KEY, "Weavon document merge"),
        (MERGE_DRIVER_KEY, &driver),
    ];
    let mut config_changed = false;
    for (key, value) in settings {
        if git_text(&dir, &["config", scope, "--get", key], true)?.as_deref() != Some(value) {
            config_changed = true;
            if dry {
                report(&say!(
                    "git config {} --replace-all {} \"{}\"\n",
                    scope,
                    key,
                    value
                ))?;
            } else {
                git_text(&dir, &["config", scope, "--replace-all", key, value], false)?;
            }
        }
    }
    let mut hook_installed = false;
    if let Some(path) = hook_path {
        pre_commit(&path.join("pre-commit"), dry)?;
        hook_installed = true;
    }
    if !dry {
        let mut details = vec![format!("attributes: {}", attributes.display())];
        if config_changed {
            details.push(say!(
                "git config {} ({}={}, {}={})",
                scope,
                TEXTCONV_KEY,
                textconv,
                MERGE_DRIVER_KEY,
                driver
            ));
        }
        if hook_installed {
            details.push(cold!("pre-commit hook installed").to_owned());
        }
        let status = if attributes_changed || config_changed || hook_installed {
            cold!("Configured Git diffs and merges")
        } else {
            cold!("Git diffs and merges are already configured")
        };
        report(&format!("{status} ({}).\n", details.join(", ")))?;
    }
    Ok(0)
}

fn report(text: &str) -> Result<()> {
    crate::write_stdout(text.as_bytes()).map_err(Into::into)
}

fn git_text(dir: &Path, args: &[&str], optional: bool) -> Result<Option<String>> {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|err| crate::io_error("git", "runProcess", &err))?;
    if status.success() {
        return String::from_utf8(stdout)
            .map(|text| Some(text.trim_end_matches(['\r', '\n']).to_owned()))
            .map_err(|_| app_err!("Git returned a path or setting that is not UTF-8."));
    }
    if optional && status.code() == Some(1) {
        return Ok(None);
    }
    Err(crate::app_err(String::from_utf8_lossy(&stderr).trim_end()))
}

fn global_attributes(dir: &Path) -> Result<PathBuf> {
    if let Some(path) = git_text(
        dir,
        &[
            "config",
            "--global",
            "--path",
            "--get",
            "core.attributesFile",
        ],
        true,
    )? {
        return Ok(dir.join(path));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|p| PathBuf::from(p).join(".config"))
        });
    config
        .map(|p| p.join("git/attributes"))
        .ok_or_else(|| app_err!("Git's global attributes directory is unavailable."))
}

fn read_existing(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(path_error(path, &err)),
    }
}

fn attributes_file(path: &Path, dry: bool) -> Result<bool> {
    let text = read_existing(path)?;
    let missing = RULES
        .iter()
        .filter(|(pattern, name)| !text.lines().any(|line| sets(line, pattern, name)))
        .map(|(pattern, name)| weavon_data::concat4(pattern, " ", name, "=weavon\n"))
        .collect::<String>();
    if missing.is_empty() {
        return Ok(false);
    }
    let start = weavon_data::concat2(START, "\n");
    // Later rules can override these defaults for specific files and directories.
    let updated = match text.split_once(&start) {
        Some((before, after)) if after.contains(END) => {
            weavon_data::concat4(before, &start, &missing, after)
        }
        _ => weavon_data::concat5(&start, &missing, END, "\n", &text),
    };
    if dry {
        report(&say!(
            "Add default rules at the start of {}\n{}{}{}\n",
            display: path.display(),
            start,
            missing,
            END
        ))?;
        return Ok(true);
    }
    let permissions = fs::metadata(path).ok().map(|meta| meta.permissions());
    replace(path, &updated, permissions)?;
    Ok(true)
}

/// Returns whether a line of an attributes file gives a value to the
/// attribute `name` for the files of `pattern`.
fn sets(line: &str, pattern: &str, name: &str) -> bool {
    let mut fields = line.split_whitespace();
    let field = fields.next().unwrap_or_default();
    let unquoted = field.strip_prefix('"').and_then(|f| f.strip_suffix('"'));
    unquoted.unwrap_or(field) == pattern
        && fields.any(|attr| {
            let attr = attr.strip_prefix(['-', '!']).unwrap_or(attr);
            attr.split('=').next() == Some(name)
        })
}

fn pre_commit(path: &Path, dry: bool) -> Result<()> {
    if dry {
        return install_hook(path, true);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| path_error(dir, &err))?;
    }
    let lock_path = path.with_extension("weavon-lock");
    let lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|err| path_error(&lock_path, &err))?;
    let result = install_hook(path, false);
    drop(lock);
    let unlock = fs::remove_file(&lock_path).map_err(|err| path_error(&lock_path, &err));
    result.and(unlock)
}

fn hook_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(path_error(path, &err)),
    }
}

fn install_hook(path: &Path, dry: bool) -> Result<()> {
    let original = hook_metadata(path)?;
    let script = check_script();
    let mut updated = String::from("#!/bin/sh\n");
    updated.push_str(script);
    let mut backup = None;
    if let Some(meta) = &original {
        if meta.is_file() {
            let bytes = fs::read(path).map_err(|err| path_error(path, &err))?;
            if let Ok(text) = std::str::from_utf8(&bytes)
                && let Some((before, check)) = text.split_once(&weavon_data::concat2(START, "\n"))
                && let Some((_, after)) = check.split_once(&weavon_data::concat2(END, "\n"))
                && before.starts_with("#!")
            {
                updated = weavon_data::concat3(before, script, after);
                if updated == text {
                    return Ok(());
                }
            } else {
                backup = Some(path.with_file_name(ORIGINAL));
            }
        } else if meta.is_symlink() {
            backup = Some(path.with_file_name(ORIGINAL));
        } else {
            return Err(app_err!(
                "The hook at {} must be a file or a symbolic link.",
                display: path.display()
            ));
        }
    }
    if let Some(backup) = &backup {
        if hook_metadata(backup)?.is_some() {
            return Err(app_err!(
                "Cannot preserve the hook because {} already exists.",
                display: backup.display()
            ));
        }
        updated.push_str(cold!(
            "exec \"$(dirname -- \"$0\")/pre-commit.weavon-original\" \"$@\"\n"
        ));
        if dry {
            report(&weavon::ast::join_text!(
                "Move ",
                path.display(),
                " to ",
                backup.display(),
                "\n"
            ))?;
        }
    }
    if dry {
        return report(&say!("Install check in {}\n{}", display: path.display(), script));
    }
    let permissions = match original {
        Some(meta) if meta.is_symlink() => {
            fs::metadata(path).ok().map(|target| target.permissions())
        }
        Some(meta) => Some(meta.permissions()),
        None => None,
    };
    #[cfg(unix)]
    let permissions = permissions.or_else(|| {
        use std::os::unix::fs::PermissionsExt;
        Some(fs::Permissions::from_mode(0o755))
    });
    if let Some(backup) = &backup {
        fs::rename(path, backup).map_err(|err| path_error(path, &err))?;
    }
    if let Err(error) = replace(path, &updated, permissions) {
        if let Some(backup) = backup {
            fs::rename(backup, path).map_err(|err| path_error(path, &err))?;
        }
        return Err(error);
    }
    Ok(())
}

fn replace(path: &Path, text: &str, permissions: Option<fs::Permissions>) -> Result<()> {
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|err| path_error(dir, &err))?;
    }
    let tmp = path.with_extension(weavon::ast::join_text!(
        "weavon-",
        std::process::id(),
        ".tmp"
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(|err| path_error(&tmp, &err))?;
    let result = (|| {
        file.write_all(text.as_bytes())
            .map_err(|err| path_error(&tmp, &err))?;
        drop(file);
        if let Some(permissions) = permissions {
            fs::set_permissions(&tmp, permissions).map_err(|err| path_error(&tmp, &err))?;
        }
        fs::rename(&tmp, path).map_err(|err| path_error(path, &err))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn path_error(path: &Path, error: &io::Error) -> BoxError {
    crate::io_error(&path.to_string_lossy(), "withFile", error)
}
