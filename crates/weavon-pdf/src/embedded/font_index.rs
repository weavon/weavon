//! Cross-platform system font index and on-disk cache for the embedded PDF engine.
//!
//! Discovers installed system fonts outside `--sandbox` and without
//! `WEAVON_NO_SYSTEM_FONTS` on macOS, Linux (fontconfig XML `<dir>` and
//! `<include>` declarations parsed in pure Rust plus the standard font folders),
//! and Windows (`%WINDIR%/Fonts` and `%LOCALAPPDATA%/Microsoft/Windows/Fonts`).
//!
//! All filesystem and environment reads route through [`Context::host`], keeping
//! `--sandbox`, `PureHost`, and WebAssembly builds intact. A compact binary cache
//! stores face metadata and `cmap` page bitmaps keyed by directory modification
//! times so subsequent runs skip scanning font folders.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use weavon_core::{Context, PathKind, PathTimes};
use weavon_font::{
    Collection, CoverageSummary, Face, FaceData, FaceStyle, FontLimits, ScriptId,
    grapheme_clusters, is_cluster_visible, normalize_nfc,
};

use super::font::{
    CjkLang, FontClass, FontFile, Role, classify_font_name, language_score, normalize_font_key,
    style_distance_regular,
};

/// Binary cache header magic and format version.
const CACHE_MAGIC: &[u8; 8] = b"WVNFI001";

/// Largest font file read during system indexing (128 MiB). Skips huge
/// bitmap-only color emoji collections while accommodating large CJK `.ttc`
/// files such as `Songti.ttc` and `PingFang.ttc`.
const MAX_INDEX_FILE_BYTES: usize = 128 << 20;

/// Largest cached index file loaded from disk (16 MiB).
const MAX_CACHE_BYTES: usize = 16 << 20;

/// Largest fontconfig XML file parsed on Linux (256 KiB).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const MAX_FONTCONFIG_BYTES: usize = 256 << 10;

/// Maximum recursion depth for `<include>` inside fontconfig XML files.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const MAX_FONTCONFIG_DEPTH: usize = 4;

/// Maximum fontconfig XML files read in one discovery pass.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const MAX_FONTCONFIG_FILES: usize = 64;

/// Maximum directory entries inspected during a cold system font scan.
const MAX_SCAN_ENTRIES: usize = 16_384;

/// Maximum directory recursion depth on Linux/Unix font trees.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const UNIX_FONT_DEPTH: usize = 4;

/// Typographic style class stored in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum IndexedClass {
    Sans = 0,
    Serif = 1,
    Mono = 2,
}

impl IndexedClass {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Serif,
            2 => Self::Mono,
            _ => Self::Sans,
        }
    }

    pub(super) fn matches_body(self, class: FontClass, want_mono: bool) -> bool {
        if want_mono {
            self == Self::Mono
        } else {
            match class {
                FontClass::Sans => self == Self::Sans,
                FontClass::Serif => self == Self::Serif,
            }
        }
    }
}

/// Directory path and last modification timestamp recorded in the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DirStamp {
    pub(super) path: String,
    pub(super) mtime_sec: i64,
    pub(super) mtime_nsec: u32,
}

/// Indexed metadata for one vector font face in a system font file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct IndexedFace {
    /// Index into [`FontIndex::paths`].
    pub(super) path_id: u32,
    /// Face index inside a `.ttc`/`.otc` collection (`0` for single fonts).
    pub(super) face_index: u16,
    /// Preferred or legacy family name.
    pub(super) family: String,
    /// PostScript name.
    pub(super) postscript: String,
    /// Weight, italic flag, and width class.
    pub(super) style: FaceStyle,
    /// Classified style (sans, serif, or monospaced).
    pub(super) class: IndexedClass,
    /// `true` for CFF/OpenType outlines, `false` for TrueType `glyf`.
    pub(super) is_cff: bool,
    /// `true` for hidden interface faces (names starting with `.`).
    pub(super) is_hidden_ui: bool,
    /// `true` for generic pan-Unicode catch-all families.
    pub(super) is_pan_unicode: bool,
    /// Units per em from `head`.
    pub(super) units_per_em: u16,
    /// Measured x-height (`0` if unavailable).
    pub(super) x_height: i16,
    /// Cap height from `OS/2` or `'H'`.
    pub(super) cap_height: i16,
    /// Measured ideographic glyph height (`0` if unavailable).
    pub(super) ideo_height: i16,
    /// Compact script bitmask and BMP/SMP coverage page bitmaps.
    pub(super) coverage: CoverageSummary,
}

/// Cached index of embeddable vector system font faces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FontIndex {
    /// Root directories configured for this scan.
    pub(super) roots: Vec<String>,
    /// All watched directories (roots plus scanned subdirectories) with mtimes.
    pub(super) watched: Vec<DirStamp>,
    /// Deduplicated font file paths referenced by `IndexedFace::path_id`.
    pub(super) paths: Vec<String>,
    /// Indexed vector faces.
    pub(super) faces: Vec<IndexedFace>,
}

/// A ranked fallback candidate returned by [`FontIndex::candidates_for_cluster`].
#[derive(Clone, Debug)]
pub(super) struct RankedCandidate {
    pub(super) path: String,
    pub(super) face_index: usize,
    pub(super) family: String,
    pub(super) class: IndexedClass,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CandidateRank<'a> {
    effective_tier: u8,
    hidden_rank: u8,
    class_mismatch: u8,
    pref: u16,
    italic_mismatch: u8,
    weight_dist: u16,
    width_dist: u16,
    path: &'a str,
    face_index: u16,
}

/// Process-wide in-memory cache so repeated conversions avoid disk I/O.
struct ProcessCache {
    cache_path: Option<String>,
    index: Arc<FontIndex>,
}

static PROCESS_CACHE: Mutex<Option<ProcessCache>> = Mutex::new(None);

/// Returns `true` when system font discovery is disabled by `--sandbox` or
/// `WEAVON_NO_SYSTEM_FONTS`.
pub(super) fn system_fonts_disabled(context: &mut Context) -> bool {
    context.host().is_sandboxed()
        || context
            .host()
            .environment_variable("WEAVON_NO_SYSTEM_FONTS")
            .is_some_and(|value| !value.is_empty() && value != "0")
}

/// Loads the system font index from the in-process or on-disk cache, or scans
/// system font folders on a cache miss. Returns `(index, cache_hit)`.
///
/// Returns an empty index without touching the filesystem when `--sandbox` or
/// `WEAVON_NO_SYSTEM_FONTS` is active.
pub(super) fn load_or_build(context: &mut Context) -> (Arc<FontIndex>, bool) {
    if system_fonts_disabled(context) {
        return (Arc::new(FontIndex::default()), false);
    }
    let roots = platform_font_dirs(context);
    let cache = cache_file_path(context);
    load_or_build_in(context, &roots, cache.as_deref())
}

