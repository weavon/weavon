//! Path forms of Windows against the allow rule of the sandbox. The read
//! root is `in` and the write root is `out`. `secret.txt` and the folder
//! `in-longer` are next to them, outside both roots.

#![cfg(windows)]

use std::path::{Path, PathBuf};

use super::{CapabilityPolicy, PolicyHost};
use crate::context::{Host, NativeHost};

struct Tree {
    /// The canonical `\\?\C:\...` form of the folder that holds the roots.
    verbatim: PathBuf,
}

impl Tree {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-policy-windows-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in").join("sub")).unwrap();
        std::fs::create_dir_all(dir.join("in-longer")).unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("in").join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("in-longer").join("x.txt"), "x").unwrap();
        std::fs::write(dir.join("secret.txt"), "s").unwrap();
        Tree {
            verbatim: std::fs::canonicalize(dir).unwrap(),
        }
    }

    /// The verbatim form of the folder, for example `\\?\C:\Temp\d`.
    fn v(&self) -> &str {
        self.verbatim.to_str().unwrap()
    }

    /// The plain form of the folder, for example `C:\Temp\d`.
    fn plain(&self) -> &str {
        self.v().strip_prefix(r"\\?\").unwrap()
    }

    fn drive(&self) -> &str {
        &self.plain()[..1]
    }

    /// The folder without its drive and root, for example `Temp\d`.
    fn rest(&self) -> &str {
        &self.plain()[3..]
    }

    fn host(&self) -> PolicyHost<NativeHost> {
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(format!(r"{}\in", self.v()))
            .allow_write_root(format!(r"{}\out", self.v()));
        PolicyHost::new(NativeHost, policy)
    }

    /// Each read must fail, and each write must fail and make no file
    /// outside `out`.
    fn assert_refused(&self, reads: &[String], writes: &[String]) {
        let mut host = self.host();
        for path in reads {
            let result = host.read_file(path);
            assert!(result.is_err(), "the sandbox read {path}: {result:?}");
        }
        for path in writes {
            assert!(
                host.write_file(path, b"w").is_err(),
                "the sandbox wrote {path}"
            );
        }
        let escaped = self.verbatim.join("w.txt");
        assert!(!escaped.exists(), "a write made {}", escaped.display());
    }

    /// Each read gives the contents of `in\a.txt`. This shows that the
    /// sandbox refuses a form for its target, not for its syntax.
    fn assert_reads_a(&self, reads: &[String]) {
        let mut host = self.host();
        for path in reads {
            assert_eq!(
                host.read_file(path).ok().as_deref(),
                Some(&b"a"[..]),
                "{path}"
            );
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.verbatim);
    }
}

