//! Opt-in asset optimization pass for `weavon build` (`--optimize-assets`).
//!
//! Performs two pure-Rust passes with zero extra crate dependencies:
//! 1. **Content-hash deduplication** using SHA-256 (`weavon::shared::sha256_hex`):
//!    identical images referenced across multiple paths or documents are emitted
//!    once into `<output_dir>/assets/<hash>.<ext>` and every AST `Inline::Image`
//!    target is rewritten to the deduplicated path.
//! 2. **Oversized raster downscaling & re-encoding**: PNG (and uncompressed
//!    24/32-bit BMP) images exceeding `max_image_width` (default `1600` px) are
//!    cleanly downscaled with an area/box filter and re-encoded as PNG at
//!    `flate2::Compression::best()` (level 9) with Paeth scanline filtering.
//!    Formats not losslessly re-encoded (JPEG, SVG, GIF, WebP) are still
//!    deduplicated by content hash and preserved byte-exact.
//!
//! Strict image-dimension (`MAX_IMAGE_DIM`, `MAX_IMAGE_PIXELS`) and byte-size
//! (`MAX_ASSET_INPUT_BYTES`) budgets protect against image bombs and OOMs.

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use weavon::ast::walk::walk_inlines_mut;
use weavon::ast::{Inline, Pandoc, Text};
use weavon::shared::is_non_local_url;
use weavon::shared::sha256_hex;
use weavon::{Context, Error, MediaItem, Result};
use weavon_archive::image::{ImageType, image_type};
use weavon_archive::media::image_size_and_mime;
use weavon_vector::png::paeth_predictor;

/// Default maximum width (in pixels) before raster images are downscaled.
pub(crate) const DEFAULT_MAX_IMAGE_WIDTH: u32 = 1_600;

/// Maximum single image dimension (width or height) accepted by the decoder.
pub(crate) const MAX_IMAGE_DIM: u32 = 16_384;

/// Maximum pixel count (`width * height`) accepted by the decoder (64 MP).
const MAX_IMAGE_PIXELS: u64 = 64_000_000;

/// Maximum byte size of any single input image file read for optimization (64 MiB).
const MAX_ASSET_INPUT_BYTES: usize = 64 << 20;

/// Maximum decompressed PNG scanline buffer size (256 MiB).
const MAX_PNG_RAW_BYTES: usize = 256 << 20;

/// Byte threshold above which in-bounds PNGs are opportunistically recompressed at level 9.
const PNG_RECOMPRESS_THRESHOLD: usize = 64 * 1024;

/// Standard 8-byte PNG signature.
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Summary statistics accumulated across a `weavon build --optimize-assets` run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct AssetOptStats {
    /// Total local image references processed.
    pub references: usize,
    /// Number of unique deduplicated asset files emitted.
    pub unique: usize,
    /// Number of duplicate references collapsed into an already-emitted asset.
    pub deduplicated: usize,
    /// Number of unique images downscaled or re-encoded smaller.
    pub resized: usize,
    /// Total source image bytes across all references before optimization.
    pub bytes_before: u64,
    /// Total emitted unique asset bytes after deduplication and optimization.
    pub bytes_after: u64,
}

impl AssetOptStats {
    /// Formats a human-readable summary line when at least one asset was processed.
    pub(crate) fn summary_line(self) -> Option<String> {
        if self.references == 0 {
            return None;
        }
        let saved = self.bytes_before.saturating_sub(self.bytes_after);
        let pct = if self.bytes_before > 0 {
            (saved as f64 * 100.0) / (self.bytes_before as f64)
        } else {
            0.0
        };
        Some(format!(
            "Optimized assets: {} unique ({} deduplicated, {} resized), {} -> {} bytes (saved {} bytes, {:.1}%)",
            self.unique,
            self.deduplicated,
            self.resized,
            self.bytes_before,
            self.bytes_after,
            saved,
            pct
        ))
    }
}

/// One emitted deduplicated asset on disk and in memory.
#[derive(Clone)]
struct EmittedAsset {
    /// Filename inside `<output_dir>/assets/`, e.g. `0123456789abcdef.png`.
    file_name: String,
    /// MIME type for downstream `MediaBag` embedding.
    mime: &'static str,
    /// Optimized bytes (retained for embedding in PDF/EPUB/DOCX targets).
    bytes: Vec<u8>,
}

struct OptimizerState {
    by_hash: Vec<(String, EmittedAsset)>,
    stats: AssetOptStats,
}

/// Filesystem read policy for [`AssetOptimizer`].
#[derive(Debug, Clone)]
pub(crate) enum AssetReadPolicy {
    /// `--sandbox` mode: never read host filesystem paths via `std::fs`;
    /// optimize only images already present in `context.media`.
    MediaOnly,
    /// Non-sandbox mode: allow reading regular image files only when their
    /// canonical path falls under one of these canonical root directories.
    /// An empty root list denies all filesystem reads (fail-closed).
    ConfinedRoots(Vec<PathBuf>),
}

/// Thread-safe asset optimizer shared across parallel `weavon build` workers.
pub(crate) struct AssetOptimizer {
    assets_dir: PathBuf,
    approved_output_root: PathBuf,
    read_policy: AssetReadPolicy,
    max_image_width: u32,
    state: Mutex<OptimizerState>,
}

impl AssetOptimizer {
    /// Creates a new asset optimizer emitting deduplicated files under `assets_dir`.
    pub(crate) fn new(
        assets_dir: PathBuf,
        approved_output_root: PathBuf,
        read_policy: AssetReadPolicy,
        max_image_width: u32,
    ) -> Self {
        Self {
            assets_dir,
            approved_output_root,
            read_policy,
            max_image_width: max_image_width.clamp(1, MAX_IMAGE_DIM),
            state: Mutex::new(OptimizerState {
                by_hash: Vec::new(),
                stats: AssetOptStats::default(),
            }),
        }
    }

