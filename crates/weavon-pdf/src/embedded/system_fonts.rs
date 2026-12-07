//! Discovery of installed system fonts for the embedded PDF engine.
//!
//! The engine uses a system font only in native mode, only outside
//! `--sandbox`, and only for the CJK language of the document whose font
//! pack is absent. Every read goes through [`Context::host`], so the engine
//! has no direct file access. The search is bounded in folders, depth and
//! entries, and the candidates are sorted, so one machine always picks the
//! same font.

use weavon_core::{Context, PathKind};
use weavon_font::normalize_nfc;

use super::font::{CjkLang, FontFile};

/// The deepest folder below a font folder that the search enters. Linux
/// keeps fonts in vendor folders such as `truetype/noto`.
#[cfg(all(unix, not(target_os = "macos")))]
const MAX_DEPTH: usize = 3;

/// The largest number of directory entries that one search reads.
const MAX_ENTRIES: usize = 8192;

/// The number of candidate files that the search returns. Several slots let
/// a subsettable TrueType font follow a CFF family of the same preference.
const MAX_CANDIDATES: usize = 4;

/// A font file that the search found.
#[derive(Debug, PartialEq, Eq)]
struct Candidate {
    path: String,
    /// The position of the matching family hint: a smaller value is better.
    hint: usize,
    /// The number of markers of a non-regular style, such as `bold`.
    style: usize,
}

/// The entries that the search has left to read.
struct Budget {
    entries: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            entries: MAX_ENTRIES,
        }
    }
}

impl Budget {
    fn take(&mut self) -> bool {
        if self.entries == 0 {
            return false;
        }
        self.entries -= 1;
        true
    }
}

/// Returns up to [`MAX_CANDIDATES`] installed font files for `lang`, best
/// first. Returns no file under `--sandbox`, where only the files that the
/// caller names and the font packs read.
pub(super) fn discover(context: &mut Context, lang: CjkLang) -> Vec<FontFile> {
    if context.host().is_sandboxed() || disabled(context) {
        return Vec::new();
    }
    let dirs = font_dirs(context);
    discover_in(context, lang, dirs)
}

