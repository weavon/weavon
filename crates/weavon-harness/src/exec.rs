//! Running a converter program in a clean environment.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::cases::{Outcome, Unit};
use crate::files::{CaptureFiles, Snapshot};
use crate::random;

/// The time that both programs see as the current time, so that dates in the output are equal.
pub(crate) const SOURCE_DATE_EPOCH: &str = "1700000000";

const POLL: Duration = Duration::from_millis(2);

#[cfg(unix)]
const MAX_SIGNALS: usize = 500;

pub(crate) const DEFAULT_WALL_SECONDS: u64 = 600;

#[cfg(unix)]
const EXEC_WITH_LIMIT: &str = r#"
ulimit -t 60 && perl=$1 && shift && PERL_BADLANG=0 exec "$perl" -e '
    my $program = shift @ARGV;
    delete @ENV{qw(PWD OLDPWD SHLVL _ PERL_BADLANG)};
    exec {$program} "pandoc", @ARGV;
    kill "KILL", $$;
' -- "$@"
kill -KILL "$$"
"#;

/// The heap limit of the oracle, a Haskell program. On 2026-11-10 one oracle
/// run used 22 GB and filled the swap space of the machine.
pub(crate) const ORACLE_GHCRTS: &str = "-M3g";

/// The exit code of a Haskell program whose heap reached the `-M` limit.
const HEAP_EXHAUSTED: i32 = 251;

/// A program to run and the limits for one run.
#[derive(Debug, Clone)]
pub(crate) struct Program {
    /// The path of the executable file.
    pub binary: std::path::PathBuf,
    /// The wall time after which the harness stops the program.
    pub timeout: Duration,
    /// The GHC runtime options (`GHCRTS`) of the oracle, `None` for Weavon.
    /// An oracle run that reaches the heap limit has no result.
    pub ghcrts: Option<&'static str>,
    #[cfg(unix)]
    pub launcher: Launcher,
}

#[cfg(unix)]
#[derive(Debug, Clone)]
pub(crate) struct Launcher {
    path: std::ffi::OsString,
    pub(crate) perl: std::path::PathBuf,
    harness_sh: std::path::PathBuf,
}

#[cfg(unix)]
impl Launcher {
    pub(crate) fn from_env() -> Result<Launcher, String> {
        Launcher::new(
            std::env::var_os("WEAVON_HARNESS_PATH").filter(|path| !path.is_empty()),
            standard_path(),
            std::env::var_os("PATH").unwrap_or_default(),
        )
    }

    /// A Nix build sandbox has no standard `PATH` with `perl`.
    fn new(
        chosen: Option<std::ffi::OsString>,
        standard: Option<std::ffi::OsString>,
        harness: std::ffi::OsString,
    ) -> Result<Launcher, String> {
        let harness_sh = find_tool(&harness, "sh")
            .ok_or_else(|| format!("no sh in the PATH {} of the harness", harness.display()))?;
        let path = chosen
            .or_else(|| standard.filter(|path| find_tool(path, "perl").is_some()))
            .unwrap_or(harness);
        let perl = find_tool(&path, "perl").ok_or_else(|| {
            format!(
                "no perl in the PATH {} of the program. Set WEAVON_HARNESS_PATH to the folders of perl and of the tools that the cases call",
                path.display()
            )
        })?;
        Ok(Launcher {
            path,
            perl,
            harness_sh,
        })
    }
}

/// The `PATH` that finds the standard tools of the system, as the POSIX
/// command `getconf PATH` gives it.
#[cfg(unix)]
fn standard_path() -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStringExt;
    let output = Command::new("getconf")
        .arg("PATH")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let path = output.stdout.trim_ascii_end();
    (!path.is_empty()).then(|| std::ffi::OsString::from_vec(path.to_vec()))
}

/// Returns a file in `folder` with the name `pandoc` and the bytes of
/// `binary`, so that the program sees the name of the oracle in `argv[0]`.
/// Perl gives that name on Unix, but Windows starts a program only with its
/// own file name. A second call returns the file of the first call.
#[cfg(any(windows, test))]
pub(crate) fn named_pandoc(binary: &Path, folder: &Path) -> Result<std::path::PathBuf, String> {
    let named = folder.join(format!("pandoc{}", std::env::consts::EXE_SUFFIX));
    if !named.exists() {
        fs::create_dir_all(folder)
            .and_then(|()| {
                fs::hard_link(binary, &named).or_else(|_| fs::copy(binary, &named).map(drop))
            })
            .map_err(|e| format!("{}: {e}", named.display()))?;
    }
    Ok(named)
}