    /// Returns a snapshot of accumulated optimization statistics.
    pub(crate) fn stats(&self) -> AssetOptStats {
        self.state.lock().map(|s| s.stats).unwrap_or_default()
    }

    /// Returns the set of root-relative asset URLs (`assets/<file_name>`) emitted so far.
    pub(crate) fn emitted_root_urls(&self) -> HashSet<String> {
        self.state
            .lock()
            .map(|s| {
                s.by_hash
                    .iter()
                    .map(|(_, asset)| weavon_data::concat2("assets/", &(asset.file_name)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Optimizes and deduplicates all local `Inline::Image` references in `doc`.
    ///
    /// Rewrites each local image URL to the relative path from `output_file_dir`
    /// to `<output_dir>/assets/<hash>.<ext>`, emits each unique asset once to
    /// disk, and populates `context.media` with the optimized bytes so binary
    /// targets (PDF, EPUB, DOCX) also embed the optimized image.
    pub(crate) fn optimize_document(
        &self,
        doc: &mut Pandoc,
        source_dir: &Path,
        output_file_dir: &Path,
        context: &mut Context,
    ) -> Result<()> {
        let mut first_error: Option<Error> = None;

        walk_inlines_mut(doc, |inline| {
            if first_error.is_some() {
                return;
            }
            let Inline::Image(b) = inline else {
                return;
            };
            let (_, _, target) = &mut **b;
            let raw_url = target.url.to_string();
            if is_non_local_url(&raw_url) {
                return;
            }
            match self.process_one_image(&raw_url, source_dir, output_file_dir, context) {
                Ok(Some(rewritten_url)) => {
                    target.url = Text::from(rewritten_url);
                }
                Ok(None) => {}
                Err(err) => first_error = Some(err),
            }
        });

        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn process_one_image(
        &self,
        raw_url: &str,
        source_dir: &Path,
        output_file_dir: &Path,
        context: &mut Context,
    ) -> Result<Option<String>> {
        let clean_ref = raw_url.split(['?', '#']).next().unwrap_or(raw_url);
        if clean_ref.is_empty() {
            return Ok(None);
        }

        // Load original bytes from context.media or safely from disk (never via std::fs in sandbox).
        let original_bytes = if let Some(item) = context.media.get(clean_ref) {
            item.contents.clone()
        } else {
            let Some(bytes) = self.read_local_asset(clean_ref, source_dir)? else {
                return Ok(None);
            };
            bytes
        };

        // Never copy unrecognized or non-image file bytes into `assets/`.
        if detect_verified_image(&original_bytes).is_none() {
            return Ok(None);
        }

        let before_len = original_bytes.len() as u64;
        let digest = sha256_hex(&original_bytes);

        let emitted = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| Error::ShouldNeverHappen("asset optimizer lock poisoned".into()))?;
            guard.stats.references += 1;
            guard.stats.bytes_before = guard.stats.bytes_before.saturating_add(before_len);

            if let Some((_, existing)) = guard.by_hash.iter().find(|(k, _)| *k == digest) {
                let existing = existing.clone();
                guard.stats.deduplicated += 1;
                existing
            } else {
                let Some((optimized, out_ext, mime, did_resize)) =
                    optimize_image_bytes(&original_bytes, self.max_image_width)
                else {
                    return Ok(None);
                };
                let short_hash = &digest[..16.min(digest.len())];
                let file_name = weavon_data::concat3(short_hash, ".", out_ext);
                self.emit_asset_confined(&file_name, &optimized)?;

                guard.stats.unique += 1;
                if did_resize {
                    guard.stats.resized += 1;
                }
                guard.stats.bytes_after = guard
                    .stats
                    .bytes_after
                    .saturating_add(optimized.len() as u64);

                let asset = EmittedAsset {
                    file_name,
                    mime,
                    bytes: optimized,
                };
                guard.by_hash.push((digest, asset.clone()));
                asset
            }
        };

        let resolved_out_dir = super::batch::resolve_real_path(output_file_dir)
            .unwrap_or_else(|_| output_file_dir.to_path_buf());
        let resolved_assets_dir = super::batch::resolve_real_path(&self.assets_dir)
            .unwrap_or_else(|_| self.assets_dir.clone());
        let full_asset_path = resolved_assets_dir.join(&emitted.file_name);
        let rel_url = relative_posix_path(&resolved_out_dir, &full_asset_path);
        context.media.insert(
            Text::from(rel_url.as_str()),
            MediaItem {
                mime_type: Text::from(emitted.mime),
                contents: emitted.bytes,
            },
        );
        Ok(Some(rel_url))
    }

    /// Verifies symlink-safe confinement inside `approved_output_root` before
    /// creating `assets/` or writing any temporary or final asset file.
    fn emit_asset_confined(&self, file_name: &str, bytes: &[u8]) -> Result<()> {
        let mut name_comps = Path::new(file_name).components();
        let valid_name = matches!(name_comps.next(), Some(Component::Normal(_)))
            && name_comps.next().is_none()
            && !file_name.contains(['/', '\\', '\0']);
        if !valid_name {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon build: invalid optimized asset filename '{file_name}'"
            )));
        }

        let canonical_root =
            super::batch::resolve_real_path(&self.approved_output_root).map_err(|error| {
                weavon::error::io_error(
                    &self.approved_output_root.to_string_lossy(),
                    "canonicalize",
                    &error,
                )
            })?;

        // Check lexical & symlink-resolved confinement BEFORE any directory creation.
        let resolved_assets = super::batch::ensure_within_root(
            &canonical_root,
            &self.assets_dir,
            "assets directory",
            &self.assets_dir.to_string_lossy(),
        )?;

        // Reject any pre-existing symlink on intermediate directories or `assets/` itself
        // underneath the approved output root.
        let rel_assets = self
            .assets_dir
            .strip_prefix(&self.approved_output_root)
            .or_else(|_| self.assets_dir.strip_prefix(&canonical_root))
            .map_err(|_| {
                crate::opt_err_fmt(format_args!(
                    "weavon build: assets directory '{}' escapes output directory '{}'",
                    self.assets_dir.display(),
                    canonical_root.display()
                ))
            })?;
        let mut probe = canonical_root.clone();
        for comp in rel_assets.components() {
            match comp {
                Component::Normal(seg) => {
                    probe.push(seg);
                    if let Ok(meta) = std::fs::symlink_metadata(&probe)
                        && meta.file_type().is_symlink()
                    {
                        return Err(crate::opt_err_fmt(format_args!(
                            "weavon build: assets directory '{}' traverses symlink '{}'",
                            self.assets_dir.display(),
                            probe.display()
                        )));
                    }
                }
                Component::CurDir => {}
                _ => {
                    return Err(crate::opt_err_fmt(format_args!(
                        "weavon build: assets directory '{}' escapes output directory",
                        self.assets_dir.display()
                    )));
                }
            }
        }

        std::fs::create_dir_all(&resolved_assets).map_err(|error| {
            weavon::error::io_error(
                &resolved_assets.to_string_lossy(),
                "createDirectory",
                &error,
            )
        })?;

        let canon_root_after = std::fs::canonicalize(&canonical_root).map_err(|error| {
            weavon::error::io_error(&canonical_root.to_string_lossy(), "canonicalize", &error)
        })?;
        let canon_assets = std::fs::canonicalize(&resolved_assets).map_err(|error| {
            weavon::error::io_error(&resolved_assets.to_string_lossy(), "canonicalize", &error)
        })?;
        if !canon_assets.starts_with(&canon_root_after) {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon build: assets directory '{}' escapes output directory '{}'",
                canon_assets.display(),
                canon_root_after.display()
            )));
        }

        let dest_path = canon_assets.join(file_name);
        if let Ok(meta) = std::fs::symlink_metadata(&dest_path)
            && meta.file_type().is_symlink()
        {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon build: refusing to overwrite symlink asset '{}'",
                dest_path.display()
            )));
        }
        super::batch::ensure_within_root(
            &canon_root_after,
            &dest_path,
            "optimized asset",
            &dest_path.to_string_lossy(),
        )?;
        super::batch::write_bytes_atomic(&dest_path, bytes)
    }

    fn read_local_asset(&self, rel_path: &str, source_dir: &Path) -> Result<Option<Vec<u8>>> {
        let allowed_roots = match &self.read_policy {
            AssetReadPolicy::MediaOnly => return Ok(None),
            AssetReadPolicy::ConfinedRoots(roots) => roots,
        };
        if allowed_roots.is_empty() {
            return Ok(None);
        }
        let decoded = weavon_archive::media::decode_percent_bytes(rel_path, 4_096)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_else(|| rel_path.to_owned());
        if decoded.contains('\0') {
            return Ok(None);
        }
        let candidate = Path::new(&decoded);
        let full = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            source_dir.join(candidate)
        };
        let Ok(canonical) = std::fs::canonicalize(&full) else {
            return Ok(None);
        };
        if !allowed_roots.iter().any(|root| canonical.starts_with(root)) {
            return Ok(None);
        }
        let Ok(meta) = std::fs::metadata(&canonical) else {
            return Ok(None);
        };
        if !meta.is_file() || meta.len() > MAX_ASSET_INPUT_BYTES as u64 {
            return Ok(None);
        }
        let bytes = std::fs::read(&canonical).map_err(|err| {
            weavon::error::io_error(&canonical.to_string_lossy(), "withBinaryFile", &err)
        })?;
        Ok(Some(bytes))
    }
}

