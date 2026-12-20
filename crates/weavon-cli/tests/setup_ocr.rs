//! Tests of the OCR pack install of `weavon setup`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;

use std::fs;
use std::path::{Path, PathBuf};

use weavon::pack::PackKind;

use packs::*;

const PROGRAM: &str = if cfg!(windows) {
    "bin/weavon-ocr.exe"
} else {
    "bin/weavon-ocr"
};
const SCRIPT: &[u8] = b"#!/bin/sh\necho \"ocr of $2\"\n";
const INSTALLS: [&[&str]; 2] = [
    &["setup", "ocr", "--from", "from"],
    &["setup", "--models", "ocr", "--from", "from"],
];

fn target(arch: &str) -> String {
    let system = if cfg!(target_os = "macos") {
        "apple-darwin"
    } else if cfg!(windows) {
        "pc-windows-msvc"
    } else {
        "unknown-linux-gnu"
    };
    format!("{arch}-{system}")
}

fn ocr_pack(name: &str, target: &str) -> Vec<u8> {
    pack_of(
        name,
        PackKind::Executable,
        Some(target),
        &[
            (PROGRAM, SCRIPT),
            ("ocr.json", b"{}"),
            ("models/det.onnx", b"model"),
        ],
    )
}

fn serve(case: &str, name: &str, bytes: &[u8]) -> Work {
    let work = Work::new(&format!("ocr-{case}"));
    work.serve(1, &[(name, PackKind::Executable, bytes)]);
    work
}

fn unpacked(work: &Work) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(work.packs())
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    folders.retain(|path| path.is_dir());
    folders
}

fn ocr_status(work: &Work) -> String {
    let output = work.weavon(&["setup"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let (_, rest) = text.split_once("\nPlugins and OCR\n").unwrap();
    rest.split("\n\n").next().unwrap().to_owned()
}

#[test]
fn each_spelling_installs_reports_and_removes_the_ocr_pack() {
    let work = serve(
        "install",
        "ocr",
        &ocr_pack("ocr", &target(std::env::consts::ARCH)),
    );
    let not_installed =
        "  Plugins       weavon setup plugin list\n  Install OCR   weavon setup ocr";
    assert_eq!(ocr_status(&work), not_installed);
    for install in INSTALLS {
        for state in ["installed", "already installed"] {
            let output = work.weavon(install);
            assert!(output.status.success(), "{}", stderr(&output));
            assert_eq!(
                stdout(&output),
                format!(
                    "OCR pack folder: {}\n  ocr                      1.0.0        [{state}]\n",
                    work.packs().display()
                )
            );
        }
        let folders = unpacked(&work);
        let [folder] = folders.as_slice() else {
            panic!("{folders:?}");
        };
        let program = folder.join(PROGRAM);
        assert_eq!(fs::read(&program).unwrap(), SCRIPT);
        assert_eq!(fs::read(folder.join("models/det.onnx")).unwrap(), b"model");
        assert!(folder.join("manifest.json").is_file());
        assert!(ocr_status(&work).ends_with(&format!(
            "  OCR           {} --pack {}",
            program.display(),
            folder.display()
        )));
        #[cfg(unix)]
        {
            let run = std::process::Command::new(&program)
                .args([Path::new("--pack"), folder])
                .output()
                .unwrap();
            assert_eq!(stdout(&run), format!("ocr of {}\n", folder.display()));
        }

        let undo = [&install[..install.len() - 2], &["--undo"]].concat();
        assert!(stdout(&work.weavon(&undo)).contains("[removed]"));
        assert!(stdout(&work.weavon(&undo)).contains("No OCR pack is installed."));
        assert_eq!(work.stored(), ["index.signed"]);
        assert_eq!(ocr_status(&work), not_installed);
    }
}

#[test]
fn the_pack_with_the_target_of_this_computer_in_its_name_installs() {
    let (here, other) = (target(std::env::consts::ARCH), target("sparc64"));
    let (name, other_name) = (format!("ocr-{here}"), format!("ocr-{other}"));
    let work = Work::new("ocr-targets");
    work.serve(
        1,
        &[
            (
                &other_name,
                PackKind::Executable,
                &ocr_pack(&other_name, &other),
            ),
            (&name, PackKind::Executable, &ocr_pack(&name, &here)),
        ],
    );
    assert!(stdout(&work.weavon(INSTALLS[0])).contains(&name));
    assert!(work.packs().join(format!("{name}.wvpk")).is_file());
}

#[test]
fn a_wrong_target_signature_or_content_installs_nothing() {
    let here = target(std::env::consts::ARCH);
    let mut unsigned = ocr_pack("ocr", &here);
    let key_id = unsigned
        .windows(8)
        .position(|part| part == KEY_ID.as_bytes())
        .unwrap();
    let signature = key_id
        + unsigned[key_id..]
            .iter()
            .position(|byte| *byte > 127)
            .unwrap();
    unsigned[signature] ^= 1;
    let files = |files: &[(&str, &[u8])]| pack_of("ocr", PackKind::Executable, Some(&here), files);
    for (case, bytes, message) in [
        (
            "target",
            ocr_pack("ocr", &target("sparc64")),
            "does not run on",
        ),
        (
            "system",
            ocr_pack("ocr", &format!("{}-sun-solaris", std::env::consts::ARCH)),
            "does not run on",
        ),
        ("signature", unsigned, "The signature is not valid."),
        (
            "config",
            files(&[(PROGRAM, SCRIPT)]),
            "The pack has no file ocr.json.",
        ),
        (
            "program",
            files(&[("ocr.json", b"{}")]),
            "The pack has no file bin/weavon-ocr",
        ),
    ] {
        for install in INSTALLS {
            let work = serve(case, "ocr", &bytes);
            assert_refused(&work.weavon(install), message);
            assert_eq!(work.stored(), ["index.signed"], "{case}");
        }
    }
    let work = serve("plugins-only", "alpha", &pack("alpha", PackKind::Wasm));
    assert_refused(
        &work.weavon(INSTALLS[0]),
        "the index has no OCR pack for this computer",
    );
}

#[test]
fn a_changed_installed_file_is_refused_until_the_next_install() {
    let work = serve(
        "changed",
        "ocr",
        &ocr_pack("ocr", &target(std::env::consts::ARCH)),
    );
    assert!(work.weavon(INSTALLS[0]).status.success());
    let folder = unpacked(&work).remove(0);
    for changed in [
        folder.join(PROGRAM),
        folder.join("manifest.json"),
        work.packs().join("ocr.wvpk"),
    ] {
        assert!(ocr_status(&work).contains(" --pack "));
        change_last_byte(&changed);
        let status = ocr_status(&work);
        assert!(
            status.contains("OCR refused"),
            "{}: {status}",
            changed.display()
        );
        assert!(work.weavon(INSTALLS[0]).status.success());
    }
    assert!(ocr_status(&work).contains(" --pack "));
    assert_eq!(unpacked(&work), [folder]);
}