/// Testable core of [`load_or_build`] accepting explicit `(dir, depth)` roots and
/// an optional cache file path.
pub(super) fn load_or_build_in(
    context: &mut Context,
    roots: &[(String, usize)],
    cache_path: Option<&str>,
) -> (Arc<FontIndex>, bool) {
    if system_fonts_disabled(context) {
        return (Arc::new(FontIndex::default()), false);
    }
    let root_paths: Vec<String> = roots.iter().map(|(d, _)| d.clone()).collect();

    // 1. Check in-process cache.
    if let Ok(guard) = PROCESS_CACHE.lock()
        && let Some(cached) = guard.as_ref()
        && cached.cache_path.as_deref() == cache_path
        && cached.index.roots == root_paths
        && stamps_fresh(context, &cached.index.watched)
    {
        return (Arc::clone(&cached.index), true);
    }

    // 2. Check on-disk cache.
    if let Some(path) = cache_path
        && let Ok(bytes) = context.host().read_file_limited(path, MAX_CACHE_BYTES)
        && let Some(index) = FontIndex::deserialize(&bytes)
        && index.roots == root_paths
        && stamps_fresh(context, &index.watched)
    {
        let arc = Arc::new(index);
        store_process_cache(cache_path, &arc);
        return (arc, true);
    }

    // 3. Cold scan of font folders.
    let index = scan_dirs(context, roots);
    if let Some(path) = cache_path {
        let encoded = index.serialize();
        write_cache(context, path, &encoded);
    }
    let arc = Arc::new(index);
    store_process_cache(cache_path, &arc);
    (arc, false)
}

fn store_process_cache(cache_path: Option<&str>, index: &Arc<FontIndex>) {
    if let Ok(mut guard) = PROCESS_CACHE.lock() {
        *guard = Some(ProcessCache {
            cache_path: cache_path.map(str::to_owned),
            index: Arc::clone(index),
        });
    }
}

fn dir_stamp(context: &mut Context, dir: &str) -> Option<DirStamp> {
    let times: PathTimes = context.host().path_times(dir).ok()?;
    Some(DirStamp {
        path: dir.to_owned(),
        mtime_sec: times.modified.unix_seconds,
        mtime_nsec: times.modified.nanoseconds,
    })
}

fn stamps_fresh(context: &mut Context, watched: &[DirStamp]) -> bool {
    if watched.is_empty() {
        return false;
    }
    watched.iter().all(|stamp| {
        context
            .host()
            .path_times(&stamp.path)
            .ok()
            .is_some_and(|t| {
                t.modified.unix_seconds == stamp.mtime_sec
                    && t.modified.nanoseconds == stamp.mtime_nsec
            })
    })
}

fn write_cache(context: &mut Context, path: &str, bytes: &[u8]) {
    if let Some((parent, _)) = path.rsplit_once('/')
        && !parent.is_empty()
    {
        let _ = context.host().create_directory(parent, true);
    }
    let tmp = format!("{path}.tmp");
    if context.host().write_file(&tmp, bytes).is_ok() {
        if context.host().rename(&tmp, path).is_err() {
            let _ = context.host().remove_file(&tmp);
            let _ = context.host().write_file(path, bytes);
        }
    } else {
        let _ = context.host().write_file(path, bytes);
    }
}

/// Resolves the cache file path through `Context::host().environment_variable`.
fn cache_file_path(context: &mut Context) -> Option<String> {
    if let Some(custom) = context.host().environment_variable("WEAVON_FONT_CACHE") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.replace('\\', "/"));
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = context.host().environment_variable("HOME")
        && !home.is_empty()
    {
        return Some(format!(
            "{}/Library/Caches/weavon/font-index-v1.bin",
            home.trim_end_matches('/')
        ));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = context.host().environment_variable("XDG_CACHE_HOME")
            && !xdg.is_empty()
        {
            return Some(format!(
                "{}/weavon/font-index-v1.bin",
                xdg.trim_end_matches('/')
            ));
        }
        if let Some(home) = context.host().environment_variable("HOME")
            && !home.is_empty()
        {
            return Some(format!(
                "{}/.cache/weavon/font-index-v1.bin",
                home.trim_end_matches('/')
            ));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(local) = context.host().environment_variable("LOCALAPPDATA")
        && !local.is_empty()
    {
        return Some(format!(
            "{}/weavon/cache/font-index-v1.bin",
            local.replace('\\', "/").trim_end_matches('/')
        ));
    }
    context
        .state
        .user_data_dir
        .as_deref()
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}/font-index-v1.bin", d.trim_end_matches('/')))
}

/// Returns platform system font directories with search depths.
pub(super) fn platform_font_dirs(context: &mut Context) -> Vec<(String, usize)> {
    let var = |ctx: &mut Context, name: &str| {
        ctx.host()
            .environment_variable(name)
            .filter(|v| !v.is_empty())
            .map(|v| v.replace('\\', "/"))
    };
    #[cfg(target_os = "macos")]
    {
        let mut dirs = vec![
            ("/System/Library/Fonts".to_owned(), 1),
            ("/System/Library/Fonts/Supplemental".to_owned(), 1),
            ("/Library/Fonts".to_owned(), 1),
        ];
        if let Some(home) = var(context, "HOME") {
            dirs.push((format!("{}/Library/Fonts", home.trim_end_matches('/')), 2));
        }
        dirs
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut dirs = collect_fontconfig_dirs(context);
        let mut defaults = vec![
            "/usr/share/fonts".to_owned(),
            "/usr/local/share/fonts".to_owned(),
        ];
        if let Some(xdg) = var(context, "XDG_DATA_HOME") {
            defaults.push(format!("{}/fonts", xdg.trim_end_matches('/')));
        }
        if let Some(home) = var(context, "HOME") {
            let base = home.trim_end_matches('/');
            defaults.push(format!("{base}/.local/share/fonts"));
            defaults.push(format!("{base}/.fonts"));
        }
        for d in defaults {
            if !dirs.iter().any(|(existing, _)| existing == &d) {
                dirs.push((d, UNIX_FONT_DEPTH));
            }
        }
        dirs
    }
    #[cfg(target_os = "windows")]
    {
        let win = var(context, "WINDIR").unwrap_or_else(|| "C:/Windows".to_owned());
        let mut dirs = vec![(format!("{}/Fonts", win.trim_end_matches('/')), 1)];
        if let Some(local) = var(context, "LOCALAPPDATA") {
            dirs.push((
                format!("{}/Microsoft/Windows/Fonts", local.trim_end_matches('/')),
                1,
            ));
        } else if let Some(profile) = var(context, "USERPROFILE") {
            dirs.push((
                format!(
                    "{}/AppData/Local/Microsoft/Windows/Fonts",
                    profile.trim_end_matches('/')
                ),
                1,
            ));
        }
        dirs
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = (context, var);
        Vec::new()
    }
}