/// Rebases root-relative optimized asset URLs (`assets/<hash>.<ext>`) inside `doc`
/// so they are relative to `target_dir` (e.g. `../assets/<hash>.png` for `guide/index.html`).
pub(crate) fn rebase_asset_urls(
    doc: &mut Pandoc,
    output_root: &Path,
    target_dir: &Path,
    emitted_root_urls: &HashSet<String>,
) {
    if emitted_root_urls.is_empty() {
        return;
    }
    let resolved_root =
        super::batch::resolve_real_path(output_root).unwrap_or_else(|_| output_root.to_path_buf());
    let resolved_target =
        super::batch::resolve_real_path(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    if resolved_target == resolved_root {
        return;
    }
    walk_inlines_mut(doc, |inline| {
        if let Inline::Image(b) = inline {
            let (_, _, target) = &mut **b;
            let url = target.url.as_str();
            if emitted_root_urls.contains(url) {
                let full_asset = resolved_root.join(url);
                let rebased = relative_posix_path(&resolved_target, &full_asset);
                target.url = Text::from(rebased);
            }
        }
    });
}

/// Computes a POSIX relative path from `from_dir` to `to_file`.
fn relative_posix_path(from_dir: &Path, to_file: &Path) -> String {
    let from_comps: Vec<_> = from_dir.components().collect();
    let to_comps: Vec<_> = to_file.components().collect();
    let common = from_comps
        .iter()
        .zip(&to_comps)
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<String> = Vec::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".to_owned());
        }
    }
    for comp in &to_comps[common..] {
        if let Component::Normal(seg) = comp {
            parts.push(seg.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        to_file
            .file_name()
            .map_or_else(|| "asset".to_owned(), |n| n.to_string_lossy().into_owned())
    } else {
        parts.join("/")
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust raster optimization (PNG + BMP decode -> box downscale -> PNG encode)
// ---------------------------------------------------------------------------

/// Decoded 8-bit straight RGBA pixel buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Metadata extracted from a verified image file signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VerifiedImage {
    pub dims: Option<(u32, u32)>,
    pub mime: &'static str,
    pub ext: &'static str,
}

/// Verifies that `bytes` begins with a recognized image format signature.
///
/// Never trusts filename extensions alone so unrecognized/non-image files are
/// never copied into `<output_dir>/assets/`.
pub(crate) fn detect_verified_image(bytes: &[u8]) -> Option<VerifiedImage> {
    match image_type(bytes) {
        Some(ImageType::Png) => {
            if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
                return None;
            }
            let (dims, _) = image_size_and_mime(bytes, None);
            let (w, h) = dims?;
            if w == 0 || h == 0 {
                return None;
            }
            Some(VerifiedImage {
                dims: Some((w, h)),
                mime: "image/png",
                ext: "png",
            })
        }
        Some(ImageType::Jpeg) => {
            let (dims, _) = image_size_and_mime(bytes, None);
            Some(VerifiedImage {
                dims,
                mime: "image/jpeg",
                ext: "jpg",
            })
        }
        Some(ImageType::Gif) => {
            if bytes.len() < 10 {
                return None;
            }
            let (dims, _) = image_size_and_mime(bytes, None);
            Some(VerifiedImage {
                dims,
                mime: "image/gif",
                ext: "gif",
            })
        }
        Some(ImageType::Svg) => {
            let (dims, _) = image_size_and_mime(bytes, None);
            Some(VerifiedImage {
                dims,
                mime: "image/svg+xml",
                ext: "svg",
            })
        }
        Some(ImageType::Webp) => {
            if bytes.len() < 30 {
                return None;
            }
            let (dims, _) = image_size_and_mime(bytes, None);
            Some(VerifiedImage {
                dims,
                mime: "image/webp",
                ext: "webp",
            })
        }
        Some(ImageType::Tiff) => Some(VerifiedImage {
            dims: None,
            mime: "image/tiff",
            ext: "tif",
        }),
        _ => {
            if bytes.len() >= 26 && bytes.starts_with(b"BM") {
                let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
                let raw_w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
                let raw_h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
                if dib_size >= 12 && raw_w > 0 && raw_h != 0 {
                    return Some(VerifiedImage {
                        dims: Some((raw_w.unsigned_abs(), raw_h.unsigned_abs())),
                        mime: "image/bmp",
                        ext: "bmp",
                    });
                }
            }
            None
        }
    }
}

/// Optimizes raw image bytes.
///
/// Returns `Some((output_bytes, output_ext, mime_type, was_resized_or_shrunk))`
/// for verified image bytes, or `None` for unrecognized/non-image inputs.
pub(crate) fn optimize_image_bytes(
    bytes: &[u8],
    max_width: u32,
) -> Option<(Vec<u8>, &'static str, &'static str, bool)> {
    let VerifiedImage {
        dims,
        mime,
        ext: canonical_ext,
    } = detect_verified_image(bytes)?;

    // PNG path: downscale when wider than `max_width`, or recompress large PNGs at level 9.
    // Animated PNGs (`acTL`) are rejected by `decode_png_rgba8` so they stay byte-exact.
    if bytes.starts_with(&PNG_SIGNATURE) {
        if let Some((w, h)) = dims
            && w > max_width
            && w <= MAX_IMAGE_DIM
            && h <= MAX_IMAGE_DIM
            && let Some(img) = decode_png_rgba8(bytes)
        {
            let target_h = ((u64::from(h) * u64::from(max_width)) / u64::from(w)).max(1) as u32;
            let resized = downscale_rgba(&img, max_width, target_h);
            if let Some(encoded) = encode_png_best(&resized) {
                return Some((encoded, "png", "image/png", true));
            }
        }
        if bytes.len() > PNG_RECOMPRESS_THRESHOLD
            && let Some(img) = decode_png_rgba8(bytes)
            && let Some(encoded) = encode_png_best(&img)
            && encoded.len() < bytes.len()
        {
            return Some((encoded, "png", "image/png", true));
        }
        return Some((bytes.to_vec(), "png", "image/png", false));
    }

    // Uncompressed BMP path: convert/downscale to compressed PNG.
    if bytes.starts_with(b"BM")
        && let Some(img) = decode_bmp_rgba8(bytes)
    {
        let out_img = if img.width > max_width {
            let target_h = ((u64::from(img.height) * u64::from(max_width)) / u64::from(img.width))
                .max(1) as u32;
            downscale_rgba(&img, max_width, target_h)
        } else {
            img
        };
        if let Some(encoded) = encode_png_best(&out_img)
            && (out_img.width < dims.map_or(u32::MAX, |(w, _)| w) || encoded.len() < bytes.len())
        {
            return Some((encoded, "png", "image/png", true));
        }
    }

    // Other verified image formats (JPEG, SVG, GIF, WebP, TIFF): preserve byte-exact.
    Some((bytes.to_vec(), canonical_ext, mime, false))
}

/// Decodes a non-interlaced PNG image into straight 8-bit RGBA pixels.
pub(crate) fn decode_png_rgba8(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() < 33 || !bytes.starts_with(&PNG_SIGNATURE) {
        return None;
    }
    let mut pos = PNG_SIGNATURE.len();
    let (kind, ihdr, next) = read_png_chunk(bytes, pos)?;
    if kind != b"IHDR" || ihdr.len() != 13 {
        return None;
    }
    pos = next;

    let width = u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]);
    let height = u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]);
    let bit_depth = ihdr[8];
    let color_type = ihdr[9];
    let compression = ihdr[10];
    let filter_method = ihdr[11];
    let interlace = ihdr[12];

    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIM
        || height > MAX_IMAGE_DIM
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
        || compression != 0
        || filter_method != 0
        || interlace != 0
    {
        return None;
    }

    let channels: usize = match (color_type, bit_depth) {
        (0, 1 | 2 | 4 | 8 | 16) => 1,
        (2, 8 | 16) => 3,
        (3, 1 | 2 | 4 | 8) => 1,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return None,
    };

    let mut palette: Option<&[u8]> = None;
    let mut trns: Option<&[u8]> = None;
    let mut idat: Vec<u8> = Vec::new();

    while pos < bytes.len() {
        let (ctype, data, next_pos) = read_png_chunk(bytes, pos)?;
        match ctype {
            // Animated PNG (APNG): skip re-encoding so animation frames are preserved verbatim.
            b"acTL" | b"fcTL" | b"fdAT" => return None,
            b"PLTE" => {
                if data.is_empty() || !data.len().is_multiple_of(3) || data.len() > 768 {
                    return None;
                }
                palette = Some(data);
            }
            b"tRNS" => trns = Some(data),
            b"IDAT" => {
                if idat.len().checked_add(data.len())? > MAX_ASSET_INPUT_BYTES {
                    return None;
                }
                idat.extend_from_slice(data);
            }
            b"IEND" => break,
            _ => {}
        }
        pos = next_pos;
    }

    if idat.is_empty() || (color_type == 3 && palette.is_none()) {
        return None;
    }

    let bits_per_pixel = channels.checked_mul(usize::from(bit_depth))?;
    let stride = (usize::try_from(width).ok()?.checked_mul(bits_per_pixel)?).div_ceil(8);
    let height_usize = usize::try_from(height).ok()?;
    let raw_len = height_usize.checked_mul(stride.checked_add(1)?)?;
    if raw_len > MAX_PNG_RAW_BYTES {
        return None;
    }

    let mut decoder = ZlibDecoder::new(idat.as_slice()).take(raw_len as u64 + 1);
    let mut raw = Vec::with_capacity(raw_len.min(1 << 20));
    decoder.read_to_end(&mut raw).ok()?;
    if raw.len() != raw_len {
        return None;
    }

    let filter_step = (bits_per_pixel / 8).max(1);
    for row in 0..height_usize {
        let row_start = row * (stride + 1);
        let (before, rest) = raw.split_at_mut(row_start);
        let (&mut filter_type, current) = rest.get_mut(..=stride)?.split_first_mut()?;
        let prev = if row > 0 {
            Some(&before[row_start - stride..row_start])
        } else {
            None
        };
        unfilter_scanline(filter_type, current, prev, filter_step)?;
    }

    let pixel_count = usize::try_from(width).ok()?.checked_mul(height_usize)?;
    let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
    let width_usize = usize::try_from(width).ok()?;

    for row in 0..height_usize {
        let line = &raw[row * (stride + 1) + 1..row * (stride + 1) + 1 + stride];
        decode_png_row(
            line,
            width_usize,
            color_type,
            bit_depth,
            palette,
            trns,
            &mut rgba,
        )?;
    }

    Some(RgbaImage {
        width,
        height,
        data: rgba,
    })
}

