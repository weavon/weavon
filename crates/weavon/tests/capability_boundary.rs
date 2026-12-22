//! The capability boundary of the library crates.
//!
//! Except for the [`OWNERS`], a library crate gets the file system, the
//! network, the environment, and processes only through the `Host` trait of
//! `weavon-core`. Clippy enforces this rule for the code that it compiles on
//! one machine. These tests read each source file, so they also cover the code
//! of the other systems, the code of each feature, `std::net`, and a crate
//! without the Clippy rule.

#![allow(
    clippy::expect_used,
    reason = "a source file that the test cannot read is a failed test"
)]

use std::{
    collections::BTreeSet,
    fs, iter,
    path::{Path, PathBuf},
};

/// Each crate or file that has a capability, and the reason.
const OWNERS: &[(&str, &str)] = &[
    ("weavon-buildutil/", "helpers for build scripts"),
    ("weavon-cli/", "the program"),
    ("weavon-harness/", "the conformance test program"),
    ("weavon-server/", "the server program"),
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
        "weavon-core/src/context/pack_store.rs",
        "the pack store of the native host",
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

/// The standard modules that reach out of the process.
const AMBIENT: &[&str] = &["env", "fs", "net", "process"];

/// The parts of these modules that hold data and do not reach out.
const PURE: &[&str] = &[
    "std::env::consts",
    "std::net::IpAddr",
    "std::net::Ipv4Addr",
    "std::net::Ipv6Addr",
];

/// The methods that reach the file system or the network. `metadata` and
/// `read_link` are not here, because other types have methods with these names.
const AMBIENT_METHODS: &[&str] = &[
    "canonicalize",
    "exists",
    "is_dir",
    "is_file",
    "is_symlink",
    "read_dir",
    "symlink_metadata",
    "to_socket_addrs",
    "try_exists",
];

/// The folders of a crate that hold no code of its library.
const OTHER_TARGETS: &[&str] = &["benches", "build", "examples", "fuzz", "tests", "tools"];

const NO_CLIPPY_RULE: &[&str] = &[
    "weavon",
    "weavon-alloc",
    "weavon-buildutil",
    "weavon-c",
    "weavon-cli",
    "weavon-harness",
    "weavon-lua",
    "weavon-server",
    "weavon-wasm",
    "weavon-wasm-filter",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Ident(&'a str),
    Text(&'a str),
    PathSep,
    Mark(char),
}

type Tokens<'a> = [(usize, Token<'a>)];

/// Splits Rust source into tokens with their lines. Comments go away.
fn tokens(source: &str) -> Vec<(usize, Token<'_>)> {
    let mut found = Vec::new();
    let mut line = 1;
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let (len, token) = token(rest, first);
        if let Some(token) = token {
            found.push((line, token));
        }
        let (read, tail) = rest.split_at(len);
        line += read.matches('\n').count();
        rest = tail;
    }
    found
}

fn token(rest: &str, first: char) -> (usize, Option<Token<'_>>) {
    if first.is_whitespace() {
        return (rest.len() - rest.trim_start().len(), None);
    }
    if rest.starts_with("//") {
        return (rest.find('\n').unwrap_or(rest.len()), None);
    }
    if rest.starts_with("/*") {
        return (block_comment_len(rest), None);
    }
    if rest.starts_with("::") {
        return (2, Some(Token::PathSep));
    }
    if let Some((len, text)) = string(rest) {
        return (len, Some(Token::Text(text)));
    }
    if first == '\'' {
        return (quote_len(rest), None);
    }
    let raw = rest.strip_prefix("r#").unwrap_or(rest);
    let word = raw
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(raw.len());
    if word > 0 {
        return (
            rest.len() - raw.len() + word,
            Some(Token::Ident(&raw[..word])),
        );
    }
    (first.len_utf8(), Some(Token::Mark(first)))
}

fn block_comment_len(rest: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < rest.len() {
        if rest.as_bytes()[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if rest.as_bytes()[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                break;
            }
        } else {
            at += 1;
        }
    }
    at
}

/// Reads a string literal of any kind. Gives its length and its text.
fn string(rest: &str) -> Option<(usize, &str)> {
    let marked = rest.trim_start_matches(['b', 'c', 'r']);
    let quoted = marked.trim_start_matches('#');
    let kind = &rest[..rest.len() - marked.len()];
    let hashes = &marked[..marked.len() - quoted.len()];
    let body = quoted.strip_prefix('"')?;
    let len = if kind.ends_with('r') {
        body.find(&format!("\"{hashes}"))?
    } else {
        let mut escaped = false;
        body.find(|c| {
            let end = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            end
        })?
    };
    let end = rest.len() - body.len() + len + 1 + hashes.len();
    Some((end, &body[..len]))
}