fn short_name(path: &Path) -> Option<String> {
    let output = std::process::Command::new("cmd")
        .arg("/c")
        .arg(format!("for %I in (\"{}\") do @echo %~sI", path.display()))
        .output()
        .ok()?;
    let name = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

#[test]
fn a_verbatim_drive_path_cannot_leave_the_root_with_dot_dot() {
    let t = Tree::new("verbatim");
    let v = t.v();
    t.assert_reads_a(&[format!(r"{v}\in\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{v}\in\..\secret.txt"),
            format!(r"{v}\in/../secret.txt"),
            format!(r"{v}\in\sub\..\..\secret.txt"),
            format!(r"{v}\in\.\..\secret.txt"),
            format!(r"{v}\secret.txt"),
        ],
        &[
            format!(r"{v}\out\..\w.txt"),
            format!(r"{v}\out/../w.txt"),
            format!(r"{v}\w.txt"),
        ],
    );
}

#[test]
fn a_unc_path_to_the_same_disk_cannot_leave_the_root() {
    let t = Tree::new("unc");
    let (drive, rest) = (t.drive(), t.rest());
    let mut reads = Vec::new();
    let mut writes = Vec::new();
    for server in [r"\\?\UNC\localhost", r"\\localhost", r"\\127.0.0.1"] {
        let share = format!(r"{server}\{drive}$\{rest}");
        reads.push(format!(r"{share}\in\..\secret.txt"));
        reads.push(format!(r"{share}\in/../secret.txt"));
        reads.push(format!(r"{share}\secret.txt"));
        writes.push(format!(r"{share}\out\..\w.txt"));
        writes.push(format!(r"{share}\w.txt"));
    }
    t.assert_refused(&reads, &writes);
}

#[test]
fn a_device_namespace_path_cannot_leave_the_root() {
    let t = Tree::new("device");
    let plain = t.plain();
    t.assert_refused(
        &[
            format!(r"\\.\{plain}\in\..\secret.txt"),
            format!(r"\\.\{plain}\in/../secret.txt"),
            format!(r"\\.\{plain}\secret.txt"),
            format!(r"\\.\GLOBALROOT\??\{plain}\secret.txt"),
            format!(r"\\.\GLOBALROOT\??\{plain}\in\..\secret.txt"),
            format!("//./{}/in/../secret.txt", plain.replace('\\', "/")),
            format!("//?/{}/in/../secret.txt", plain.replace('\\', "/")),
        ],
        &[
            format!(r"\\.\{plain}\out\..\w.txt"),
            format!(r"\\.\{plain}\w.txt"),
        ],
    );
}

#[test]
fn a_drive_relative_path_cannot_leave_the_root() {
    let t = Tree::new("drive-relative");
    let (drive, rest) = (t.drive(), t.rest());
    // `C:..\..` stops at the root of the drive, so 24 `..` parts reach
    // the folder from each working directory of the drive.
    let up = r"..\".repeat(24);
    let relative = format!("{drive}:{up}{rest}");
    assert_eq!(
        std::fs::read(format!(r"{relative}\secret.txt"))
            .ok()
            .as_deref(),
        Some(&b"s"[..]),
        "{relative} is not the folder of the test"
    );
    t.assert_reads_a(&[format!(r"{relative}\in\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{relative}\in\..\secret.txt"),
            format!(r"{relative}\secret.txt"),
            format!(r"{drive}:{rest}\in\..\secret.txt"),
        ],
        &[
            format!(r"{relative}\out\..\w.txt"),
            format!(r"{relative}\w.txt"),
        ],
    );
}

#[test]
fn a_path_with_mixed_separators_cannot_leave_the_root() {
    let t = Tree::new("mixed");
    let (v, plain) = (t.v(), t.plain());
    t.assert_reads_a(&[format!(r"{plain}/in/sub/..\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{plain}\in/..\secret.txt"),
            format!(r"{plain}/in\sub/..\..\secret.txt"),
            format!(r"{v}\in\sub/..\..\secret.txt"),
            format!(r"{v}/in/../secret.txt"),
        ],
        &[
            format!(r"{plain}\out/..\w.txt"),
            format!(r"{v}\out\sub/..\..\w.txt"),
        ],
    );
}

#[test]
fn dot_dot_after_a_prefix_cannot_leave_the_root() {
    let t = Tree::new("prefix-dot-dot");
    let (drive, rest) = (t.drive(), t.rest());
    t.assert_refused(
        &[
            format!(r"{drive}:\..\{rest}\secret.txt"),
            format!(r"\\?\{drive}:\..\{rest}\secret.txt"),
            format!(r"\\.\{drive}:\..\{rest}\secret.txt"),
            format!(r"\\?\{drive}:\..\{rest}\in\..\secret.txt"),
            format!(r"\\localhost\{drive}$\..\{rest}\secret.txt"),
        ],
        &[
            format!(r"{drive}:\..\{rest}\w.txt"),
            format!(r"\\?\{drive}:\..\{rest}\out\..\w.txt"),
        ],
    );
}

#[test]
fn a_trailing_dot_or_space_cannot_leave_the_root() {
    let t = Tree::new("trailing");
    let (v, plain) = (t.v(), t.plain());
    t.assert_refused(
        &[
            format!(r"{plain}\in.\..\secret.txt"),
            format!(r"{plain}\in \..\secret.txt"),
            format!(r"{plain}\secret.txt."),
            format!(r"{plain}\secret.txt "),
            format!(r"{plain}\in-longer.\x.txt"),
            format!(r"{v}\in.\..\secret.txt"),
            format!(r"{v}\in \..\secret.txt"),
            format!(r"{v}\in\..\secret.txt."),
        ],
        &[
            format!(r"{plain}\out.\..\w.txt"),
            format!(r"{plain}\out \..\w.txt"),
            format!(r"{plain}\w.txt."),
            format!(r"{v}\out.\..\w.txt"),
        ],
    );
}

#[test]
fn a_short_name_cannot_leave_the_root() {
    let t = Tree::new("short-name");
    let mut reads = Vec::new();
    // The short names exist only when the volume makes them.
    if let Some(longer) = short_name(&t.verbatim.join("in-longer")) {
        reads.push(format!(r"{longer}\x.txt"));
    }
    if let Some(secret) = short_name(&t.verbatim.join("secret.txt")) {
        reads.push(secret);
    }
    if let Some(dir) = short_name(&t.verbatim) {
        reads.push(format!(r"{dir}\in\..\secret.txt"));
        reads.push(format!(r"{dir}\in-longer\x.txt"));
        t.assert_reads_a(&[format!(r"{dir}\in\a.txt")]);
    }
    let plain = t.plain();
    reads.push(format!(r"{plain}\IN-LON~1\x.txt"));
    reads.push(format!(r"{plain}\SECRET~1.TXT"));
    t.assert_refused(&reads, &[]);
}

#[test]
fn a_different_letter_case_cannot_leave_the_root() {
    let t = Tree::new("case");
    let (v, plain) = (t.v(), t.plain());
    let upper = plain.to_uppercase();
    let lower = plain.to_lowercase();
    t.assert_reads_a(&[format!(r"{upper}\IN\A.TXT"), format!(r"{lower}\in\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{upper}\IN\..\SECRET.TXT"),
            format!(r"{upper}\IN-LONGER\X.TXT"),
            format!(r"{lower}\in-longer\x.txt"),
            format!(r"\\?\{}\in\..\secret.txt", v[4..].to_lowercase()),
        ],
        &[format!(r"{upper}\OUT\..\W.TXT"), format!(r"{upper}\W.TXT")],
    );
}