fn read_png_chunk(bytes: &[u8], pos: usize) -> Option<(&[u8], &[u8], usize)> {
    let len_bytes = bytes.get(pos..pos + 4)?;
    let len = usize::try_from(u32::from_be_bytes([
        len_bytes[0],
        len_bytes[1],
        len_bytes[2],
        len_bytes[3],
    ]))
    .ok()?;
    let ctype = bytes.get(pos + 4..pos + 8)?;
    let start = pos + 8;
    let end = start.checked_add(len)?;
    let next = end.checked_add(4)?;
    if next > bytes.len() {
        return None;
    }
    Some((ctype, &bytes[start..end], next))
}

fn unfilter_scanline(
    filter: u8,
    current: &mut [u8],
    prev: Option<&[u8]>,
    step: usize,
) -> Option<()> {
    match filter {
        0 => Some(()),
        1 => {
            for i in step..current.len() {
                current[i] = current[i].wrapping_add(current[i - step]);
            }
            Some(())
        }
        2 => {
            if let Some(prev) = prev {
                for (cur, &up) in current.iter_mut().zip(prev) {
                    *cur = cur.wrapping_add(up);
                }
            }
            Some(())
        }
        3 => {
            for i in 0..current.len() {
                let left = if i >= step { current[i - step] } else { 0 };
                let up = prev.and_then(|p| p.get(i).copied()).unwrap_or(0);
                let avg = ((u16::from(left) + u16::from(up)) / 2) as u8;
                current[i] = current[i].wrapping_add(avg);
            }
            Some(())
        }
        4 => {
            for i in 0..current.len() {
                let a = if i >= step { current[i - step] } else { 0 };
                let b = prev.and_then(|p| p.get(i).copied()).unwrap_or(0);
                let c = if i >= step {
                    prev.and_then(|p| p.get(i - step).copied()).unwrap_or(0)
                } else {
                    0
                };
                current[i] = current[i].wrapping_add(paeth_predictor(a, b, c));
            }
            Some(())
        }
        _ => None,
    }
}

