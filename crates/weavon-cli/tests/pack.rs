//! Pack diagnostics with an isolated, initially empty installation.
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;

use packs::{Work, root, stderr, stdout};

#[test]
fn doctor_and_list_never_install_or_guess_a_trust_root() {
    let work = Work::new("empty-store");
    let key = root().public_key().to_string();
    for args in [["doctor", "pack"], ["pack", "list"]] {
        for trust in [None, Some("malformed"), Some(key.as_str())] {
            let mut cmd = work.command();
            cmd.env_clear()
                .env("HOME", &work.0)
                .env("WEAVON_PACK_PATH", work.packs());
            if let Some(trust) = trust {
                cmd.env("WEAVON_PACK_ROOT_KEY", trust);
            }
            let output = cmd.args(args).output().unwrap();
            if trust == Some(key.as_str()) {
                assert!(output.status.success(), "{}", stderr(&output));
                assert_eq!(stdout(&output).is_empty(), args[0] == "pack");
            } else {
                assert_eq!(output.status.code(), Some(4));
                assert!(output.stdout.is_empty());
                assert!(stderr(&output).contains("E_PACK_ROOT_MISSING"));
                assert!(!stderr(&output).contains("Fix:"));
                if args[0] == "doctor" {
                    assert!(stderr(&output).contains("WEAVON_PACK_ROOT_KEY"));
                }
            }
            assert!(!work.packs().join("index.signed").exists());
        }
    }
}

#[test]
fn no_implicit_download_or_fallback_to_an_unsigned_program() {
    let work = Work::new("untrusted-program");
    std::fs::write(work.path("weavon-press"), b"unsigned").unwrap();
    let result = work
        .command()
        .env("WEAVON_PACK_ROOT_KEY", root().public_key().to_string())
        .env("WEAVON_PACK_PATH", work.packs())
        .env("PATH", &work.0)
        .args(["pack", "verify", "press"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(4));
    assert!(result.stdout.is_empty());
    assert!(stderr(&result).contains("weavon pack install press"));
}