/// The length of a character literal, or of the quote of a lifetime.
fn quote_len(rest: &str) -> usize {
    let mut chars = rest.char_indices().skip(1);
    match chars.next() {
        Some((_, '\\')) => rest[3..].find('\'').map_or(rest.len(), |end| end + 4),
        Some((at, c)) if rest[at + c.len_utf8()..].starts_with('\'') => at + c.len_utf8() + 1,
        _ => 1,
    }
}

fn is(tokens: &Tokens<'_>, at: usize, token: Token<'_>) -> bool {
    tokens.get(at).is_some_and(|&(_, found)| found == token)
}

/// The position after the bracket that closes the one at `open`.
fn after_group(tokens: &Tokens<'_>, open: usize) -> usize {
    let mut depth = 0;
    for (at, (_, token)) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Mark('(' | '[' | '{') => depth += 1,
            Token::Mark(')' | ']' | '}') => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return at + 1;
        }
    }
    tokens.len()
}

/// The contents of the attribute at `at`, and the position after it.
fn attribute<'t, 'a>(tokens: &'t Tokens<'a>, at: usize) -> Option<(&'t Tokens<'a>, usize)> {
    let open = at + 1 + usize::from(is(tokens, at + 1, Token::Mark('!')));
    if !is(tokens, at, Token::Mark('#')) || !is(tokens, open, Token::Mark('[')) {
        return None;
    }
    let end = after_group(tokens, open);
    Some((&tokens[open + 1..end - 1], end))
}

/// `true` for `cfg(test)` and for `cfg(all(test, ...))`.
fn is_test_only(attribute: &Tokens<'_>) -> bool {
    let words: Vec<Token<'_>> = attribute.iter().map(|&(_, token)| token).collect();
    let (cfg, all, test) = (
        Token::Ident("cfg"),
        Token::Ident("all"),
        Token::Ident("test"),
    );
    let open = Token::Mark('(');
    words.starts_with(&[cfg, open, test, Token::Mark(')')])
        || words.starts_with(&[cfg, open, all, open, test])
}

/// The position after the item, the statement, or the field at `at`.
fn after_item(tokens: &Tokens<'_>, mut at: usize) -> usize {
    const ITEMS: &[&str] = &[
        "async", "const", "enum", "extern", "fn", "impl", "mod", "pub", "static", "struct",
        "trait", "type", "unsafe", "use",
    ];
    let is_item = matches!(tokens.get(at), Some((_, Token::Ident(word))) if ITEMS.contains(word));
    while let Some((_, token)) = tokens.get(at) {
        match token {
            Token::Mark('{') => return after_group(tokens, at),
            Token::Mark('(' | '[') => at = after_group(tokens, at),
            Token::Mark(';') => return at + 1,
            Token::Mark(',') if !is_item => return at + 1,
            Token::Mark(')' | ']' | '}') => return at,
            _ => at += 1,
        }
    }
    at
}

/// What one source file uses, without its test code.
#[derive(Debug, Default)]
struct Scan {
    ambient: Vec<(usize, String)>,
    /// Each module file that only a test build compiles, as its name or as
    /// the text of its `#[path]`.
    test_modules: Vec<TestModule>,
}

#[derive(Debug, PartialEq, Eq)]
enum TestModule {
    Named(String),
    At(String),
}

fn scan(source: &str) -> Scan {
    let tokens = tokens(source);
    let mut scan = Scan::default();
    let mut at = 0;
    while at < tokens.len() {
        if let Some((contents, end)) = attribute(&tokens, at) {
            if !is_test_only(contents) {
                at += 1;
                continue;
            }
            if is(&tokens, at + 1, Token::Mark('!')) {
                return Scan::default();
            }
            at = skip_test_item(&tokens, end, &mut scan);
            continue;
        }
        let (line, token) = tokens[at];
        let is_member = at > 0 && is(&tokens, at - 1, Token::Mark('.'));
        match token {
            Token::Ident("std")
                if is(&tokens, at + 1, Token::PathSep)
                    || is(&tokens, at + 1, Token::Ident("as")) =>
            {
                let mut paths = Vec::new();
                at = use_tree(&tokens, at, "", &mut paths);
                let ambient = paths.into_iter().filter(|(_, path)| is_ambient(path));
                scan.ambient.extend(ambient);
                continue;
            }
            Token::Ident(name)
                if is_member
                    && AMBIENT_METHODS.contains(&name)
                    && is(&tokens, at + 1, Token::Mark('(')) =>
            {
                scan.ambient.push((line, format!(".{name}()")));
            }
            _ => {}
        }
        at += 1;
    }
    scan
}

