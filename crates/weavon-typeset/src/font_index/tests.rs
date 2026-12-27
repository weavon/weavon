use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use weavon_core::{PureHost, Timestamp};
use weavon_data::fonts::{arimo_bold, arimo_regular, cousine_regular};

#[test]
fn parses_linux_fontconfig_dirs_and_includes_without_libfontconfig() {
    let mut host = PureHost::default();
    host.environment.insert("HOME".into(), "/home/alice".into());
    host.environment
        .insert("XDG_DATA_HOME".into(), "/home/alice/.data".into());
    host.files.insert(
        "/etc/fonts/fonts.conf".into(),
        br#"<?xml version="1.0"?>
<fontconfig>
  <!-- <dir>/ignored/comment</dir> -->
  <dir>/usr/share/fonts</dir>
  <dir prefix="xdg">fonts</dir>
  <dir>~/.fonts</dir>
  <include ignore_missing="yes">conf.d</include>
</fontconfig>"#
            .to_vec(),
    );
    host.files.insert(
        "/etc/fonts/conf.d/10-custom.conf".into(),
        b"<fontconfig><dir>/opt/custom-fonts</dir></fontconfig>".to_vec(),
    );
    let mut ctx = Context::new(Box::new(host));
    let dirs = collect_fontconfig_dirs(&mut ctx);
    let paths: Vec<&str> = dirs.iter().map(|(p, _)| p.as_str()).collect();
    assert!(paths.contains(&"/usr/share/fonts"), "{paths:?}");
    assert!(paths.contains(&"/home/alice/.data/fonts"), "{paths:?}");
    assert!(paths.contains(&"/home/alice/.fonts"), "{paths:?}");
    assert!(paths.contains(&"/opt/custom-fonts"), "{paths:?}");
    assert!(!paths.contains(&"/ignored/comment"), "{paths:?}");
}

struct FontReadsOnly {
    inner: PureHost,
    file_nsec: Option<u32>,
    dir_sec: i64,
    reads: Arc<AtomicUsize>,
}

impl FontReadsOnly {
    fn new(inner: PureHost) -> Self {
        Self {
            inner,
            file_nsec: Some(0),
            dir_sec: 0,
            reads: Arc::default(),
        }
    }
}

impl weavon_core::Host for FontReadsOnly {
    fn read_file_limited(&mut self, _: &str, _: usize) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::PermissionDenied.into())
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        if path.ends_with(".ttf") {
            self.reads.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.read_file_limited(path, max_bytes)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<PathKind> {
        self.inner.path_kind(path, follow_links)
    }

    fn list_directory(&mut self, path: &str) -> std::io::Result<Vec<weavon_core::Text>> {
        self.inner.list_directory(path)
    }

    fn path_times(&mut self, path: &str) -> std::io::Result<PathTimes> {
        let mut time = Timestamp::default();
        if path.ends_with(".ttf") {
            time.nanoseconds = self.file_nsec.ok_or(std::io::ErrorKind::Unsupported)?;
        } else {
            time.unix_seconds = self.dir_sec;
        }
        Ok(PathTimes {
            modified: time,
            accessed: time,
        })
    }
}

#[test]
fn the_index_reads_its_config_and_cache_files_as_font_files() {
    let mut host = PureHost::default();
    host.files.insert(
        "/etc/fonts/fonts.conf".into(),
        b"<fontconfig><include>conf.d</include></fontconfig>".to_vec(),
    );
    host.files.insert(
        "/etc/fonts/conf.d/10-opt.conf".into(),
        b"<fontconfig><dir>/opt/fonts</dir></fontconfig>".to_vec(),
    );
    host.files
        .insert("/fonts/a.ttf".into(), arimo_regular().to_vec());
    let mut ctx = Context::new(Box::new(FontReadsOnly::new(host)));
    let dirs = collect_fontconfig_dirs(&mut ctx);
    assert_eq!(
        dirs.first().map(|(dir, _)| dir.as_str()),
        Some("/opt/fonts")
    );

    let roots = [("/fonts".to_owned(), 1)];
    let (index, _) = load_or_build_in(&mut ctx, &roots, None);
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/a.ttf".into(), arimo_regular().to_vec());
    host.files
        .insert("/font-reads/index.bin".into(), index.serialize());
    let mut ctx = Context::new(Box::new(FontReadsOnly::new(host)));
    let (_, hit) = load_or_build_in(&mut ctx, &roots, Some("/font-reads/index.bin"));
    assert!(hit);
}

