//! Platform linker flags, and the LZMA-packed cold texts, messages and licence table of the `weavon` CLI binary.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use weavon_buildutil::lzma_compress;

fn read_cold_texts(manifest: &Path) -> io::Result<String> {
    println!("cargo:rerun-if-changed=cold_texts.txt");
    Ok(std::fs::read_to_string(manifest.join("cold_texts.txt"))?.replace("\r\n", "\n"))
}

const MESSAGE_MACROS: [&str; 8] = [
    "text_id!(",
    "cold!(",
    "say!(",
    "opt_err!(",
    "app_err!(",
    "parse_err!(",
    "io_err!(",
    "pdf_err!(",
];

fn collect_messages(path: &Path, texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            collect_messages(&entry?.path(), texts)?;
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let source = std::fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in MESSAGE_MACROS {
            for (at, _) in source.match_indices(name) {
                if let Some(literal) = source[at + name.len()..].trim_start().strip_prefix('"') {
                    texts.insert(string_value(literal).ok_or_else(|| {
                        io::Error::other(format!("{}: bad text after {name}", path.display()))
                    })?);
                }
            }
        }
    }
    Ok(())
}

fn string_value(literal: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = literal.chars();
    loop {
        match rest.next()? {
            '"' => return Some(value),
            '\\' => match rest.next()? {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'x' => {
                    let digits = [rest.next()?, rest.next()?].iter().collect::<String>();
                    value.push(char::from(u8::from_str_radix(&digits, 16).ok()?));
                }
                '\n' => rest = rest.as_str().trim_start().chars(),
                same @ ('"' | '\\' | '\'') => value.push(same),
                _ => return None,
            },
            same => value.push(same),
        }
    }
}

fn collect_and_write_messages(manifest: &Path, out_dir: &Path) -> io::Result<String> {
    println!("cargo:rerun-if-changed=src");
    let mut texts = BTreeSet::new();
    collect_messages(&manifest.join("src"), &mut texts)?;
    let texts: Vec<String> = texts.into_iter().collect();
    std::fs::write(out_dir.join("messages.rs"), format!("&{texts:?}"))?;
    Ok(texts.join("\u{c}"))
}

fn read_licenses(manifest: &Path) -> io::Result<String> {
    println!("cargo:rerun-if-changed=licenses.tsv");
    let target = std::env::var("TARGET").map_err(io::Error::other)?;
    let table = std::fs::read_to_string(manifest.join("licenses.tsv"))?.replace("\r\n", "\n");
    let mut lines = table.lines();
    let release_target = lines
        .next()
        .and_then(|line| line.strip_prefix("targets\t"))
        .ok_or_else(|| io::Error::other("licenses.tsv does not start with the targets line"))?
        .split(',')
        .any(|name| name == target);
    let mut rows = String::new();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        let [kind, name, version, licence, targets] = fields[..] else {
            return Err(io::Error::other(format!("licenses.tsv: bad line {line:?}")));
        };
        if !release_target || targets.is_empty() || targets.split(',').any(|name| name == target) {
            rows.push_str(&[kind, name, version, licence].join("\t"));
            rows.push('\n');
        }
    }
    Ok(rows)
}

fn pack_bundle(
    out_dir: &Path,
    complete: &str,
    local: &str,
    licenses: &str,
    messages: &str,
    commands: &str,
) -> io::Result<()> {
    let mut bundle = String::with_capacity(
        complete.len() + local.len() + licenses.len() + messages.len() + commands.len(),
    );
    bundle.push_str(complete);
    let complete_end = bundle.len();
    bundle.push_str(commands);
    let commands_end = bundle.len();
    bundle.push_str(local);
    let local_end = bundle.len();
    bundle.push_str(messages);
    let messages_end = bundle.len();
    bundle.push_str(licenses);
    let index = [
        format!("const COMPLETE_END: usize = {complete_end};"),
        format!("const COMMANDS_RANGE: std::ops::Range<usize> = {complete_end}..{commands_end};"),
        format!("const LOCAL_RANGE: std::ops::Range<usize> = {commands_end}..{local_end};"),
        format!("const MESSAGES_RANGE: std::ops::Range<usize> = {local_end}..{messages_end};"),
        format!("const LICENSES_START: usize = {messages_end};"),
    ]
    .join("\n");
    std::fs::write(out_dir.join("cli_bundle.rs"), index)?;
    std::fs::write(
        out_dir.join("cli_bundle.lzma"),
        lzma_compress(bundle.as_bytes())?,
    )
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=link/elf-no-eh-frame.ld");
    println!("cargo:rerun-if-env-changed=WEAVON_DIST_LINK");
    let manifest = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        std::env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let topics = weavon_buildutil::cli_spec::generate(&out_dir)?;
    let local = read_cold_texts(&manifest)?;
    let messages = collect_and_write_messages(&manifest, &out_dir)?;
    let licenses = read_licenses(&manifest)?;
    pack_bundle(
        &out_dir,
        &topics.complete,
        &local,
        &licenses,
        &messages,
        &topics.commands,
    )?;

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let dist_link = std::env::var("WEAVON_DIST_LINK")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    if target_os == "macos" {
        // Drop unused system dylibs (such as libiconv.2.dylib) to cut cold-start cost.
        println!("cargo:rustc-link-arg-bin=weavon=-Wl,-dead_strip_dylibs");
        if std::env::var("CARGO_CFG_DEBUG_ASSERTIONS").is_err() {
            // Release/dist binaries strip symbols; omit the 59 KB LC_FUNCTION_STARTS
            // table generated for LLVM's AArch64 machine-outlined stubs.
            println!("cargo:rustc-link-arg-bin=weavon=-Wl,-no_function_starts");
        }
    } else if target_os == "linux" && dist_link {
        let script = manifest
            .join("link")
            .join("elf-no-eh-frame.ld")
            .canonicalize()?;
        let script = script
            .to_str()
            .ok_or_else(|| io::Error::other("link/elf-no-eh-frame.ld path is not valid UTF-8"))?;
        // With panic = "abort" and lld (opted in via WEAVON_DIST_LINK=1 in
        // release CI; Cargo always reports CARGO_CFG_PANIC=unwind to build.rs),
        // Linux dist binaries do not unwind through ELF .eh_frame tables;
        // discarding them alongside ICF saves ~1.5-2.0 MB. Pass the script via
        // -Xlinker so commas in checkout paths do not split the argument.
        println!("cargo:rustc-link-arg-bin=weavon=-Wl,--icf=all");
        println!("cargo:rustc-link-arg-bin=weavon=-Wl,-O2");
        println!("cargo:rustc-link-arg-bin=weavon=-Wl,--no-eh-frame-hdr");
        println!("cargo:rustc-link-arg-bin=weavon=-Xlinker");
        println!("cargo:rustc-link-arg-bin=weavon={script}");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("musl") {
            // DT_RELR is supported by musl 1.2+; omit for gnu to keep glibc 2.35 compatibility.
            println!("cargo:rustc-link-arg-bin=weavon=-Wl,-z,pack-relative-relocs");
        }
    }

    Ok(())
}