/// Returns `true` when `WEAVON_NO_SYSTEM_FONTS` asks for no discovery. A
/// conversion with installed fonts on different machines otherwise gives
/// different PDF files.
fn disabled(context: &mut Context) -> bool {
    context
        .host()
        .environment_variable("WEAVON_NO_SYSTEM_FONTS")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

/// Returns the candidates for `lang` in `dirs`, best first.
fn discover_in(context: &mut Context, lang: CjkLang, dirs: Vec<(String, usize)>) -> Vec<FontFile> {
    let mut found = Vec::new();
    let mut budget = Budget::default();
    for (dir, depth) in dirs {
        scan(context, &dir, depth, lang, &mut found, &mut budget);
    }
    found.sort_by(|a, b| {
        (a.hint, a.style, a.path.as_str()).cmp(&(b.hint, b.style, b.path.as_str()))
    });
    found.dedup_by(|a, b| a.path == b.path);
    found.truncate(MAX_CANDIDATES);
    found
        .into_iter()
        .map(|candidate| FontFile {
            path: candidate.path,
            index: None,
            lang: Some(lang),
        })
        .collect()
}

/// Reads the font folders of `dir` and returns the matching files. A folder
/// that the host cannot read gives no file.
fn scan(
    context: &mut Context,
    dir: &str,
    depth: usize,
    lang: CjkLang,
    out: &mut Vec<Candidate>,
    budget: &mut Budget,
) {
    if depth == 0 {
        return;
    }
    let Ok(mut names) = context.host().list_directory(dir) else {
        return;
    };
    // The host gives the entries in read_dir order. Sorting first keeps the
    // budget deterministic when a folder is close to `MAX_ENTRIES`.
    names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for name in names {
        if !budget.take() {
            return;
        }
        let name = name.as_str();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        // APFS stores some Japanese font names in NFD. The hints are NFC, so
        // normalize the name before matching it.
        let lower = normalize_nfc(name).to_lowercase();
        if is_font_name(&lower) {
            if let Some(hint) = file_hint(&lower, lang) {
                out.push(Candidate {
                    path: join(dir, name),
                    hint,
                    style: style_penalty(&lower),
                });
            }
        } else if depth > 1 {
            let path = join(dir, name);
            if context.host().path_kind(&path, true).ok() == Some(PathKind::Directory) {
                scan(context, &path, depth - 1, lang, out, budget);
            }
        }
    }
}

/// Returns the font folders of the system, with the depth to search in
/// each one.
fn font_dirs(context: &mut Context) -> Vec<(String, usize)> {
    let variable = |context: &mut Context, name: &str| {
        context
            .host()
            .environment_variable(name)
            .map(|value| value.replace('\\', "/"))
    };
    #[cfg(target_os = "windows")]
    {
        let windows = variable(context, "WINDIR").unwrap_or_else(|| "C:/Windows".to_owned());
        let mut dirs = vec![(format!("{}/Fonts", windows.trim_end_matches('/')), 1)];
        if let Some(local) = variable(context, "LOCALAPPDATA") {
            dirs.push((
                format!("{}/Microsoft/Windows/Fonts", local.trim_end_matches('/')),
                1,
            ));
        }
        dirs
    }
    #[cfg(target_os = "macos")]
    {
        let mut dirs = vec![
            ("/System/Library/Fonts".to_owned(), 1),
            ("/System/Library/Fonts/Supplemental".to_owned(), 1),
            ("/Library/Fonts".to_owned(), 1),
        ];
        if let Some(home) = variable(context, "HOME") {
            dirs.push((format!("{}/Library/Fonts", home.trim_end_matches('/')), 1));
        }
        dirs
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut dirs = vec![
            ("/usr/share/fonts".to_owned(), MAX_DEPTH),
            ("/usr/local/share/fonts".to_owned(), MAX_DEPTH),
        ];
        if let Some(home) = variable(context, "HOME") {
            dirs.push((
                format!("{}/.local/share/fonts", home.trim_end_matches('/')),
                MAX_DEPTH,
            ));
            dirs.push((format!("{}/.fonts", home.trim_end_matches('/')), MAX_DEPTH));
        }
        dirs
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = variable;
        Vec::new()
    }
}

/// Returns the position of the first file name hint that matches, or `None`.
/// The hints are in preference order. `name` is NFC-normalized and
/// lowercase.
fn file_hint(name: &str, lang: CjkLang) -> Option<usize> {
    file_hints(lang).iter().position(|hint| {
        name.contains(hint)
            // `Hiragino Sans GB` is the Simplified Chinese family. It must
            // not stand in for a Japanese Hiragino font.
            && !(lang == CjkLang::Japanese && *hint == "hiragino" && name.contains("gb"))
    })
}

/// File name fragments that select a family, in preference order. The same
/// fragments occur in the names of the installed files on each system.
/// Subsettable TrueType families come before CFF collections that embed
/// whole.
fn file_hints(lang: CjkLang) -> &'static [&'static str] {
    match lang {
        CjkLang::ChineseSimplified => &[
            "msyh",
            "simhei",
            "simsun",
            "dengxian",
            "deng",
            "songti",
            "kaiti",
            "arial unicode",
            "wqy-microhei",
            "wqy-zenhei",
            "wqy",
            "pingfang",
            "hiragino sans gb",
            "hiraginosansgb",
            "notosanssc",
            "notoserifsc",
            "notosanscjk",
            "notoserifcjk",
            "sourcehansans",
            "sourcehanserif",
            "uming",
            "ukai",
        ],
        CjkLang::ChineseTraditional => &[
            "msjh",
            "mingliu",
            "pmingliu",
            "songti",
            "kaiti",
            "arial unicode",
            "uming",
            "ukai",
            "wqy-microhei",
            "wqy-zenhei",
            "wqy",
            "pingfang",
            "hiragino sans gb",
            "hiraginosansgb",
            "notosanscjk",
            "notoserifcjk",
            "notosanstc",
            "notoseriftc",
            "sourcehansans",
            "sourcehanserif",
        ],
        CjkLang::Japanese => &[
            "meiryo",
            "yugoth",
            "yu gothic",
            "msgothic",
            "ms p gothic",
            "msmincho",
            "osaka",
            "arial unicode",
            "ヒラギノ",
            "hiragino",
            "ipag",
            "ipam",
            "takao",
            "notosansjp",
            "notoserifjp",
            "notosanscjk",
            "notoserifcjk",
            "sourcehansans",
        ],
        CjkLang::Korean => &[
            "malgun",
            "gulim",
            "batang",
            "dotum",
            "nanum",
            "applegothic",
            "arial unicode",
            "applesdgothic",
            "notosanskr",
            "notoserifkr",
            "notosanscjk",
            "notoserifcjk",
            "sourcehansans",
        ],
    }
}