/// Parses Linux fontconfig configuration files in pure Rust to extract `<dir>`
/// font folders without linking `libfontconfig`.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(super) fn collect_fontconfig_dirs(context: &mut Context) -> Vec<(String, usize)> {
    let mut seeds = Vec::new();
    if let Some(file) = context.host().environment_variable("FONTCONFIG_FILE")
        && !file.is_empty()
    {
        seeds.push(file.to_string());
    }
    seeds.push("/etc/fonts/fonts.conf".to_owned());
    seeds.push("/etc/fonts/local.conf".to_owned());
    if let Some(xdg) = context.host().environment_variable("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        seeds.push(format!(
            "{}/fontconfig/fonts.conf",
            xdg.trim_end_matches('/')
        ));
    } else if let Some(home) = context.host().environment_variable("HOME")
        && !home.is_empty()
    {
        let base = home.trim_end_matches('/');
        seeds.push(format!("{base}/.config/fontconfig/fonts.conf"));
        seeds.push(format!("{base}/.fonts.conf"));
    }

    let mut out = Vec::new();
    let mut visited_files = HashSet::new();
    for seed in seeds {
        parse_fontconfig_file(context, &seed, 0, &mut visited_files, &mut out);
    }
    out
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_fontconfig_file(
    context: &mut Context,
    path: &str,
    depth: usize,
    visited: &mut HashSet<String>,
    out: &mut Vec<(String, usize)>,
) {
    if depth >= MAX_FONTCONFIG_DEPTH || visited.len() >= MAX_FONTCONFIG_FILES {
        return;
    }
    if !visited.insert(path.to_owned()) {
        return;
    }
    let Ok(bytes) = context.host().read_file_limited(path, MAX_FONTCONFIG_BYTES) else {
        return;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return;
    };
    let parent_dir = path.rsplit_once('/').map_or("/", |(p, _)| p);
    let cleaned = strip_xml_comments(text);
    let mut includes = Vec::new();
    for (tag, prefix, value) in extract_fontconfig_tags(&cleaned) {
        let resolved = resolve_fc_path(context, prefix.as_deref(), &value, parent_dir);
        if resolved.is_empty() {
            continue;
        }
        if tag == "dir" {
            if !out.iter().any(|(d, _)| d == &resolved) {
                out.push((resolved, UNIX_FONT_DEPTH));
            }
        } else if tag == "include" {
            includes.push(resolved);
        }
    }
    for inc in includes {
        if context.host().path_kind(&inc, true).ok() == Some(PathKind::Directory) {
            if let Ok(mut names) = context.host().list_directory(&inc) {
                names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                for name in names {
                    if name.ends_with(".conf") {
                        let child = format!("{}/{}", inc.trim_end_matches('/'), name);
                        parse_fontconfig_file(context, &child, depth + 1, visited, out);
                    }
                }
            }
        } else {
            parse_fontconfig_file(context, &inc, depth + 1, visited, out);
        }
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn strip_xml_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Extracts `(tag_name, optional_prefix_attr, inner_text)` for `<dir>` and
/// `<include>` elements in fontconfig XML.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn extract_fontconfig_tags(xml: &str) -> Vec<(&'static str, Option<String>, String)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();
    while pos < bytes.len() {
        let Some(rel) = xml[pos..].find('<') else {
            break;
        };
        let open = pos + rel;
        let tail = &xml[open + 1..];
        let tag = if tail.starts_with("dir")
            && tail
                .as_bytes()
                .get(3)
                .is_some_and(|b| matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            "dir"
        } else if tail.starts_with("include")
            && tail
                .as_bytes()
                .get(7)
                .is_some_and(|b| matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            "include"
        } else {
            pos = open + 1;
            continue;
        };
        let Some(gt_rel) = tail.find('>') else {
            break;
        };
        let header = &tail[tag.len()..gt_rel];
        let content_start = open + 1 + gt_rel + 1;
        let close_pat = if tag == "dir" { "</dir>" } else { "</include>" };
        let Some(close_rel) = xml[content_start..].find(close_pat) else {
            pos = content_start;
            continue;
        };
        let inner = xml[content_start..content_start + close_rel].trim();
        if !inner.is_empty() {
            let prefix = extract_attr(header, "prefix");
            out.push((tag, prefix, inner.to_owned()));
        }
        pos = content_start + close_rel + close_pat.len();
    }
    out
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn extract_attr(header: &str, name: &str) -> Option<String> {
    let idx = header.find(name)?;
    let after = header[idx + name.len()..].trim_start();
    let after = after.strip_prefix('=')?.trim_start();
    let quote = after.bytes().next()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let rest = &after[1..];
    let end = rest.find(char::from(quote))?;
    Some(rest[..end].to_owned())
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn resolve_fc_path(
    context: &mut Context,
    prefix: Option<&str>,
    raw: &str,
    parent_dir: &str,
) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return match context.host().environment_variable("HOME") {
            Some(home) if !home.is_empty() => format!("{}/{rest}", home.trim_end_matches('/')),
            _ => String::new(),
        };
    }
    match prefix {
        Some("xdg") => {
            if let Some(xdg) = context.host().environment_variable("XDG_DATA_HOME")
                && !xdg.is_empty()
            {
                return format!(
                    "{}/{}",
                    xdg.trim_end_matches('/'),
                    trimmed.trim_start_matches('/')
                );
            }
            if let Some(home) = context.host().environment_variable("HOME")
                && !home.is_empty()
            {
                return format!(
                    "{}/.local/share/{}",
                    home.trim_end_matches('/'),
                    trimmed.trim_start_matches('/')
                );
            }
            String::new()
        }
        Some("relative") => {
            if trimmed.starts_with('/') {
                trimmed.to_owned()
            } else {
                format!("{}/{}", parent_dir.trim_end_matches('/'), trimmed)
            }
        }
        _ => {
            if trimmed.starts_with('/') {
                trimmed.to_owned()
            } else {
                format!("{}/{}", parent_dir.trim_end_matches('/'), trimmed)
            }
        }
    }
}

fn scan_dirs(context: &mut Context, roots: &[(String, usize)]) -> FontIndex {
    let mut index = FontIndex {
        roots: roots.iter().map(|(d, _)| d.clone()).collect(),
        watched: Vec::new(),
        paths: Vec::new(),
        faces: Vec::new(),
    };
    let mut seen_dirs = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut remaining = MAX_SCAN_ENTRIES;
    let limits = FontLimits::default();

    for (dir, depth) in roots {
        scan_dir_rec(
            context,
            dir,
            *depth,
            &limits,
            &mut seen_dirs,
            &mut seen_files,
            &mut remaining,
            &mut index,
        );
    }
    index
}

#[expect(
    clippy::too_many_arguments,
    reason = "recursive directory scan carries limits, dedup sets, budget, and output index"
)]
fn scan_dir_rec(
    context: &mut Context,
    dir: &str,
    depth: usize,
    limits: &FontLimits,
    seen_dirs: &mut HashSet<String>,
    seen_files: &mut HashSet<String>,
    remaining: &mut usize,
    index: &mut FontIndex,
) {
    if depth == 0 || *remaining == 0 || !seen_dirs.insert(dir.to_owned()) {
        return;
    }
    let Ok(mut names) = context.host().list_directory(dir) else {
        return;
    };
    if let Some(stamp) = dir_stamp(context, dir) {
        index.watched.push(stamp);
    }
    names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let prefix = dir.trim_end_matches('/');
    for entry in names {
        if *remaining == 0 {
            return;
        }
        *remaining -= 1;
        let name = entry.as_str();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let path = format!("{prefix}/{name}");
        let lower = normalize_nfc(name).to_lowercase();
        if is_font_extension(&lower) {
            if is_skipped_non_vector_file(&lower) || !seen_files.insert(path.clone()) {
                continue;
            }
            index_font_file(context, &path, limits, index);
        } else if depth > 1
            && context.host().path_kind(&path, true).ok() == Some(PathKind::Directory)
        {
            scan_dir_rec(
                context,
                &path,
                depth - 1,
                limits,
                seen_dirs,
                seen_files,
                remaining,
                index,
            );
        }
    }
}