/// Makes `dir` an empty directory.
///
/// The work directory of a worker is empty after most runs, so the function
/// first reads it and makes it only when it is missing: on exFAT each
/// `mkdir` and `stat` costs more than the run of a small conversion.
fn clear_dir(dir: &Path) -> std::io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return fs::create_dir_all(dir);
        }
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let is_dir = match entry.file_type() {
            Ok(kind) => kind.is_dir(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let removed = if is_dir {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match removed {
            // On FAT volumes macOS removes the `._` companion file together with its file.
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

fn is_safe_relative(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn stage_fixtures(args: &[String], repo_root: &Path, work_dir: &Path) -> Result<(), String> {
    use crate::cases::{FIXTURE_PREFIX as PREFIX, arg_value};
    for arg in args {
        let value = arg_value(arg);
        let fixture = value.starts_with(PREFIX);
        // Compare with `/` separators, so that each Windows form, such as
        // `..\conformance\fixtures\x`, `C:conformance\fixtures\x` or a UNC path, is checked too.
        let probe = value.replace('\\', "/");
        if !fixture && !probe.contains(PREFIX) {
            continue;
        }
        // A backslash or a colon (a drive such as `C:`) is never part of a safe fixture path.
        if !is_safe_relative(value) || value.contains(['\\', ':']) {
            return Err(format!("fixture '{value}' is not a safe relative path"));
        }
        if !fixture {
            continue;
        }

        let root = repo_root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", repo_root.display()))?;
        let source = root.join(value);
        let resolved = source
            .canonicalize()
            .map_err(|e| format!("{}: {e}", source.display()))?;
        if !resolved.starts_with(root.join(PREFIX)) || !resolved.is_file() {
            return Err(format!("fixture '{value}' is not a file in {PREFIX}"));
        }

        let destination = work_dir.join(value);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::copy(&resolved, &destination).map_err(|e| format!("{}: {e}", destination.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn find_tool(paths: &std::ffi::OsStr, name: &str) -> Option<std::path::PathBuf> {
    std::env::split_paths(paths)
        .map(|folder| folder.join(name))
        .find(|path| is_executable(path))
}

/// True when `path` is a regular file with an execute bit, so that a plain
/// file with the name of a tool early in `PATH` does not hide the tool.
#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Stops the program and each process that it started.
fn kill_tree(child: &mut Child) {
    let _ = child.kill();
    #[cfg(not(unix))]
    let _ = child.wait();
    #[cfg(unix)]
    {
        let group = ProcessGroup::new(child.id());
        // A process that starts during a signal does not get it.
        let (mut empty, mut ended) = (false, false);
        let stopped = (0..MAX_SIGNALS).any(|_| {
            empty = empty || group.is_none_or(ProcessGroup::kill);
            // The group is empty only after the harness reads the exit status of the program.
            ended = ended || matches!(child.try_wait(), Ok(Some(_)));
            if !(empty && ended) {
                std::thread::sleep(POLL);
            }
            empty && ended
        });
        if !stopped {
            eprintln!(
                "weavon-harness: could not stop the process group {}",
                child.id()
            );
        }
    }
}

/// The group that a program leads. The identifier of the group is the process
/// identifier of the program.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessGroup(u32);

#[cfg(unix)]
impl ProcessGroup {
    /// For `kill`, the group 0 is the group of the harness, and the group 1 is
    /// each process of the user.
    pub(crate) fn new(id: u32) -> Option<ProcessGroup> {
        (id >= 2).then_some(ProcessGroup(id))
    }

    /// Sends `SIGKILL` to the group. Returns true when the group has no process.
    fn kill(self) -> bool {
        Command::new("kill")
            .args(["-9", "--", &format!("-{self}")])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .is_ok_and(|output| {
                !output.status.success()
                    && String::from_utf8_lossy(&output.stderr)
                        .to_ascii_lowercase()
                        .contains("no such process")
            })
    }
}

#[cfg(unix)]
impl std::fmt::Display for ProcessGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn read_in_thread<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            // A read error leaves the bytes that arrived before the error.
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    });
    receiver
}

/// What a run adds to the work directory and to the environment.
struct Setup<'a> {
    files: &'a BTreeMap<String, Vec<u8>>,
    fixtures: &'a BTreeMap<String, Vec<u8>>,
    env: &'a BTreeMap<String, String>,
    unset_env: &'a [String],
    capture: Option<&'a CaptureFiles>,
    /// The folder that holds the fixtures that the arguments name.
    repo_root: Option<&'a Path>,
    fix_random: bool,
}

pub(crate) struct UnitRun {
    pub(crate) raw: Outcome,
    /// The outcome with fixed text in the place of each random identifier, or
    /// `None` when the harness replaced nothing.
    pub(crate) fixed: Option<Outcome>,
}

/// Gets the time since the start of the program, and returns true at the limit.
type Limit<'a> = &'a dyn Fn(Duration) -> bool;

impl Program {
    /// Runs the program under the name `pandoc` in `work_dir` and returns the outcome.
    ///
    /// The function empties `work_dir` first and writes `files` into it. The
    /// program gets a fixed environment, so the result does not depend on the
    /// settings of the user.
    ///
    /// An error means that the harness has no result of the program: the
    /// program did not start, did not end in time, or ended without an exit
    /// code. An error is never a result to compare.
    pub(crate) fn run(
        &self,
        args: &[String],
        stdin: &[u8],
        files: &BTreeMap<String, Vec<u8>>,
        work_dir: &Path,
    ) -> Result<Outcome, String> {
        self.run_until(args, stdin, files, work_dir, &|elapsed| {
            elapsed >= self.timeout
        })
    }

    fn run_until(
        &self,
        args: &[String],
        stdin: &[u8],
        files: &BTreeMap<String, Vec<u8>>,
        work_dir: &Path,
        limit: Limit<'_>,
    ) -> Result<Outcome, String> {
        let setup = Setup {
            files,
            fixtures: &BTreeMap::new(),
            env: &BTreeMap::new(),
            unset_env: &[],
            capture: None,
            repo_root: None,
            fix_random: false,
        };
        self.run_captured(args, stdin, work_dir, setup, limit)
            .map(|run| run.raw)
    }

    pub(crate) fn run_unit(
        &self,
        unit: &Unit,
        stdin: &[u8],
        work_dir: &Path,
        repo_root: &Path,
        fix_random: bool,
    ) -> Result<Outcome, String> {
        self.run_unit_both_ways(unit, stdin, work_dir, repo_root, fix_random)
            .map(|run| run.fixed.unwrap_or(run.raw))
    }

    pub(crate) fn run_unit_both_ways(
        &self,
        unit: &Unit,
        stdin: &[u8],
        work_dir: &Path,
        repo_root: &Path,
        fix_random: bool,
    ) -> Result<UnitRun, String> {
        // The stored conformance outputs were recorded by the Unix Pandoc
        // oracle (where `--eol=native` is LF). On Windows, ask Weavon for LF
        // when the unit does not test `--eol` itself so both stdout and `-o`
        // file snapshots compare against the Unix oracle expectations.
        let adjusted;
        let args: &[String] = if cfg!(windows)
            && self.ghcrts.is_none()
            && !crate::compare::unit_sets_eol(unit)
            && !unit
                .args
                .first()
                .is_some_and(|first| matches!(first.as_str(), "lua" | "server"))
        {
            adjusted = std::iter::once("--eol=lf".to_owned())
                .chain(unit.args.iter().cloned())
                .collect::<Vec<_>>();
            &adjusted
        } else {
            &unit.args
        };
        let setup = Setup {
            files: &unit.files,
            fixtures: &unit.fixtures,
            env: &unit.env,
            unset_env: &unit.unset_env,
            capture: unit.capture_files.as_ref(),
            repo_root: Some(repo_root),
            fix_random,
        };
        self.run_captured(args, stdin, work_dir, setup, &|elapsed| {
            elapsed >= self.timeout
        })
    }

    fn run_captured(
        &self,
        args: &[String],
        stdin: &[u8],
        work_dir: &Path,
        setup: Setup<'_>,
        limit: Limit<'_>,
    ) -> Result<UnitRun, String> {
        let Setup {
            files,
            fixtures,
            env,
            unset_env,
            capture,
            repo_root,
            fix_random,
        } = setup;
        let isolated = capture.map(|_| {
            static RUN: AtomicUsize = AtomicUsize::new(0);
            work_dir.with_extension(format!("files-{}", RUN.fetch_add(1, Ordering::Relaxed)))
        });
        let work_dir = match isolated.as_deref() {
            Some(dir) => {
                if let Some(parent) = dir.parent().filter(|path| !path.as_os_str().is_empty()) {
                    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                dir
            }
            None => {
                clear_dir(work_dir).map_err(|e| format!("{}: {e}", work_dir.display()))?;
                work_dir
            }
        };
        // Keep fixtures out of `Unit::files` so existing fingerprints stay valid.
        if let Some(repo_root) = repo_root {
            stage_fixtures(args, repo_root, work_dir)?;
        }
        for (name, contents) in files {
            if !is_safe_relative(name) {
                return Err(format!(
                    "file name '{name}' is not a relative path in the work directory"
                ));
            }
            let path = work_dir.join(name);
            if let Some(parent) = path.parent().filter(|parent| *parent != work_dir) {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            stage_file(&path, contents).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let before = capture
            .map(|_| Snapshot::read(work_dir, None))
            .transpose()?;

        #[cfg(unix)]
        let mut command = {
            use std::os::unix::process::CommandExt;
            let mut shell = Command::new(&self.launcher.harness_sh);
            // Perl preserves argv[0] and removes the variables that the shell adds.
            shell
                .args(["-c", EXEC_WITH_LIMIT, "weavon-harness"])
                .arg(&self.launcher.perl)
                .arg(&self.binary)
                .process_group(0);
            shell
        };
        #[cfg(not(unix))]
        let mut command = Command::new(&self.binary);
        command
            .args(args)
            .current_dir(work_dir)
            .env_clear()
            .env("HOME", work_dir.join(".home"))
            .env("LANG", "en_US.UTF-8")
            .env("LC_ALL", "en_US.UTF-8")
            .env("TZ", "UTC")
            .env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH)
            // ADR 28: Weavon runs in Pandoc compat mode. Pandoc ignores the variable.
            .env("WEAVON_COMPAT", "pandoc")
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        command.env("PATH", &self.launcher.path);
        #[cfg(not(unix))]
        {
            for key in [
                "PATH",
                "SYSTEMROOT",
                "WINDIR",
                "TEMP",
                "TMP",
                "COMSPEC",
                "PATHEXT",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
        }
        for name in unset_env {
            command.env_remove(name);
        }
        if let Some(options) = self.ghcrts {
            command.env("GHCRTS", options);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("{}: {e}", self.binary.display()))?;
        #[cfg(unix)]
        let _group =
            crate::scratch::RunningGroup::new(child.id()).inspect_err(|_| kill_tree(&mut child))?;

        let child_stdin = child.stdin.take();
        let input = stdin.to_vec();
        std::thread::spawn(move || {
            if let Some(mut pipe) = child_stdin {
                // The program can close its input early. That is not an error here.
                let _ = pipe.write_all(&input);
            }
        });
        let stdout = read_in_thread(child.stdout.take());
        let stderr = read_in_thread(child.stderr.take());

        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if limit(started.elapsed()) => {
                    kill_tree(&mut child);
                    return Err(format!("no result after {} s", self.timeout.as_secs()));
                }
                Ok(None) => std::thread::sleep(POLL),
                Err(error) => {
                    kill_tree(&mut child);
                    return Err(format!("cannot wait for the program: {error}"));
                }
            }
        };

        // A process that the program started can hold the pipes open after the program ends.
        let mut receive = |receiver: &mpsc::Receiver<Vec<u8>>| loop {
            match receiver.recv_timeout(POLL) {
                Ok(bytes) => return Ok(bytes),
                Err(mpsc::RecvTimeoutError::Timeout) if !limit(started.elapsed()) => {}
                Err(_) => {
                    kill_tree(&mut child);
                    return Err("the output pipes stayed open after the program ended".to_owned());
                }
            }
        };
        let stdout = receive(&stdout)?;
        let stderr = receive(&stderr)?;
        let exit = status
            .code()
            .ok_or_else(|| format!("{} ended without an exit code", self.binary.display()))?;
        if let Some(options) = self.ghcrts.filter(|_| exit == HEAP_EXHAUSTED) {
            return Err(format!(
                "the oracle reached its heap limit (GHCRTS={options})"
            ));
        }
        let outcome = |stdout, stderr| -> Result<Outcome, String> {
            let mut outcome = Outcome::new(exit, stdout, stderr);
            if let Some((capture, before)) = capture.zip(before.as_ref()) {
                outcome.file_changes =
                    Some(before.changes(Snapshot::read(work_dir, Some(&capture.zip))?));
            }
            Ok(outcome)
        };
        if !fix_random {
            let raw = outcome(stdout, stderr)?;
            return Ok(UnitRun { raw, fixed: None });
        }
        let raw = outcome(stdout.clone(), stderr.clone())?;
        let input = random::Input::new(
            std::iter::once(stdin)
                .chain(args.iter().chain(env.values()).map(String::as_bytes))
                .chain(files.values().chain(fixtures.values()).map(Vec::as_slice))
                .collect(),
        );
        let is_output = |path: &Path| {
            !path.starts_with(crate::cases::FIXTURE_PREFIX)
                // Windows paths compare equal with both separators, and texts do not.
                && !files.keys().any(|name| Path::new(name) == path)
        };
        let files_changed = capture.is_some() && random::fix_files(work_dir, &is_output, &input)?;
        let fixed_stdout = random::fixed(&stdout, &input);
        let fixed = (files_changed || fixed_stdout.is_some())
            .then(|| outcome(fixed_stdout.unwrap_or(stdout), stderr))
            .transpose()?;
        Ok(UnitRun { raw, fixed })
    }
}

pub(crate) fn stage_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    if contents.starts_with(b"#!") || path.extension().is_some_and(|ext| ext == "sh") {
        return stage_program(path, contents);
    }
    fs::write(path, contents)
}

/// Writes a program through `tee`, so that this process never holds it open
/// for writing. A child that another thread starts at that time inherits each
/// open file until its `exec`, and Linux refuses to start a program that a
/// process holds open for writing (`ETXTBSY`).
#[cfg(unix)]
fn stage_program(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut tee = Command::new("tee")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let written = tee
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(contents));
    let status = tee.wait()?;
    written?;
    if !status.success() {
        return Err(std::io::Error::other(format!("tee: {status}")));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// Calls `work` for each item on `jobs` threads and returns the results in item order.
///
/// `work` gets the index of its thread, so that each thread can use its own directory.
pub(super) fn parallel_map<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    work: impl Fn(usize, &T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new(items.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for worker in 0..jobs.min(items.len()).max(1) {
            let (next, results, work) = (&next, &results, &work);
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    let result = work(worker, item);
                    if let Ok(mut slots) = results.lock() {
                        slots[index] = Some(result);
                    }
                }
            });
        }
    });
    results.into_inner().unwrap_or_default()
}

#[test]
fn parallel_map_keeps_item_order() {
    let items: Vec<usize> = (0..100).collect();
    let doubled = parallel_map(&items, 8, |_, item| item * 2);
    let expected: Vec<Option<usize>> = items.iter().map(|item| Some(item * 2)).collect();
    assert_eq!(doubled, expected);
    assert!(parallel_map(&Vec::<usize>::new(), 4, |_, item| *item).is_empty());
    let workers = parallel_map(&items, 3, |worker, _| worker);
    assert!(workers.iter().all(|worker| worker.is_some_and(|w| w < 3)));
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::io::{BufRead, BufReader};

    use super::*;
    use crate::scratch::Scratch;

    fn system_tool(name: &str) -> std::path::PathBuf {
        find_tool(&std::env::var_os("PATH").unwrap_or_default(), name)
            .unwrap_or_else(|| panic!("no {name} in the PATH of the test"))
    }

    #[test]
    fn a_tool_is_the_first_executable_file_with_its_name_in_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new().unwrap();
        let folders = ["plain", "folder", "tool"].map(|name| dir.path().join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let [plain, folder, tool] = &folders;
        fs::write(plain.join("perl"), "").unwrap();
        fs::create_dir(folder.join("perl")).unwrap();
        fs::write(tool.join("perl"), "").unwrap();
        fs::set_permissions(tool.join("perl"), fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(&folders).unwrap();
        assert_eq!(find_tool(&path, "perl"), Some(tool.join("perl")));
        assert_eq!(find_tool(&path, "sh"), None);
    }

    #[test]
    fn a_group_with_no_process_counts_as_stopped() {
        // No process has this group identifier: `kill` says "No such process".
        assert!(ProcessGroup::new(999_999).unwrap().kill());
    }

    #[test]
    fn a_group_identifier_that_names_other_processes_is_no_group() {
        assert_eq!([0, 1].map(ProcessGroup::new), [None, None]);
    }

    /// The program runs with the name `pandoc`. Bash ignores that name, but
    /// a multi-call shell such as the BusyBox `sh` of the Nix build sandbox
    /// looks for a tool with it.
    fn shell() -> Result<Program, String> {
        Ok(Program {
            binary: system_tool("bash"),
            timeout: Duration::from_secs(DEFAULT_WALL_SECONDS),
            ghcrts: None,
            launcher: Launcher::from_env()?,
        })
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".to_owned(), script.to_owned()]
    }

    /// The `env` of a multi-call coreutils also looks for a tool with the
    /// name `pandoc`, so perl prints the environment.
    fn print_env() -> [String; 2] {
        ["-e", r#"print "$_=$ENV{$_}\n" for sort keys %ENV"#].map(str::to_owned)
    }

    #[test]
    fn stages_shebang_files_with_execute_permission() {
        use std::os::unix::fs::PermissionsExt;

        let dir = Scratch::new().unwrap();
        let script = format!("#!{}\nprintf ready\n", system_tool("sh").display());
        let files = BTreeMap::from([("filter".into(), script.into_bytes())]);
        let outcome = shell()
            .unwrap()
            .run(&sh("./filter"), b"", &files, dir.path())
            .unwrap();
        let mode = fs::metadata(dir.path().join("filter"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o100, 0);
        assert_eq!(outcome.exit, 0);
        assert_eq!(outcome.stdout_bytes().unwrap(), b"ready");
    }

    #[test]
    fn stages_shell_files_without_a_shebang_with_mode_755() {
        use std::os::unix::fs::PermissionsExt;

        let dir = Scratch::new().unwrap();
        let path = dir.path().join("plain.sh");
        stage_file(&path, b"printf ready\n").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o755);
    }

    #[test]
    fn a_staged_program_runs_while_other_threads_start_programs() {
        let dir = Scratch::new().unwrap();
        let program = format!("#!{}\nexit 0\n", system_tool("sh").display());
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let _ = Command::new("sh").args(["-c", ":"]).status();
                    }
                });
            }
            let runs: std::io::Result<Vec<_>> = (0..500)
                .map(|index| {
                    let path = dir.path().join(format!("program-{index}"));
                    stage_file(&path, program.as_bytes())?;
                    Command::new(&path).status()
                })
                .collect();
            stop.store(true, Ordering::Relaxed);
            assert!(runs.unwrap().iter().all(|status| status.success()));
        });
    }

    /// Bash and perl write a warning to stderr when the locale that the
    /// launcher sets is not installed, as in the Nix build sandbox. Python
    /// does not, so this test also shows that the launcher writes nothing.
    #[test]
    fn captures_output_exit_code_and_stdin() {
        let dir = Scratch::new().unwrap();
        let program = Program {
            binary: system_tool("python3"),
            ..shell().unwrap()
        };
        let script = "import sys
sys.stdout.buffer.write(sys.stdin.buffer.read())
sys.stderr.write('err\\n')
sys.exit(7)";
        let outcome = program
            .run(
                &["-c", script].map(str::to_owned),
                b"in\n",
                &BTreeMap::new(),
                dir.path(),
            )
            .unwrap();
        assert_eq!(outcome.exit, 7);
        assert_eq!(outcome.stdout_bytes().unwrap(), b"in\n");
        assert_eq!(outcome.stderr_bytes(), b"err\n");
    }

    #[test]
    fn the_child_has_a_cpu_limit_and_keeps_its_arguments_and_exit_code() {
        let dir = Scratch::new().unwrap();
        let args = [
            "-c",
            "ulimit -t; printf '%s\\n' \"$1\"; exit 127",
            "pandoc",
            "a $b ' c",
        ];
        let outcome = shell()
            .unwrap()
            .run(&args.map(str::to_owned), b"", &BTreeMap::new(), dir.path())
            .unwrap();
        assert_eq!(outcome.stdout_bytes().unwrap(), b"60\na $b ' c\n");
        assert_eq!(outcome.exit, 127);
    }

    #[test]
    fn the_environment_is_fixed_and_the_work_directory_starts_clean() {
        let dir = Scratch::new().unwrap();
        fs::create_dir_all(dir.path().join("old")).unwrap();
        fs::write(dir.path().join("stale.txt"), "x").unwrap();
        let mut files = BTreeMap::new();
        files.insert("sub/a.txt".to_owned(), b"A".to_vec());
        files.insert("b.txt".to_owned(), b"B".to_vec());
        let script = "echo $SOURCE_DATE_EPOCH $TZ $LANG; echo $0; cat sub/a.txt b.txt; ls";
        let outcome = shell()
            .unwrap()
            .run(&sh(script), b"", &files, dir.path())
            .unwrap();
        assert_eq!(
            String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap(),
            "1700000000 UTC en_US.UTF-8\npandoc\nABb.txt\nsub\n"
        );
    }

    #[test]
    fn the_launcher_adds_no_variables_to_the_child_environment() {
        let dir = Scratch::new().unwrap();
        let program = Program {
            binary: system_tool("perl"),
            ..shell().unwrap()
        };
        let path = program.launcher.path.to_str().unwrap().to_owned();
        let outcome = program
            .run(&print_env(), b"", &BTreeMap::new(), dir.path())
            .unwrap();
        let stdout = String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap();
        let mut variables: Vec<_> = stdout.lines().collect();
        variables.sort_unstable();
        assert_eq!(
            variables,
            [
                format!("HOME={}", dir.path().join(".home").display()),
                "LANG=en_US.UTF-8".to_owned(),
                "LC_ALL=en_US.UTF-8".to_owned(),
                format!("PATH={path}"),
                "SOURCE_DATE_EPOCH=1700000000".to_owned(),
                "TZ=UTC".to_owned(),
                "WEAVON_COMPAT=pandoc".to_owned(),
            ]
        );
    }

    fn marking_tool(folder: &Path, marks: &Path, name: &str) {
        let script = format!(
            "#!{}\n: > '{}'\nexec '{}' \"$@\"\n",
            system_tool("sh").display(),
            marks.join(format!("{name}-started")).display(),
            system_tool(name).display()
        );
        stage_file(&folder.join(name), script.as_bytes()).unwrap();
    }

    #[test]
    fn the_program_path_is_the_variable_then_a_standard_path_with_perl_then_the_harness_path() {
        let dir = Scratch::new().unwrap();
        let folders = ["chosen", "standard", "empty"].map(|name| dir.path().join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let [chosen, standard, empty] = &folders;
        marking_tool(chosen, dir.path(), "perl");
        marking_tool(standard, dir.path(), "perl");
        let harness = std::env::var_os("PATH").unwrap_or_default();
        let path = |chosen: Option<&std::path::PathBuf>, standard: Option<&std::path::PathBuf>| {
            let launcher = Launcher::new(
                chosen.map(|folder| folder.into()),
                standard.map(|folder| folder.into()),
                harness.clone(),
            );
            std::path::PathBuf::from(launcher.unwrap().path)
        };
        assert_eq!(path(Some(chosen), Some(standard)), *chosen);
        assert_eq!(path(None, Some(standard)), *standard);
        assert_eq!(path(None, Some(empty)), harness);
        assert_eq!(path(None, None), harness);
    }

    #[test]
    fn a_harness_path_without_system_folders_starts_the_program() {
        let dir = Scratch::new().unwrap();
        let tools = Scratch::new().unwrap();
        let folders = ["bin", "system"].map(|name| tools.path().join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let [bin, system] = folders;
        for name in ["sh", "perl"] {
            marking_tool(&bin, tools.path(), name);
        }
        let program = Program {
            binary: system_tool("perl"),
            launcher: Launcher::new(None, Some(system.into()), bin.clone().into()).unwrap(),
            ..shell().unwrap()
        };
        let outcome = program
            .run(&print_env(), b"", &BTreeMap::new(), dir.path())
            .unwrap();
        let stdout = String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap();
        let path = format!("PATH={}", bin.display());
        assert!(stdout.lines().any(|line| line == path), "{stdout}");
        for name in ["sh", "perl"] {
            assert!(
                tools.path().join(format!("{name}-started")).exists(),
                "the {name} of the harness PATH did not start the program"
            );
        }
    }

    #[test]
    fn the_program_named_pandoc_has_the_bytes_of_the_binary() {
        let dir = Scratch::new().unwrap();
        let binary = dir.path().join("weavon.exe");
        fs::write(&binary, b"program").unwrap();
        let folder = dir.path().join("bin");
        let named = named_pandoc(&binary, &folder).unwrap();
        let expected = format!("pandoc{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(named.file_name(), Some(std::ffi::OsStr::new(&expected)));
        assert_eq!(fs::read(&named).unwrap(), b"program");
        assert_eq!(named_pandoc(&binary, &folder).unwrap(), named);
        assert_eq!(fs::read(&binary).unwrap(), b"program");
    }

    #[test]
    fn a_launcher_path_without_perl_is_an_error_that_names_the_variable() {
        let empty = Scratch::new().unwrap();
        let harness = std::env::var_os("PATH").unwrap_or_default();
        let error = Launcher::new(Some(empty.path().into()), None, harness).unwrap_err();
        assert!(error.contains("WEAVON_HARNESS_PATH"), "{error}");
    }

    /// Runs `script` and reaches the limit of the run when the script writes
    /// its first line to descriptor 3. Returns the error of the run and all
    /// text that the processes of the script wrote to descriptor 3. The text ends
    /// only when no process of the script is alive.
    fn stopped_after_its_first_line(script: &str) -> (String, String) {
        let dir = Scratch::new().unwrap();
        let fifo = dir.path().join("fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        // Without a writer, the next open blocks.
        let writer = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .unwrap();
        let mut lines = BufReader::new(fs::File::open(&fifo).unwrap());
        let (first_line, limit) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            lines.read_line(&mut text).unwrap();
            drop(writer);
            first_line.send(()).unwrap();
            lines.read_to_string(&mut text).unwrap();
            text
        });
        let error = shell()
            .unwrap()
            .run_until(
                &sh(&format!("exec 3>'{}'; {script}", fifo.display())),
                b"",
                &BTreeMap::new(),
                &dir.path().join("work"),
                &|_| limit.try_recv().is_ok(),
            )
            .unwrap_err();
        (error, reader.join().unwrap())
    }

    #[test]
    fn a_slow_program_is_stopped_with_the_processes_that_it_started() {
        for script in [
            "sleep 30; echo alive >&3",
            "(sleep 30; echo alive >&3) & wait",
            "sleep 30 & sleep 30; echo alive >&3",
            "for _ in $(seq 100); do sleep 30 & done; wait; echo alive >&3",
        ] {
            let (error, lines) =
                stopped_after_its_first_line(&format!("echo started >&3; {script}"));
            assert!(error.contains("no result after"), "{script}: {error}");
            assert_eq!(lines, "started\n", "{script}");
        }
    }

    #[test]
    fn a_background_process_that_holds_the_pipes_is_an_error() {
        // `kill -0` finds the program until the harness reads its exit
        // status, so the line comes only after the harness saw the end.
        let (error, lines) = stopped_after_its_first_line(
            "(while kill -0 $$ 2>&-; do sleep 0.01; done; echo ended >&3; sleep 30; echo alive >&3) & exit 0",
        );
        assert!(error.contains("pipes stayed open"), "{error}");
        assert_eq!(lines, "ended\n");
    }

    #[test]
    fn output_that_a_background_process_writes_after_the_program_ends_is_complete() {
        let dir = Scratch::new().unwrap();
        let script = "(while kill -0 $$ 2>&-; do sleep 0.01; done; echo late) & echo early";
        let outcome = shell()
            .unwrap()
            .run(&sh(script), b"", &BTreeMap::new(), dir.path())
            .unwrap();
        assert_eq!(outcome.stdout_bytes().unwrap(), b"early\nlate\n");
    }

    #[test]
    fn unsafe_file_names_and_missing_programs_are_errors() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path().join("work");
        let mut files = BTreeMap::new();
        files.insert("../escape.txt".to_owned(), Vec::new());
        let error = shell()
            .unwrap()
            .run(&sh("true"), b"", &files, &dir)
            .unwrap_err();
        assert!(error.contains("not a relative path"));
        assert!(!scratch.path().join("escape.txt").exists());

        let missing = Program {
            binary: "/nonexistent/program".into(),
            ..shell().unwrap()
        };
        let error = missing.run(&[], b"", &BTreeMap::new(), &dir).unwrap_err();
        assert!(error.contains("/nonexistent/program"));
    }

    #[test]
    fn a_program_that_ignores_large_input_does_not_block() {
        let dir = Scratch::new().unwrap();
        let input = vec![b'x'; 4 << 20];
        let outcome = shell()
            .unwrap()
            .run(&sh("exit 0"), &input, &BTreeMap::new(), dir.path())
            .unwrap();
        assert_eq!(outcome.exit, 0);
    }

    #[test]
    fn only_the_oracle_gets_the_heap_limit_and_its_exit_251_is_no_result() {
        let dir = Scratch::new().unwrap();
        let oracle = Program {
            ghcrts: Some(ORACLE_GHCRTS),
            ..shell().unwrap()
        };
        let outcome = oracle
            .run(&sh("echo \"[$GHCRTS]\""), b"", &BTreeMap::new(), dir.path())
            .unwrap();
        assert_eq!(outcome.stdout_bytes().unwrap(), b"[-M3g]\n");
        let error = oracle
            .run(&sh("exit 251"), b"", &BTreeMap::new(), dir.path())
            .unwrap_err();
        assert!(error.contains("heap limit"), "{error}");

        let weavon = shell().unwrap();
        let outcome = weavon
            .run(
                &sh("echo \"[$GHCRTS]\"; exit 251"),
                b"",
                &BTreeMap::new(),
                dir.path(),
            )
            .unwrap();
        assert_eq!(
            (outcome.exit, outcome.stdout_bytes().unwrap()),
            (251, b"[]\n".to_vec())
        );
    }

    #[test]
    fn a_program_that_a_signal_stops_is_an_error() {
        let dir = Scratch::new().unwrap();
        let error = shell()
            .unwrap()
            .run(&sh("kill -9 $$"), b"", &BTreeMap::new(), dir.path())
            .unwrap_err();
        assert!(error.contains("without an exit code"), "{error}");
    }
}