/// Returns the number of markers of a non-regular style in `name`.
fn style_penalty(name: &str) -> usize {
    const STYLES: &[&str] = &[
        "bold",
        "italic",
        "oblique",
        "light",
        "thin",
        "black",
        "heavy",
        "semibold",
        "medium",
        "extended",
        "condensed",
        "-vf",
        "variable",
    ];
    let mut penalty = STYLES.iter().filter(|style| name.contains(*style)).count();
    // Several Windows families mark the style with one trailing letter,
    // for example `YuGothR.ttc` (regular) and `YuGothM.ttc` (medium).
    const LETTER_STYLES: &[&str] = &[
        "deng", "simsun", "msyh", "malgun", "yugoth", "gulim", "batang", "dotum",
    ];
    if let Some((stem, _)) = name.rsplit_once('.')
        && let Some(family) = LETTER_STYLES
            .iter()
            .find(|family| stem.starts_with(**family))
    {
        // Check the suffix after the family name, not the last letter of the
        // family itself: `gulim.ttc` and `dotum.ttc` end in `m` but are
        // regular.
        let suffix = &stem[family.len()..];
        penalty += if suffix.ends_with("bd") {
            2
        } else {
            match suffix.chars().last() {
                Some('r') => 0,
                Some('m') => 1,
                Some('b') => 2,
                Some('l') => 3,
                _ => 0,
            }
        };
    }
    penalty
}

/// Returns `true` when `name` ends with a font extension.
fn is_font_name(name: &str) -> bool {
    [".ttf", ".otf", ".ttc", ".otc"]
        .iter()
        .any(|extension| name.ends_with(extension))
}

/// Joins a folder and an entry name with `/`, the separator of host paths.
fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

#[cfg(test)]
mod tests {
    use super::super::font::language_score;
    use super::*;
    use weavon_core::PureHost;

    fn context(files: &[(&str, &[u8])], sandboxed: bool) -> Context {
        let mut host = PureHost {
            sandboxed,
            ..PureHost::default()
        };
        for (path, bytes) in files {
            host.files.insert((*path).into(), bytes.to_vec());
        }
        Context::new(Box::new(host))
    }

    #[test]
    fn file_names_rank_the_regular_family_first() {
        assert_eq!(file_hint("msyh.ttc", CjkLang::ChineseSimplified), Some(0));
        assert!(file_hint("notosanscjk-regular.ttc", CjkLang::ChineseSimplified).is_some());
        assert!(
            file_hint("simhei.ttf", CjkLang::ChineseSimplified)
                < file_hint("simsun.ttc", CjkLang::ChineseSimplified)
        );
        assert_eq!(file_hint("meiryo.ttc", CjkLang::Japanese), Some(0));
        assert_eq!(file_hint("malgun.ttf", CjkLang::Korean), Some(0));
        assert_eq!(file_hint("readme.txt", CjkLang::ChineseSimplified), None);
        assert_eq!(style_penalty("msyh.ttc"), 0);
        assert_eq!(style_penalty("yugothr.ttc"), 0);
        assert_eq!(style_penalty("yugothm.ttc"), 1);
        assert_eq!(style_penalty("msyhbd.ttc"), 2);
        assert_eq!(style_penalty("notosanscjk-bold.otf"), 1);
        // The family name itself can end in a letter that looks like a style
        // suffix.
        assert_eq!(style_penalty("gulim.ttc"), 0);
        assert_eq!(style_penalty("dotum.ttc"), 0);
        assert_eq!(style_penalty("gulimb.ttc"), 2);
        assert_eq!(style_penalty("dotuml.ttc"), 3);
    }

    #[test]
    fn the_decomposed_japanese_name_matches_and_gb_is_not_japanese() {
        // APFS stores this name in NFD: ギ is キ plus U+3099, and ゴ is コ
        // plus U+3099.
        let nfd = "ヒラキ\u{3099}ノ角コ\u{3099}シック W3.ttc";
        let hint = file_hint(&normalize_nfc(nfd).to_lowercase(), CjkLang::Japanese)
            .expect("the NFC Japanese hint");
        assert_eq!(file_hints(CjkLang::Japanese)[hint], "ヒラギノ");
        assert_eq!(file_hint("hiragino sans gb.ttc", CjkLang::Japanese), None);
        assert!(file_hint("hiragino sans gb.ttc", CjkLang::ChineseSimplified).is_some());
    }

