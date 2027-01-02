//! The capability boundary of the library crates.
//!
//! Except for the [`OWNERS`], a library crate gets the file system, the
//! network, the environment, and processes only through the `Host` trait of
//! `weavon-core`. Clippy enforces this rule for the code that it compiles on
//! one machine, after macro expansion. These tests read each source file, so
//! they also cover the code of the other systems, the code of each feature, and
//! a crate without the Clippy rule.

#![allow(
    clippy::expect_used,
    reason = "a source file that the test cannot read is a failed test"
)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, iter,
    path::{Component, Path, PathBuf},
};

#[path = "capability_boundary/scan.rs"]
mod scan;

use scan::{AMBIENT_METHODS, Scan, SourceFile, scan};

/// Each crate or file that has a capability, and the reason.
const OWNERS: &[(&str, &str)] = &[
    ("weavon-buildutil/", "helpers for build scripts"),
    ("weavon-cli/", "the program"),
    ("weavon-harness/", "the conformance test program"),
    ("weavon-server/", "the server program"),
    ("weavon-testkit/", "checks that only tests use"),
    (
        "weavon-core/src/context/access.rs",
        "the access check of the native host",
    ),
    (
        "weavon-core/src/context/access/windows.rs",
        "the access check of the native host",
    ),
    (
        "weavon-core/src/context/file_source.rs",
        "the reads of a file that the native host opened",
    ),
    (
        "weavon-core/src/context/files.rs",
        "the file reads of the native host",
    ),
    ("weavon-core/src/context/native.rs", "the native host"),
    (
        "weavon-core/src/context/net.rs",
        "the network policy of the native host",
    ),
    (
        "weavon-core/src/context/net/",
        "the network client of the native host",
    ),
    (
        "weavon-core/src/context/open_folder.rs",
        "the open root folder of the native host",
    ),
    (
        "weavon-core/src/context/pack_store.rs",
        "the pack store of the native host",
    ),
    (
        "weavon-core/src/context/policy.rs",
        "the access policy of the native host",
    ),
    (
        "weavon-core/src/context/policy/pinned_root.rs",
        "the root folders of the access policy",
    ),
    (
        "weavon-core/src/context/policy/real_files.rs",
        "the file access of the access policy",
    ),
    (
        "weavon-core/src/context/scoped.rs",
        "the programs of the native host",
    ),
    ("weavon-index/src/store.rs", "the index files of the user"),
    ("weavon-lua/src/filter.rs", "the Lua module `pandoc.path`"),
    ("weavon-lua/src/options.rs", "the Lua system modules"),
    ("weavon-lua/src/os.rs", "the Lua modules `os` and `io`"),
    ("weavon-lua/src/script.rs", "the Lua script search"),
    ("weavon-lua/src/system.rs", "the Lua module `pandoc.system`"),
    ("weavon-pdf/src/staging.rs", "the temporary files of a PDF"),
    ("weavon/src/cache.rs", "the conversion cache"),
    ("weavon/src/cache/", "the conversion cache"),
];

/// The folders of a crate that hold no code of its library.
const OTHER_TARGETS: &[&str] = &["benches", "build", "examples", "fuzz", "tests", "tools"];

const NO_CLIPPY_RULE: &[&str] = &[
    "weavon",
    "weavon-buildutil",
    "weavon-cli",
    "weavon-harness",
    "weavon-lua",
    "weavon-server",
    "weavon-testkit",
];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crate is in `crates`")
        .to_owned()
}

