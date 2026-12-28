//! Tests of conversions and format lists with installed WebAssembly plugins.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;

use std::fs;
use std::process::Output;

use weavon::pack::PackKind;

use packs::*;

const PREFIX: &str = r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[{"t":"Header","c":[1,["",[],[]],[{"t":"Str","c":"Sample"}]]},{"t":"Para","c":[{"t":"Str","c":""#;
const SUFFIX: &str = r#""}]}]}"#;
const INPUT_AT: i64 = 4096;

fn leb(mut value: i64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn len(value: usize) -> [u8; 4] {
    let part = |shift: usize| (value >> shift & 0x7f) as u8;
    [part(0) | 0x80, part(7) | 0x80, part(14) | 0x80, part(21)]
}

fn section(id: u8, body: &[u8]) -> Vec<u8> {
    [&[id], &len(body.len())[..], body].concat()
}

fn i32_const(value: i64) -> Vec<u8> {
    [vec![0x41], leb(value)].concat()
}

fn module(code: &[u8], pages: usize) -> Vec<u8> {
    let import = |name: &str, kind: u8| {
        [
            &[6][..],
            b"weavon",
            &[name.len() as u8],
            name.as_bytes(),
            &[0, kind],
        ]
        .concat()
    };
    let data = |at: i64, text: &str| {
        [
            &[0][..],
            &i32_const(at),
            &[0x0b],
            &len(text.len()),
            text.as_bytes(),
        ]
        .concat()
    };
    let body = [&[0][..], code, &[0x0b]].concat();
    [
        b"\0asm\x01\0\0\0".to_vec(),
        section(
            1,
            &[
                4, 0x60, 0, 1, 0x7e, 0x60, 3, 0x7e, 0x7f, 0x7f, 1, 0x7f, 0x60, 2, 0x7f, 0x7f, 1,
                0x7f, 0x60, 0, 1, 0x7f,
            ],
        ),
        section(
            2,
            &[
                &[3][..],
                &import("input_size", 0),
                &import("read_at", 1),
                &import("write", 2),
            ]
            .concat(),
        ),
        section(3, &[1, 3]),
        section(5, &[&[1, 0][..], &len(pages)].concat()),
        section(
            7,
            &[
                &[2, 6][..],
                b"memory",
                &[2, 0, 17],
                b"weavon_plugin_run",
                &[0, 3],
            ]
            .concat(),
        ),
        section(10, &[&[1][..], &len(body.len()), &body].concat()),
        section(
            11,
            &[&[2][..], &data(0, PREFIX), &data(2048, SUFFIX)].concat(),
        ),
    ]
    .concat()
}

fn sample_module() -> Vec<u8> {
    module(&sample_code(), 1)
}

fn sample_code() -> Vec<u8> {
    let write = [0x10, 2, 0x1a];
    [
        i32_const(0),
        i32_const(PREFIX.len() as i64),
        write.to_vec(),
        i32_const(INPUT_AT),
        vec![0x42, 0],
        i32_const(INPUT_AT),
        i32_const(32),
        vec![0x10, 1],
        write.to_vec(),
        i32_const(2048),
        i32_const(SUFFIX.len() as i64),
        write.to_vec(),
        i32_const(0),
    ]
    .concat()
}

/// The sample module after `rounds` fills of its memory. The fuel of a fill
/// grows with the number of its bytes.
fn busy_module(rounds: i64) -> Vec<u8> {
    const COUNTER_AT: i64 = 60_000;
    let count = [i32_const(COUNTER_AT), vec![0x28, 2, 0]].concat();
    let fill = [
        i32_const(1 << 16),
        i32_const(0),
        i32_const(1 << 20),
        vec![0xfc, 0x0b, 0],
    ]
    .concat();
    let code = [
        vec![0x03, 0x40],
        fill,
        i32_const(COUNTER_AT),
        count.clone(),
        i32_const(1),
        vec![0x6a, 0x36, 2, 0],
        count,
        i32_const(rounds),
        vec![0x49, 0x0d, 0, 0x0b],
        sample_code(),
    ]
    .concat();
    module(&code, 17)
}

fn install(case: &str, packs: &[(&str, &[u8])]) -> Work {
    let work = Work::new(&format!("conversion-{case}"));
    let served: Vec<_> = packs
        .iter()
        .map(|(name, bytes)| (*name, PackKind::Wasm, *bytes))
        .collect();
    work.serve(1, &served);
    let output = work.weavon(&["setup", "plugin", "all", "--from", "from"]);
    assert!(output.status.success(), "{}", stderr(&output));
    fs::write(work.path("doc.sample"), "hello").unwrap();
    fs::write(work.path("doc.bin"), "binary").unwrap();
    work
}

fn sample(case: &str) -> Work {
    install(
        case,
        &[(
            "sample",
            &plugin_pack("sample", DESCRIPTOR, &sample_module()),
        )],
    )
}

fn success(output: &Output) -> String {
    assert!(output.status.success(), "{}", stderr(output));
    assert_eq!(stderr(output), "");
    stdout(output)
}

fn formats(work: &Work, args: &[&str]) -> Vec<String> {
    success(&work.weavon(&[args, &["--list-input-formats"]].concat()))
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_plugin_format_is_in_the_native_list_and_not_in_the_compat_list() {
    let work = sample("list");
    let native = formats(&work, &[]);
    assert!(native.contains(&"sample".to_owned()));
    assert!(native.is_sorted());
    assert!(!formats(&work, &["--compat=pandoc"]).contains(&"sample".to_owned()));

    work.weavon(&["setup", "plugin", "sample", "--undo"]);
    let without: Vec<String> = native.into_iter().filter(|name| name != "sample").collect();
    assert_eq!(formats(&work, &[]), without);
}

#[test]
fn a_plugin_reads_by_extension_by_name_from_standard_input_and_in_the_sandbox() {
    let work = sample("convert");
    success(&work.weavon(&["doc.sample", "-o", "out.html"]));
    let html = fs::read_to_string(work.path("out.html")).unwrap();
    assert!(
        html.contains(">Sample</h1>") && html.contains("<p>hello</p>"),
        "{html}"
    );

    let two = "# Sample\n\nhello\n\n# Sample\n\nbinary\n";
    for (args, expected) in [
        (&["-f", "sample", "doc.bin"][..], "# Sample\n\nbinary\n"),
        (
            &["--sandbox", "-f", "sample", "doc.bin"],
            "# Sample\n\nbinary\n",
        ),
        (&["--sandbox", "doc.sample"], "# Sample\n\nhello\n"),
        (&["doc.sample", "doc.bin"], two),
    ] {
        let args = [args, &["-t", "markdown"]].concat();
        assert_eq!(success(&work.weavon(&args)), expected, "{args:?}");
    }

    let mut command = work.command();
    command
        .args(["-f", "sample", "-t", "markdown"])
        .env("WEAVON_PACK_PATH", work.packs())
        .env("WEAVON_PACK_ROOT_KEY", root().public_key().to_string())
        .stdin(fs::File::open(work.path("doc.bin")).unwrap());
    assert_eq!(success(&command.output().unwrap()), "# Sample\n\nbinary\n");
}

#[test]
fn the_rest_of_the_pipeline_gets_the_document_of_a_plugin() {
    let work = sample("pipeline");
    for (file, magic) in [("out.docx", &b"PK"[..]), ("out.pdf", b"%PDF")] {
        let output = work.weavon(&["doc.sample", "-o", file]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(
            fs::read(work.path(file)).unwrap().starts_with(magic),
            "{file}"
        );
    }
    fs::write(
        work.path("upper.lua"),
        "function Str(s) return pandoc.Str(s.text:upper()) end",
    )
    .unwrap();
    assert_eq!(
        success(&work.weavon(&["doc.sample", "-L", "upper.lua", "-t", "markdown"])),
        "# SAMPLE\n\nHELLO\n"
    );
    let envelope = success(&work.weavon(&["doc.sample", "-t", "markdown", "--envelope"]));
    let digest = weavon::revision::Sha256Digest::of(b"hello").to_string();
    assert!(
        envelope.contains("hello") && envelope.contains(&digest),
        "{envelope}"
    );
}

#[test]
fn a_format_name_with_a_hyphen_selects_its_plugin() {
    let descriptor = DESCRIPTOR.replace("\"name\":\"sample\"", "\"name\":\"sam-ple\"");
    let work = install(
        "hyphen",
        &[(
            "sample",
            &plugin_pack("sample", &descriptor, &sample_module()),
        )],
    );
    for args in [&["-f", "sam-ple", "doc.bin"][..], &["doc.sample"]] {
        let text = success(&work.weavon(&[args, &["-t", "plain"]].concat()));
        assert!(text.contains("Sample"), "{args:?}: {text}");
    }
}

#[test]
fn a_built_in_reader_and_compat_mode_never_use_a_plugin() {
    let descriptor = DESCRIPTOR
        .replace("\"name\":\"sample\"", "\"name\":\"markdown\"")
        .replace("[\"sample\"]", "[\"md\",\"sample\"]");
    let work = install(
        "core",
        &[(
            "sample",
            &plugin_pack("sample", &descriptor, &sample_module()),
        )],
    );
    fs::write(work.path("doc.md"), "*core*\n").unwrap();
    for args in [&["doc.md"][..], &["-f", "markdown", "doc.md"]] {
        let html = success(&work.weavon(&[args, &["-t", "html"]].concat()));
        assert_eq!(html, "<p><em>core</em></p>\n", "{args:?}");
    }
    let names = formats(&work, &[]);
    assert_eq!(names.iter().filter(|name| *name == "markdown").count(), 1);

    let work = sample("compat");
    let output = work.weavon(&["--compat=pandoc", "-f", "sample", "doc.bin"]);
    assert_eq!(output.status.code(), Some(21), "{}", stderr(&output));
    let output = work.weavon(&["--compat=pandoc", "doc.sample", "-t", "markdown"]);
    assert_eq!(stdout(&output), "hello\n");
}

#[test]
fn a_changed_or_revoked_plugin_never_runs() {
    let work = sample("tampered");
    let installed = work.packs().join("sample.wvpk");
    let good = fs::read(&installed).unwrap();
    change_last_byte(&installed);
    let refusal = format!("Weavon refuses the installed pack {}.", installed.display());
    for args in [
        &["doc.sample", "-o", "out.html"][..],
        &["-f", "sample", "doc.bin"],
    ] {
        assert_refused(&work.weavon(args), &refusal);
    }
    assert!(!work.path("out.html").exists());
    let list = work.weavon(&["--list-input-formats"]);
    assert!(list.status.success() && stderr(&list).contains(&refusal));
    assert!(!stdout(&list).lines().any(|name| name == "sample"));
    fs::write(work.path("doc.md"), "core\n").unwrap();
    assert_eq!(success(&work.weavon(&["doc.md", "-t", "plain"])), "core\n");

    fs::write(&installed, &good).unwrap();
    success(&work.weavon(&["doc.sample", "-t", "plain"]));
    let mut index: serde_json::Value =
        serde_json::from_slice(&plugin_index(2, &[("sample", PackKind::Wasm, &good)])).unwrap();
    index["revoked_packs"] =
        serde_json::json!([weavon::revision::Sha256Digest::of(&good).to_string()]);
    work.keep(index.to_string().as_bytes(), &root());
    assert_refused(
        &work.weavon(&["doc.sample", "-t", "plain"]),
        "The index revokes the pack",
    );
}

#[test]
fn installed_plugins_without_a_trusted_root_key_never_run() {
    let work = sample("no-key");
    let run = |key: Option<&str>| {
        let mut command = work.command();
        command.args(["doc.sample", "-t", "plain"]);
        command.env("WEAVON_PACK_PATH", work.packs());
        if let Some(key) = key {
            command.env("WEAVON_PACK_ROOT_KEY", key);
        }
        command.output().unwrap()
    };
    assert_refused(
        &run(None),
        "This build trusts no root key for signed packs.",
    );
    assert_refused(&run(Some("")), "expected root public keys");
    let other = weavon::pack::SigningKey::from_seed([9; 32]);
    assert_refused(
        &run(Some(&other.public_key().to_string())),
        "does not pass the check.",
    );
    fs::remove_file(work.packs().join("index.signed")).unwrap();
    let key = root().public_key().to_string();
    assert_refused(
        &run(Some(&key)),
        "the folder has packs and no signed index.",
    );
}

#[test]
fn a_plugin_that_passes_a_limit_stops_the_conversion() {
    let endless = module(&[0x03, 0x40, 0x0c, 0, 0x0b, 0x41, 0], 1);
    let large = module(&[0x41, 0], 60_000);
    let status = module(&[0x41, 2], 1);
    let silent = module(&[0x41, 0], 1);
    for (case, module, message) in [
        (
            "fuel",
            endless,
            "The plugin sample: the plugin used all of its fuel",
        ),
        (
            "memory",
            large,
            "The plugin sample: the plugin memory reached its limit",
        ),
        (
            "status",
            status,
            "The plugin sample: the plugin returned status 2",
        ),
        (
            "invalid",
            MODULE.to_vec(),
            "The plugin sample: not a weavon-plugin-1 module",
        ),
        ("no-output", silent, ""),
    ] {
        let work = install(
            case,
            &[("sample", &plugin_pack("sample", DESCRIPTOR, &module))],
        );
        let output = work.weavon(&["--sandbox", "doc.sample", "-o", "out.html"]);
        assert!(!output.status.success(), "{case}");
        assert!(
            stderr(&output).contains(message),
            "{case}: {}",
            stderr(&output)
        );
        assert!(!work.path("out.html").exists(), "{case}");
    }
}

#[test]
fn a_plugin_gets_more_fuel_outside_the_sandbox() {
    let install = |case: &str, rounds: i64| {
        let pack = plugin_pack("sample", DESCRIPTOR, &busy_module(rounds));
        install(case, &[("sample", &pack)])
    };
    // 6 times the fuel of a WebAssembly filter, and 12 times the fuel of the
    // sandbox.
    let work = install("busy", 18_310);
    assert_eq!(
        success(&work.weavon(&["doc.sample", "-t", "markdown"])),
        "# Sample\n\nhello\n"
    );
    let stopped = "The plugin sample: the plugin used all of its fuel";
    assert_refused(
        &work.weavon(&["--sandbox", "doc.sample", "-t", "markdown"]),
        stopped,
    );

    let work = install("sandbox-fuel", 1_600);
    assert_refused(
        &work.weavon(&["--sandbox", "doc.sample", "-t", "markdown"]),
        stopped,
    );
    let work = install("sandbox-fit", 1_400);
    success(&work.weavon(&["--sandbox", "doc.sample", "-t", "markdown"]));
}

#[cfg(unix)]
#[test]
fn a_plugin_input_must_be_a_regular_file() {
    let work = sample("fifo");
    let fifo = work.path("pipe.sample");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    fs::create_dir(work.path("folder.sample")).unwrap();
    for (name, message) in [
        ("pipe.sample", "cannot read pipe.sample"),
        ("folder.sample", "directory"),
        ("missing.sample", "no such file"),
    ] {
        let output = work.weavon(&[name, "-t", "plain"]);
        assert!(!output.status.success(), "{name}");
        assert!(
            stderr(&output).contains(message),
            "{name}: {}",
            stderr(&output)
        );
    }
    std::os::unix::fs::symlink(work.path("doc.sample"), work.path("link.sample")).unwrap();
    success(&work.weavon(&["link.sample", "-t", "plain"]));
}

const MESSAGE: &str = "From: Ada <ada@example.org>\r\nTo: Grace <grace@example.org>\r\nSubject: Report\r\nDate: Tue, 01 Dec 2026 10:00:00 +0000\r\nMessage-ID: <1@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe report is ready.\r\n\r\n> When is the review?\r\n";

#[test]
#[ignore = "needs the wasm32 target, which the plugin-packs check of scripts/gate.py runs"]
fn the_mail_plugin_of_this_repository_reads_a_message() {
    let work = Work::new("conversion-mail");
    let plugins = concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/packs");
    let build = std::process::Command::new(env!("CARGO"))
        .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
        .args(["-p", "weavon-plugin-mail", "--manifest-path"])
        .arg(format!("{plugins}/Cargo.toml"))
        .arg("--target-dir")
        .arg(work.path("target"))
        .status()
        .unwrap();
    assert!(build.success());
    let module = work.path("target/wasm32-unknown-unknown/release/mail.wasm");
    let mail = pack_of(
        "mail",
        PackKind::Wasm,
        None,
        &[
            (
                "plugin.json",
                &fs::read(format!("{plugins}/mail/plugin.json")).unwrap(),
            ),
            ("mail.wasm", &fs::read(module).unwrap()),
        ],
    );
    work.serve(1, &[("mail", PackKind::Wasm, &mail)]);
    let install = work.weavon(&["setup", "plugin", "mail", "--from", "from"]);
    assert!(install.status.success(), "{}", stderr(&install));
    fs::write(work.path("report.eml"), MESSAGE).unwrap();
    let names = formats(&work, &[]);
    for name in ["eml", "mbox", "msg", "tnef"] {
        assert!(names.iter().any(|known| known == name), "{name}");
    }
    let markdown = success(&work.weavon(&["report.eml", "-t", "markdown", "-s"]));
    for part in [
        "title: Report",
        "Ada",
        "The report is ready.",
        "> When is the review?",
    ] {
        assert!(markdown.contains(part), "{part}: {markdown}");
    }
}

fn renamed(format: &str, extension: &str) -> String {
    DESCRIPTOR
        .replace("\"name\":\"sample\"", &format!("\"name\":\"{format}\""))
        .replace("[\"sample\"]", &format!("[\"{extension}\"]"))
}

fn fallback_input(work: &Work) {
    fs::write(work.path("note.log"), "*plain*\n").unwrap();
}

#[test]
fn without_an_installed_pack_an_unknown_format_needs_no_root_key() {
    let work = Work::new("conversion-no-packs");
    fallback_input(&work);
    fs::create_dir(work.path("empty")).unwrap();
    fs::create_dir(work.path("other-files")).unwrap();
    fs::write(work.path("other-files/readme.txt"), b"x").unwrap();
    for folder in ["missing", "empty", "other-files"] {
        let run = |args: &[&str]| {
            let mut command = work.command();
            command
                .args(args)
                .env("WEAVON_PACK_PATH", work.path(folder));
            command.output().unwrap()
        };
        let converted = run(&["note.log", "-t", "html"]);
        assert_eq!(converted.status.code(), Some(0), "{}", stderr(&converted));
        assert_eq!(stdout(&converted), "<p><em>plain</em></p>\n", "{folder}");
        assert!(
            !stderr(&converted).contains("pack"),
            "{}",
            stderr(&converted)
        );
        let unknown = run(&["-f", "bogus", "note.log"]);
        assert_eq!(unknown.status.code(), Some(21), "{}", stderr(&unknown));
    }
}

#[test]
fn a_pack_folder_that_does_not_open_stops_only_an_explicit_format() {
    let work = Work::new("conversion-bad-folder");
    fallback_input(&work);
    fs::write(work.path("file"), b"x").unwrap();
    #[cfg(unix)]
    {
        fs::create_dir(work.path("real")).unwrap();
        std::os::unix::fs::symlink(work.path("real"), work.path("link")).unwrap();
    }
    let folders: &[&str] = if cfg!(unix) {
        &["file", "link"]
    } else {
        &["file"]
    };
    for &folder in folders {
        let shown = work.path(folder).display().to_string();
        let run = |args: &[&str]| {
            let mut command = work.command();
            command.args(args).env("WEAVON_PACK_PATH", &shown);
            command.output().unwrap()
        };
        let converted = run(&["note.log", "-t", "html"]);
        assert_eq!(converted.status.code(), Some(0), "{}", stderr(&converted));
        assert_eq!(stdout(&converted), "<p><em>plain</em></p>\n", "{folder}");
        assert!(
            stderr(&converted).contains(&shown),
            "{}",
            stderr(&converted)
        );
        assert_refused(&run(&["-f", "bogus", "note.log"]), &shown);
    }
}

#[test]
fn a_refused_pack_gives_a_warning_to_a_file_that_it_does_not_read() {
    let sample = plugin_pack("sample", DESCRIPTOR, &sample_module());
    let other = plugin_pack("other", &renamed("other", "otherext"), &sample_module());
    let work = install("unrelated", &[("other", &other), ("sample", &sample)]);
    fallback_input(&work);
    fs::write(work.path("note.otherext"), "other").unwrap();
    success(&work.weavon(&["note.otherext", "-t", "plain"]));
    let unknown = work.weavon(&["-f", "bogus", "note.log"]);
    assert_eq!(unknown.status.code(), Some(21), "{}", stderr(&unknown));

    change_last_byte(&work.packs().join("sample.wvpk"));
    let refusal = format!(
        "Weavon refuses the installed pack {}.",
        work.packs().join("sample.wvpk").display()
    );
    for (args, expected) in [
        (&["note.log"][..], "*plain*\n"),
        (&["note.otherext"], "# Sample\n\nother\n"),
        (&["-f", "other", "doc.bin"], "# Sample\n\nbinary\n"),
    ] {
        let output = work.weavon(&[args, &["-t", "markdown"]].concat());
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        assert_eq!(stdout(&output), expected, "{args:?}");
        assert_eq!(
            stderr(&output).matches(&refusal).count(),
            1,
            "{args:?}: {}",
            stderr(&output)
        );
    }
    for args in [
        &["-f", "bogus", "note.log"][..],
        &["-f", "sample", "note.log"],
        &["doc.sample"],
        &["note.log", "doc.SAMPLE"],
    ] {
        assert_refused(&work.weavon(args), &refusal);
    }

    let mut command = work.command();
    command
        .args(["note.log", "-t", "html"])
        .env("WEAVON_PACK_PATH", work.packs());
    let no_key = command.output().unwrap();
    assert_eq!(stdout(&no_key), "<p><em>plain</em></p>\n");
    assert!(
        stderr(&no_key).contains("This build trusts no root key for signed packs."),
        "{}",
        stderr(&no_key)
    );
}

#[test]
fn a_damaged_pack_stops_the_file_extension_of_its_name() {
    let work = sample("damaged");
    fallback_input(&work);
    fs::write(work.packs().join("sample.wvpk"), b"not a pack").unwrap();
    assert_refused(
        &work.weavon(&["doc.sample", "-t", "plain"]),
        "Weavon refuses the installed pack",
    );
    let output = work.weavon(&["note.log", "-t", "html"]);
    assert_eq!(stdout(&output), "<p><em>plain</em></p>\n");
    assert!(stderr(&output).contains("Weavon refuses the installed pack"));
}

#[test]
fn a_plugin_format_matches_as_a_built_in_format_does() {
    let work = install(
        "spec",
        &[
            (
                "sample",
                &plugin_pack("sample", DESCRIPTOR, &sample_module()),
            ),
            (
                "hyphen",
                &plugin_pack("hyphen", &renamed("sam-ple", "sam"), &sample_module()),
            ),
            (
                "markdown",
                &plugin_pack("markdown", &renamed("markdown", "mdx2"), &sample_module()),
            ),
        ],
    );
    for format in [
        "SAMPLE",
        "Sample",
        "sample+smart",
        "SAMPLE-smart+footnotes",
        "sam-ple",
        "Sam-Ple+smart",
    ] {
        let output = work.weavon(&["-f", format, "doc.bin", "-t", "markdown"]);
        assert_eq!(success(&output), "# Sample\n\nbinary\n", "{format}");
    }
    fs::write(work.path("doc.md"), "*core*\n").unwrap();
    for format in ["MARKDOWN", "markdown-smart"] {
        let output = work.weavon(&["-f", format, "doc.md", "-t", "html"]);
        assert_eq!(success(&output), "<p><em>core</em></p>\n", "{format}");
    }
    let unknown = work.weavon(&["-f", "samples", "doc.bin"]);
    assert_eq!(unknown.status.code(), Some(21), "{}", stderr(&unknown));
}

#[test]
fn the_first_of_two_plugins_with_one_format_reads_and_a_warning_names_both() {
    let first = sample_module();
    let at = first.windows(6).position(|part| part == b"Sample").unwrap();
    let second = [&first[..at], b"Second", &first[at + 6..]].concat();
    let work = install(
        "two",
        &[
            ("zeta", &plugin_pack("zeta", DESCRIPTOR, &second)),
            ("alpha", &plugin_pack("alpha", DESCRIPTOR, &first)),
        ],
    );
    for args in [&["doc.sample"][..], &["-f", "sample", "doc.sample"]] {
        let output = work.weavon(&[args, &["-t", "markdown"]].concat());
        assert_eq!(stdout(&output), "# Sample\n\nhello\n", "{args:?}");
        let text = stderr(&output);
        assert!(
            text.contains("[WARNING]") && text.contains("alpha") && text.contains("zeta"),
            "{args:?}: {text}"
        );
    }
    let names = formats(&work, &[]);
    assert_eq!(names.iter().filter(|name| *name == "sample").count(), 1);
    work.weavon(&["setup", "plugin", "alpha", "--undo"]);
    let left = success(&work.weavon(&["doc.sample", "-t", "markdown"]));
    assert_eq!(left, "# Second\n\nhello\n");
}
