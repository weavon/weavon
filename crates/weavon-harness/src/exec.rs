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

/// The time that both programs see as the current time, so that dates in the output are equal.
pub(crate) const SOURCE_DATE_EPOCH: &str = "1700000000";

/// The time that the harness gives the output pipes to close after the program ends.
const PIPE_GRACE: Duration = Duration::from_secs(2);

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
    /// The `PATH` of the program, and the shell and the Perl that start it.
    #[cfg(unix)]
    pub launcher: Launcher,
}

/// The fixed `PATH` that the program gets on Unix, the `perl` in it that
/// starts the program, and the `sh` of the harness that sets the CPU limit
/// before `perl` runs.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub(crate) struct Launcher {
    path: std::ffi::OsString,
    perl: std::path::PathBuf,
    sh: std::path::PathBuf,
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

    /// The program gets `chosen`, or else the `standard` `PATH` of the
    /// system when it has `perl`, or else the `PATH` of the harness. A Nix
    /// build sandbox has no standard `PATH` with `perl`.
    fn new(
        chosen: Option<std::ffi::OsString>,
        standard: Option<std::ffi::OsString>,
        harness: std::ffi::OsString,
    ) -> Result<Launcher, String> {
        let sh = find_tool(&harness, "sh")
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
        Ok(Launcher { path, perl, sh })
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
    #[cfg(unix)]
    if !kill_group(child.id()) {
        // The processes that the program started can stay. The program
        // itself stops below.
        eprintln!(
            "weavon-harness: could not stop the process group {}",
            child.id()
        );
    }
    // The program can have stopped already: then the kill fails, and the
    // wait collects its status.
    let _ = child.kill();
    let _ = child.wait();
}

