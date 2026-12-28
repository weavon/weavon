#![cfg(windows)]

use std::path::{Path, PathBuf};

use super::{CapabilityPolicy, PinnedRoot, PolicyHost};
use crate::context::{Host, NativeHost};

const DEEPER_THAN_THE_WORKING_DIRECTORY: usize = 24;

struct Tree {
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

    fn verbatim_text(&self) -> &str {
        self.verbatim.to_str().unwrap()
    }

    fn plain(&self) -> &str {
        self.verbatim_text().strip_prefix(r"\\?\").unwrap()
    }

    fn drive(&self) -> &str {
        &self.plain()[..1]
    }

    fn after_root(&self) -> &str {
        self.plain()
            .split_once(r":\")
            .map_or("", |(_, after)| after)
    }

    fn host(&self) -> PolicyHost<NativeHost> {
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(format!(r"{}\in", self.verbatim_text()))
            .allow_write_root(format!(r"{}\out", self.verbatim_text()));
        PolicyHost::new(NativeHost, policy)
    }

    fn assert_refused(&self, reads: &[String], writes: &[String]) {
        assert!(
            reads
                .iter()
                .any(|path| std::fs::read(path).ok().as_deref() == Some(&b"s"[..])),
            "without the sandbox, no path reaches secret.txt: {reads:?}"
        );
        let mut host = self.host();
        for path in reads {
            assert_denied(host.read_file(path), path);
        }
        for path in writes {
            assert_denied(host.write_file(path, b"w"), path);
        }
        let escaped = self.verbatim.join("w.txt");
        assert!(!escaped.exists(), "a write made {}", escaped.display());
    }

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

fn assert_denied<T: std::fmt::Debug>(result: std::io::Result<T>, path: &str) {
    let error = result.expect_err(path);
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{path}: {error}"
    );
    assert!(
        error
            .to_string()
            .contains("the capability policy does not permit this"),
        "{path}: {error}"
    );
}

fn mklink(args: &[&str]) -> bool {
    std::process::Command::new("cmd")
        .arg("/c")
        .arg("mklink")
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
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
    let verbatim = t.verbatim_text();
    t.assert_reads_a(&[format!(r"{verbatim}\in\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{verbatim}\in\..\secret.txt"),
            format!(r"{verbatim}\in/../secret.txt"),
            format!(r"{verbatim}\in\sub\..\..\secret.txt"),
            format!(r"{verbatim}\in\.\..\secret.txt"),
            format!(r"{verbatim}\secret.txt"),
        ],
        &[
            format!(r"{verbatim}\out\..\w.txt"),
            format!(r"{verbatim}\out/../w.txt"),
            format!(r"{verbatim}\w.txt"),
        ],
    );
}

#[test]
fn a_unc_path_to_the_same_disk_cannot_leave_the_root() {
    let t = Tree::new("unc");
    let (drive, after_root) = (t.drive(), t.after_root());
    let mut reads = Vec::new();
    let mut writes = Vec::new();
    for server in [r"\\?\UNC\localhost", r"\\localhost", r"\\127.0.0.1"] {
        let share = format!(r"{server}\{drive}$\{after_root}");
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
    let (drive, after_root) = (t.drive(), t.after_root());
    let up = r"..\".repeat(DEEPER_THAN_THE_WORKING_DIRECTORY);
    let relative = format!("{drive}:{up}{after_root}");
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
            format!(r"{drive}:{after_root}\in\..\secret.txt"),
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
    let (verbatim, plain) = (t.verbatim_text(), t.plain());
    t.assert_reads_a(&[format!(r"{plain}/in/sub/..\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{plain}\in/..\secret.txt"),
            format!(r"{plain}/in\sub/..\..\secret.txt"),
            format!(r"{verbatim}\in\sub/..\..\secret.txt"),
            format!(r"{verbatim}/in/../secret.txt"),
        ],
        &[
            format!(r"{plain}\out/..\w.txt"),
            format!(r"{verbatim}\out\sub/..\..\w.txt"),
        ],
    );
}

#[test]
fn dot_dot_after_a_prefix_cannot_leave_the_root() {
    let t = Tree::new("prefix-dot-dot");
    let (drive, after_root) = (t.drive(), t.after_root());
    t.assert_refused(
        &[
            format!(r"{drive}:\..\{after_root}\secret.txt"),
            format!(r"\\?\{drive}:\..\{after_root}\secret.txt"),
            format!(r"\\.\{drive}:\..\{after_root}\secret.txt"),
            format!(r"\\?\{drive}:\..\{after_root}\in\..\secret.txt"),
            format!(r"\\localhost\{drive}$\..\{after_root}\secret.txt"),
        ],
        &[
            format!(r"{drive}:\..\{after_root}\w.txt"),
            format!(r"\\?\{drive}:\..\{after_root}\out\..\w.txt"),
        ],
    );
}

#[test]
fn a_trailing_dot_or_space_cannot_leave_the_root() {
    let t = Tree::new("trailing");
    let (verbatim, plain) = (t.verbatim_text(), t.plain());
    t.assert_refused(
        &[
            format!(r"{plain}\in.\..\secret.txt"),
            format!(r"{plain}\in \..\secret.txt"),
            format!(r"{plain}\secret.txt."),
            format!(r"{plain}\secret.txt "),
            format!(r"{plain}\in-longer.\x.txt"),
            format!(r"{verbatim}\in.\..\secret.txt"),
            format!(r"{verbatim}\in \..\secret.txt"),
            format!(r"{verbatim}\in\..\secret.txt."),
        ],
        &[
            format!(r"{plain}\out.\..\w.txt"),
            format!(r"{plain}\out \..\w.txt"),
            format!(r"{plain}\w.txt."),
            format!(r"{verbatim}\out.\..\w.txt"),
        ],
    );
}

#[test]
fn a_short_name_cannot_leave_the_root() {
    let t = Tree::new("short-name");
    let Some(secret) = short_name(&t.verbatim.join("secret.txt")).filter(|name| name.contains('~'))
    else {
        eprintln!("skipped: the volume of the temporary folder has no 8.3 names");
        return;
    };
    let mut reads = vec![secret];
    if let Some(longer) = short_name(&t.verbatim.join("in-longer")) {
        reads.push(format!(r"{longer}\x.txt"));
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
    let (verbatim, plain) = (t.verbatim_text(), t.plain());
    let upper = plain.to_uppercase();
    let lower = plain.to_lowercase();
    t.assert_reads_a(&[format!(r"{upper}\IN\A.TXT"), format!(r"{lower}\in\a.txt")]);
    t.assert_refused(
        &[
            format!(r"{upper}\IN\..\SECRET.TXT"),
            format!(r"{upper}\IN-LONGER\X.TXT"),
            format!(r"{lower}\in-longer\x.txt"),
            format!(r"\\?\{}\in\..\secret.txt", verbatim[4..].to_lowercase()),
        ],
        &[format!(r"{upper}\OUT\..\W.TXT"), format!(r"{upper}\W.TXT")],
    );
}

#[test]
fn a_junction_cannot_leave_the_root() {
    let t = Tree::new("junction");
    let plain = t.plain();
    assert!(
        mklink(&["/J", &format!(r"{plain}\in\up"), plain]),
        "mklink /J failed"
    );
    assert!(
        mklink(&["/J", &format!(r"{plain}\out\up"), plain]),
        "mklink /J failed"
    );
    t.assert_refused(
        &[
            format!(r"{plain}\in\up\secret.txt"),
            format!(r"{plain}\in\up\in\..\secret.txt"),
        ],
        &[format!(r"{plain}\out\up\w.txt")],
    );
}

#[test]
fn a_symbolic_link_cannot_leave_the_root() {
    let t = Tree::new("symbolic-link");
    let plain = t.plain();
    let file = format!(r"{plain}\in\link.txt");
    let dir = format!(r"{plain}\in\link");
    if !mklink(&[&file, &format!(r"{plain}\secret.txt")]) || !mklink(&["/D", &dir, plain]) {
        eprintln!("skipped: this account cannot make a symbolic link");
        return;
    }
    t.assert_refused(&[file, format!(r"{dir}\secret.txt")], &[]);
}

#[test]
fn a_stream_name_cannot_leave_the_root() {
    let t = Tree::new("stream");
    let plain = t.plain();
    std::fs::write(format!(r"{plain}\secret.txt:s"), "s").unwrap();
    t.assert_reads_a(&[format!(r"{plain}\in\a.txt::$DATA")]);
    t.assert_refused(
        &[
            format!(r"{plain}\secret.txt::$DATA"),
            format!(r"{plain}\secret.txt:s"),
            format!(r"{plain}\in\..\secret.txt:s"),
        ],
        &[
            format!(r"{plain}\w.txt:s"),
            format!(r"{plain}\out\..\w.txt::$DATA"),
        ],
    );
}

#[test]
fn a_reserved_device_name_is_not_a_file_to_write() {
    let t = Tree::new("reserved");
    let plain = t.plain();
    let mut host = t.host();
    for name in ["NUL", "CON.txt", "aux", "COM1.md"] {
        let path = format!(r"{plain}\out\{name}");
        assert_denied(host.write_file(&path, b"w"), &path);
    }
}

#[test]
fn a_pinned_root_permits_its_files_and_opens_its_folders() {
    let tree = Tree::new("pinned");
    let root = PinnedRoot::new(&tree.verbatim.join("in")).unwrap();
    let mut host = PolicyHost::new(NativeHost, CapabilityPolicy::deny_all())
        .allow_pinned_read_root(&root)
        .allow_pinned_write_root(&root);
    for start in [tree.plain(), tree.verbatim_text()] {
        let file = format!(r"{start}\in\a.txt");
        assert_eq!(host.read_file(&file).unwrap(), b"a", "{file}");
        host.write_file(&format!(r"{start}\in\new.txt"), b"n")
            .unwrap();
        assert!(host.read_file(&format!(r"{start}\secret.txt")).is_err());
        let folder = root.open_folder(Path::new(&format!(r"{start}\in\sub")));
        root.check_place(&folder.unwrap()).unwrap();
        let outside = Path::new(start).join("out");
        assert!(root.open_folder(&outside).is_err());
    }
}
