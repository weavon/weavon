//! `Drop` does not run when a signal such as `SIGKILL` stops the harness. The
//! cleanup process then reads the end of its input, stops the listed process
//! groups and removes the listed folders.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug)]
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Result<Scratch, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir();
        // The cleanup process has another current folder.
        let base = std::path::absolute(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        loop {
            let path = base.join(format!(
                "weavon-harness-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match private_folder().create(&path) {
                Ok(()) => {
                    let scratch = Scratch(path);
                    #[cfg(unix)]
                    cleanup::tell(b"+f", scratch.0.as_os_str())?;
                    return Ok(scratch);
                }
                // A stopped process with the same identifier can leave its folder.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_ok() {
            #[cfg(unix)]
            let _ = cleanup::tell(b"-f", self.0.as_os_str());
        }
    }
}

fn private_folder() -> fs::DirBuilder {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

#[cfg(unix)]
pub(crate) struct RunningGroup(crate::exec::ProcessGroup);

#[cfg(unix)]
impl RunningGroup {
    pub(crate) fn new(id: u32) -> Result<RunningGroup, String> {
        let group = crate::exec::ProcessGroup::new(id)
            .ok_or_else(|| format!("{id} is not the identifier of a process group"))?;
        cleanup::tell(b"+g", group.to_string().as_ref())?;
        Ok(RunningGroup(group))
    }
}

#[cfg(unix)]
impl Drop for RunningGroup {
    fn drop(&mut self) {
        let _ = cleanup::tell(b"-g", self.0.to_string().as_ref());
    }
}

#[cfg(unix)]
mod cleanup {
    use std::ffi::OsStr;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, OnceLock};

    /// A harness that a signal stops can write a part of a message, and
    /// `rm -rf` must not get a part of a path. So each message ends with NUL.
    ///
    /// The script closes the pipes that it got from other threads, because
    /// an open copy would keep the output of a program open.
    const SCRIPT: &str = r#"
use POSIX ();
my @files = 3 .. 255;
if (opendir my $open, "/dev/fd") {
    push @files, grep { /^[0-9]+\z/ && $_ > 2 } readdir $open;
    closedir $open;
}
POSIX::close($_) for @files;
$SIG{$_} = "IGNORE" for qw(HUP INT TERM);
$/ = "\0";
my (%folders, %groups);
while (my $message = <STDIN>) {
    last unless chomp $message;
    my ($change, $kind, $name) = $message =~ /^([+-])([fg])(.+)$/s or next;
    next if $kind eq "g" && ($name !~ /^[0-9]+\z/ || $name < 2);
    my $list = $kind eq "f" ? \%folders : \%groups;
    if ($change eq "+") { $list->{$name} = 1 } else { delete $list->{$name} }
}
for (1 .. 500) {
    # A process that starts during a signal does not get it.
    for my $group (keys %groups) {
        delete $groups{$group} if !kill("KILL", -$group) && $! == POSIX::ESRCH();
    }
    last unless %groups;
    select undef, undef, undef, 0.002;
}
for (1 .. 100) {
    my @left = grep { -e } keys %folders or last;
    system "rm", "-rf", "--", @left;
    select undef, undef, undef, 0.02 if grep { -e } @left;
}
"#;

    fn start() -> Result<Child, String> {
        let perl = crate::exec::Launcher::from_env()?.perl;
        Command::new(&perl)
            .args(["-e", SCRIPT])
            .env_remove("PERL5OPT")
            .env_remove("PERL5LIB")
            .env("LC_ALL", "C")
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("{}: {e}", perl.display()))
    }

    pub(super) fn tell(change: &[u8; 2], name: &OsStr) -> Result<(), String> {
        static PROCESS: OnceLock<Result<Mutex<Child>, String>> = OnceLock::new();
        let process = PROCESS
            .get_or_init(|| start().map(Mutex::new))
            .as_ref()
            .map_err(|e| format!("the cleanup process did not start: {e}"))?;
        let message = [change, name.as_bytes(), b"\0"].concat();
        let mut child = process.lock().map_err(|e| e.to_string())?;
        child
            .stdin
            .as_mut()
            .map_or(Ok(()), |pipe| pipe.write_all(&message))
            .map_err(|e| format!("the cleanup process ended: {e}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::scratch::Scratch;

        #[test]
        fn a_group_that_the_harness_never_starts_gets_no_signal() {
            let scratch = Scratch::new().unwrap();
            let folder = scratch.path().join("folder");
            std::fs::create_dir(&folder).unwrap();
            let mut cleanup = start().unwrap();
            let mut messages = cleanup.stdin.take().unwrap();
            // For `kill`, the group 0 is the group of the cleanup process.
            messages.write_all(b"+g0\0+gx\0+f").unwrap();
            messages.write_all(folder.as_os_str().as_bytes()).unwrap();
            messages.write_all(b"\0").unwrap();
            drop(messages);
            let status = cleanup.wait().unwrap();
            assert!(status.success(), "{status}");
            assert!(!folder.exists());
        }

        #[test]
        fn a_group_with_no_process_gets_one_signal() {
            let start_group = |program: &str, arg: &str| {
                Command::new(program)
                    .arg(arg)
                    .process_group(0)
                    .spawn()
                    .unwrap()
            };
            let mut ended = start_group("true", "");
            ended.wait().unwrap();
            let mut running = start_group("sleep", "600");
            let log_signals = r#"
BEGIN {
    *CORE::GLOBAL::kill = sub {
        my ($signal, $group) = @_;
        print "$group\n";
        CORE::kill($signal, $group);
    };
}
"#;
            let mut cleanup = Command::new(crate::exec::Launcher::from_env().unwrap().perl)
                .args(["-e", &format!("{log_signals}{SCRIPT}")])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let messages = format!("+g{}\0+g{}\0", ended.id(), running.id());
            let mut stdin = cleanup.stdin.take().unwrap();
            stdin.write_all(messages.as_bytes()).unwrap();
            drop(stdin);
            let output = cleanup.wait_with_output().unwrap();
            running.kill().unwrap();
            running.wait().unwrap();
            let signals = String::from_utf8(output.stdout).unwrap();
            let count = |group: u32| {
                signals
                    .lines()
                    .filter(|line| *line == format!("-{group}"))
                    .count()
            };
            assert_eq!(count(ended.id()), 1, "{signals}");
            assert!(count(running.id()) > 1, "{signals}");
        }

        #[test]
        fn a_group_number_with_a_line_end_gets_no_signal() {
            let mut running = Command::new("sleep")
                .arg("600")
                .process_group(0)
                .spawn()
                .unwrap();
            let mut cleanup = start().unwrap();
            let mut messages = cleanup.stdin.take().unwrap();
            messages
                .write_all(format!("+g{}\n\0", running.id()).as_bytes())
                .unwrap();
            drop(messages);
            let status = cleanup.wait().unwrap();
            let ended = running.try_wait().unwrap();
            if ended.is_none() {
                running.kill().unwrap();
            }
            running.wait().unwrap();
            assert!(status.success(), "{status}");
            assert_eq!(ended, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_goes_away_when_the_code_that_uses_it_panics() {
        let mut seen = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let scratch = Scratch::new().unwrap();
            fs::create_dir(scratch.path().join("sub")).unwrap();
            fs::write(scratch.path().join("sub/file"), "x").unwrap();
            seen = Some(scratch.path().to_path_buf());
            assert!(!scratch.path().exists(), "the planted failure");
        }));
        assert!(result.is_err());
        assert!(!seen.unwrap().exists());
    }

    #[test]
    fn two_folders_of_one_process_are_different_and_empty() {
        let (a, b) = (Scratch::new().unwrap(), Scratch::new().unwrap());
        assert_ne!(a.path(), b.path());
        for scratch in [&a, &b] {
            assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
        }
    }
}