fn is_font_extension(lower: &str) -> bool {
    [".ttf", ".otf", ".ttc", ".otc"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Skips known bitmap-only emoji collections and placeholder-box LastResort
/// fonts during cold scans so indexing does not read 180+ MiB files that can
/// never be embedded.
fn is_skipped_non_vector_file(lower: &str) -> bool {
    matches!(
        lower,
        "lastresort.otf"
            | "lastresort.ttf"
            | "apple color emoji.ttc"
            | "apple color emoji.ttf"
            | "noto color emoji.ttf"
            | "notocoloremoji.ttf"
            | "notocoloremoji-regular.ttf"
    )
}

fn index_font_file(context: &mut Context, path: &str, limits: &FontLimits, index: &mut FontIndex) {
    let Ok(bytes) = context.host().read_font(path, MAX_INDEX_FILE_BYTES) else {
        return;
    };
    let Ok(collection) = Collection::parse(&bytes, limits) else {
        return;
    };
    let mut path_id: Option<u32> = None;
    for face_idx in 0..collection.len() {
        let Ok(face) = collection.face(face_idx) else {
            continue;
        };
        if face.is_bitmap_only() || face.is_many_to_one_cmap() {
            continue;
        }
        if face.is_cid_keyed_cff() && face.cid_map().is_none() {
            continue;
        }
        let family = face
            .family_name()
            .or_else(|| face.postscript_name())
            .unwrap_or_default();
        let postscript = face.postscript_name().unwrap_or_else(|| family.clone());
        let ps_lower = postscript.to_ascii_lowercase();
        let fam_lower = family.to_ascii_lowercase();
        if fam_lower.contains("lastresort") || ps_lower.contains("lastresort") {
            continue;
        }
        let coverage = face.coverage_summary();
        if coverage.bmp_pages == [0; 4] && coverage.smp_pages == 0 {
            continue;
        }
        let pid = match path_id {
            Some(id) => id,
            None => {
                let Ok(id) = u32::try_from(index.paths.len()) else {
                    return;
                };
                index.paths.push(path.to_owned());
                path_id = Some(id);
                id
            }
        };
        let Ok(face_index) = u16::try_from(face_idx) else {
            continue;
        };
        let metrics = face.metrics();
        let class = classify_indexed_face(&postscript, &family, &face, metrics.is_fixed_pitch);
        let is_hidden_ui = family.starts_with('.') || postscript.starts_with('.');
        let is_pan_unicode = is_pan_unicode_name(&fam_lower) || is_pan_unicode_name(&ps_lower);
        index.faces.push(IndexedFace {
            path_id: pid,
            face_index,
            family,
            postscript,
            style: face.style(),
            class,
            is_cff: face.outline_format() == weavon_font::OutlineFormat::Cff,
            is_hidden_ui,
            is_pan_unicode,
            units_per_em: face.units_per_em(),
            x_height: face.measured_x_height().unwrap_or(0),
            cap_height: metrics.cap_height,
            ideo_height: face.measured_ideographic_height().unwrap_or(0),
            coverage,
        });
    }
}

fn classify_indexed_face(
    ps: &str,
    family: &str,
    face: &weavon_font::Face<'_>,
    is_fixed_pitch: bool,
) -> IndexedClass {
    let lower_fam = family.to_ascii_lowercase();
    let lower_ps = ps.to_ascii_lowercase();
    if is_fixed_pitch
        || lower_fam.contains("mono")
        || lower_fam.contains("courier")
        || lower_fam.contains("menlo")
        || lower_fam.contains("consolas")
        || lower_fam.contains("cousine")
        || lower_ps.contains("mono")
    {
        return IndexedClass::Mono;
    }
    for name in [ps, family] {
        if let Some(c) = classify_font_name(name) {
            return match c {
                FontClass::Sans => IndexedClass::Sans,
                FontClass::Serif => IndexedClass::Serif,
            };
        }
    }
    // Additional script-specific serif markers (Arabic Naskh/Geeza, Indic MT,
    // Hebrew Frank/David, STIX math/text, DejaVu Serif, Liberation Serif).
    for name in [&lower_fam, &lower_ps] {
        if [
            "naskh",
            "amiri",
            "al nile",
            "alnile",
            "devanagarimt",
            "devanagari mt",
            "itfdevanagari",
            "stix",
            "david",
            "frank",
            "sylfaen",
            "mshtakan",
            "angsana",
            "cordia",
            "browallia",
            "freeserif",
        ]
        .iter()
        .any(|tok| name.contains(tok))
        {
            return IndexedClass::Serif;
        }
        if [
            "kohinoor",
            "sangam",
            "thonburi",
            "ayuthaya",
            "krungthep",
            "sathu",
            "silom",
            "sukhumvit",
            "damascus",
            "sfarabic",
            "sfhebrew",
            "sfarmenian",
            "sfgeorgian",
            "tahoma",
            "segoe",
            "calibri",
            "dejavu sans",
            "liberation sans",
            "freesans",
            "geneva",
        ]
        .iter()
        .any(|tok| name.contains(tok))
        {
            return IndexedClass::Sans;
        }
    }
    match face.os2_is_serif() {
        Some(true) => IndexedClass::Serif,
        Some(false) | None => IndexedClass::Sans,
    }
}

fn is_pan_unicode_name(lower: &str) -> bool {
    [
        "arial unicode",
        "arialunicode",
        "unifont",
        "code2000",
        "symbola",
        "apple symbols",
        "applesymbols",
        "noto sans symbols",
        "notosanssymbols",
        "seguisym",
    ]
    .iter()
    .any(|tok| lower.contains(tok))
}

fn is_ornamental_or_calligraphic(lower: &str) -> bool {
    [
        "nastaliq",
        "nastaleeq",
        "thuluth",
        "kufi",
        "ruqaa",
        "diwan",
        "mishafi",
        "farah",
        "waseem",
        "sana",
        "muna",
        "papyrus",
        "zapfino",
        "snell",
        "chalk",
        "marker",
        "bradley",
        "trattatello",
        "luminari",
        "herculanum",
        "braille",
        "wingdings",
        "webdings",
        "keyboard",
        "comic",
        "party",
        "savoye",
        "signpainter",
        "noteworthy",
    ]
    .iter()
    .any(|tok| lower.contains(tok))
}

/// Curated clean text-family preference score for `script` (`0..=50` for
/// preferred clean families, `500` for normal neutral faces, `900` for
/// ornamental/calligraphic/display faces).
fn script_preference(
    script: ScriptId,
    doc_lang: Option<CjkLang>,
    body_class: FontClass,
    lower_fam: &str,
    lower_ps: &str,
) -> u16 {
    if is_ornamental_or_calligraphic(lower_fam) || is_ornamental_or_calligraphic(lower_ps) {
        return 900;
    }
    let preferred: &[&str] = match script {
        ScriptId::Arabic => match body_class {
            FontClass::Serif => &[
                "geeza pro",
                "geezapro",
                "noto naskh arabic",
                "notonaskharabic",
                "amiri",
                "times new roman",
                "al nile",
                "damascus",
                "arial",
            ],
            FontClass::Sans => &[
                "sf arabic",
                "sfarabic",
                "geeza pro",
                "geezapro",
                "damascus",
                "noto sans arabic",
                "notosansarabic",
                "arial",
                "tahoma",
                "segoe ui",
            ],
        },
        ScriptId::Hebrew => match body_class {
            FontClass::Serif => &[
                "times new roman",
                "noto serif hebrew",
                "frank ruehl",
                "david",
                "arial hebrew",
                "arialhb",
                "sf hebrew",
                "sfhebrew",
            ],
            FontClass::Sans => &[
                "arial hebrew",
                "arialhb",
                "sf hebrew",
                "sfhebrew",
                "noto sans hebrew",
                "notosanshebrew",
                "arial",
                "tahoma",
                "segoe ui",
            ],
        },
        ScriptId::Devanagari => match body_class {
            FontClass::Serif => &[
                "devanagari mt",
                "devanagarimt",
                "itf devanagari",
                "itfdevanagari",
                "noto serif devanagari",
                "kohinoor devanagari",
                "kohinoor",
            ],
            FontClass::Sans => &[
                "kohinoor devanagari",
                "kohinoor",
                "devanagari sangam",
                "noto sans devanagari",
                "notosansdevanagari",
                "nirmala ui",
                "mangal",
            ],
        },
        ScriptId::Thai => match body_class {
            FontClass::Serif => &[
                "angsana",
                "cordia",
                "noto serif thai",
                "thonburi",
                "sathu",
                "ayuthaya",
            ],
            FontClass::Sans => &[
                "thonburi",
                "noto sans thai",
                "notosansthai",
                "sukhumvit",
                "ayuthaya",
                "krungthep",
                "sathu",
                "tahoma",
                "leelawadee",
            ],
        },
        ScriptId::Armenian => match body_class {
            FontClass::Serif => &[
                "mshtakan",
                "noto serif armenian",
                "sylfaen",
                "noto sans armenian",
                "sf armenian",
                "sfarmenian",
            ],
            FontClass::Sans => &[
                "noto sans armenian",
                "notosansarmenian",
                "sf armenian",
                "sfarmenian",
                "mshtakan",
                "dejavu sans",
                "segoe ui",
            ],
        },
        ScriptId::Georgian => match body_class {
            FontClass::Serif => &[
                "noto serif georgian",
                "sylfaen",
                "sf georgian",
                "sfgeorgian",
                "noto sans georgian",
                "dejavu serif",
            ],
            FontClass::Sans => &[
                "sf georgian",
                "sfgeorgian",
                "noto sans georgian",
                "notosansgeorgian",
                "dejavu sans",
                "segoe ui",
                "menlo",
            ],
        },
        ScriptId::Hangul => match body_class {
            FontClass::Serif => &[
                "applemyungjo",
                "myungjo",
                "myeongjo",
                "batang",
                "noto serif kr",
                "noto serif cjk kr",
                "nanum myeongjo",
            ],
            FontClass::Sans => &[
                "apple sd gothic",
                "applesdgothic",
                "malgun",
                "nanum gothic",
                "nanumgothic",
                "noto sans kr",
                "noto sans cjk kr",
                "applegothic",
                "gulim",
                "dotum",
            ],
        },
        ScriptId::Kana => match body_class {
            FontClass::Serif => &[
                "hiragino mincho",
                "hiramin",
                "yu mincho",
                "yumin",
                "ms mincho",
                "noto serif jp",
                "noto serif cjk jp",
                "ipam",
            ],
            FontClass::Sans => &[
                "hiragino sans",
                "hiragino kaku",
                "hirakaku",
                "meiryo",
                "yu gothic",
                "yugoth",
                "noto sans jp",
                "noto sans cjk jp",
                "aquakana",
                "ipag",
                "stheiti",
            ],
        },
        ScriptId::Han | ScriptId::FullwidthPunct => {
            if let Some(lang) = doc_lang
                && let Some(score) =
                    language_score(lower_fam, lang).or_else(|| language_score(lower_ps, lang))
            {
                return u16::try_from(score).unwrap_or(50);
            }
            match body_class {
                FontClass::Serif => &[
                    "songti",
                    "simsun",
                    "mingliu",
                    "hiragino mincho",
                    "noto serif cjk",
                    "noto serif sc",
                ],
                FontClass::Sans => &[
                    "stheiti",
                    "pingfang",
                    "msyh",
                    "microsoft yahei",
                    "hiragino sans",
                    "apple sd gothic",
                    "applesdgothic",
                    "noto sans cjk",
                    "noto sans sc",
                ],
            }
        }
        ScriptId::Math => &[
            "stix two math",
            "stixtwomath",
            "stixgeneral",
            "stix general",
            "cambria math",
            "latin modern math",
            "dejavu math",
            "apple symbols",
        ],
        ScriptId::Symbols => &[
            "apple symbols",
            "applesymbols",
            "dejavu sans",
            "noto sans symbols",
            "segoe ui symbol",
            "menlo",
            "arial unicode",
        ],
        ScriptId::Emoji => &[
            "noto emoji",
            "notoemoji",
            "segoe ui emoji",
            "symbola",
            "apple symbols",
        ],
        ScriptId::Greek | ScriptId::Cyrillic | ScriptId::Latin => match body_class {
            FontClass::Serif => &[
                "times new roman",
                "georgia",
                "stix two text",
                "liberation serif",
                "dejavu serif",
                "noto serif",
                "pt serif",
                "cambria",
            ],
            FontClass::Sans => &[
                "arial",
                "helvetica",
                "liberation sans",
                "dejavu sans",
                "noto sans",
                "segoe ui",
                "geneva",
                "avenir",
            ],
        },
        _ => &[],
    };
    preferred
        .iter()
        .position(|tok| lower_fam.contains(tok) || lower_ps.contains(tok))
        .map_or(500, |pos| u16::try_from(pos).unwrap_or(50))
}

impl FontIndex {
    /// Returns ranked fallback candidates whose `cmap` page bitmap may cover
    /// every visible code point in `cluster`, ordered by the 5-tier fallback
    /// rule, style class match, and weight/italic match.
    #[expect(
        clippy::too_many_arguments,
        reason = "candidate lookup needs cluster, script, document language, style class, weight, italic, mono, and preferred family"
    )]
    pub(super) fn candidates_for_cluster(
        &self,
        cluster: &str,
        script: ScriptId,
        doc_lang: Option<CjkLang>,
        body_class: FontClass,
        want_weight: u16,
        want_italic: bool,
        want_mono: bool,
        prefer_family_key: Option<&str>,
        limit: usize,
    ) -> Vec<RankedCandidate> {
        let mut scored: Vec<(CandidateRank<'_>, usize)> = Vec::new();

        for (idx, face) in self.faces.iter().enumerate() {
            if !face.coverage.may_cover_cluster(cluster) {
                continue;
            }
            let Some(path) = self.paths.get(face.path_id as usize) else {
                continue;
            };
            let lower_fam = face.family.to_ascii_lowercase();
            let lower_ps = face.postscript.to_ascii_lowercase();
            let fam_key: String = lower_fam
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            let same_family =
                prefer_family_key.is_some_and(|pref| !pref.is_empty() && fam_key == pref);
            let matches_doc_lang = matches!(
                script,
                ScriptId::Han | ScriptId::Kana | ScriptId::Hangul | ScriptId::FullwidthPunct
            ) && doc_lang.is_some_and(|lang| {
                language_score(&face.postscript, lang)
                    .or_else(|| language_score(&face.family, lang))
                    .is_some()
            });
            let tier_rank = if same_family {
                0u8
            } else if matches_doc_lang && !face.is_pan_unicode {
                1u8
            } else if face.coverage.has_script(script) && !face.is_pan_unicode {
                2u8
            } else if !face.is_pan_unicode {
                3u8
            } else {
                4u8
            };

            let hidden_rank = u8::from(face.is_hidden_ui);
            let class_mismatch = u8::from(!face.class.matches_body(body_class, want_mono));
            let pref = script_preference(script, doc_lang, body_class, &lower_fam, &lower_ps);
            let italic_mismatch = u8::from(face.style.italic != want_italic);
            let weight_dist = face.style.weight.abs_diff(want_weight);
            let width_dist = face.style.width.abs_diff(5);

            // For curated non-CJK scripts, style class match comes ahead of
            // family preference; ornamental fonts (pref >= 900) are always
            // demoted behind clean text fonts of either class.
            let ornamental = u8::from(pref >= 900);
            let effective_tier = tier_rank.saturating_add(ornamental * 2);

            scored.push((
                CandidateRank {
                    effective_tier,
                    hidden_rank,
                    class_mismatch,
                    pref,
                    italic_mismatch,
                    weight_dist,
                    width_dist,
                    path: path.as_str(),
                    face_index: face.face_index,
                },
                idx,
            ));
        }

        scored.sort_by(|a, b| a.0.cmp(&b.0));
        scored
            .into_iter()
            .take(limit)
            .filter_map(|(_, idx)| {
                let face = self.faces.get(idx)?;
                let path = self.paths.get(face.path_id as usize)?.clone();
                Some(RankedCandidate {
                    path,
                    face_index: usize::from(face.face_index),
                    family: face.family.clone(),
                    class: face.class,
                })
            })
            .collect()
    }

    /// Finds a bold companion face (`weight >= 600`, upright) in the same family
    /// as `family`.
    pub(super) fn bold_companion_for(
        &self,
        family: &str,
        want_weight: u16,
    ) -> Option<(String, usize)> {
        let target_key: String = family
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if target_key.is_empty() {
            return None;
        }
        self.faces
            .iter()
            .filter_map(|face| {
                if face.style.italic || !face.style.is_bold() {
                    return None;
                }
                let key: String = face
                    .family
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                if key != target_key {
                    return None;
                }
                let path = self.paths.get(face.path_id as usize)?;
                Some((
                    (
                        u8::from(face.is_hidden_ui),
                        face.style.weight.abs_diff(want_weight),
                        face.style.width.abs_diff(5),
                        path.as_str(),
                        face.face_index,
                    ),
                    (path.clone(), usize::from(face.face_index)),
                ))
            })
            .min_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, hit)| hit)
    }

    /// Returns the file and face index of the regular face of the family
    /// that `name` names, or `None` when no indexed family matches. A name
    /// matches a face's family name or its PostScript name after
    /// normalization, and the face closest to the regular style wins.
    pub(super) fn family_file(&self, name: &str) -> Option<FontFile> {
        let target = normalize_font_key(name);
        if target.is_empty() {
            return None;
        }
        self.faces
            .iter()
            .filter_map(|face| {
                let rank = if normalize_font_key(&face.family) == target {
                    0
                } else if normalize_font_key(&face.postscript) == target {
                    1
                } else {
                    return None;
                };
                let path = self.paths.get(face.path_id as usize)?;
                Some((
                    (
                        rank,
                        style_distance_regular(face.style),
                        path.as_str(),
                        face.face_index,
                    ),
                    FontFile {
                        path: path.clone(),
                        index: Some(usize::from(face.face_index)),
                        lang: None,
                    },
                ))
            })
            .min_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, file)| file)
    }

    /// Serializes the index into the compact `WVNFI001` binary format.
    pub(super) fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.faces.len() * 96 + 256);
        out.extend_from_slice(CACHE_MAGIC);
        put_u32(&mut out, self.roots.len() as u32);
        for root in &self.roots {
            put_str(&mut out, root);
        }
        put_u32(&mut out, self.watched.len() as u32);
        for stamp in &self.watched {
            put_str(&mut out, &stamp.path);
            out.extend_from_slice(&stamp.mtime_sec.to_le_bytes());
            out.extend_from_slice(&stamp.mtime_nsec.to_le_bytes());
        }
        put_u32(&mut out, self.paths.len() as u32);
        for path in &self.paths {
            put_str(&mut out, path);
        }
        put_u32(&mut out, self.faces.len() as u32);
        for face in &self.faces {
            put_u32(&mut out, face.path_id);
            out.extend_from_slice(&face.face_index.to_le_bytes());
            put_str(&mut out, &face.family);
            put_str(&mut out, &face.postscript);
            out.extend_from_slice(&face.style.weight.to_le_bytes());
            out.extend_from_slice(&face.style.width.to_le_bytes());
            let flags = u8::from(face.style.italic)
                | (u8::from(face.is_cff) << 1)
                | (u8::from(face.is_hidden_ui) << 2)
                | (u8::from(face.is_pan_unicode) << 3)
                | ((face.class as u8) << 4);
            out.push(flags);
            out.extend_from_slice(&face.units_per_em.to_le_bytes());
            out.extend_from_slice(&face.x_height.to_le_bytes());
            out.extend_from_slice(&face.cap_height.to_le_bytes());
            out.extend_from_slice(&face.ideo_height.to_le_bytes());
            out.extend_from_slice(&face.coverage.script_mask.to_le_bytes());
            for word in face.coverage.bmp_pages {
                out.extend_from_slice(&word.to_le_bytes());
            }
            out.extend_from_slice(&face.coverage.smp_pages.to_le_bytes());
        }
        out
    }

    /// Deserializes a `WVNFI001` cache buffer, returning `None` if corrupt or
    /// truncated.
    pub(super) fn deserialize(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..8)? != CACHE_MAGIC {
            return None;
        }
        let mut cur = &bytes[8..];
        let root_count = take_u32(&mut cur)? as usize;
        if root_count > 1024 {
            return None;
        }
        let mut roots = Vec::with_capacity(root_count);
        for _ in 0..root_count {
            roots.push(take_str(&mut cur)?);
        }
        let watched_count = take_u32(&mut cur)? as usize;
        if watched_count > 4096 {
            return None;
        }
        let mut watched = Vec::with_capacity(watched_count);
        for _ in 0..watched_count {
            let path = take_str(&mut cur)?;
            let mtime_sec = take_i64(&mut cur)?;
            let mtime_nsec = take_u32(&mut cur)?;
            watched.push(DirStamp {
                path,
                mtime_sec,
                mtime_nsec,
            });
        }
        let path_count = take_u32(&mut cur)? as usize;
        if path_count > 65_536 {
            return None;
        }
        let mut paths = Vec::with_capacity(path_count);
        for _ in 0..path_count {
            paths.push(take_str(&mut cur)?);
        }
        let face_count = take_u32(&mut cur)? as usize;
        if face_count > 131_072 {
            return None;
        }
        let mut faces = Vec::with_capacity(face_count);
        for _ in 0..face_count {
            let path_id = take_u32(&mut cur)?;
            if (path_id as usize) >= paths.len() {
                return None;
            }
            let face_index = take_u16(&mut cur)?;
            let family = take_str(&mut cur)?;
            let postscript = take_str(&mut cur)?;
            let weight = take_u16(&mut cur)?;
            let width = take_u16(&mut cur)?;
            let flags = take_u8(&mut cur)?;
            let units_per_em = take_u16(&mut cur)?;
            let x_height = take_i16(&mut cur)?;
            let cap_height = take_i16(&mut cur)?;
            let ideo_height = take_i16(&mut cur)?;
            let script_mask = take_u64(&mut cur)?;
            let bmp_pages = [
                take_u64(&mut cur)?,
                take_u64(&mut cur)?,
                take_u64(&mut cur)?,
                take_u64(&mut cur)?,
            ];
            let smp_pages = take_u64(&mut cur)?;
            faces.push(IndexedFace {
                path_id,
                face_index,
                family,
                postscript,
                style: FaceStyle {
                    weight,
                    italic: flags & 1 != 0,
                    width,
                },
                class: IndexedClass::from_u8((flags >> 4) & 0x03),
                is_cff: flags & 2 != 0,
                is_hidden_ui: flags & 4 != 0,
                is_pan_unicode: flags & 8 != 0,
                units_per_em,
                x_height,
                cap_height,
                ideo_height,
                coverage: CoverageSummary {
                    script_mask,
                    bmp_pages,
                    smp_pages,
                },
            });
        }
        if !cur.is_empty() {
            return None;
        }
        Some(Self {
            roots,
            watched,
            paths,
            faces,
        })
    }
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&s.as_bytes()[..usize::from(len)]);
}