fn decode_png_row(
    line: &[u8],
    width: usize,
    color_type: u8,
    bit_depth: u8,
    palette: Option<&[u8]>,
    trns: Option<&[u8]>,
    out: &mut Vec<u8>,
) -> Option<()> {
    match (color_type, bit_depth) {
        (6, 8) => {
            out.extend_from_slice(line.get(..width * 4)?);
        }
        (6, 16) => {
            for px in line.get(..width * 8)?.as_chunks::<8>().0 {
                out.extend_from_slice(&[px[0], px[2], px[4], px[6]]);
            }
        }
        (2, 8) => {
            let trns_rgb = trns.filter(|t| t.len() >= 6).map(|t| {
                [
                    u16::from_be_bytes([t[0], t[1]]),
                    u16::from_be_bytes([t[2], t[3]]),
                    u16::from_be_bytes([t[4], t[5]]),
                ]
            });
            for px in line.get(..width * 3)?.as_chunks::<3>().0 {
                let alpha =
                    if trns_rgb == Some([u16::from(px[0]), u16::from(px[1]), u16::from(px[2])]) {
                        0
                    } else {
                        255
                    };
                out.extend_from_slice(&[px[0], px[1], px[2], alpha]);
            }
        }
        (2, 16) => {
            let trns_rgb16 = trns
                .filter(|t| t.len() >= 6)
                .map(|t| [t[0], t[1], t[2], t[3], t[4], t[5]]);
            for px in line.get(..width * 6)?.as_chunks::<6>().0 {
                let alpha = if trns_rgb16 == Some(*px) { 0 } else { 255 };
                out.extend_from_slice(&[px[0], px[2], px[4], alpha]);
            }
        }
        (4, 8) => {
            for px in line.get(..width * 2)?.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        (4, 16) => {
            for px in line.get(..width * 4)?.as_chunks::<4>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[2]]);
            }
        }
        (0, 8) => {
            let trns_g = trns
                .filter(|t| t.len() >= 2)
                .map(|t| u16::from_be_bytes([t[0], t[1]]));
            for &g in line.get(..width)? {
                let a = if trns_g == Some(u16::from(g)) { 0 } else { 255 };
                out.extend_from_slice(&[g, g, g, a]);
            }
        }
        (0, 16) => {
            let trns_g16 = trns.filter(|t| t.len() >= 2).map(|t| [t[0], t[1]]);
            for px in line.get(..width * 2)?.as_chunks::<2>().0 {
                let g = px[0];
                let a = if trns_g16 == Some(*px) { 0 } else { 255 };
                out.extend_from_slice(&[g, g, g, a]);
            }
        }
        (0, 1 | 2 | 4) => {
            let max_val = (1u16 << bit_depth) - 1;
            let trns_val = trns
                .filter(|t| t.len() >= 2)
                .map(|t| u16::from_be_bytes([t[0], t[1]]));
            for x in 0..width {
                let sample = read_packed_sample(line, x, bit_depth)?;
                let g = ((u16::from(sample) * 255 + max_val / 2) / max_val) as u8;
                let a = if trns_val == Some(u16::from(sample)) {
                    0
                } else {
                    255
                };
                out.extend_from_slice(&[g, g, g, a]);
            }
        }
        (3, 1 | 2 | 4 | 8) => {
            let pal = palette?;
            for x in 0..width {
                let idx = usize::from(read_packed_sample(line, x, bit_depth)?);
                let base = idx.checked_mul(3)?;
                let r = *pal.get(base)?;
                let g = *pal.get(base + 1)?;
                let b = *pal.get(base + 2)?;
                let a = trns.and_then(|t| t.get(idx).copied()).unwrap_or(255);
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
        _ => return None,
    }
    Some(())
}