/// Sends `SIGKILL` to the process group `group`. The program runs in its
/// own process group, and the group identifier is its process identifier.
/// Returns false when `kill` cannot start or fails. A group with no process
/// left is a success.
#[cfg(unix)]
fn kill_group(group: u32) -> bool {
    let output = Command::new("kill")
        .args(["-9", "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    match output {
        Ok(output) if output.status.success() => true,
        // `kill` fails with "No such process" when each process of the
        // group stopped already.
        Ok(output) => String::from_utf8_lossy(&output.stderr)
            .to_ascii_lowercase()
            .contains("no such process"),
        Err(_) => false,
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
        self.run_captured(args, stdin, files, work_dir, None, None)
    }

    pub(crate) fn run_unit(
        &self,
        unit: &Unit,
        stdin: &[u8],
        work_dir: &Path,
        repo_root: &Path,
    ) -> Result<Outcome, String> {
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
        self.run_captured(
            args,
            stdin,
            &unit.files,
            work_dir,
            unit.capture_files.as_ref(),
            Some(repo_root),
        )
    }

    fn run_captured(
        &self,
        args: &[String],
        stdin: &[u8],
        files: &BTreeMap<String, Vec<u8>>,
        work_dir: &Path,
        capture: Option<&CaptureFiles>,
        repo_root: Option<&Path>,
    ) -> Result<Outcome, String> {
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
            let mut shell = Command::new(&self.launcher.sh);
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
            // ADR 28: Weavon runs in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compat mode. Pandoc ignores the variable.
            .env("WEAVON_COMPAT", "pandoc-3.14")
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
        if let Some(options) = self.ghcrts {
            command.env("GHCRTS", options);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("{}: {e}", self.binary.display()))?;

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
                Ok(None) if started.elapsed() >= self.timeout => {
                    kill_tree(&mut child);
                    return Err(format!("no result after {} s", self.timeout.as_secs()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(error) => {
                    kill_tree(&mut child);
                    return Err(format!("cannot wait for the program: {error}"));
                }
            }
        };

        // A process that the program started can hold the pipes open after the program ends.
        let pipe_deadline = Instant::now() + PIPE_GRACE;
        let mut receive = |receiver: &mpsc::Receiver<Vec<u8>>| {
            let wait = pipe_deadline.saturating_duration_since(Instant::now());
            receiver.recv_timeout(wait).map_err(|_| {
                kill_tree(&mut child);
                "the output pipes stayed open after the program ended".to_owned()
            })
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
        let mut outcome = Outcome::new(exit, stdout, stderr);
        if let Some((capture, before)) = capture.zip(before) {
            outcome.file_changes =
                Some(before.changes(Snapshot::read(work_dir, Some(&capture.zip))?));
        }
        Ok(outcome)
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
    use super::*;

    /// Returns the first executable `name` in a folder of the `PATH` of the test.
    fn system_tool(name: &str) -> std::path::PathBuf {
        find_tool(&std::env::var_os("PATH").unwrap_or_default(), name)
            .unwrap_or_else(|| panic!("no {name} in the PATH of the test"))
    }

    #[test]
    fn a_tool_is_the_first_executable_file_with_its_name_in_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = PrivateDir::new().unwrap();
        let folders = ["plain", "folder", "tool"].map(|name| dir.0.join(name));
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
        assert!(kill_group(999_999));
    }

    fn work_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("weavon-harness-exec-{name}-{}", std::process::id()))
    }

    /// The program runs with the name `pandoc`. Bash ignores that name, but
    /// a multi-call shell such as the BusyBox `sh` of the Nix build sandbox
    /// looks for a tool with it.
    fn shell(timeout_ms: u64) -> Result<Program, String> {
        Ok(Program {
            binary: system_tool("bash"),
            timeout: Duration::from_millis(timeout_ms),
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

        let dir = work_dir("script-mode");
        let script = format!("#!{}\nprintf ready\n", system_tool("sh").display());
        let files = BTreeMap::from([("filter".into(), script.into_bytes())]);
        let outcome = shell(20_000)
            .unwrap()
            .run(&sh("./filter"), b"", &files, &dir)
            .unwrap();
        let mode = fs::metadata(dir.join("filter"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o100, 0);
        assert_eq!(outcome.exit, 0);
        assert_eq!(outcome.stdout_bytes().unwrap(), b"ready");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stages_shell_files_without_a_shebang_with_mode_755() {
        use std::os::unix::fs::PermissionsExt;

        let dir = PrivateDir::new().unwrap();
        let path = dir.0.join("plain.sh");
        stage_file(&path, b"printf ready\n").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o755);
    }

    #[test]
    fn a_staged_program_runs_while_other_threads_start_programs() {
        let dir = PrivateDir::new().unwrap();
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
                    let path = dir.0.join(format!("program-{index}"));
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
        let dir = work_dir("basic");
        let program = Program {
            binary: system_tool("python3"),
            ..shell(20_000).unwrap()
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
                &dir,
            )
            .unwrap();
        assert_eq!(outcome.exit, 7);
        assert_eq!(outcome.stdout_bytes().unwrap(), b"in\n");
        assert_eq!(outcome.stderr_bytes(), b"err\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_child_has_a_cpu_limit_and_keeps_its_arguments_and_exit_code() {
        let dir = work_dir("cpu");
        let args = [
            "-c",
            "ulimit -t; printf '%s\\n' \"$1\"; exit 127",
            "pandoc",
            "a $b ' c",
        ];
        let outcome = shell(20_000)
            .unwrap()
            .run(&args.map(str::to_owned), b"", &BTreeMap::new(), &dir)
            .unwrap();
        assert_eq!(outcome.stdout_bytes().unwrap(), b"60\na $b ' c\n");
        assert_eq!(outcome.exit, 127);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_environment_is_fixed_and_the_work_directory_starts_clean() {
        let dir = work_dir("env");
        fs::create_dir_all(dir.join("old")).unwrap();
        fs::write(dir.join("stale.txt"), "x").unwrap();
        let mut files = BTreeMap::new();
        files.insert("sub/a.txt".to_owned(), b"A".to_vec());
        files.insert("b.txt".to_owned(), b"B".to_vec());
        let script = "echo $SOURCE_DATE_EPOCH $TZ $LANG; echo $0; cat sub/a.txt b.txt; ls";
        let outcome = shell(20_000)
            .unwrap()
            .run(&sh(script), b"", &files, &dir)
            .unwrap();
        assert_eq!(
            String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap(),
            "1700000000 UTC en_US.UTF-8\npandoc\nABb.txt\nsub\n"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_launcher_adds_no_variables_to_the_child_environment() {
        let dir = work_dir("fixed-env");
        let program = Program {
            binary: system_tool("perl"),
            ..shell(20_000).unwrap()
        };
        let path = program.launcher.path.to_str().unwrap().to_owned();
        let outcome = program
            .run(&print_env(), b"", &BTreeMap::new(), &dir)
            .unwrap();
        let stdout = String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap();
        let mut variables: Vec<_> = stdout.lines().collect();
        variables.sort_unstable();
        assert_eq!(
            variables,
            [
                format!("HOME={}", dir.join(".home").display()),
                "LANG=en_US.UTF-8".to_owned(),
                "LC_ALL=en_US.UTF-8".to_owned(),
                format!("PATH={path}"),
                "SOURCE_DATE_EPOCH=1700000000".to_owned(),
                "TZ=UTC".to_owned(),
                "WEAVON_COMPAT=pandoc-3.14".to_owned(),
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Writes `folder/name`, a program that makes the file `name-started` in
    /// `marks` and then runs the `name` of the `PATH` of the test.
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
        let dir = PrivateDir::new().unwrap();
        let folders = ["chosen", "standard", "empty"].map(|name| dir.0.join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let [chosen, standard, empty] = &folders;
        marking_tool(chosen, &dir.0, "perl");
        marking_tool(standard, &dir.0, "perl");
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

    /// A Nix build sandbox has no system folders with tools, so its standard
    /// `PATH` has no `perl`. The `sh` and the `perl` of the `PATH` of the
    /// harness then start the program, and the program gets that `PATH`.
    #[test]
    fn a_harness_path_without_system_folders_starts_the_program() {
        let dir = work_dir("no-system-folders");
        let tools = PrivateDir::new().unwrap();
        let folders = ["bin", "system"].map(|name| tools.0.join(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        let [bin, system] = folders;
        for name in ["sh", "perl"] {
            marking_tool(&bin, &tools.0, name);
        }
        let program = Program {
            binary: system_tool("perl"),
            launcher: Launcher::new(None, Some(system.into()), bin.clone().into()).unwrap(),
            ..shell(20_000).unwrap()
        };
        let outcome = program
            .run(&print_env(), b"", &BTreeMap::new(), &dir)
            .unwrap();
        let stdout = String::from_utf8(outcome.stdout_bytes().unwrap()).unwrap();
        let path = format!("PATH={}", bin.display());
        assert!(stdout.lines().any(|line| line == path), "{stdout}");
        for name in ["sh", "perl"] {
            assert!(
                tools.0.join(format!("{name}-started")).exists(),
                "the {name} of the harness PATH did not start the program"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_program_named_pandoc_has_the_bytes_of_the_binary() {
        let dir = PrivateDir::new().unwrap();
        let binary = dir.0.join("weavon.exe");
        fs::write(&binary, b"program").unwrap();
        let folder = dir.0.join("bin");
        let named = named_pandoc(&binary, &folder).unwrap();
        let expected = format!("pandoc{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(named.file_name(), Some(std::ffi::OsStr::new(&expected)));
        assert_eq!(fs::read(&named).unwrap(), b"program");
        assert_eq!(named_pandoc(&binary, &folder).unwrap(), named);
        assert_eq!(fs::read(&binary).unwrap(), b"program");
    }

    #[test]
    fn a_launcher_path_without_perl_is_an_error_that_names_the_variable() {
        let empty = PrivateDir::new().unwrap();
        let harness = std::env::var_os("PATH").unwrap_or_default();
        let error = Launcher::new(Some(empty.0.clone().into()), None, harness).unwrap_err();
        assert!(error.contains("WEAVON_HARNESS_PATH"), "{error}");
    }

    /// A folder with mode 0700 and a name that `mktemp` chooses. `Drop` removes it.
    struct PrivateDir(std::path::PathBuf);

    impl PrivateDir {
        fn new() -> std::io::Result<PrivateDir> {
            // Not `temp_dir()`: it can be on an exFAT volume, which has no named pipes.
            // On macOS the folder of the user, not `/tmp`: the build sandbox can write only that one.
            let base = Command::new("getconf")
                .arg("DARWIN_USER_TEMP_DIR")
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .trim_end()
                        .to_owned()
                })
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| "/tmp".to_owned());
            let template = format!("{}/weavon-harness.XXXXXX", base.trim_end_matches('/'));
            let output = Command::new("mktemp").args(["-d", &template]).output()?;
            assert!(output.status.success());
            let path = String::from_utf8_lossy(&output.stdout);
            Ok(PrivateDir(path.trim_end().into()))
        }
    }

    impl Drop for PrivateDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Far below the 20 s bound and the 30 s sleep, and far above the start time of a shell.
    const SLOW_LIMIT_MS: u64 = 3_000;
    /// A wide bound that a harness that stops the program late or waits too long still exceeds.
    const ELAPSED_BOUND: Duration = Duration::from_secs(20);

    #[test]
    fn a_slow_program_is_stopped_with_the_processes_that_it_started() {
        let dir = work_dir("slow");
        let private = PrivateDir::new().unwrap();
        let fifo = private.0.join("fifo");
        assert!(
            Command::new("mkfifo")
                .args(["-m", "600"])
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let fifo_name = fifo.to_str().unwrap();
        for script in [
            "sleep 30; echo alive >&3",
            "(sleep 30; echo alive >&3) & wait",
            "sleep 30 & sleep 30; echo alive >&3",
        ] {
            // Each process of the script inherits descriptor 3, so the read below gets the end of
            // the file only when each process is dead. A process that survives writes `alive`.
            let both_ends = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&fifo)
                .unwrap();
            let mut reader = fs::File::open(&fifo).unwrap();
            drop(both_ends);
            let script = format!("exec 3>'{fifo_name}'; echo started >&3; {script}");
            let start = Instant::now();
            let error = shell(SLOW_LIMIT_MS)
                .unwrap()
                .run(&sh(&script), b"", &BTreeMap::new(), &dir)
                .unwrap_err();
            let elapsed = start.elapsed();
            assert!(error.contains("no result after"), "{script}: {error}");
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(elapsed < ELAPSED_BOUND, "{script}: {elapsed:?}");
            }
            let mut lines = String::new();
            reader.read_to_string(&mut lines).unwrap();
            assert_eq!(lines, "started\n", "{script}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_background_process_that_holds_the_pipes_is_an_error() {
        let dir = work_dir("pipes");
        let start = Instant::now();
        let error = shell(20_000)
            .unwrap()
            .run(&sh("sleep 30 & exit 0"), b"", &BTreeMap::new(), &dir)
            .unwrap_err();
        let elapsed = start.elapsed();
        assert!(error.contains("pipes stayed open"), "{error}");
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(elapsed < ELAPSED_BOUND, "{elapsed:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unsafe_file_names_and_missing_programs_are_errors() {
        let dir = work_dir("unsafe");
        let mut files = BTreeMap::new();
        files.insert("../escape.txt".to_owned(), Vec::new());
        let error = shell(20_000)
            .unwrap()
            .run(&sh("true"), b"", &files, &dir)
            .unwrap_err();
        assert!(error.contains("not a relative path"));
        assert!(!dir.join("../escape.txt").exists());

        let missing = Program {
            binary: "/nonexistent/program".into(),
            ..shell(1_000).unwrap()
        };
        let error = missing.run(&[], b"", &BTreeMap::new(), &dir).unwrap_err();
        assert!(error.contains("/nonexistent/program"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_program_that_ignores_large_input_does_not_block() {
        let dir = work_dir("large");
        let input = vec![b'x'; 4 << 20];
        let outcome = shell(20_000)
            .unwrap()
            .run(&sh("exit 0"), &input, &BTreeMap::new(), &dir)
            .unwrap();
        assert_eq!(outcome.exit, 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_oracle_gets_the_heap_limit_and_its_exit_251_is_no_result() {
        let dir = work_dir("heap");
        let oracle = Program {
            ghcrts: Some(ORACLE_GHCRTS),
            ..shell(20_000).unwrap()
        };
        let outcome = oracle
            .run(&sh("echo \"[$GHCRTS]\""), b"", &BTreeMap::new(), &dir)
            .unwrap();
        assert_eq!(outcome.stdout_bytes().unwrap(), b"[-M3g]\n");
        let error = oracle
            .run(&sh("exit 251"), b"", &BTreeMap::new(), &dir)
            .unwrap_err();
        assert!(error.contains("heap limit"), "{error}");

        let weavon = shell(20_000).unwrap();
        let outcome = weavon
            .run(
                &sh("echo \"[$GHCRTS]\"; exit 251"),
                b"",
                &BTreeMap::new(),
                &dir,
            )
            .unwrap();
        assert_eq!(
            (outcome.exit, outcome.stdout_bytes().unwrap()),
            (251, b"[]\n".to_vec())
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_program_that_a_signal_stops_is_an_error() {
        let dir = work_dir("signal");
        let error = shell(20_000)
            .unwrap()
            .run(&sh("kill -9 $$"), b"", &BTreeMap::new(), &dir)
            .unwrap_err();
        assert!(error.contains("without an exit code"), "{error}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
