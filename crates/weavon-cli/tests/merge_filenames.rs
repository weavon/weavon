#![doc = "Merge must reject invalid filenames before it creates the output directory."]

use std::fs;
use std::process::Command;

#[test]
fn only_the_filename_template_can_add_directories() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("weavon-merge-names-{}", std::process::id()));
    fs::create_dir(&dir)?;
    fs::write(dir.join("letter.md"), "Hello {{name}}\n")?;
    let merge = |field: &str, pattern: &str| {
        fs::write(dir.join("data.csv"), format!("name\n{field}\n"))?;
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&dir)
            .args([
                "merge",
                "letter.md",
                "--data",
                "data.csv",
                "--output-dir",
                "out",
                "--filename",
                pattern,
            ])
            .output()
    };
    for field in ["a/b", "a\\b", "=cmd|' /C calc'!A0", "a/../b"] {
        for pattern in ["{{name}}.html", "{{{name}}}.html"] {
            let output = merge(field, pattern)?;
            assert!(!output.status.success(), "{field} produced an output file");
            assert!(!dir.join("out").exists());
        }
    }
    for field in ["CONIN$", "CONOUT$", "foo..tar.gz", "foo .tar.gz"] {
        let output = merge(field, "{{name}}")?;
        assert_eq!(output.status.code(), Some(6), "{field}");
        assert!(!dir.join("out").exists());
    }
    let output = merge("A/B", "reports/{{name | slug}}.html")?;
    assert!(output.status.success(), "{output:?}");
    assert!(fs::read_to_string(dir.join("out/reports/a-b.html"))?.contains("A/B"));
    fs::remove_dir_all(dir)
}
