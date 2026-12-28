//! The font files for the tests that need real fonts.

use std::path::{Path, PathBuf};

const FONT_FOLDERS: [&str; 6] = [
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/fixtures/fonts"
    ),
    "/System/Library/Fonts",
    "/Library/Fonts",
    "/usr/share/fonts",
    "/usr/local/share/fonts",
    "C:\\Windows\\Fonts",
];

pub(crate) fn font_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for folder in FONT_FOLDERS {
        add_fonts(Path::new(folder), &mut files);
    }
    if let Some(folder) = std::env::var_os("WEAVON_TEST_FONTS") {
        add_fonts(Path::new(&folder), &mut files);
    }
    files.sort();
    files
}

fn add_fonts(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            add_fonts(&path, out);
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            )
        }) {
            out.push(path);
        }
    }
}