    #[test]
    fn face_names_mark_the_language() {
        assert_eq!(
            language_score("Noto Sans CJK SC", CjkLang::ChineseSimplified),
            Some(0)
        );
        let simplified_tc = language_score("Noto Sans CJK TC", CjkLang::ChineseSimplified);
        assert!(simplified_tc > language_score("Noto Sans CJK SC", CjkLang::ChineseSimplified));
        assert_eq!(
            language_score("Noto Sans CJK TC", CjkLang::ChineseTraditional),
            Some(0)
        );
        assert!(
            language_score("Noto Sans CJK SC", CjkLang::ChineseTraditional)
                > language_score("Noto Sans CJK TC", CjkLang::ChineseTraditional)
        );
        assert_eq!(
            language_score("Songti SC", CjkLang::ChineseSimplified),
            Some(0)
        );
        assert!(
            language_score("Songti TC", CjkLang::ChineseSimplified)
                > language_score("Songti SC", CjkLang::ChineseSimplified)
        );
        assert_eq!(
            language_score("Songti TC", CjkLang::ChineseTraditional),
            Some(0)
        );
        assert_eq!(
            language_score("Microsoft JhengHei", CjkLang::ChineseTraditional),
            Some(7)
        );
        assert!(language_score("Noto Sans CJK SC", CjkLang::Japanese).is_none());
        assert!(language_score("Meiryo", CjkLang::Japanese).is_some());
        assert!(language_score("Yu Gothic", CjkLang::Japanese).is_some());
        assert!(language_score("Malgun Gothic", CjkLang::Korean).is_some());
        assert!(language_score("Microsoft YaHei", CjkLang::ChineseSimplified).is_some());
        assert!(language_score("SimHei", CjkLang::ChineseSimplified).is_some());
    }

    #[test]
    fn the_search_sorts_candidates_and_skips_other_scripts() {
        let mut context = context(
            &[
                ("/fonts/msyhbd.ttc", b"x"),
                ("/fonts/msyh.ttc", b"x"),
                ("/fonts/meiryo.ttc", b"x"),
                ("/fonts/readme.txt", b"x"),
            ],
            false,
        );
        let mut out = Vec::new();
        let mut budget = Budget::default();
        scan(
            &mut context,
            "/fonts",
            1,
            CjkLang::ChineseSimplified,
            &mut out,
            &mut budget,
        );
        out.sort_by(|a, b| {
            (a.hint, a.style, a.path.as_str()).cmp(&(b.hint, b.style, b.path.as_str()))
        });
        let paths: Vec<&str> = out.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["/fonts/msyh.ttc", "/fonts/msyhbd.ttc"]);
    }

    #[test]
    fn the_search_enters_vendor_folders() {
        let mut context = context(
            &[
                ("/fonts/truetype/noto/NotoSansCJK-Regular.ttc", b"x"),
                ("/fonts/opentype/noto/NotoSansCJK-Regular.ttc", b"x"),
            ],
            false,
        );
        let mut out = Vec::new();
        let mut budget = Budget::default();
        scan(
            &mut context,
            "/fonts",
            3,
            CjkLang::ChineseSimplified,
            &mut out,
            &mut budget,
        );
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn the_search_budget_reads_names_in_order() {
        let mut context = context(
            &[("/fonts/zmsyh.ttc", b"x"), ("/fonts/amsyh.ttc", b"x")],
            false,
        );
        let mut out = Vec::new();
        let mut budget = Budget { entries: 1 };
        scan(
            &mut context,
            "/fonts",
            1,
            CjkLang::ChineseSimplified,
            &mut out,
            &mut budget,
        );
        let paths: Vec<&str> = out
            .iter()
            .map(|candidate| candidate.path.as_str())
            .collect();
        assert_eq!(paths, ["/fonts/amsyh.ttc"]);
    }

    #[test]
    fn the_environment_can_disable_discovery() {
        let mut host = PureHost::default();
        host.files.insert("/fonts/msyh.ttc".into(), b"x".to_vec());
        host.environment
            .insert("WEAVON_NO_SYSTEM_FONTS".into(), "1".into());
        let mut context = Context::new(Box::new(host));
        assert!(discover(&mut context, CjkLang::ChineseSimplified).is_empty());
    }

    #[test]
    fn sandboxed_hosts_discover_no_font() {
        let mut context = context(&[("/fonts/msyh.ttc", b"x")], true);
        // No listing happens at all, not even in the platform folder.
        assert!(discover(&mut context, CjkLang::ChineseSimplified).is_empty());
    }

    #[test]
    fn discovery_returns_language_hinted_candidates() {
        let mut context = context(
            &[
                ("/fonts/msyhbd.ttc", b"x"),
                ("/fonts/msyh.ttc", b"x"),
                ("/fonts/meiryo.ttc", b"x"),
            ],
            false,
        );
        let found = discover_in(
            &mut context,
            CjkLang::ChineseSimplified,
            vec![("/fonts".to_owned(), 1)],
        );
        let paths: Vec<&str> = found.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["/fonts/msyh.ttc", "/fonts/msyhbd.ttc"]);
        assert!(
            found
                .iter()
                .all(|file| file.lang == Some(CjkLang::ChineseSimplified))
        );
    }
}