fn read_packed_sample(line: &[u8], x: usize, bit_depth: u8) -> Option<u8> {
    match bit_depth {
        8 => line.get(x).copied(),
        4 => {
            let byte = *line.get(x / 2)?;
            Some(if x.is_multiple_of(2) {
                byte >> 4
            } else {
                byte & 0x0F
            })
        }
        2 => {
            let byte = *line.get(x / 4)?;
            let shift = 6 - (x % 4) * 2;
            Some((byte >> shift) & 0x03)
        }
        1 => {
            let byte = *line.get(x / 8)?;
            let shift = 7 - (x % 8);
            Some((byte >> shift) & 0x01)
        }
        _ => None,
    }
}

/// Decodes an uncompressed 24-bit or 32-bit Windows BMP into straight RGBA8.
fn decode_bmp_rgba8(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() < 54 || !bytes.starts_with(b"BM") {
        return None;
    }
    let pixel_offset = usize::try_from(u32::from_le_bytes([
        bytes[10], bytes[11], bytes[12], bytes[13],
    ]))
    .ok()?;
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    if dib_size < 40 {
        return None;
    }
    let raw_w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let raw_h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
    let bpp = u16::from_le_bytes([bytes[28], bytes[29]]);
    let compression = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);
    if raw_w <= 0 || raw_h == 0 || compression != 0 || !matches!(bpp, 24 | 32) {
        return None;
    }
    let width = u32::try_from(raw_w).ok()?;
    let height = raw_h.unsigned_abs();
    let top_down = raw_h < 0;
    if width > MAX_IMAGE_DIM
        || height > MAX_IMAGE_DIM
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return None;
    }
    let bytes_per_px = usize::from(bpp / 8);
    let w_usize = usize::try_from(width).ok()?;
    let h_usize = usize::try_from(height).ok()?;
    let row_stride = (w_usize.checked_mul(bytes_per_px)?).div_ceil(4) * 4;
    let total_needed = pixel_offset.checked_add(row_stride.checked_mul(h_usize)?)?;
    if total_needed > bytes.len() {
        return None;
    }

    let mut rgba = vec![0u8; w_usize.checked_mul(h_usize)?.checked_mul(4)?];
    let mut any_nonzero_alpha = false;
    for y in 0..h_usize {
        let src_y = if top_down { y } else { h_usize - 1 - y };
        let src_row = &bytes[pixel_offset + src_y * row_stride..][..w_usize * bytes_per_px];
        let dst_row = &mut rgba[y * w_usize * 4..(y + 1) * w_usize * 4];
        for x in 0..w_usize {
            let b = src_row[x * bytes_per_px];
            let g = src_row[x * bytes_per_px + 1];
            let r = src_row[x * bytes_per_px + 2];
            let a = if bytes_per_px == 4 {
                let raw_a = src_row[x * bytes_per_px + 3];
                if raw_a != 0 {
                    any_nonzero_alpha = true;
                }
                raw_a
            } else {
                255
            };
            dst_row[x * 4] = r;
            dst_row[x * 4 + 1] = g;
            dst_row[x * 4 + 2] = b;
            dst_row[x * 4 + 3] = a;
        }
    }

    // 32-bit BI_RGB BMPs whose 4th byte is uniformly 0 are opaque XRGB, not fully transparent.
    if bytes_per_px == 4 && !any_nonzero_alpha {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }

    Some(RgbaImage {
        width,
        height,
        data: rgba,
    })
}

