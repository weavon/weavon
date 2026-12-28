//! Tests of the font that `weavon pdf stamp` and `weavon pdf fill --flatten`
//! choose for text that Arimo cannot show. A font pack of
//! `weavon setup --fonts` comes first, then an installed system font.

#![cfg(feature = "pdf-edit")]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const CJK_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../conformance/fixtures/fonts/weavon-test-cjk.otf"
);

#[cfg(target_os = "macos")]
const USER_FONTS: &str = "home/Library/Fonts";
#[cfg(windows)]
const USER_FONTS: &str = "local/Microsoft/Windows/Fonts";
#[cfg(not(any(target_os = "macos", windows)))]
const USER_FONTS: &str = "data/fonts";

#[derive(Clone, Copy, Debug)]
enum Fonts {
    Pack,
    System,
}

struct Work(PathBuf);

impl Work {
    fn new(name: &str, fonts: Fonts) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-pdf-fonts-{name}-{fonts:?}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let folder = match fonts {
            Fonts::Pack => "data/pandoc/fonts",
            Fonts::System => USER_FONTS,
        };
        fs::create_dir_all(dir.join(folder)).unwrap();
        fs::copy(CJK_FONT, dir.join(folder).join("Kosugi-Regular.ttf")).unwrap();
        let work = Self(dir);
        fs::write(work.0.join("page.md"), "# Notice\n\nBody text.\n").unwrap();
        work.ok(fonts, &["page.md", "-o", "page.pdf"]);
        fs::write(work.0.join("form.pdf"), form_pdf()).unwrap();
        work
    }

    fn run(&self, fonts: Fonts, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env("HOME", self.0.join("home"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("LOCALAPPDATA", self.0.join("local"))
            .env("WEAVON_FONT_CACHE", self.0.join("font-index.bin"));
        match fonts {
            Fonts::Pack => command.env("WEAVON_NO_SYSTEM_FONTS", "1"),
            Fonts::System => command.env_remove("WEAVON_NO_SYSTEM_FONTS"),
        };
        command.args(args).output().unwrap()
    }

    fn ok(&self, fonts: Fonts, args: &[&str]) -> String {
        let result = self.run(fonts, args);
        assert!(
            result.status.success(),
            "{fonts:?} {args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    fn shows(&self, fonts: Fonts, file: &str, text: &str) {
        let result = self.run(fonts, &["pdf", "verify-redaction", file, "--term", text]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("Term 1 remains in the text of page 1."),
            "{fonts:?} {text} is not in {file}: {stderr}"
        );
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn form_pdf() -> Vec<u8> {
    let objects = [
        "<</Type /Catalog /Pages 2 0 R /AcroForm <</Fields [5 0 R] /DA (/Helv 0 Tf 0 g) /DR <</Font <</Helv 6 0 R>>>>>>>>",
        "<</Type /Pages /Kids [3 0 R] /Count 1>>",
        "<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [5 0 R]>>",
        "<</Length 0>>\nstream\n\nendstream",
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [72 700 272 720] /DA (/Helv 12 Tf 0 g) /P 3 0 R>>",
        "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>",
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (num, body) in (1..).zip(objects) {
        offsets.push(out.len());
        out.extend(format!("{num} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<</Size {} /Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[test]
fn stamp_draws_cjk_text_in_a_font_pack_or_a_system_font() {
    for fonts in [Fonts::Pack, Fonts::System] {
        let work = Work::new("stamp", fonts);
        let args = [
            "pdf", "stamp", "page.pdf", "--text", "中文", "-o", "out.pdf",
        ];
        work.ok(fonts, &args);
        work.shows(fonts, "out.pdf", "中文");
    }
}

#[test]
fn fill_flatten_draws_cjk_text_in_a_font_pack_or_a_system_font() {
    for fonts in [Fonts::Pack, Fonts::System] {
        let work = Work::new("fill", fonts);
        let args = [
            "pdf",
            "fill",
            "form.pdf",
            "--set",
            "name=日本語",
            "--flatten",
            "-o",
            "flat.pdf",
        ];
        work.ok(fonts, &args);
        assert_eq!(
            work.ok(fonts, &["pdf", "forms", "flat.pdf"]),
            "The file has no form fields.\n"
        );
        work.shows(fonts, "flat.pdf", "日本語");
    }
}