fn take_bytes<'a>(cur: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = cur.split_at_checked(n)?;
    *cur = tail;
    Some(head)
}

fn take_u8(cur: &mut &[u8]) -> Option<u8> {
    Some(take_bytes(cur, 1)?[0])
}

fn take_u16(cur: &mut &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(take_bytes(cur, 2)?.try_into().ok()?))
}

fn take_i16(cur: &mut &[u8]) -> Option<i16> {
    Some(i16::from_le_bytes(take_bytes(cur, 2)?.try_into().ok()?))
}

fn take_u32(cur: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take_bytes(cur, 4)?.try_into().ok()?))
}

fn take_i64(cur: &mut &[u8]) -> Option<i64> {
    Some(i64::from_le_bytes(take_bytes(cur, 8)?.try_into().ok()?))
}

fn take_u64(cur: &mut &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(take_bytes(cur, 8)?.try_into().ok()?))
}

fn take_str(cur: &mut &[u8]) -> Option<String> {
    let len = usize::from(take_u16(cur)?);
    let raw = take_bytes(cur, len)?;
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

/// Returns the distinct Chinese and Japanese characters of each run of CJK
/// text in `text`, for runs with more than one such character. A letter of a
/// script other than CJK, such as a Latin word, ends a run.
fn cjk_runs(text: &str) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    let mut run: Vec<char> = Vec::new();
    let mut flush = |run: &mut Vec<char>| {
        run.sort_unstable();
        run.dedup();
        if run.len() > 1 {
            runs.push(run.iter().collect());
        }
        run.clear();
    };
    for c in text.chars() {
        if super::font::is_han_run_char(c) {
            if is_cluster_visible(c) && !c.is_whitespace() {
                run.push(c);
            }
        } else if c.is_alphabetic() && !super::cjk::is_unambiguous_cjk(c) {
            flush(&mut run);
        }
    }
    flush(&mut run);
    runs
}