fn skip_test_item(tokens: &Tokens<'_>, mut at: usize, scan: &mut Scan) -> usize {
    let mut path = None;
    while let Some((contents, end)) = attribute(tokens, at) {
        if let [(_, Token::Ident("path")), _, (_, Token::Text(text))] = contents {
            path = Some(*text);
        }
        at = end;
    }
    let end = after_item(tokens, at);
    if let [
        ..,
        (_, Token::Ident("mod")),
        (_, Token::Ident(name)),
        (_, Token::Mark(';')),
    ] = &tokens[at..end]
    {
        scan.test_modules.push(path.map_or_else(
            || TestModule::Named((*name).to_owned()),
            |path| TestModule::At(path.to_owned()),
        ));
    }
    end
}

/// Adds each full path of the path or the `use` tree at `at` to `paths`.
/// Gives the position after the tree.
fn use_tree(
    tokens: &Tokens<'_>,
    at: usize,
    parent: &str,
    paths: &mut Vec<(usize, String)>,
) -> usize {
    let Some(&(line, token)) = tokens.get(at) else {
        return at;
    };
    match token {
        Token::Mark('{') => {
            let end = after_group(tokens, at);
            let mut next = at + 1;
            while next < end - 1 {
                next = use_tree(tokens, next, parent, paths).max(next + 1);
            }
            end
        }
        Token::Ident(name) => {
            let path = match (parent, name) {
                ("", _) => name.to_owned(),
                (_, "self") => parent.to_owned(),
                _ => format!("{parent}::{name}"),
            };
            let has_child =
                is(tokens, at + 1, Token::PathSep) && !is(tokens, at + 2, Token::Mark('<'));
            if has_child {
                return use_tree(tokens, at + 2, &path, paths);
            }
            paths.push((line, path));
            at + 1
        }
        Token::Mark('*') => {
            paths.push((line, format!("{parent}::*")));
            at + 1
        }
        _ => at,
    }
}

fn is_ambient(path: &str) -> bool {
    let inside = |root: &&str| {
        path.strip_prefix(*root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    };
    if PURE.iter().any(inside) {
        return false;
    }
    let mut parts = path.split("::").skip(1);
    match parts.next() {
        // A different name for `std` would hide each later path.
        None | Some("*") => true,
        Some("os") => parts.any(|part| AMBIENT.contains(&part)),
        Some(part) => AMBIENT.contains(&part),
    }
}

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

/// The file and the folder of a module that `file` declares.
fn module_places(file: &Path, module: &TestModule) -> [PathBuf; 2] {
    let dir = file.parent().expect("a source file is in a folder");
    let base = match module {
        TestModule::At(path) => dir.join(path).with_extension(""),
        TestModule::Named(name) => {
            let stem = file.file_stem().unwrap_or_default();
            if ["lib", "main", "mod"].iter().any(|root| stem == *root) {
                dir.join(name)
            } else {
                dir.join(stem).join(name)
            }
        }
    };
    [base.with_extension("rs"), base]
}

struct Use {
    file: String,
    line: usize,
    path: String,
}

fn ambient_uses(dir: &Path, krate: &str) -> Vec<Use> {
    let sources = library_files(&dir.join(krate)).into_iter().map(|file| {
        let source = fs::read_to_string(&file).expect("read a source file");
        (file, source)
    });
    uses_in(dir, sources)
}

/// The uses in the source files of one crate in `dir`.
fn uses_in(dir: &Path, sources: impl Iterator<Item = (PathBuf, String)>) -> Vec<Use> {
    let scans: Vec<(PathBuf, Scan)> = sources
        .map(|(file, source)| (file, scan(&source)))
        .collect();
    let test_places: Vec<PathBuf> = scans
        .iter()
        .flat_map(|(file, scan)| iter::repeat(file).zip(&scan.test_modules))
        .flat_map(|(file, module)| module_places(file, module))
        .collect();
    scans
        .iter()
        .filter(|(file, _)| !test_places.iter().any(|place| file.starts_with(place)))
        .flat_map(|(file, scan)| {
            let file = file.strip_prefix(dir).expect("the file is in `crates`");
            let file = file.to_string_lossy().replace('\\', "/");
            scan.ambient.iter().map(move |(line, path)| Use {
                file: file.clone(),
                line: *line,
                path: path.clone(),
            })
        })
        .collect()
}

/// The uses in a crate with these files, as `FILE: PATH`.
fn uses_of_crate(files: &[(&str, &str)]) -> Vec<String> {
    let dir = Path::new("/crates");
    let sources = files
        .iter()
        .map(|(file, source)| (dir.join("a").join(file), (*source).to_owned()));
    let uses = uses_in(dir, sources).into_iter();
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
        (
            "use std::path::Path as P; P::try_exists(p);",
            "::try_exists",
        ),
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
        "let x = self.exists;",
        "#![cfg(test)] use std::fs;",
        "#[cfg(test)] #[allow(dead_code)] fn f<A, B>() { std::fs::read(p); }",
        "#[cfg(all(test, unix))] mod tests { use std::fs; }",
        "mod t { #![cfg(test)] use std::fs; }",
        "use crate::writer::metadata; metadata::core(m);",
        "self.metadata(map); host.read_link(path);",
        "use std::{os::unix::ffi::OsStrExt, path::{Path, PathBuf}};",
    ] {
        assert_eq!(ambient_paths(source), [""; 0], "{source}");
    }
}

