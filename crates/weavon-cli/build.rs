//! Platform linker flags and BWT-packed cold texts for the `weavon` CLI binary.

use std::io;
use std::path::PathBuf;
use weavon_buildutil::bwt_compress;

fn pack_cold_texts() -> io::Result<()> {
    println!("cargo:rerun-if-changed=cold_texts.txt");
    let manifest = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        std::env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let text = std::fs::read_to_string(manifest.join("cold_texts.txt"))?.replace("\r\n", "\n");
    std::fs::write(out_dir.join("cli_cold.bwt"), bwt_compress(text.as_bytes())?)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=link/elf-no-eh-frame.ld");
    println!("cargo:rerun-if-env-changed=WEAVON_DIST_LINK");
    pack_cold_texts()?;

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
        let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?;
        let script = PathBuf::from(manifest_dir)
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