#[test]
fn deterministic_font_cache_tracks_scan_depth() {
    let mut host = PureHost::default();
    host.files
        .insert("/depth/sub/a.ttf".into(), arimo_regular().to_vec());
    let mut ctx = Context::new(Box::new(FontReadsOnly::new(host)));
    let roots = |depth| [("/depth".to_owned(), depth)];
    let (shallow, _) = load_or_build_in(&mut ctx, &roots(1), None);
    assert!(shallow.faces.is_empty());
    let (deep, hit) = load_or_build_in(&mut ctx, &roots(2), None);
    assert!(!hit);
    assert_eq!(deep.faces[0].family, "Arimo");
}

#[test]
fn adding_a_font_invalidates_the_directory_stamp() {
    let roots = [("/added".to_owned(), 1)];
    let mut host = FontReadsOnly::new(PureHost::default());
    host.inner
        .files
        .insert("/added/a.ttf".into(), arimo_regular().to_vec());
    let mut ctx = Context::new(Box::new(host));
    let (index, _) = load_or_build_in(&mut ctx, &roots, None);
    let mut host = FontReadsOnly::new(PureHost::default());
    host.inner
        .files
        .insert("/added/a.ttf".into(), arimo_regular().to_vec());
    host.inner
        .files
        .insert("/added/b.ttf".into(), cousine_regular().to_vec());
    host.inner
        .files
        .insert("/added.bin".into(), index.serialize());
    host.dir_sec = 1;
    let mut ctx = Context::new(Box::new(host));
    let (new, hit) = load_or_build_in(&mut ctx, &roots, Some("/added.bin"));
    assert!(!hit);
    assert_eq!(new.faces.len(), 2);
}

fn cached_font(font: &[u8], modified: Option<u32>, cache: Vec<u8>) -> (Context, Arc<AtomicUsize>) {
    let mut host = FontReadsOnly::new(PureHost::default());
    host.file_nsec = modified;
    host.inner
        .files
        .insert("/replace/a.ttf".into(), font.to_vec());
    host.inner.files.insert("/index.bin".into(), cache);
    let reads = Arc::clone(&host.reads);
    (Context::new(Box::new(host)), reads)
}

#[test]
fn deterministic_font_cache_checks_the_file_time_without_reading_unchanged_fonts() {
    let roots = [("/replace".to_owned(), 1)];
    let (mut ctx, _) = cached_font(arimo_regular(), Some(1), Vec::new());
    let (old, _) = load_or_build_in(&mut ctx, &roots, None);
    assert_eq!(old.faces[0].family, "Arimo");

    let (mut unchanged, reads) = cached_font(arimo_regular(), Some(1), old.serialize());
    let cache = Some("/index.bin");
    for _ in 0..2 {
        assert!(load_or_build_in(&mut unchanged, &roots, cache).1);
    }
    assert_eq!(reads.load(Ordering::Relaxed), 0);

    let (mut replaced, reads) = cached_font(cousine_regular(), Some(2), old.serialize());
    let (new, hit) = load_or_build_in(&mut replaced, &roots, cache);
    assert!(!hit);
    assert_eq!(new.faces[0].family, "Cousine");
    assert_eq!(reads.load(Ordering::Relaxed), 1);
}

#[test]
fn missing_file_times_disable_reuse_even_when_the_directory_has_a_time() {
    let roots = [("/replace".to_owned(), 1)];
    let (mut ctx, _) = cached_font(arimo_regular(), None, Vec::new());
    let (old, _) = load_or_build_in(&mut ctx, &roots, Some("/no-times.bin"));
    let (mut ctx, reads) = cached_font(cousine_regular(), None, old.serialize());
    let (new, hit) = load_or_build_in(&mut ctx, &roots, Some("/index.bin"));
    assert!(!hit);
    assert_eq!(new.faces[0].family, "Cousine");
    assert_eq!(reads.load(Ordering::Relaxed), 1);
}