/// Each workspace crate in `crates`, by its folder name.
fn crates() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(crates_dir())
        .expect("read `crates`")
        .map(|entry| entry.expect("read an entry of `crates`").path())
        .filter(|path| path.join("Cargo.toml").is_file())
        .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
        .collect();
    names.sort();
    names
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("read a source folder");
    for path in entries.map(|entry| entry.expect("read an entry").path()) {
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn library_files(krate: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(krate).expect("read a crate folder") {
        let path = entry.expect("read an entry").path();
        let name = path.file_name().unwrap_or_default();
        if path.is_dir() && !OTHER_TARGETS.iter().any(|other| name == *other) {
            rust_files(&path, &mut files);
        }
    }
    files.sort();
    files
}

/// The path that `file` gives relative to its own folder.
fn relative_place(file: &Path, path: &str) -> PathBuf {
    let dir = file.parent().expect("a source file is in a folder");
    let mut place = PathBuf::new();
    for part in dir.join(path).components() {
        if part == Component::ParentDir {
            place.pop();
        } else {
            place.push(part);
        }
    }
    place
}

struct Sources {
    scans: BTreeMap<PathBuf, Scan>,
    /// Each file that a `#[path]` or an `include!` names. The compiler looks
    /// for the modules of such a file in the folder of the file.
    named_by_path: BTreeSet<PathBuf>,
}

impl Sources {
    fn new(sources: impl Iterator<Item = (PathBuf, String)>) -> Self {
        let scans: BTreeMap<PathBuf, Scan> = sources
            .map(|(file, source)| (file, scan(&source)))
            .collect();
        let mut named_by_path = BTreeSet::new();
        for (file, scan) in &scans {
            let library = scan.library_files.iter().map(|(_, source)| source);
            for source in library.chain(&scan.declared_for_tests) {
                if let SourceFile::RelativePath(path) = source {
                    named_by_path.insert(relative_place(file, path));
                }
            }
        }
        Self {
            scans,
            named_by_path,
        }
    }

    fn places(&self, file: &Path, source: &SourceFile) -> Vec<PathBuf> {
        let name = match source {
            SourceFile::RelativePath(path) => return vec![relative_place(file, path)],
            SourceFile::Module(name) => name,
            SourceFile::Generated | SourceFile::Unresolved(_) => return Vec::new(),
        };
        let is_folder_root = ["lib.rs", "main.rs", "mod.rs"]
            .iter()
            .any(|root| file.ends_with(root));
        let mut folders = Vec::new();
        if is_folder_root || self.named_by_path.contains(file) {
            folders.push(file.with_file_name(""));
        }
        if !is_folder_root {
            folders.push(file.with_extension(""));
        }
        folders
            .iter()
            .map(|folder| folder.join(name))
            .flat_map(|base| [base.with_extension("rs"), base.join("mod.rs")])
            .collect()
    }

    /// A file outside each test module counts as library code, because the scan
    /// can miss its declaration.
    fn library_code(&self) -> BTreeSet<&Path> {
        let test_places: Vec<PathBuf> = self
            .scans
            .iter()
            .flat_map(|(file, scan)| iter::repeat(file).zip(&scan.declared_for_tests))
            .flat_map(|(file, source)| self.places(file, source))
            .flat_map(|place| {
                let folder = if place.ends_with("mod.rs") {
                    place.with_file_name("")
                } else {
                    place.with_extension("")
                };
                [place, folder]
            })
            .collect();
        let is_root = |file: &Path| file.ends_with("src/lib.rs") || file.ends_with("src/main.rs");
        let is_test = |file: &Path| test_places.iter().any(|place| file.starts_with(place));
        let files = self.scans.keys().map(PathBuf::as_path);
        let mut next: Vec<&Path> = files
            .filter(|file| is_root(file) || !is_test(file))
            .collect();
        let mut library = BTreeSet::new();
        while let Some(file) = next.pop() {
            if library.insert(file) {
                let files = self.scans[file].library_files.iter();
                let places = files.flat_map(|(_, source)| self.places(file, source));
                next.extend(
                    places.filter_map(|place| Some(self.scans.get_key_value(&place)?.0.as_path())),
                );
            }
        }
        library
    }
}

struct Finding {
    file: String,
    line: usize,
    path: String,
}

fn ambient_uses(dir: &Path, krate: &str) -> Vec<Finding> {
    let sources = library_files(&dir.join(krate)).into_iter().map(|file| {
        let source = fs::read_to_string(&file).expect("read a source file");
        (file, source)
    });
    uses_in(dir, sources, has_clippy_rule(krate))
}

/// Clippy reads a file that the build script writes, when the crate has the
/// Clippy rule.
fn uses_in(
    dir: &Path,
    sources: impl Iterator<Item = (PathBuf, String)>,
    has_clippy_rule: bool,
) -> Vec<Finding> {
    let sources = Sources::new(sources);
    let mut uses = Vec::new();
    for file in sources.library_code() {
        let scan = &sources.scans[file];
        let unread = scan.library_files.iter().filter_map(|(line, source)| {
            let is_read = match source {
                SourceFile::Generated => has_clippy_rule,
                _ => sources
                    .places(file, source)
                    .iter()
                    .any(|place| sources.scans.contains_key(place)),
            };
            let name = match source {
                SourceFile::Generated => "include!".to_owned(),
                SourceFile::Module(name) => format!("mod {name}"),
                SourceFile::RelativePath(text) | SourceFile::Unresolved(text) => text.clone(),
            };
            (!is_read).then_some((*line, name))
        });
        let name = file.strip_prefix(dir).expect("the file is in `crates`");
        let name = name.to_string_lossy().replace('\\', "/");
        uses.extend(
            scan.ambient
                .iter()
                .cloned()
                .chain(unread)
                .map(|(line, path)| Finding {
                    file: name.clone(),
                    line,
                    path,
                }),
        );
    }
    uses
}

fn uses_with_clippy_rule(files: &[(&str, &str)]) -> Vec<String> {
    uses_of(files, true)
}

fn uses_of(files: &[(&str, &str)], has_clippy_rule: bool) -> Vec<String> {
    let dir = Path::new("/crates");
    let sources = files
        .iter()
        .map(|(file, source)| (dir.join("a").join(file), (*source).to_owned()));
    let uses = uses_in(dir, sources, has_clippy_rule).into_iter();
    uses.map(|found| format!("{}: {}", found.file, found.path))
        .collect()
}

fn ambient_paths(source: &str) -> Vec<String> {
    let found = scan(source).ambient.into_iter();
    found.map(|(_, path)| path).collect()
}

#[test]
fn each_way_to_name_a_capability_is_a_use() {
    for (source, expected) in [
        ("let x = std::fs::read(p);", "std::fs::read"),
        ("let x = ::std::fs::read(p);", "std::fs::read"),
        ("let x = std :: r#fs /* a */ :: read(p);", "std::fs::read"),
        ("use std::fs;", "std::fs"),
        ("use std::{io, fs as files};", "std::fs"),
        ("use std::{io::{self, Read}, fs::{self}};", "std::fs"),
        (
            "use {core::fmt, std::process::Command};",
            "std::process::Command",
        ),
        ("use std::*;", "std::*"),
        ("use std as other;", "std"),
        ("extern crate std as other;", "std"),
        ("use std::{self as other};", "std"),
        ("let x = std::env::var(\"HOME\");", "std::env::var"),
        (
            "let x = std::env::args().collect::<Vec<_>>();",
            "std::env::args",
        ),
        ("fn f(s: &std::net::TcpStream) {}", "std::net::TcpStream"),
        (
            "std::os::unix::fs::symlink(a, b)",
            "std::os::unix::fs::symlink",
        ),
        (
            "#[cfg(windows)] fn f() { std::fs::read(p); }",
            "std::fs::read",
        ),
        (
            "#[cfg(not(test))] fn f() { std::fs::read(p); }",
            "std::fs::read",
        ),
        ("m! { std::fs::read(p) }", "std::fs::read"),
        (
            "let q = '\"'; std::fs::read(p); let r = '\"';",
            "std::fs::read",
        ),
        ("let s = \"\\\"\"; std::fs::read(p);", "std::fs::read"),
        ("fn f<'a>(p: &'a Path) -> bool { p.exists() }", ".exists()"),
        (
            "#[cfg(test)] mod tests {} fn f() { std::fs::read(p); }",
            "std::fs::read",
        ),
        (
            "struct S { #[cfg(test)] a: u8, b: std::fs::File }",
            "std::fs::File",
        ),
        (
            "fn f() { std::fs::read(p); } mod t { #![cfg(test)] }",
            "std::fs::read",
        ),
        (
            "mod t { #![cfg(test)] use std::env; } fn f() { std::fs::read(p); }",
            "std::fs::read",
        ),
        ("m! { #![cfg(test)] std::fs::read(p) }", "std::fs::read"),
        ("std::path::absolute(p)", "std::path::absolute"),
        ("use std::path::{Path, absolute};", "std::path::absolute"),
        ("use std::path::*;", "std::path::*"),
        ("use std::path as p; p::absolute(q);", "::absolute"),
        ("std::path::Path::exists(p)", "std::path::Path::exists"),
        ("Path::exists(p)", "::exists"),
        ("Path::canonicalize(p)", "::canonicalize"),
        ("Path::read_dir(p)", "::read_dir"),
        ("Path::read_link(p)", "::read_link"),
        ("paths.any(PathBuf::is_file)", "::is_file"),
        ("<Path>::metadata(p)", "::metadata"),
        ("<std::path::Path>::is_dir(p)", "::is_dir"),
        ("P::try_exists(p)", "::try_exists"),
        ("p.metadata()", ".metadata()"),
        ("p.read_link()", ".read_link()"),
        ("m!(std, net, TcpListener::bind(a))", "std"),
        (
            "macro_rules! m { ($m:ident) => { std::$m::read } }",
            "std::$",
        ),
        (
            "use std::os::unix; unix::fs::symlink(a, b);",
            "std::os::unix",
        ),
        ("m!(std.fs.read)", "std"),
        ("m!(std.$module.read)", "std"),
        ("p::exists(q)", "::exists"),
        ("paths.any(p::is_file)", "::is_file"),
        ("use a::{b::{c}, metadata}; p::metadata(q);", "::metadata"),
        ("m!(use a, p::exists(q))", "::exists"),
        ("use std::path::Path as p;", "std::path::Path as"),
        (
            "use std::path::{self, PathBuf as p};",
            "std::path::PathBuf as",
        ),
        ("use crate::Path as p;", "Path as"),
        ("macro_rules! m { ($m:ident) => { Path::$m(p) } }", "::$"),
        ("macro_rules! m { ($m:ident) => { <Path>::$m(p) } }", "::$"),
        ("m! { { #![cfg(test)] std::fs::read(p) } }", "std::fs::read"),
        ("m! { #[cfg(test)] std::fs::read(p); }", "std::fs::read"),
        (
            "m!(a, { #[cfg(test)] { std::fs::read(p) } })",
            "std::fs::read",
        ),
        (
            "macro_rules! m { ($i:item) => { #[cfg(test)] $i fn f() { std::fs::read(p); } } }",
            "std::fs::read",
        ),
        ("(#[cfg(test)] r#type, std::fs::read(p))", "std::fs::read"),
        (
            "(#[cfg(test)] r#type as u8, std::fs::read(p))",
            "std::fs::read",
        ),
        (
            "struct S { #[cfg(test)] pub a: u8, pub b: std::fs::File }",
            "std::fs::File",
        ),
        (
            "struct S { #[cfg(test)] pub(crate) a: u8, b: std::fs::File }",
            "std::fs::File",
        ),
        (
            "struct S(#[cfg(test)] pub fn(u8) -> u8, std::fs::File);",
            "std::fs::File",
        ),
        (
            "(#[cfg(test)] async || 1, std::fs::read(p))",
            "std::fs::read",
        ),
        (
            "fn f<#[cfg(test)] const N: usize, T>() { std::fs::read(p); }",
            "std::fs::read",
        ),
    ] {
        assert_eq!(ambient_paths(source), [expected], "{source}");
    }
}

#[test]
fn text_test_code_and_pure_types_are_not_a_use() {
    for source in [
        "// std::fs::read",
        "/* std::fs /* std::env */ std::net */",
        "/// Calls `std::fs::read`.\nfn f() {}",
        "let s = \"std::fs::read\";",
        "let s = r#\"\"std::fs::read\"\"#;",
        "let s = b\"\\\\\"; let t = \"std::fs\";",
        "use std::net::{IpAddr, Ipv4Addr};",
        "let x = std::env::consts::OS;",
        "use std::{fmt, io::Read, sync::Arc};",
        "let x = crate::fs::read(p);",
        "let std = 1; std + 1",
        "let std = Standard::new(); format!(\"{}\", std.name());",
        "let x = self.exists;",
        "#![cfg(test)] use std::fs;",
        "#[cfg(test)] #[allow(dead_code)] fn f<A, B>() { std::fs::read(p); }",
        "#[cfg(all(test, unix))] mod tests { use std::fs; }",
        "mod t { #![cfg(test)] use std::fs; }",
        "use crate::writer::metadata; metadata::core(m);",
        "use crate::{a::{b}, writer::metadata}; use super::metadata as m;",
        "#[cfg(test)] pub fn f<A, B>() -> A { std::fs::read(p); }",
        "#[cfg(test)] pub(crate) struct S<A, B>(std::fs::File);",
        "#[cfg(test)] impl<A, B> T for S where A: C, B: D { type F = std::fs::File; }",
        "self.metadata(map); host.read_link(path);",
        "<Path as AsRef<OsStr>>::as_ref(p); <Path as Join>::join(p, q);",
        "<std::path::Path as std::convert::AsRef<OsStr>>::as_ref(p);",
        "use std::{os::unix::ffi::OsStrExt, path::{Path, PathBuf}};",
    ] {
        assert_eq!(ambient_paths(source), [""; 0], "{source}");
    }
}

#[test]
fn a_file_of_a_test_module_is_test_code() {
    const READ: &str = "use std::fs;";
    let source = "#[cfg(test)] mod tests; #[cfg(test)] #[path = \"a/b.rs\"] mod c; mod d;";
    let found = uses_with_clippy_rule(&[
        ("src/lib.rs", source),
        ("src/tests.rs", READ),
        ("src/tests/more.rs", READ),
        ("src/a/b.rs", READ),
        ("src/a/b/more.rs", READ),
        ("src/a/other.rs", READ),
        ("src/d.rs", source),
        ("src/d/tests/mod.rs", READ),
        ("src/d/tests/more.rs", READ),
        ("src/d/d.rs", READ),
    ]);
    assert_eq!(
        found,
        ["a/src/a/other.rs: std::fs", "a/src/d/d.rs: std::fs"]
    );
}

#[test]
fn a_file_is_test_code_only_when_each_declaration_is_for_tests() {
    const READ: &str = "fn f() { std::fs::read(p); }";
    let found = ["a/src/seq.rs: std::fs::read"];
    let alias = "mod seq; #[cfg(test)] #[path = \"seq.rs\"] mod t;";
    assert_eq!(
        uses_with_clippy_rule(&[("src/lib.rs", alias), ("src/seq.rs", READ)]),
        found
    );
    assert_eq!(
        uses_with_clippy_rule(&[
            (
                "src/lib.rs",
                "mod a; #[cfg(test)] #[path = \"seq.rs\"] mod t;"
            ),
            ("src/a.rs", "#[cfg_attr(unix, path = \"seq.rs\")] mod b;"),
            ("src/a/b.rs", ""),
            ("src/seq.rs", READ),
        ]),
        found
    );
    for root in ["#[path = \"b.rs\"] mod a;", "include!(\"b.rs\");"] {
        let root = format!("{root} #[cfg(test)] #[path = \"seq.rs\"] mod t;");
        assert_eq!(
            uses_with_clippy_rule(&[
                ("src/lib.rs", &root),
                ("src/b.rs", "mod seq;"),
                ("src/b/seq.rs", ""),
                ("src/seq.rs", READ),
            ]),
            found,
            "{root}"
        );
    }
    let conditional = "#[cfg_attr(windows, path = \"b.rs\")] mod seq; \
                       #[cfg(test)] #[path = \"seq.rs\"] mod t;";
    assert_eq!(
        uses_with_clippy_rule(&[
            ("src/lib.rs", conditional),
            ("src/b.rs", ""),
            ("src/seq.rs", READ),
        ]),
        found
    );
    assert_eq!(
        uses_with_clippy_rule(&[
            (
                "src/lib.rs",
                "mod seq; #[cfg(test)] #[path = \"lib.rs\"] mod t;"
            ),
            ("src/seq.rs", READ),
        ]),
        found
    );
    assert_eq!(
        uses_with_clippy_rule(&[
            (
                "src/lib.rs",
                "mod a; #[path = \"b.rs\"] #[cfg(test)] mod t;"
            ),
            ("src/a.rs", "#[cfg(test)] mod tests;"),
            ("src/a/tests.rs", "mod common; use std::fs;"),
            ("src/a/tests/common.rs", READ),
            ("src/b.rs", READ),
        ]),
        [""; 0]
    );
}

#[test]
fn a_library_compiles_only_files_that_the_scan_reads() {
    for (root, expected) in [
        (
            "macro_rules! m { ($n:ident) => { mod $n; } }",
            "mod in a block",
        ),
        ("include!(\"../tests/a.rs\");", "../tests/a.rs"),
        ("core::include![\"a.txt\"];", "a.txt"),
        ("include!(concat!(\"../tests\", \"/a.rs\"));", "include!"),
        (
            "include!(concat!(env!(\"OUT_DIR\"), \"/../a.rs\"));",
            "include!",
        ),
        (
            "macro_rules! m { ($p:expr) => { include!($p) } }",
            "include!",
        ),
        ("use core::include as other;", "include!"),
        ("#[path = \"../tests/a.rs\"] mod a;", "../tests/a.rs"),
        (
            "#[cfg_attr(unix, path = \"../tests/a.rs\")] mod seq;",
            "../tests/a.rs",
        ),
        ("mod missing;", "mod missing"),
        ("mod a { mod seq; }", "mod in a block"),
        ("mod a { #[path = \"seq.rs\"] mod b; }", "mod in a block"),
    ] {
        assert_eq!(
            uses_with_clippy_rule(&[("src/lib.rs", root), ("src/seq.rs", "")]),
            [format!("a/src/lib.rs: {expected}")],
            "{root}"
        );
    }
    for root in [
        "include!(\"seq.rs\");",
        "include!(\"../src/seq.rs\",);",
        "include!(concat!(env!(\"OUT_DIR\"), \"/a.rs\"));",
        "#[cfg(test)] include!(\"../tests/a.rs\");",
        "self.include(path);",
        "include != path;",
        "include_str!(\"../data/a.txt\");",
    ] {
        assert_eq!(
            uses_with_clippy_rule(&[("src/lib.rs", root), ("src/seq.rs", "")]),
            [""; 0],
            "{root}"
        );
    }
}

#[test]
fn a_crate_without_the_clippy_rule_has_no_generated_code() {
    let root = "include!(concat!(env!(\"OUT_DIR\"), \"/a.rs\"));";
    let files = [("src/lib.rs", root)];
    assert_eq!(uses_of(&files, false), ["a/src/lib.rs: include!"]);
    assert_eq!(uses_of(&files, true), [""; 0]);
}

fn has_clippy_rule(krate: &str) -> bool {
    let root = crates_dir().join(krate).join("src/lib.rs");
    let root = fs::read_to_string(root).expect("read the root module");
    root.contains("deny(clippy::disallowed_methods)")
}

/// The text of each `path` in the `disallowed-methods` list of a crate.
fn disallowed_methods(krate: &str) -> BTreeSet<String> {
    let file = crates_dir().join(krate).join("clippy.toml");
    let config = fs::read_to_string(file).unwrap_or_default();
    config
        .lines()
        .filter_map(|line| line.trim().strip_prefix("{ path = \""))
        .filter_map(|line| Some(line.split_once('"')?.0.to_owned()))
        .collect()
}

/// Without its own `clippy.toml`, a crate gets the root file, which has no list
/// of methods. Then the rule finds nothing.
#[test]
fn each_crate_with_the_clippy_rule_has_the_list_of_methods() {
    let list = disallowed_methods("weavon-archive");
    for method in [
        "std::fs::read",
        "std::fs::soft_link",
        "std::net::TcpStream::connect",
        "std::os::unix::net::UnixDatagram::bind",
        "std::os::unix::net::UnixDatagram::bind_addr",
        "std::os::unix::net::UnixDatagram::pair",
        "std::os::unix::net::UnixDatagram::unbound",
        "std::os::unix::net::UnixListener::bind",
        "std::os::unix::net::UnixListener::bind_addr",
        "std::os::unix::net::UnixStream::connect",
        "std::os::unix::net::UnixStream::connect_addr",
        "std::os::unix::net::UnixStream::pair",
        "std::path::absolute",
        "std::process::Command::new",
    ] {
        assert!(list.contains(method), "{method}");
    }
    for method in AMBIENT_METHODS {
        let owners = ["std::path::Path", "std::net::ToSocketAddrs"];
        let mut paths = owners.map(|owner| format!("{owner}::{method}")).into_iter();
        assert!(paths.any(|path| list.contains(&path)), "{method}");
    }
    let mut without_rule = Vec::new();
    for krate in crates() {
        if !has_clippy_rule(&krate) {
            without_rule.push(krate);
        } else {
            let own = disallowed_methods(&krate);
            let missing: Vec<&String> = list.difference(&own).collect();
            assert!(
                missing.is_empty(),
                "crates/{krate}/clippy.toml does not disallow {missing:?}"
            );
        }
    }
    assert_eq!(without_rule, NO_CLIPPY_RULE);
}

#[test]
fn only_the_owners_use_an_ambient_capability() {
    let dir = crates_dir();
    let mut used = BTreeSet::new();
    let mut violations = Vec::new();
    for found in crates().iter().flat_map(|krate| ambient_uses(&dir, krate)) {
        let owner = OWNERS.iter().find(|(owner, _)| {
            found.file == *owner || (owner.ends_with('/') && found.file.starts_with(owner))
        });
        match owner {
            Some((owner, _)) => {
                used.insert(*owner);
            }
            None => violations.push(format!(
                "crates/{}:{} uses `{}`",
                found.file, found.line, found.path
            )),
        }
    }
    assert!(
        violations.is_empty(),
        "a library crate reaches the system without the `Host` trait of `weavon-core`, \
         or compiles a file that this test cannot find:\n{}\n\
         Take the data from the `Context` that the caller gives. \
         Keep each source file in `src` or `data` of its crate.",
        violations.join("\n")
    );
    let unused: Vec<&str> = OWNERS
        .iter()
        .map(|(owner, _)| *owner)
        .filter(|owner| !used.contains(owner))
        .collect();
    assert!(
        unused.is_empty(),
        "these owners use no capability, so remove them from `OWNERS`: {unused:?}"
    );
}