/// Maximum number of additional system fallback faces loaded per document for
/// uncovered scripts/clusters.
const MAX_EXTRA_FALLBACK_FACES: usize = 32;

/// Returns `true` when `face` covers every visible code point in `cluster`.
pub(super) fn face_covers_cluster(face: &Face<'_>, cluster: &str) -> bool {
    let mut any = false;
    for c in cluster.chars() {
        if is_cluster_visible(c) {
            any = true;
            if face.glyph(c).is_none() {
                return false;
            }
        }
    }
    any
}

/// Computes an optical size correction factor so a fallback face's x-height or
/// ideographic height fits the primary face (and, for secondary CJK fallbacks,
/// the primary CJK face).
pub(super) fn compute_fallback_scale(
    main_face: &Face<'_>,
    fallback_face: &Face<'_>,
    primary_cjk: Option<&Face<'_>>,
    script: ScriptId,
) -> f64 {
    let main_upem = f64::from(main_face.units_per_em().max(1));
    let fb_upem = f64::from(fallback_face.units_per_em().max(1));

    let raw = if script.is_ideographic() {
        if let Some(fb_ideo) = fallback_face.measured_ideographic_height() {
            let fb_ratio = f64::from(fb_ideo) / fb_upem;
            if let Some(cjk) = primary_cjk
                && let Some(cjk_ideo) = cjk.measured_ideographic_height()
            {
                let cjk_ratio = f64::from(cjk_ideo) / f64::from(cjk.units_per_em().max(1));
                let r = cjk_ratio / fb_ratio;
                if (r - 1.0).abs() < 0.025 {
                    1.0
                } else {
                    r.clamp(0.85, 1.18)
                }
            } else {
                let main_cap = f64::from(main_face.metrics().cap_height) / main_upem;
                let target = (main_cap * 1.24).clamp(0.78, 0.96);
                let r = target / fb_ratio;
                if (r - 1.0).abs() < 0.04 {
                    1.0
                } else {
                    r.clamp(0.85, 1.18)
                }
            }
        } else {
            1.0
        }
    } else if let (Some(main_x), Some(fb_x)) = (
        main_face.measured_x_height(),
        fallback_face.measured_x_height(),
    ) {
        let main_ratio = f64::from(main_x) / main_upem;
        let fb_ratio = f64::from(fb_x) / fb_upem;
        let r = main_ratio / fb_ratio;
        if (r - 1.0).abs() < 0.025 {
            1.0
        } else {
            r.clamp(0.80, 1.25)
        }
    } else {
        let main_cap = f64::from(main_face.metrics().cap_height) / main_upem;
        let fb_cap = f64::from(fallback_face.metrics().cap_height) / fb_upem;
        if main_cap > 0.0 && fb_cap > 0.0 {
            let r = main_cap / fb_cap;
            if (r - 1.0).abs() < 0.03 {
                1.0
            } else {
                r.clamp(0.80, 1.25)
            }
        } else {
            1.0
        }
    };
    if !raw.is_finite() || (raw - 1.0).abs() < 0.005 {
        1.0
    } else {
        (raw * 1000.0).round() / 1000.0
    }
}