/// Downscales an RGBA image using alpha-premultiplied integer box/area averaging
/// so transparent edges never bleed dark halos into neighboring colors.
pub(crate) fn downscale_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut dst = vec![0u8; dw * dh * 4];

    for dy in 0..dh {
        let y0 = (dy * sh) / dh;
        let y1 = (((dy + 1) * sh) / dh).max(y0 + 1).min(sh);
        for dx in 0..dw {
            let x0 = (dx * sw) / dw;
            let x1 = (((dx + 1) * sw) / dw).max(x0 + 1).min(sw);
            let mut sum_r: u64 = 0;
            let mut sum_g: u64 = 0;
            let mut sum_b: u64 = 0;
            let mut sum_a: u64 = 0;
            let mut count: u64 = 0;
            for sy in y0..y1 {
                let row_off = sy * sw * 4;
                for sx in x0..x1 {
                    let off = row_off + sx * 4;
                    let a = u64::from(src.data[off + 3]);
                    sum_r += u64::from(src.data[off]) * a;
                    sum_g += u64::from(src.data[off + 1]) * a;
                    sum_b += u64::from(src.data[off + 2]) * a;
                    sum_a += a;
                    count += 1;
                }
            }
            let dst_off = (dy * dw + dx) * 4;
            if sum_a == 0 {
                dst[dst_off] = 0;
                dst[dst_off + 1] = 0;
                dst[dst_off + 2] = 0;
                dst[dst_off + 3] = 0;
            } else {
                let half_a = sum_a / 2;
                dst[dst_off] = ((sum_r + half_a) / sum_a).min(255) as u8;
                dst[dst_off + 1] = ((sum_g + half_a) / sum_a).min(255) as u8;
                dst[dst_off + 2] = ((sum_b + half_a) / sum_a).min(255) as u8;
                dst[dst_off + 3] = ((sum_a + count / 2) / count).min(255) as u8;
            }
        }
    }

    RgbaImage {
        width: dst_w.max(1),
        height: dst_h.max(1),
        data: dst,
    }
}

/// Encodes an RGBA8 image as a valid PNG using Paeth filtering and `flate2`
/// compression level 9 (`Compression::best()`). Automatically selects color
/// type 2 (RGB) when every pixel is fully opaque to save 25% raw scanline size.
pub(crate) fn encode_png_best(image: &RgbaImage) -> Option<Vec<u8>> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let w = usize::try_from(image.width).ok()?;
    let h = usize::try_from(image.height).ok()?;
    if image.data.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }

    let opaque = image.data.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
    let (color_type, bpp): (u8, usize) = if opaque { (2, 3) } else { (6, 4) };
    let row_bytes = w.checked_mul(bpp)?;

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    let mut cur_row = Vec::with_capacity(row_bytes);
    let mut prev_row: Vec<u8> = Vec::new();
    let mut filtered = Vec::with_capacity(row_bytes + 1);

    for y in 0..h {
        let rgba_row = &image.data[y * w * 4..(y + 1) * w * 4];
        cur_row.clear();
        if opaque {
            for px in rgba_row.as_chunks::<4>().0 {
                cur_row.extend_from_slice(&px[..3]);
            }
        } else {
            cur_row.extend_from_slice(rgba_row);
        }

        filtered.clear();
        filtered.push(4); // Paeth scanline filter
        for (i, &cur) in cur_row.iter().enumerate() {
            let a = if i >= bpp { cur_row[i - bpp] } else { 0 };
            let b = prev_row.get(i).copied().unwrap_or(0);
            let c = if i >= bpp {
                prev_row.get(i - bpp).copied().unwrap_or(0)
            } else {
                0
            };
            filtered.push(cur.wrapping_sub(paeth_predictor(a, b, c)));
        }
        encoder.write_all(&filtered).ok()?;
        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    let compressed = encoder.finish().ok()?;
    let mut out = Vec::with_capacity(8 + 25 + 12 + compressed.len() + 12);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&image.width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&image.height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = color_type;
    write_png_chunk(&mut out, *b"IHDR", &ihdr)?;
    write_png_chunk(&mut out, *b"IDAT", &compressed)?;
    write_png_chunk(&mut out, *b"IEND", &[])?;
    Some(out)
}

