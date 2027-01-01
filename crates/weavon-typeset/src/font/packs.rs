use super::*;

/// A font file that a `mainfont`, `monofont`, `CJKmainfont`, `pdf-font`
/// value or the system font discovery names: a path, an optional face index
/// and, for a collection without an index, the language of the face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFile {
    /// The path of the file.
    pub path: String,
    /// The face of a collection (`path#N`). `None` selects the faces by
    /// style.
    pub index: Option<usize>,
    /// The language of the face to choose in a collection, for a system font
    /// that holds one face for each CJK language, for example Noto Sans CJK.
    pub lang: Option<CjkLang>,
}

/// The faces that one font file contributes to the fallback chain.
pub(super) type LoadedFaces = Vec<(Role, Arc<FaceData>)>;

/// The paths of the font packs in the user data folder, in default fallback
/// order (Japanese, Chinese, Korean, Arabic, math).
pub fn font_pack_paths(user_data_dir: &str) -> Vec<String> {
    font_pack_paths_for_lang(user_data_dir, None)
}

/// The paths of the font packs in the user data folder, ordered for `lang`:
/// Chinese first for Chinese, Korean first for Korean, and default
/// `font_packs` order otherwise.
pub(crate) fn font_pack_paths_for_lang(user_data_dir: &str, lang: Option<CjkLang>) -> Vec<String> {
    let packs = font_packs();
    let preferred = lang.map(CjkLang::preferred_packs).unwrap_or(&[]);
    if preferred.is_empty() {
        return packs
            .iter()
            .map(|pack| font_pack_path(user_data_dir, pack))
            .collect();
    }
    let mut out = Vec::with_capacity(packs.len());
    for &id in preferred {
        if let Some(pack) = packs.iter().find(|pack| pack.id == id) {
            out.push(font_pack_path(user_data_dir, pack));
        }
    }
    for pack in packs {
        let path = font_pack_path(user_data_dir, pack);
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// The path of one font pack in the user data folder.
pub(super) fn font_pack_path(user_data_dir: &str, pack: &FontPackSpec) -> String {
    crate::text::cat3(
        user_data_dir.trim_end_matches('/'),
        "/fonts/",
        pack.filename,
    )
}

/// Returns `true` when the font pack for `lang` exists and matches `class`.
/// All pinned CJK font packs (`Kosugi`, `ChocolateClassicalSans`, `NanumGothic`)
/// are sans-serif, so a serif body font still discovers a serif system font.
pub(super) fn primary_pack_matches_class(
    context: &mut Context,
    dir: Option<&str>,
    lang: CjkLang,
    class: FontClass,
) -> bool {
    if class != FontClass::Sans {
        return false;
    }
    primary_pack_exists(context, dir, lang)
}

/// Returns `true` when the font pack for `lang` is in the user data folder.
pub(super) fn primary_pack_exists(context: &mut Context, dir: Option<&str>, lang: CjkLang) -> bool {
    let Some(dir) = dir else {
        return false;
    };
    let Some(pack) = font_packs().iter().find(|pack| pack.id == lang.pack()) else {
        return false;
    };
    context.host().file_exists(&font_pack_path(dir, pack))
}

/// Returns the fallback font files in order: the pack of the document's
/// CJK language first, then its system fonts, then the other packs. A
/// missing file is still listed, so the caller tries the next one.
pub(super) fn fallback_files(
    dir: Option<&str>,
    lang: Option<CjkLang>,
    system: Vec<FontFile>,
) -> Vec<FontFile> {
    let mut files: Vec<FontFile> = dir
        .map(|dir| font_pack_paths_for_lang(dir, lang))
        .unwrap_or_default()
        .into_iter()
        .map(|path| FontFile {
            path,
            index: None,
            lang: None,
        })
        .collect();
    let at = files.len().min(1);
    files.splice(at..at, system);
    files
}

/// Returns the best discovered font file that loads for `body_class`, with its
/// faces. Priority order:
/// 1. Matches `body_class` (`Sans` with sans, `Serif` with serif).
/// 2. Dedicated CJK family ahead of generic pan-Unicode fallbacks (`Arial Unicode`).
///
/// Discovery is opportunistic, so a file that does not load gives no warning.
pub(super) fn choose_system_font(
    context: &mut Context,
    files: &[FontFile],
    body_class: FontClass,
) -> Option<(FontFile, LoadedFaces)> {
    let mut best: Option<((bool, bool), FontFile, LoadedFaces)> = None;
    let read_limit = FontLimits::default().max_collection_bytes;
    for file in files {
        let Ok(faces) = read_faces(context, Role::Fallback, file, false, true, read_limit) else {
            continue;
        };
        let Some((_, primary)) = faces.first() else {
            continue;
        };
        let rank = (
            classify_face(primary) == body_class,
            !is_generic_unicode_fallback(primary),
        );
        if rank == (true, true) {
            return Some((file.clone(), faces));
        }
        if best
            .as_ref()
            .is_none_or(|(best_rank, _, _)| rank > *best_rank)
        {
            best = Some((rank, file.clone(), faces));
        }
    }
    best.map(|(_, file, faces)| (file, faces))
}

/// Loads the first companion bold face of `body_class`.
pub(super) fn choose_system_bold_face(
    context: &mut Context,
    files: &[FontFile],
    body_class: FontClass,
) -> Option<Arc<FaceData>> {
    let read_limit = FontLimits::default().max_collection_bytes;
    for file in files {
        let Ok(faces) = read_faces(context, Role::FallbackBold, file, false, true, read_limit)
        else {
            continue;
        };
        for (_, face) in faces {
            let name = face.postscript_name().unwrap_or("").to_ascii_lowercase();
            let is_bold = face.face().style().is_bold() || name.contains("bold");
            if is_bold && classify_face(&face) == body_class {
                return Some(face);
            }
        }
    }
    None
}