/// Discovers and loads system fallback faces (with bold companions and optical
/// size scaling) for every grapheme cluster in `doc_text` not covered by
/// `existing_regular`.
///
/// Returns an empty list without touching the filesystem when every cluster is
/// already covered, when `--sandbox` or `WEAVON_NO_SYSTEM_FONTS` is active, or
/// in compat mode.
#[expect(
    clippy::too_many_arguments,
    reason = "fallback discovery needs context, document text, existing faces, primary anchors, style class, language, and main family"
)]
pub(super) fn discover_for_uncovered_clusters(
    context: &mut Context,
    doc_text: &str,
    existing_regular: &[Arc<FaceData>],
    main_face: &Arc<FaceData>,
    primary_cjk: Option<&Arc<FaceData>>,
    lang: Option<CjkLang>,
    body_class: FontClass,
    main_weight: u16,
    main_family_key: Option<&str>,
    prefer_before_core_sans: bool,
) -> Vec<(Role, Arc<FaceData>, f64)> {
    if doc_text.is_empty() || !context.compat_mode().is_native() || system_fonts_disabled(context) {
        return Vec::new();
    }
    let norm = normalize_nfc(doc_text);
    let mut uncovered: Vec<String> = Vec::new();
    let mut seen_clusters: HashSet<&str> = HashSet::new();
    for range in grapheme_clusters(&norm) {
        let cluster = &norm[range];
        if cluster.trim().is_empty() || !seen_clusters.insert(cluster) {
            continue;
        }
        let has_visible = cluster.chars().any(is_cluster_visible);
        if !has_visible {
            continue;
        }
        if existing_regular
            .iter()
            .any(|face| face_covers_cluster(&face.face(), cluster))
        {
            continue;
        }
        uncovered.push(cluster.to_owned());
    }
    let runs: Vec<String> = cjk_runs(&norm)
        .into_iter()
        .filter(|run| {
            !existing_regular
                .iter()
                .any(|face| face_covers_cluster(&face.face(), run))
        })
        .collect();
    if uncovered.is_empty() && runs.is_empty() {
        return Vec::new();
    }

    let (index, _) = load_or_build(context);
    if index.faces.is_empty() {
        return Vec::new();
    }

    let limits = FontLimits::default();
    let mut file_bytes: HashMap<String, Arc<Vec<u8>>> = HashMap::new();
    let mut loaded_keys: HashSet<(String, usize)> = HashSet::new();
    let mut added_regular: Vec<Arc<FaceData>> = Vec::new();
    let mut out: Vec<(Role, Arc<FaceData>, f64)> = Vec::new();
    let bold_weight = main_weight.saturating_add(300).clamp(600, 900);

    // Each face loads once. `None` marks a face that cannot be used.
    let mut faces: HashMap<(String, usize), Option<Arc<FaceData>>> = HashMap::new();
    let mut load_face = |ctx: &mut Context, path: &str, face_idx: usize| -> Option<Arc<FaceData>> {
        let key = (path.to_owned(), face_idx);
        if let Some(loaded) = faces.get(&key) {
            return loaded.clone();
        }
        let bytes = if let Some(cached) = file_bytes.get(path) {
            Some(Arc::clone(cached))
        } else {
            ctx.host()
                .read_font(path, limits.max_collection_bytes)
                .ok()
                .map(|raw| {
                    let arc = Arc::new(raw);
                    file_bytes.insert(path.to_owned(), Arc::clone(&arc));
                    arc
                })
        };
        let face = bytes
            .and_then(|bytes| FaceData::from_arc_index(bytes, face_idx, &limits).ok())
            .filter(|face| {
                !face.is_bitmap_only()
                    && !face.face().is_many_to_one_cmap()
                    && !(face.is_cid_keyed_cff() && face.face().cid_map().is_none())
            })
            .map(Arc::new);
        faces.insert(key, face.clone());
        face
    };

    let primary_cjk_key = primary_cjk
        .and_then(|face| face.family_name())
        .map(|name| {
            name.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>()
        })
        .filter(|key| !key.is_empty());

    // A run of CJK text first gets one face that has the full run, when the
    // fonts so far have no such face, so that the layout can keep one face
    // for the run (see `Fonts::cjk_run_font`). Then each cluster that no
    // face has gets the first indexed face that has it.
    let units = runs.iter().map(|run| (run.as_str(), ScriptId::Han)).chain(
        uncovered
            .iter()
            .map(|cluster| (cluster.as_str(), ScriptId::for_cluster(cluster))),
    );
    for (unit, script) in units {
        if added_regular.len() >= MAX_EXTRA_FALLBACK_FACES {
            break;
        }
        if existing_regular
            .iter()
            .chain(added_regular.iter())
            .any(|face| face_covers_cluster(&face.face(), unit))
        {
            continue;
        }
        let is_cjk = matches!(
            script,
            ScriptId::Han | ScriptId::Kana | ScriptId::Hangul | ScriptId::FullwidthPunct
        );
        let prefer_family = if is_cjk {
            primary_cjk_key.as_deref().or(main_family_key)
        } else {
            main_family_key
        };
        let candidates = index.candidates_for_cluster(
            unit,
            script,
            lang,
            body_class,
            main_weight,
            false,
            false,
            prefer_family,
            usize::MAX,
        );
        for cand in candidates {
            let key = (cand.path.clone(), cand.face_index);
            if loaded_keys.contains(&key) {
                continue;
            }
            let Some(face_data) = load_face(context, &cand.path, cand.face_index) else {
                continue;
            };
            if !face_covers_cluster(&face_data.face(), unit) {
                continue;
            }
            loaded_keys.insert(key);
            let scale = compute_fallback_scale(
                &main_face.face(),
                &face_data.face(),
                primary_cjk.map(|f| f.face()).as_ref(),
                script,
            );
            let role = if prefer_before_core_sans && cand.class == IndexedClass::Serif {
                Role::StyledFallback
            } else {
                Role::Fallback
            };
            out.push((role, Arc::clone(&face_data), scale));
            added_regular.push(Arc::clone(&face_data));

            // Load matching bold companion from the same family when available.
            if let Some((b_path, b_idx)) = index.bold_companion_for(&cand.family, bold_weight) {
                let b_key = (b_path.clone(), b_idx);
                if !loaded_keys.contains(&b_key)
                    && let Some(bold_data) = load_face(context, &b_path, b_idx)
                    && face_covers_cluster(&bold_data.face(), unit)
                {
                    loaded_keys.insert(b_key);
                    let bold_role = if role == Role::StyledFallback {
                        Role::StyledFallbackBold
                    } else {
                        Role::FallbackBold
                    };
                    out.push((bold_role, bold_data, scale));
                }
            }
            break;
        }
    }

    out
}

#[cfg(test)]
mod tests {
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
            index.family_file("WeavonTestSerif Regular"),
            Some(expected.clone())
        );
        assert_eq!(index.family_file("weavontestserif-regular"), Some(expected));
        assert_eq!(index.family_file("No Such Family"), None);
    }
}
