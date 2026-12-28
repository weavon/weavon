use super::script_families::preferred_families;
use super::*;

pub(super) fn scan_dirs(context: &mut Context, roots: &[(String, usize)]) -> FontIndex {
    let mut index = FontIndex {
        roots: roots.to_vec(),
        ..FontIndex::default()
    };
    let mut scan = Scan {
        seen_dirs: HashSet::new(),
        seen_files: HashSet::new(),
        remaining: MAX_SCAN_ENTRIES,
        limits: FontLimits::default(),
        watched: Some(Vec::new()),
    };
    for (dir, depth) in roots {
        scan.directory(context, dir, *depth, &mut index);
    }
    index.watched = scan.watched.unwrap_or_default();
    index
}

struct Scan {
    seen_dirs: HashSet<String>,
    seen_files: HashSet<String>,
    remaining: usize,
    limits: FontLimits,
    watched: Option<Vec<PathStamp>>,
}

impl Scan {
    fn watch(&mut self, path: &str, times: std::io::Result<PathTimes>) {
        let Ok(times) = times else {
            self.watched = None;
            return;
        };
        if let Some(watched) = &mut self.watched {
            watched.push(PathStamp {
                path: path.to_owned(),
                mtime_sec: times.modified.unix_seconds,
                mtime_nsec: times.modified.nanoseconds,
            });
        }
    }

    fn directory(&mut self, context: &mut Context, dir: &str, depth: usize, index: &mut FontIndex) {
        if depth == 0 || self.remaining == 0 || !self.seen_dirs.insert(dir.to_owned()) {
            return;
        }
        let times = context.host().path_times(dir);
        let Ok(mut names) = context.host().list_directory(dir) else {
            return;
        };
        self.watch(dir, times);
        names.sort_cold_by(|a, b| a.as_str().cmp(b.as_str()));
        let prefix = dir.trim_end_matches('/');
        for entry in names {
            if self.remaining == 0 {
                return;
            }
            self.remaining -= 1;
            let name = entry.as_str();
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            let path = weavon_ast::join_text!(prefix, "/", name);
            let lower = normalize_nfc(name).to_lowercase();
            if is_font_extension(&lower) {
                if is_placeholder_file(&lower) || !self.seen_files.insert(path.clone()) {
                    continue;
                }
                self.watch(&path, context.host().path_times(&path));
                if let Ok(bytes) = context
                    .host()
                    .read_font(&path, self.limits.max_collection_bytes)
                {
                    index_font_file(&bytes, &path, &self.limits, index);
                }
            } else if depth > 1
                && context.host().path_kind(&path, true).ok() == Some(PathKind::Directory)
            {
                self.directory(context, &path, depth - 1, index);
            }
        }
    }
}

pub(super) fn is_font_extension(lower: &str) -> bool {
    [".ttf", ".otf", ".ttc", ".otc"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Returns `true` for the LastResort fonts, which have a box as the glyph of
/// each character.
pub(super) fn is_placeholder_file(lower: &str) -> bool {
    weavon_ast::is_name!(lower, "lastresort.otf" | "lastresort.ttf")
}

fn index_font_file(bytes: &[u8], path: &str, limits: &FontLimits, index: &mut FontIndex) {
    let Ok(collection) = Collection::parse(bytes, limits) else {
        return;
    };
    let mut path_id: Option<u32> = None;
    for face_idx in 0..collection.len() {
        let Ok(face) = collection.face(face_idx) else {
            continue;
        };
        let has_pictures = face.has_pictures();
        if (face.is_bitmap_only() && !has_pictures) || face.is_many_to_one_cmap() {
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
            has_pictures,
            units_per_em: face.units_per_em(),
            x_height: face.measured_x_height().unwrap_or(0),
            cap_height: metrics.cap_height,
            ideo_height: face.measured_ideographic_height().unwrap_or(0),
            coverage,
        });
    }
}

pub(super) fn classify_indexed_face(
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
        if crate::cold_tables::FONT_SCRIPT_SERIF
            .names()
            .iter()
            .any(|tok| name.contains(tok))
        {
            return IndexedClass::Serif;
        }
        if crate::cold_tables::FONT_SCRIPT_SANS
            .names()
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

pub(super) fn is_pan_unicode_name(lower: &str) -> bool {
    crate::cold_tables::FONT_PAN_UNICODE
        .names()
        .iter()
        .any(|tok| lower.contains(tok))
}

pub(super) fn is_ornamental_or_calligraphic(lower: &str) -> bool {
    crate::cold_tables::FONT_ORNAMENTAL
        .names()
        .iter()
        .any(|tok| lower.contains(tok))
}

/// Curated clean text-family preference score for `script` (`0..=50` for
/// preferred clean families, `500` for normal neutral faces, `900` for
/// ornamental/calligraphic/display faces).
pub(super) fn script_preference(
    script: ScriptId,
    doc_lang: Option<CjkLang>,
    body_class: FontClass,
    lower_fam: &str,
    lower_ps: &str,
) -> u16 {
    if is_ornamental_or_calligraphic(lower_fam) || is_ornamental_or_calligraphic(lower_ps) {
        return 900;
    }
    if matches!(script, ScriptId::Han | ScriptId::FullwidthPunct)
        && let Some(lang) = doc_lang
        && let Some(score) =
            language_score(lower_fam, lang).or_else(|| language_score(lower_ps, lang))
    {
        return u16::try_from(score).unwrap_or(50);
    }
    let preferred = preferred_families(script, body_class);
    preferred
        .iter()
        .position(|tok| lower_fam.contains(tok) || lower_ps.contains(tok))
        .map_or(500, |pos| u16::try_from(pos).unwrap_or(50))
}
