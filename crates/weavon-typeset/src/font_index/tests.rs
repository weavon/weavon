use super::*;
use weavon_core::PureHost;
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

struct FontReadsOnly(PureHost);

impl weavon_core::Host for FontReadsOnly {
    fn read_file_limited(&mut self, _: &str, _: usize) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::PermissionDenied.into())
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.0.read_file_limited(path, max_bytes)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<PathKind> {
        self.0.path_kind(path, follow_links)
    }

    fn list_directory(&mut self, path: &str) -> std::io::Result<Vec<weavon_core::Text>> {
        self.0.list_directory(path)
    }

    fn path_times(&mut self, _: &str) -> std::io::Result<PathTimes> {
        let time = weavon_core::Timestamp::default();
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
    let mut ctx = Context::new(Box::new(FontReadsOnly(host)));
    let dirs = collect_fontconfig_dirs(&mut ctx);
    assert_eq!(
        dirs.first().map(|(dir, _)| dir.as_str()),
        Some("/opt/fonts")
    );

    let index = FontIndex {
        roots: vec!["/fonts".to_owned()],
        watched: vec![DirStamp {
            path: "/fonts".to_owned(),
            mtime_sec: 0,
            mtime_nsec: 0,
        }],
        ..FontIndex::default()
    };
    let mut host = PureHost::default();
    host.files
        .insert("/font-reads/index.bin".into(), index.serialize());
    let mut ctx = Context::new(Box::new(FontReadsOnly(host)));
    let roots = [("/fonts".to_owned(), 1)];
    let (_, hit) = load_or_build_in(&mut ctx, &roots, Some("/font-reads/index.bin"));
    assert!(hit);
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
