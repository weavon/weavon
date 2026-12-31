//! Tests for the missing-glyph warning of the embedded PDF engine on
//! standard error, and for `weavon setup --fonts` with `--from` and a proxy.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const CJK: &str =
    "# 테스트\n\n안녕하세요 한글 테스트\n\n日本語テスト\n\n中文测试，文档转换器，欢迎使用\n";

/// A private folder that `Drop` removes.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        Self::under(&std::env::temp_dir(), name)
    }

    fn under(base: &Path, name: &str) -> Self {
        let root = base.join(format!(
            "weavon-pdf-diagnostics-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("cjk.md"), CJK).unwrap();
        Fixture(root)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Converts `cjk.md` to an embedded PDF with an empty data folder, so
    /// that no font pack loads and no installed system font changes the
    /// result.
    fn convert(&self, extra: &[&str]) -> Output {
        self.convert_with(extra, false)
    }

    /// Converts `cjk.md`; `system_fonts` permits the system font discovery.
    fn convert_with(&self, extra: &[&str], system_fonts: bool) -> Output {
        let mut command = Command::new(WEAVON);
        command
            .current_dir(&self.0)
            .args(["cjk.md", "--pdf-engine=embedded", "-o", "out.pdf"])
            .arg("--data-dir")
            .arg(self.path("data"))
            .args(extra)
            .env_remove("XDG_DATA_HOME");
        if system_fonts {
            command.env_remove("WEAVON_NO_SYSTEM_FONTS");
        } else {
            command.env("WEAVON_NO_SYSTEM_FONTS", "1");
        }
        command.output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn setup(args: &[&str]) -> Output {
    Command::new(WEAVON)
        .arg("setup")
        .args(args)
        .env_remove("WEAVON_OFFLINE")
        .output()
        .unwrap()
}

fn is_pdf(path: &Path) -> bool {
    fs::read(path).is_ok_and(|bytes| bytes.starts_with(b"%PDF-"))
}

#[test]
fn missing_script_glyphs_stop_native_pdf_before_publication() {
    let fixture = Fixture::new("scripts");
    fs::write(fixture.path("cjk.md"), "中 あ م").unwrap();
    for args in [&[][..], &["--quiet"], &["--diagnostics=json"]] {
        let output = fixture.convert(args);
        let text = stderr(&output);
        assert!(!output.status.success(), "unexpected PDF success: {text}");
        assert!(!fixture.path("out.pdf").exists());
        for detail in [
            "U+4E2D",
            "U+3042",
            "U+0645",
            "pdf-font",
            "--allow-missing-glyphs",
        ] {
            assert!(text.contains(detail), "{text}");
        }
    }
}

#[test]
fn missing_cjk_glyphs_warn_on_stderr_in_a_preview() {
    let fixture = Fixture::new("default");
    let output = fixture.convert(&["--allow-missing-glyphs"]);
    let text = stderr(&output);
    assert!(output.status.success(), "{text}");
    assert!(is_pdf(&fixture.path("out.pdf")));
    assert!(text.contains("W_PDF_GLYPH_MISSING"), "{text}");
    assert!(text.contains("Korean (Hangul)"), "{text}");
    assert!(text.contains("U+C548"), "{text}");
    assert!(text.contains("Chinese/Japanese (CJK)"), "{text}");
    assert!(text.contains("weavon setup --fonts cjk"), "{text}");
    assert!(text.contains("--pdf-engine=lualatex"), "{text}");
    // Each script has one warning.
    assert_eq!(text.matches("Korean (Hangul)").count(), 1, "{text}");
}

#[test]
fn quiet_silences_the_missing_glyph_warning() {
    let fixture = Fixture::new("quiet");
    let output = fixture.convert(&["--allow-missing-glyphs", "--quiet"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(is_pdf(&fixture.path("out.pdf")));
    assert_eq!(stderr(&output), "");
}

#[test]
fn json_diagnostics_have_no_human_text() {
    let fixture = Fixture::new("json");
    let output = fixture.convert(&["--allow-missing-glyphs", "--diagnostics=json"]);
    let text = stderr(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.trim_start().starts_with('['), "{text}");
    assert!(text.trim_end().ends_with(']'), "{text}");
    assert!(!text.contains("warning[W_PDF_GLYPH_MISSING]"), "{text}");
    assert!(!text.contains("= help:"), "{text}");
    assert!(text.contains("\"code\":\"W_PDF_GLYPH_MISSING\""), "{text}");
    assert!(text.contains("weavon setup --fonts cjk"), "{text}");
    // The JSON array comes one time.
    assert_eq!(text.matches("Korean (Hangul)").count(), 1, "{text}");
}

#[test]
fn fail_if_warnings_stops_at_a_missing_glyph_and_writes_no_pdf() {
    let fixture = Fixture::new("fail-if-warnings");
    let output = fixture.convert(&["--fail-if-warnings"]);
    let text = stderr(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("W_PDF_GLYPH_MISSING"), "{text}");
    assert!(!fixture.path("out.pdf").exists(), "{text}");
}

#[test]
fn quiet_fail_if_warnings_suppresses_warnings_for_both_buffered_and_streaming_output() {
    // Buffered path: embedded PDF with missing Korean/CJK glyphs.
    let fixture = Fixture::new("quiet-fail-warnings");
    let buffered = fixture.convert(&["--quiet", "--fail-if-warnings"]);
    let buffered_err = stderr(&buffered);
    assert!(!buffered.status.success(), "{buffered_err}");
    assert!(!fixture.path("out.pdf").exists(), "{buffered_err}");
    assert!(!buffered_err.contains("warning["), "{buffered_err}");
    assert!(
        !buffered_err.contains("W_PDF_GLYPH_MISSING"),
        "{buffered_err}"
    );

    // Streaming `-t json` path: unresolved cross-reference emits a structured warning.
    fs::write(fixture.path("xref.md"), "See @fig:missing.\n").unwrap();
    let streaming = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args([
            "xref.md",
            "-f",
            "markdown+x_crossref",
            "-t",
            "json",
            "-o",
            "out.json",
            "--quiet",
            "--fail-if-warnings",
        ])
        .output()
        .unwrap();
    let streaming_err = stderr(&streaming);
    assert!(!streaming.status.success(), "{streaming_err}");
    assert!(!fixture.path("out.json").exists(), "{streaming_err}");
    assert!(!streaming_err.contains("warning["), "{streaming_err}");
}

#[test]
fn ascii_text_gives_no_warning() {
    let fixture = Fixture::new("ascii");
    fs::write(fixture.path("cjk.md"), "# Title\n\nPlain text.\n").unwrap();
    let output = fixture.convert(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
}

#[test]
fn setup_fonts_from_refuses_a_corrupted_or_missing_file() {
    let fixture = Fixture::new("from-bad");
    let from = fixture.path("src");
    let dest = fixture.path("fonts");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join("NanumGothic-Regular.ttf"), b"corrupted font").unwrap();
    let output = setup(&[
        "--fonts",
        "korean",
        "--from",
        from.to_str().unwrap(),
        "--dir",
        dest.to_str().unwrap(),
    ]);
    let text = stderr(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("SHA-256 mismatch"), "{text}");
    assert!(!dest.join("NanumGothic-Regular.ttf").exists());
    assert_eq!(fs::read_dir(&dest).map(Iterator::count).unwrap_or(0), 0);

    let output = setup(&[
        "--fonts",
        "cjk",
        "--from",
        fixture.path("nowhere").to_str().unwrap(),
        "--dir",
        dest.to_str().unwrap(),
    ]);
    let text = stderr(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("does not exist"), "{text}");
    assert!(text.contains("Kosugi-Regular.ttf"), "{text}");
    assert!(
        text.contains("https://raw.githubusercontent.com/"),
        "{text}"
    );
}

#[test]
fn setup_from_works_only_with_fonts() {
    let output = setup(&["--as-pandoc", "--from", "x", "--dir", "y"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("--from works only with --fonts"));
}

#[test]
fn setup_fonts_list_shows_each_pack_and_the_cjk_group() {
    let fixture = Fixture::new("list");
    let output = setup(&[
        "--fonts",
        "list",
        "--dir",
        fixture.path("fonts").to_str().unwrap(),
    ]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", stderr(&output));
    for name in [
        "Kosugi-Regular.ttf",
        "ChocolateClassicalSans-Regular.ttf",
        "NanumGothic-Regular.ttf",
        "DroidNaskh-Regular.ttf",
        "STIXTwoMath-Regular.otf",
    ] {
        assert!(text.contains(name), "{text}");
    }
    assert!(
        text.contains("cjk       japanese, chinese, korean"),
        "{text}"
    );
    assert_eq!(text.matches("[not installed]").count(), 5, "{text}");
}

/// Accepts one connection on `listener` in 10 seconds, reads the request
/// head and answers `502 Bad Gateway`. Returns the request head.
fn answer_one_proxy_request(listener: &TcpListener) -> String {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) => {
                assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock, "{error}");
                if std::env::var_os("WEAVON_TIMING").is_some() {
                    assert!(Instant::now() < deadline, "no proxy request in 10 seconds");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut head = Vec::new();
    let mut buffer = [0u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => head.extend_from_slice(&buffer[..count]),
        }
    }
    let _ = stream
        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    String::from_utf8_lossy(&head).into_owned()
}

/// The download keeps the proxy of `HTTPS_PROXY`: a local proxy gets the
/// `CONNECT` request of the pinned host and answers `502 Bad Gateway`.
#[test]
fn setup_fonts_download_uses_https_proxy() {
    let curl_works = Command::new("curl")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !curl_works {
        eprintln!("skipped: curl is not available");
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let proxy = std::thread::spawn(move || answer_one_proxy_request(&listener));
    let fixture = Fixture::new("proxy");
    let dest = fixture.path("fonts");
    let output = Command::new(WEAVON)
        .args(["setup", "--fonts", "arabic", "--dir"])
        .arg(&dest)
        .env_remove("WEAVON_OFFLINE")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .env("HTTPS_PROXY", format!("http://127.0.0.1:{port}"))
        .output()
        .unwrap();
    let request = proxy.join().unwrap();
    let text = stderr(&output);
    assert!(
        request.starts_with("CONNECT raw.githubusercontent.com:443 "),
        "{request}"
    );
    assert!(!output.status.success(), "{text}");
    assert!(!text.contains("not a public address"), "{text}");
    assert!(
        text.contains("502") || text.to_ascii_lowercase().contains("proxy"),
        "{text}"
    );
    assert!(!dest.join("DroidNaskh-Regular.ttf").exists());
}

#[cfg(unix)]
#[test]
fn setup_fonts_from_refuses_a_fifo_without_waiting() {
    use nix::sys::stat::Mode;
    // `/tmp`, because the temporary folder can be on a file system without
    // FIFOs, for example exFAT.
    let fixture = Fixture::under(Path::new("/tmp"), "from-fifo");
    let from = fixture.path("src");
    fs::create_dir_all(&from).unwrap();
    nix::unistd::mkfifo(
        &from.join("NanumGothic-Regular.ttf"),
        Mode::S_IRUSR | Mode::S_IWUSR,
    )
    .unwrap();
    let mut child = Command::new(WEAVON)
        .args(["setup", "--fonts", "korean", "--from"])
        .arg(&from)
        .arg("--dir")
        .arg(fixture.path("fonts"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
        }
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                Instant::now() <= deadline,
                "weavon setup waited for the FIFO writer"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut text = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert!(!status.success(), "{text}");
    assert!(text.contains("not a regular file"), "{text}");
}

#[test]
fn setup_fonts_list_refuses_from() {
    let output = setup(&["--fonts", "list", "--from", "x"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("--from does not work with --fonts list"),
        "{}",
        stderr(&output)
    );
}

/// The code points of the synthetic font: Hangul syllables, Han
/// ideographs and a katakana letter.
const SYNTHETIC_CHARS: [char; 5] = ['\u{D55C}', '\u{AE00}', '\u{4E2D}', '\u{65E5}', '\u{30C6}'];

/// The PostScript name of the synthetic font.
const SYNTHETIC_NAME: &str = "WeavonTestCJK";

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

fn synthetic_cjk_font() -> Vec<u8> {
    synthetic_cjk_font_named(SYNTHETIC_NAME)
}

/// Builds a small valid TrueType font with a square glyph for each
/// character of [`SYNTHETIC_CHARS`]: the tables `head`, `hhea`, `maxp`,
/// `hmtx`, `loca`, `glyf`, `cmap` (format 12) and `name`.
fn synthetic_cjk_font_named(name: &str) -> Vec<u8> {
    let glyph_count = u16::try_from(SYNTHETIC_CHARS.len() + 1).unwrap();
    let square: Vec<u8> = {
        let mut glyph = Vec::new();
        for value in [1i16, 50, 0, 950, 800] {
            glyph.extend(value.to_be_bytes());
        }
        glyph.extend(be16(3)); // the end point of the one contour
        glyph.extend(be16(0)); // no instructions
        glyph.extend([1u8; 4]); // four on-curve points
        for dx in [50i16, 0, 900, 0] {
            glyph.extend(dx.to_be_bytes());
        }
        for dy in [0i16, 800, 0, -800] {
            glyph.extend(dy.to_be_bytes());
        }
        glyph
    };
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for _ in 0..glyph_count {
        loca.extend(u32::try_from(glyf.len()).unwrap().to_be_bytes());
        glyf.extend(&square);
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    loca.extend(u32::try_from(glyf.len()).unwrap().to_be_bytes());

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&be16(1000));
    head[36..38].copy_from_slice(&50i16.to_be_bytes());
    head[40..42].copy_from_slice(&950i16.to_be_bytes());
    head[42..44].copy_from_slice(&800i16.to_be_bytes());
    head[50..52].copy_from_slice(&be16(1));
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-120i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&be16(glyph_count));
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&be16(glyph_count));
    let mut hmtx = Vec::new();
    for _ in 0..glyph_count {
        hmtx.extend(be16(1000));
        hmtx.extend(be16(50));
    }

    // `cmap`: one (3,10) subtable of format 12, one group per character.
    let mut chars: Vec<(u32, u32)> = SYNTHETIC_CHARS
        .iter()
        .zip(1u32..)
        .map(|(c, glyph)| (u32::from(*c), glyph))
        .collect();
    chars.sort_unstable();
    let groups = u32::try_from(chars.len()).unwrap();
    let mut subtable = Vec::new();
    subtable.extend(be16(12));
    subtable.extend(be16(0));
    subtable.extend((16 + 12 * groups).to_be_bytes());
    subtable.extend(0u32.to_be_bytes());
    subtable.extend(groups.to_be_bytes());
    for (code, glyph) in &chars {
        subtable.extend(code.to_be_bytes());
        subtable.extend(code.to_be_bytes());
        subtable.extend(glyph.to_be_bytes());
    }
    let mut cmap = Vec::new();
    cmap.extend(be16(0));
    cmap.extend(be16(1));
    cmap.extend(be16(3));
    cmap.extend(be16(10));
    cmap.extend(12u32.to_be_bytes());
    cmap.extend(subtable);

    // `name`: the family (ID 1) and the PostScript name (ID 6).
    let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let length = u16::try_from(text.len()).unwrap();
    let mut name = Vec::new();
    name.extend(be16(0));
    name.extend(be16(2));
    name.extend(be16(6 + 2 * 12));
    for id in [1u16, 6] {
        for value in [3, 1, 0x409, id, length, 0] {
            name.extend(be16(value));
        }
    }
    name.extend(&text);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
    ];
    tables.sort_by_key(|(tag, _)| **tag);
    let count = u16::try_from(tables.len()).unwrap();
    let mut font = Vec::new();
    font.extend(0x0001_0000u32.to_be_bytes());
    font.extend(be16(count));
    font.extend(be16(128)); // searchRange for 8 tables
    font.extend(be16(3));
    font.extend(be16(0));
    let mut offset = 12 + 16 * u32::from(count);
    let mut data = Vec::new();
    for (tag, table) in &tables {
        let length = u32::try_from(table.len()).unwrap();
        let mut padded = table.clone();
        while padded.len() % 4 != 0 {
            padded.push(0);
        }
        let checksum = padded
            .chunks(4)
            .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
            .fold(0u32, u32::wrapping_add);
        font.extend(*tag);
        font.extend(checksum.to_be_bytes());
        font.extend(offset.to_be_bytes());
        font.extend(length.to_be_bytes());
        offset += u32::try_from(padded.len()).unwrap();
        data.extend(padded);
    }
    font.extend(data);
    font
}

/// Converts Hangul, Han and kana text with the synthetic font and checks
/// that the PDF embeds a subset of it and that no glyph is missing.
fn assert_synthetic_font_embeds(fixture: &Fixture, extra: &[&str]) {
    let text: String = SYNTHETIC_CHARS.iter().collect();
    fs::write(fixture.path("cjk.md"), format!("{text}\n")).unwrap();
    let output = fixture.convert(extra);
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(!errors.contains("W_PDF_GLYPH_MISSING"), "{errors}");
    assert!(!errors.contains("W_PDF_FONT_UNAVAILABLE"), "{errors}");
    assert_eq!(errors, "");
    let pdf = fs::read(fixture.path("out.pdf")).unwrap();
    let body = String::from_utf8_lossy(&pdf);
    assert!(
        body.contains(&format!("+{SYNTHETIC_NAME}")),
        "no subset font"
    );
}

#[test]
fn a_pdf_font_file_gives_the_cjk_glyphs() {
    let fixture = Fixture::new("synthetic-pdf-font");
    let font = fixture.path("synthetic.ttf");
    fs::write(&font, synthetic_cjk_font()).unwrap();
    let metadata = format!("pdf-font={}", font.display());
    assert_synthetic_font_embeds(&fixture, &["-M", &metadata]);
}

#[test]
fn a_font_pack_file_in_the_data_folder_gives_the_cjk_glyphs() {
    let fixture = Fixture::new("synthetic-pack");
    let fonts = fixture.path("data").join("fonts");
    fs::create_dir_all(&fonts).unwrap();
    fs::write(fonts.join("NanumGothic-Regular.ttf"), synthetic_cjk_font()).unwrap();
    assert_synthetic_font_embeds(&fixture, &[]);
}

/// Writes a Japanese and a Chinese font pack of the same glyphs but
/// different PostScript names.
fn write_two_cjk_packs(fixture: &Fixture) {
    let fonts = fixture.path("data").join("fonts");
    fs::create_dir_all(&fonts).unwrap();
    fs::write(
        fonts.join("Kosugi-Regular.ttf"),
        synthetic_cjk_font_named("WeavonJapanese"),
    )
    .unwrap();
    fs::write(
        fonts.join("ChocolateClassicalSans-Regular.ttf"),
        synthetic_cjk_font_named("WeavonChinese"),
    )
    .unwrap();
}

/// Returns the text of the PDF as a lossy string.
fn pdf_text(fixture: &Fixture) -> String {
    String::from_utf8_lossy(&fs::read(fixture.path("out.pdf")).unwrap()).into_owned()
}

#[test]
fn a_chinese_document_uses_the_chinese_font_pack_first() {
    let fixture = Fixture::new("pack-order-zh");
    write_two_cjk_packs(&fixture);
    fs::write(fixture.path("cjk.md"), "\u{4E2D}\n").unwrap();
    let output = fixture.convert(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let body = pdf_text(&fixture);
    assert!(
        body.contains("+WeavonChinese"),
        "the Chinese pack comes first"
    );
    assert!(
        !body.contains("+WeavonJapanese"),
        "the Japanese pack stays unused"
    );
}

#[test]
fn a_japanese_document_uses_the_japanese_font_pack_first() {
    let fixture = Fixture::new("pack-order-ja");
    write_two_cjk_packs(&fixture);
    // Hiragana selects Japanese even though only the Han glyph is in the font.
    fs::write(fixture.path("cjk.md"), "\u{3053}\u{308C}\u{306F}\u{65E5}\n").unwrap();
    let output = fixture.convert(&["--allow-missing-glyphs"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let body = pdf_text(&fixture);
    assert!(
        body.contains("+WeavonJapanese"),
        "the Japanese pack comes first"
    );
    assert!(
        !body.contains("+WeavonChinese"),
        "the Chinese pack stays unused"
    );
}

/// A system CJK font that the discovery finds on this platform.
fn system_cjk_font() -> Option<&'static Path> {
    #[cfg(target_os = "windows")]
    const PATHS: &[&str] = &[
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/simsun.ttc",
    ];
    #[cfg(target_os = "macos")]
    const PATHS: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    const PATHS: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    #[cfg(not(any(unix, target_os = "windows")))]
    const PATHS: &[&str] = &[];
    PATHS
        .iter()
        .map(|path| Path::new(*path))
        .find(|path| path.is_file())
}

#[test]
fn a_system_cjk_font_is_used_without_a_pack() {
    if system_cjk_font().is_none() {
        eprintln!("skipped: no system CJK font");
        return;
    }
    let fixture = Fixture::new("system-font");
    fs::write(fixture.path("cjk.md"), "\u{4E2D}\n").unwrap();
    let output = fixture.convert_with(&[], true);
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(!errors.contains("W_PDF_GLYPH_MISSING"), "{errors}");
    assert!(is_pdf(&fixture.path("out.pdf")));
}

#[test]
fn the_language_metadata_overrides_the_script() {
    let fixture = Fixture::new("pack-order-tag");
    write_two_cjk_packs(&fixture);
    fs::write(
        fixture.path("cjk.md"),
        "---\nlang: zh-CN\n---\n\n\u{3053}\u{308C}\u{306F}\u{65E5}\n",
    )
    .unwrap();
    let output = fixture.convert(&["--allow-missing-glyphs"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let body = pdf_text(&fixture);
    assert!(
        body.contains("+WeavonChinese"),
        "the language metadata selects the Chinese pack"
    );
}

#[test]
fn the_traditional_chinese_metadata_uses_the_chinese_pack_first() {
    let fixture = Fixture::new("pack-order-tag-tw");
    write_two_cjk_packs(&fixture);
    fs::write(
        fixture.path("cjk.md"),
        "---\nlang: zh-TW\n---\n\n\u{3053}\u{308C}\u{306F}\u{65E5}\n",
    )
    .unwrap();
    let output = fixture.convert(&["--allow-missing-glyphs"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let body = pdf_text(&fixture);
    assert!(
        body.contains("+WeavonChinese"),
        "the Traditional Chinese tag selects the Chinese pack"
    );
}

/// Joins single fonts into a font collection (`ttcf` version 1.0). The
/// table offsets of each font change to offsets from the start of the
/// collection file, as the format requires.
fn font_collection(fonts: &[&[u8]]) -> Vec<u8> {
    let mut header = b"ttcf\0\x01\0\0".to_vec();
    header.extend(u32::try_from(fonts.len()).unwrap().to_be_bytes());
    let mut base = 12 + 4 * fonts.len();
    let mut body = Vec::new();
    for font in fonts {
        header.extend(u32::try_from(base).unwrap().to_be_bytes());
        let mut copy = font.to_vec();
        let tables = usize::from(u16::from_be_bytes([copy[4], copy[5]]));
        for i in 0..tables {
            let pos = 12 + 16 * i + 8;
            let offset =
                u32::from_be_bytes([copy[pos], copy[pos + 1], copy[pos + 2], copy[pos + 3]]);
            let moved = offset + u32::try_from(base).unwrap();
            copy[pos..pos + 4].copy_from_slice(&moved.to_be_bytes());
        }
        base += copy.len();
        body.extend(copy);
    }
    header.extend(body);
    header
}

const COUSINE: &[u8] = include_bytes!("../../weavon-data/data/fonts/cousine-regular.ttf");

#[test]
fn sandbox_reads_a_font_collection_face_that_the_command_line_names() {
    let fixture = Fixture::new("sandbox-ttc");
    let font = fixture.path("fonts.ttc");
    let synthetic = synthetic_cjk_font();
    fs::write(&font, font_collection(&[COUSINE, &synthetic])).unwrap();
    let variable = format!("CJKmainfont={}#1", font.display());
    assert_synthetic_font_embeds(&fixture, &["--sandbox", "-V", &variable]);
}

#[test]
fn sandbox_reads_single_font_files_that_v_or_m_names() {
    let fixture = Fixture::new("sandbox-ttf");
    let font = fixture.path("synthetic.ttf");
    fs::write(&font, synthetic_cjk_font()).unwrap();
    let value = format!("pdf-font={}", font.display());
    assert_synthetic_font_embeds(&fixture, &["--sandbox", "-V", &value]);
    assert_synthetic_font_embeds(&fixture, &["--sandbox", "-M", &value]);
}

/// Writes `cjk.md` with YAML front matter and the synthetic characters.
fn write_document(fixture: &Fixture, front_matter: &str) {
    let text: String = SYNTHETIC_CHARS.iter().collect();
    fs::write(
        fixture.path("cjk.md"),
        format!("---\n{front_matter}---\n\n{text}\n"),
    )
    .unwrap();
}

#[test]
fn sandbox_blocks_font_paths_in_the_document_metadata() {
    let fixture = Fixture::new("sandbox-front-matter");
    let font = fixture.path("synthetic.ttf");
    fs::write(&font, synthetic_cjk_font()).unwrap();
    write_document(&fixture, &format!("pdf-font: {}\n", font.display()));

    // Without the sandbox, the path in the document loads: it is valid.
    let output = fixture.convert(&[]);
    assert_eq!(stderr(&output), "");
    let pdf = fs::read(fixture.path("out.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains(SYNTHETIC_NAME));

    // With the sandbox, the document cannot permit its own font file.
    let output = fixture.convert(&["--allow-missing-glyphs", "--sandbox"]);
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(errors.contains("W_PDF_FONT_UNAVAILABLE"), "{errors}");
    assert!(errors.contains("not found or not permitted"), "{errors}");
    assert!(errors.contains("With --sandbox"), "{errors}");
    assert!(errors.contains("W_PDF_GLYPH_MISSING"), "{errors}");
    let pdf = fs::read(fixture.path("out.pdf")).unwrap();
    assert!(!String::from_utf8_lossy(&pdf).contains(SYNTHETIC_NAME));
}

#[test]
fn sandbox_font_permission_does_not_extend_to_other_document_paths() {
    let fixture = Fixture::new("sandbox-other-paths");
    let font = fixture.path("synthetic.ttf");
    fs::write(&font, synthetic_cjk_font()).unwrap();
    let link = fixture.path("link.ttf");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&font, &link).unwrap();
    #[cfg(not(unix))]
    fs::copy(&font, &link).unwrap();
    fs::write(fixture.path("secret.png"), b"not public").unwrap();
    // The caller permits `synthetic.ttf` as `mainfont`. The document names
    // another path to the same file (a link) as `pdf-font`, and an image.
    let text: String = SYNTHETIC_CHARS.iter().collect();
    fs::write(
        fixture.path("cjk.md"),
        format!(
            "---\npdf-font: {}\n---\n\n{text}\n\n![secret]({})\n",
            link.display(),
            fixture.path("secret.png").display()
        ),
    )
    .unwrap();
    let variable = format!("mainfont={COUSINE_PATH}");
    let output = fixture.convert(&["--allow-missing-glyphs", "--sandbox", "-V", &variable]);
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(
        errors.contains(&format!("cannot load the font file {}", link.display())),
        "{errors}"
    );
    assert!(errors.contains("W_PDF_GLYPH_MISSING"), "{errors}");
    assert!(
        errors.contains("withBinaryFile: does not exist"),
        "{errors}"
    );
    let pdf = fs::read(fixture.path("out.pdf")).unwrap();
    let body = String::from_utf8_lossy(&pdf);
    assert!(body.contains("+Cousine-Regular"), "the caller font loads");
    assert!(
        !body.contains(SYNTHETIC_NAME),
        "the document font does not load"
    );
}

/// An image that names a font file of `-V mainfont` stays blocked under
/// `--sandbox`: only the font loader reads the font file. The EPUB writer
/// does not package it.
#[test]
fn sandbox_blocks_an_image_that_names_a_caller_font() {
    let fixture = Fixture::new("sandbox-font-image");
    // A relative path: the image and `mainfont` name the same text, and a
    // space in the temporary folder does not change the image URL.
    fs::write(fixture.path("font.ttf"), COUSINE).unwrap();
    fs::write(fixture.path("image.md"), "![font](font.ttf)\n").unwrap();
    let output = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args(["image.md", "--sandbox", "-V", "mainfont=font.ttf"])
        .args(["-o", "out.epub"])
        .output()
        .unwrap();
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(
        errors.contains("Could not fetch resource font.ttf"),
        "{errors}"
    );
    // The names of the ZIP entries are not compressed.
    let epub = fs::read(fixture.path("out.epub")).unwrap();
    assert!(
        !epub.windows(11).any(|w| w == b"EPUB/media/"),
        "the EPUB packages the font file"
    );
}

/// A font pack link in the data folder that points outside the font pack
/// folder loads without `--sandbox`, but not with it.
#[cfg(unix)]
#[test]
fn sandbox_blocks_a_font_pack_link_to_a_file_outside_the_font_pack_folder() {
    let fixture = Fixture::new("sandbox-pack-link");
    let fonts = fixture.path("data").join("fonts");
    fs::create_dir_all(&fonts).unwrap();
    let outside = fixture.path("outside.ttf");
    fs::write(&outside, synthetic_cjk_font()).unwrap();
    std::os::unix::fs::symlink(&outside, fonts.join("NanumGothic-Regular.ttf")).unwrap();
    assert_synthetic_font_embeds(&fixture, &[]);

    let output = fixture.convert(&["--allow-missing-glyphs", "--sandbox"]);
    let errors = stderr(&output);
    assert!(output.status.success(), "{errors}");
    assert!(errors.contains("W_PDF_GLYPH_MISSING"), "{errors}");
    let pdf = fs::read(fixture.path("out.pdf")).unwrap();
    assert!(!String::from_utf8_lossy(&pdf).contains(SYNTHETIC_NAME));

    // A link to a file in the font pack folder loads with `--sandbox`.
    fs::remove_file(fonts.join("NanumGothic-Regular.ttf")).unwrap();
    fs::rename(&outside, fonts.join("real.ttf")).unwrap();
    std::os::unix::fs::symlink(
        fonts.join("real.ttf"),
        fonts.join("NanumGothic-Regular.ttf"),
    )
    .unwrap();
    assert_synthetic_font_embeds(&fixture, &["--sandbox"]);
}

/// The path of the Cousine font in the source tree.
const COUSINE_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../weavon-data/data/fonts/cousine-regular.ttf"
);

fn write_paged_markdown(path: &Path, frontmatter: &str, pages: usize) {
    let mut md = String::new();
    if !frontmatter.is_empty() {
        md.push_str("---\n");
        md.push_str(frontmatter);
        md.push_str("---\n\n");
    }
    for idx in 0..pages {
        if idx > 0 {
            md.push_str("\n\\newpage\n\n");
        }
        md.push_str("p\n");
    }
    fs::write(path, md).unwrap();
}

#[test]
fn sandbox_pdf_max_pages_cli_override_and_yaml_isolation() {
    let fixture = Fixture::new("sandbox-pdf-max-pages");

    // A 1001-page document that tries to raise pdf-max-pages via untrusted YAML frontmatter.
    let long_doc = fixture.path("long.md");
    write_paged_markdown(&long_doc, "pdf-max-pages: 5000\n", 1001);

    // Under --sandbox without CLI -V, document YAML MUST NOT raise the 1000-page limit.
    let blocked = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args([
            "long.md",
            "--pdf-engine=embedded",
            "--sandbox",
            "-o",
            "blocked.pdf",
        ])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    assert!(
        !blocked.status.success(),
        "document YAML pdf-max-pages must not raise the limit under --sandbox"
    );
    let blocked_err = stderr(&blocked);
    assert!(
        blocked_err.contains("more than 1000 pages"),
        "{blocked_err}"
    );
    assert!(
        blocked_err.contains("-V pdf-max-pages=N (up to 10000)"),
        "{blocked_err}"
    );

    // Under --sandbox WITH caller-supplied -V pdf-max-pages=2000, the 1001-page document succeeds.
    let raised = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args([
            "long.md",
            "--pdf-engine=embedded",
            "--sandbox",
            "-V",
            "pdf-max-pages=2000",
            "-o",
            "raised.pdf",
        ])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    let raised_err = stderr(&raised);
    assert!(raised.status.success(), "{raised_err}");
    assert!(is_pdf(&fixture.path("raised.pdf")));

    // Caller-supplied -V pdf-max-pages=5 enforces a tighter limit under --sandbox.
    let short_doc = fixture.path("short.md");
    write_paged_markdown(&short_doc, "", 6);
    let capped = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args([
            "short.md",
            "--pdf-engine=embedded",
            "--sandbox",
            "-V",
            "pdf-max-pages=5",
            "-o",
            "capped.pdf",
        ])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    assert!(!capped.status.success());
    let capped_err = stderr(&capped);
    assert!(capped_err.contains("more than 5 pages"), "{capped_err}");
    assert!(
        capped_err.contains("-V pdf-max-pages=N (up to 10000)"),
        "{capped_err}"
    );

    let allowed = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args([
            "short.md",
            "--pdf-engine=embedded",
            "--sandbox",
            "-V",
            "pdf-max-pages=6",
            "-o",
            "allowed.pdf",
        ])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    assert!(allowed.status.success(), "{}", stderr(&allowed));
    assert!(is_pdf(&fixture.path("allowed.pdf")));
}

#[test]
fn pdf_max_pages_cli_rejects_invalid_values() {
    let fixture = Fixture::new("pdf-max-pages-invalid");
    fs::write(fixture.path("one.md"), "Hello\n").unwrap();

    for bad in ["0", "10001", "abc", "-1", ""] {
        let var = format!("pdf-max-pages={bad}");
        let output = Command::new(WEAVON)
            .current_dir(&fixture.0)
            .args([
                "one.md",
                "--pdf-engine=embedded",
                "-V",
                &var,
                "-o",
                "out.pdf",
            ])
            .arg("--data-dir")
            .arg(fixture.path("data"))
            .env_remove("XDG_DATA_HOME")
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "expected -V {var} to fail validation"
        );
        let err = stderr(&output);
        assert!(
            err.contains("pdf-max-pages") && err.contains("10000"),
            "unexpected error for -V {var}: {err}"
        );
    }
}

#[test]
fn embedded_pdf_renders_less_greater_and_cdot_from_markdown_without_warnings() {
    let fixture = Fixture::new("math-less-cdot");
    fs::write(
        fixture.path("math.md"),
        "$a \\less b$, $a \\greater b$, $a \\lt b$, $a \\gt b$, $a \\cdot b$\n",
    )
    .unwrap();
    let output = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args(["math.md", "--pdf-engine=embedded", "-o", "out.pdf"])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    let err = stderr(&output);
    assert!(output.status.success(), "{err}");
    assert!(err.is_empty(), "expected no warnings, got: {err}");
    assert!(is_pdf(&fixture.path("out.pdf")));

    // Round-trip via Weavon's PDF reader: verify `<`, `>`, and dot extract cleanly with no `?`.
    let extracted = Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args(["-f", "pdf", "-t", "plain", "out.pdf"])
        .output()
        .unwrap();
    assert!(
        extracted.status.success(),
        "{}",
        String::from_utf8_lossy(&extracted.stderr)
    );
    let plain = String::from_utf8_lossy(&extracted.stdout);
    assert!(
        !plain.contains('?'),
        "unexpected `?` in extracted PDF text: {plain}"
    );
    assert!(plain.contains('<'), "{plain}");
    assert!(plain.contains('>'), "{plain}");
    assert!(
        plain.contains('\u{22C5}') || plain.contains('\u{00B7}'),
        "expected dot operator or middle dot in extracted PDF text: {plain}"
    );
}

/// Returns a 16 x 16 baseline JPEG file that is larger than one MiB. The PDF
/// stores the file without change, so `-V pdf-max-image-mib=1` is too small
/// for it.
fn large_jpeg() -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 8, 0, 16, 0, 16, 3];
    for id in 1..=3 {
        out.extend([id, 0x11, 0]);
    }
    out.extend([0xFF, 0xDA, 0x00, 0x0C, 3, 1, 0, 2, 0, 3, 0, 0, 0x3F, 0]);
    out.resize(out.len() + (6 << 20) / 5, 0);
    out.extend([0xFF, 0xD9]);
    out
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let n = group
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= group.len() {
                out.push(char::from(DIGITS[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Converts a document with `front` metadata and the image of
/// [`large_jpeg`] as a data URI to an embedded PDF. The sandbox allows a
/// data URI.
fn convert_large_image(fixture: &Fixture, front: &str, extra: &[&str]) -> Output {
    let uri = format!("data:image/jpeg;base64,{}", base64(&large_jpeg()));
    fs::write(
        fixture.path("image.md"),
        format!("---\n{front}---\n\n![alt text]({uri})\n"),
    )
    .unwrap();
    Command::new(WEAVON)
        .current_dir(&fixture.0)
        .args(["image.md", "--pdf-engine=embedded", "-o", "out.pdf"])
        .arg("--data-dir")
        .arg(fixture.path("data"))
        .args(extra)
        .env_remove("XDG_DATA_HOME")
        .env("WEAVON_NO_SYSTEM_FONTS", "1")
        .output()
        .unwrap()
}

const IMAGE_FALLBACK: &str = "cannot show the image <data:image/jpeg URI>: the images of the document need more than 1 MiB in the PDF";
const RAISE_HELP: &str = "Raise the limit with -V pdf-max-image-mib=N (up to 4096).";

#[test]
fn pdf_max_image_mib_cli_rejects_invalid_values_and_keeps_the_last() {
    let fixture = Fixture::new("pdf-max-image-mib-invalid");
    fs::write(fixture.path("one.md"), "Hello\n").unwrap();
    for bad in ["0", "-1", "1.5", "64M", "4097", "99999999999999999999", ""] {
        let var = format!("pdf-max-image-mib={bad}");
        let output = Command::new(WEAVON)
            .current_dir(&fixture.0)
            .args([
                "one.md",
                "--pdf-engine=embedded",
                "-V",
                &var,
                "-o",
                "out.pdf",
            ])
            .arg("--data-dir")
            .arg(fixture.path("data"))
            .env_remove("XDG_DATA_HOME")
            .output()
            .unwrap();
        assert!(!output.status.success(), "-V {var} must fail");
        let err = stderr(&output);
        let expected = format!(
            "Invalid pdf-max-image-mib value '{bad}': expected a whole number of MiB from 1 to 4096."
        );
        assert!(err.contains(&expected), "-V {var}: {err}");
    }
    let lowered = convert_large_image(
        &fixture,
        "",
        &["-V", "pdf-max-image-mib=0", "-V", "pdf-max-image-mib=1"],
    );
    let err = stderr(&lowered);
    assert!(lowered.status.success(), "{err}");
    assert!(err.contains(IMAGE_FALLBACK), "{err}");
    let raised = convert_large_image(
        &fixture,
        "",
        &["-V", "pdf-max-image-mib=1", "-V", "pdf-max-image-mib=2"],
    );
    let err = stderr(&raised);
    assert!(raised.status.success(), "{err}");
    assert!(
        !err.contains("W_PDF_IMAGE_FALLBACK") && !err.contains("cannot show"),
        "{err}"
    );
}

#[test]
fn front_matter_pdf_max_image_mib_has_no_effect() {
    let fixture = Fixture::new("pdf-max-image-mib-front-matter");
    for value in ["1", "4096", "0"] {
        for sandbox in [&[][..], &["--sandbox"][..]] {
            let output =
                convert_large_image(&fixture, &format!("pdf-max-image-mib: {value}\n"), sandbox);
            let err = stderr(&output);
            assert!(output.status.success(), "{value} {sandbox:?}: {err}");
            assert!(!err.contains("cannot show"), "{value} {sandbox:?}: {err}");
            assert!(is_pdf(&fixture.path("out.pdf")));
        }
    }
}

#[test]
fn sandbox_pdf_max_image_mib_cli_lowers_and_raises_the_limit() {
    let fixture = Fixture::new("sandbox-pdf-max-image-mib");
    let lowered = convert_large_image(&fixture, "", &["--sandbox", "-V", "pdf-max-image-mib=1"]);
    let err = stderr(&lowered);
    assert!(lowered.status.success(), "{err}");
    assert!(err.contains(IMAGE_FALLBACK), "{err}");
    assert!(err.contains(RAISE_HELP), "{err}");
    let raised = convert_large_image(
        &fixture,
        "pdf-max-image-mib: 1\n",
        &["--sandbox", "-V", "pdf-max-image-mib=2"],
    );
    let err = stderr(&raised);
    assert!(raised.status.success(), "{err}");
    assert!(!err.contains("cannot show"), "{err}");
}