#[test]
fn a_file_of_a_test_module_is_test_code() {
    let source = "#[cfg(test)] mod tests; #[cfg(test)] #[path = \"a/b.rs\"] mod c; mod d;";
    let places = |file: &str| {
        let modules = scan(source).test_modules;
        modules
            .iter()
            .map(|module| module_places(Path::new(file), module))
            .collect::<Vec<_>>()
    };
    let expected = |tests: &str| {
        [
            [format!("{tests}.rs"), tests.to_owned()],
            ["src/a/b.rs", "src/a/b"].map(str::to_owned),
        ]
        .map(|places| places.map(PathBuf::from))
    };
    assert_eq!(places("src/lib.rs"), expected("src/tests"));
    assert_eq!(places("src/zip.rs"), expected("src/zip/tests"));
}

#[test]
fn a_file_is_test_code_only_when_each_declaration_is_for_tests() {
    const READ: &str = "fn f() { std::fs::read(p); }";
    let found = ["a/src/seq.rs: std::fs::read"];
    let alias = "mod seq; #[cfg(test)] #[path = \"seq.rs\"] mod t;";
    assert_eq!(
        uses_of_crate(&[("src/lib.rs", alias), ("src/seq.rs", READ)]),
        found
    );
    assert_eq!(
        uses_of_crate(&[
            (
                "src/lib.rs",
                "mod a; #[cfg(test)] #[path = \"seq.rs\"] mod t;"
            ),
            ("src/a.rs", "#[path = \"seq.rs\"] mod b;"),
            ("src/seq.rs", READ),
        ]),
        found
    );
    assert_eq!(
        uses_of_crate(&[
            (
                "src/lib.rs",
                "mod seq; #[cfg(test)] #[path = \"lib.rs\"] mod t;"
            ),
            ("src/seq.rs", READ),
        ]),
        found
    );
    assert_eq!(
        uses_of_crate(&[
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
        ("mod a { mod seq; }", "mod seq"),
    ] {
        assert_eq!(
            uses_of_crate(&[("src/lib.rs", root), ("src/seq.rs", "")]),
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
        "include_str!(\"../data/a.txt\");",
    ] {
        assert_eq!(
            uses_of_crate(&[("src/lib.rs", root), ("src/seq.rs", "")]),
            [""; 0],
            "{root}"
        );
    }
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
    assert!(list.contains("std::fs::read") && list.contains("std::process::Command::new"));
    let mut without_rule = Vec::new();
    for krate in crates() {
        let root = crates_dir().join(&krate).join("src/lib.rs");
        let root = fs::read_to_string(root).expect("read the root module");
        if !root.contains("deny(clippy::disallowed_methods)") {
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
        "a library crate reaches the system without the `Host` trait of `weavon-core`:\n{}\n\
         Take the data from the `Context` that the caller gives.",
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
