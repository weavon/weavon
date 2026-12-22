use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_sdk::run_on_bytes;

use super::fixtures::{complete_files, damage};

#[test]
fn damaged_files_end_with_their_status() {
    for (name, input, status) in damage::cases() {
        let run = run_on_bytes(crate::run, &input);
        assert_eq!(run.status, status, "{name}");
        if status == 0 {
            canonical_outline(&run.output);
        }
    }
}

#[test]
fn each_start_of_a_file_ends_with_a_status() {
    for (name, file) in complete_files() {
        for len in 0..file.len() {
            let run = run_on_bytes(crate::run, &file[..len]);
            assert!(
                (0..=6).contains(&run.status),
                "{name} {len}: {}",
                run.status
            );
        }
    }
}

#[test]
fn changed_files_end_with_a_status_and_canonical_output() {
    for (name, input) in damage::changed_files(300) {
        let run = run_on_bytes(crate::run, &input);
        assert!((0..=6).contains(&run.status), "{name}: {}", run.status);
        if run.status == 0 {
            canonical_outline(&run.output);
        }
    }
}