#[test]
fn failed_cache_writes_preserve_the_old_index_and_remove_distinct_temporary_files() {
    #[derive(Default)]
    struct RefuseRename {
        inner: PureHost,
        attempts: Vec<String>,
        directories: usize,
    }

    impl Host for RefuseRename {
        fn create_temporary_directory(
            &mut self,
            parent: &str,
            template: &str,
        ) -> std::io::Result<weavon_core::Text> {
            self.directories += 1;
            Ok(format!("{parent}{template}-{}", self.directories).into())
        }

        fn write_file(&mut self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
            self.inner.write_file(path, bytes)?;
            if bytes == b"partial" {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            Ok(())
        }

        fn rename(&mut self, from: &str, _: &str) -> std::io::Result<()> {
            self.attempts.push(from.to_owned());
            Err(std::io::ErrorKind::PermissionDenied.into())
        }

        fn remove_file(&mut self, path: &str) -> std::io::Result<()> {
            self.inner.remove_file(path)
        }
    }

    let mut host = RefuseRename::default();
    let path = "/cache/index.bin";
    host.inner.write_file(path, b"old").unwrap();
    write_cache(&mut host, path, b"first");
    write_cache(&mut host, path, b"second");
    write_cache(&mut host, path, b"partial");
    assert_eq!(host.attempts.len(), 2);
    assert_ne!(host.attempts[0], host.attempts[1]);
    assert_eq!(host.inner.files.len(), 1);
    assert_eq!(host.inner.read_file(path).unwrap(), b"old");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn concurrent_cache_writes_leave_one_complete_file() {
    use weavon_core::NativeHost;

    let dir = NativeHost
        .create_temporary_directory(&std::env::temp_dir().to_string_lossy(), "font-index")
        .unwrap();
    let path = format!("{dir}/index.bin");
    std::thread::scope(|scope| {
        scope.spawn(|| write_cache(&mut NativeHost, &path, b"first"));
        write_cache(&mut NativeHost, &path, b"second");
    });
    let names = NativeHost.list_directory(&dir);
    let bytes = NativeHost.read_file(&path);
    NativeHost.remove_directory(&dir, true).unwrap();
    assert_eq!(names.unwrap(), ["index.bin"]);
    assert!(matches!(bytes.unwrap().as_slice(), b"first" | b"second"));
}

#[test]
fn binary_cache_round_trips_and_honours_sandbox_and_env() {
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/arimo-reg.ttf".into(), arimo_regular().to_vec());
    host.files
        .insert("/fonts/arimo-bold.ttf".into(), arimo_bold().to_vec());
    host.files
        .insert("/fonts/cousine.ttf".into(), cousine_regular().to_vec());
    let mut ctx = Context::new(Box::new(host));
    let roots = vec![("/fonts".to_owned(), 1)];
    let (index, hit) = load_or_build_in(&mut ctx, &roots, Some("/cache/idx.bin"));
    assert!(!hit);
    assert_eq!(index.faces.len(), 3);

    let bytes = index.serialize();
    let decoded = FontIndex::deserialize(&bytes).expect("round-trip cache");
    assert_eq!(*index, decoded);

    // Bold companion lookup matches Arimo Bold for Arimo Regular.
    let bold = index.bold_companion_for("Arimo", 700);
    assert_eq!(bold, Some(("/fonts/arimo-bold.ttf".to_owned(), 0)));

    // Sandboxed host reads no fonts.
    let mut sb_host = PureHost {
        sandboxed: true,
        ..PureHost::default()
    };
    sb_host
        .files
        .insert("/fonts/arimo-reg.ttf".into(), arimo_regular().to_vec());
    let mut sb_ctx = Context::new(Box::new(sb_host));
    let (sb_index, _) = load_or_build_in(&mut sb_ctx, &roots, Some("/cache/idx.bin"));
    assert!(sb_index.faces.is_empty());

    // WEAVON_NO_SYSTEM_FONTS reads no fonts.
    let mut env_host = PureHost::default();
    env_host
        .environment
        .insert("WEAVON_NO_SYSTEM_FONTS".into(), "1".into());
    env_host
        .files
        .insert("/fonts/arimo-reg.ttf".into(), arimo_regular().to_vec());
    let mut env_ctx = Context::new(Box::new(env_host));
    let (env_index, _) = load_or_build_in(&mut env_ctx, &roots, Some("/cache/idx.bin"));
    assert!(env_index.faces.is_empty());
}

#[test]
fn a_family_name_finds_the_regular_face_of_an_indexed_font() {
    static SERIF: &[u8] =
        include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/renamed.otf".into(), SERIF.to_vec());
    let mut ctx = Context::new(Box::new(host));
    let roots = vec![("/fonts".to_owned(), 1)];
    let (index, _) = load_or_build_in(&mut ctx, &roots, None);
    let expected = FontFile {
        path: "/fonts/renamed.otf".into(),
        index: Some(0),
        lang: None,
    };
    assert_eq!(
        index.family_files("WeavonTestSerif Regular"),
        std::slice::from_ref(&expected)
    );
    assert_eq!(index.family_files("weavontestserif-regular"), [expected]);
    assert_eq!(index.family_files("No Such Family"), []);
}

#[test]
fn a_family_name_finds_each_style_and_the_name_of_a_bold_face_one_face() {
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/b.ttf".into(), arimo_bold().to_vec());
    host.files
        .insert("/fonts/r.ttf".into(), arimo_regular().to_vec());
    let mut ctx = Context::new(Box::new(host));
    let (index, _) = load_or_build_in(&mut ctx, &[("/fonts".to_owned(), 1)], None);
    let file = |path: &str| FontFile {
        path: path.into(),
        index: Some(0),
        lang: None,
    };
    for name in ["Arimo", "Arimo-Regular"] {
        assert_eq!(
            index.family_files(name),
            [file("/fonts/r.ttf"), file("/fonts/b.ttf")],
            "{name}"
        );
    }
    assert_eq!(index.family_files("Arimo-Bold"), [file("/fonts/b.ttf")]);
}

#[test]
fn a_font_with_pictures_comes_first_for_a_pictograph_and_last_for_text() {
    let mut host = PureHost::default();
    // An empty `COLR` table marks a font with color layers.
    let color = crate::math::fixture::with_table(arimo_regular(), *b"COLR", &[0; 14]);
    host.files.insert("/fonts/z.ttf".into(), color.clone());
    host.files
        .insert("/fonts/a.ttf".into(), arimo_regular().to_vec());
    let mut ctx = Context::new(Box::new(host));
    let (index, _) = load_or_build_in(&mut ctx, &[("/fonts".to_owned(), 1)], None);
    assert_eq!(
        FontIndex::deserialize(&index.serialize()).as_ref(),
        Some(&*index)
    );
    let first = |cluster: &str| {
        let found = index.candidates_for_cluster(
            cluster,
            ScriptId::for_cluster(cluster),
            None,
            FontClass::Sans,
            400,
            false,
            false,
            None,
            1,
        );
        found.first().map(|c| (c.path.clone(), c.has_pictures))
    };
    let (color_file, text_file) = (
        ("/fonts/z.ttf".into(), true),
        ("/fonts/a.ttf".into(), false),
    );
    assert_eq!(first("\u{263A}\u{FE0F}"), Some(color_file));
    assert_eq!(first("\u{263A}"), Some(text_file.clone()));
    assert_eq!(first("\u{263A}\u{FE0E}"), Some(text_file));

    // A font without pictures has the character, but not the form that U+FE0F
    // asks for.
    let limits = FontLimits::default();
    let color = FaceData::new(color, &limits).unwrap();
    let text = FaceData::new(arimo_regular().to_vec(), &limits).unwrap();
    let shows =
        |cluster| [&color, &text].map(|face| fallback::shows_cluster(&face.face(), cluster));
    assert_eq!(shows("\u{263A}\u{FE0F}"), [true, false]);
    assert_eq!(shows("\u{263A}"), [false, true]);
    assert_eq!(shows("\u{263A}\u{FE0E}"), [false, true]);
    assert_eq!(shows("a"), [true, true]);
}

#[test]
fn distinct_clusters_are_the_first_uses_of_the_clusters_of_a_text() {
    for text in [
        "",
        "a",
        "banana",
        "na\u{EF}ve caf\u{E9} \u{201C}a\u{201D} e\u{301}e\u{301}e",
        " \u{301}x\u{301}\u{302} \u{301}",
        "\u{1F1E9}\u{1F1EA}\u{1F1E9}\u{1F1EA}a\u{1F1E9}a",
        "1\u{FE0F}\u{20E3}1 \u{A9}\u{FE0F}\u{A9}",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}-\u{1F468}",
        "\u{1100}\u{1161}\u{11A8}\u{AC00}z\u{AC00}",
        "\u{4E2D}a\u{6587}\u{4E2D}",
        "\u{E9}",
        "\u{E9}b",
    ] {
        let mut seen = HashSet::new();
        let expected: Vec<&str> = grapheme_clusters(text)
            .into_iter()
            .map(|range| &text[range])
            .filter(|cluster| seen.insert(*cluster))
            .collect();
        assert_eq!(fallback::distinct_clusters(text), expected, "{text:?}");
    }
    let lines = fallback::distinct_clusters("a\r\nb\n\u{E9}\r\nb");
    assert_eq!(lines.concat().replace(['\r', '\n'], ""), "ab\u{E9}");
}