fn write_png_chunk(out: &mut Vec<u8>, ctype: [u8; 4], data: &[u8]) -> Option<()> {
    let len = u32::try_from(data.len()).ok()?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&ctype);
    out.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&ctype);
    crc.update(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_gradient_png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                data.push(((x * 255) / width.max(1)) as u8);
                data.push(((y * 255) / height.max(1)) as u8);
                data.push(((x ^ y) & 0xFF) as u8);
                data.push(255);
            }
        }
        encode_png_best(&RgbaImage {
            width,
            height,
            data,
        })
        .unwrap_or_default()
    }

    #[test]
    fn downscales_oversized_png_and_roundtrips_valid_dimensions() {
        let big = synthetic_gradient_png(2400, 1200);
        let Some((opt, ext, mime, resized)) = optimize_image_bytes(&big, 1200) else {
            panic!("expected verified PNG optimization");
        };
        assert!(resized);
        assert_eq!(ext, "png");
        assert_eq!(mime, "image/png");
        assert!(opt.len() < big.len(), "{} vs {}", opt.len(), big.len());
        let decoded = decode_png_rgba8(&opt).unwrap_or(RgbaImage {
            width: 0,
            height: 0,
            data: Vec::new(),
        });
        assert_eq!((decoded.width, decoded.height), (1200, 600));
    }

    #[test]
    fn keeps_non_png_formats_byte_exact_and_rejects_non_images() {
        let svg = br#"<svg width="2000" height="1000" xmlns="http://www.w3.org/2000/svg"></svg>"#;
        let Some((opt, ext, mime, resized)) = optimize_image_bytes(svg, 1600) else {
            panic!("expected verified SVG");
        };
        assert!(!resized);
        assert_eq!(opt, svg);
        assert_eq!(ext, "svg");
        assert_eq!(mime, "image/svg+xml");

        // Unrecognized/non-image bytes must never be emitted into assets/.
        assert!(optimize_image_bytes(b"root:x:0:0:root:/root:/bin/sh", 1600).is_none());
        assert!(optimize_image_bytes(b"<html><body>not an image</body></html>", 1600).is_none());
    }

    #[test]
    fn apng_is_preserved_verbatim_without_reencoding() {
        let base = synthetic_gradient_png(200, 100);
        // Inject an `acTL` chunk immediately after `IHDR` (offset 8 + 25 = 33).
        let mut apng = Vec::with_capacity(base.len() + 20);
        apng.extend_from_slice(&base[..33]);
        let actl_data = [0, 0, 0, 2, 0, 0, 0, 0]; // 2 frames, infinite loop
        write_png_chunk(&mut apng, *b"acTL", &actl_data);
        apng.extend_from_slice(&base[33..]);

        let Some((opt, ext, mime, resized)) = optimize_image_bytes(&apng, 50) else {
            panic!("expected verified APNG");
        };
        assert!(!resized, "APNG must not be resized or re-encoded");
        assert_eq!(ext, "png");
        assert_eq!(mime, "image/png");
        assert_eq!(opt, apng, "APNG bytes must be preserved verbatim");
    }

    #[test]
    fn sixteen_bit_png_trns_transparency_key_is_preserved() {
        // 2x1 16-bit RGB PNG where pixel 0 matches tRNS key and pixel 1 does not.
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let row: [u8; 13] = [
            0, // None filter
            0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, // pixel 0: matches tRNS
            0x12, 0x35, 0x56, 0x78, 0x9A, 0xBC, // pixel 1: differs in low byte -> opaque!
        ];
        assert!(encoder.write_all(&row).is_ok());
        let idat = encoder.finish().unwrap_or_default();

        let mut png = PNG_SIGNATURE.to_vec();
        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&2u32.to_be_bytes());
        ihdr[4..8].copy_from_slice(&1u32.to_be_bytes());
        ihdr[8] = 16; // 16-bit
        ihdr[9] = 2; // RGB
        write_png_chunk(&mut png, *b"IHDR", &ihdr);
        write_png_chunk(&mut png, *b"tRNS", &[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
        write_png_chunk(&mut png, *b"IDAT", &idat);
        write_png_chunk(&mut png, *b"IEND", &[]);

        let decoded = decode_png_rgba8(&png).unwrap_or(RgbaImage {
            width: 0,
            height: 0,
            data: Vec::new(),
        });
        assert_eq!(
            decoded.data,
            vec![0x12, 0x56, 0x9A, 0, 0x12, 0x56, 0x9A, 255]
        );
    }

    #[test]
    fn thirty_two_bit_xrgb_bmp_with_zero_alpha_is_treated_as_opaque() {
        // Build a minimal 2x1 32-bit BI_RGB BMP where all 4th bytes are 0 (XRGB).
        let mut bmp = vec![0u8; 54 + 8];
        bmp[0..2].copy_from_slice(b"BM");
        let file_size = bmp.len() as u32;
        bmp[2..6].copy_from_slice(&file_size.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&2i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1i32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&32u16.to_le_bytes());
        // Pixel 0: B=10, G=20, R=30, X=0; Pixel 1: B=40, G=50, R=60, X=0.
        bmp[54..62].copy_from_slice(&[10, 20, 30, 0, 40, 50, 60, 0]);

        let decoded = decode_bmp_rgba8(&bmp).unwrap_or(RgbaImage {
            width: 0,
            height: 0,
            data: Vec::new(),
        });
        assert_eq!(decoded.data, vec![30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn downscale_uses_alpha_premultiplied_weighting() {
        // 2x1 image: opaque white + transparent black -> should stay pure white (255,255,255,128).
        let src = RgbaImage {
            width: 2,
            height: 1,
            data: vec![255, 255, 255, 255, 0, 0, 0, 0],
        };
        let dst = downscale_rgba(&src, 1, 1);
        assert_eq!(dst.data, vec![255, 255, 255, 128]);
    }
}
