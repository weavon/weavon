//! What each target format can hold, for the loss audit.

use weavon_ast::source::NodeKind;
use weavon_core::FormatId;

use crate::audit::cold_word;

#[cold]
#[inline(never)]
pub(super) fn target_profile(target_spec: &str) -> (String, Profile) {
    let target = base_name(target_spec);
    let mut profile = profile(&target);
    apply_format_extensions(target_spec, &target, &mut profile);
    (target, profile)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum MetadataSupport {
    All = 0,
    StandardOnly = 1,
    None = 2,
}

const RAW_ANY: u8 = 0;
const RAW_NONE: u8 = 1;

const F_LOSSLESS: u16 = 1 << 0;
const F_DROPS_ATTRIBUTES: u16 = 1 << 1;
const F_KEEPS_CUSTOM_STYLE: u16 = 1 << 2;
const F_SIMPLE_TABLES: u16 = 1 << 3;
const F_KEEPS_TABLE_CAPTIONS: u16 = 1 << 4;
const F_MATH_AS_TEXT: u16 = 1 << 5;
const F_FLATTENS_NOTES: u16 = 1 << 6;
const F_KEEPS_CITATIONS: u16 = 1 << 7;
const F_FLATTENS_FIGURES: u16 = 1 << 8;
const F_DROPS_IMAGES: u16 = 1 << 9;
const F_DROPS_LINKS: u16 = 1 << 10;
const F_FLATTENS_CODE_BLOCKS: u16 = 1 << 11;
const F_FLATTENS_DEFLISTS: u16 = 1 << 12;
const F_EMBEDS_LOCAL_MEDIA: u16 = 1 << 13;

/// What a target format can hold.
#[derive(Debug, Clone, Copy)]
pub(super) struct Profile {
    flags: u16,
    pub(super) raw: u8,
    pub(super) metadata: MetadataSupport,
    plain_styles: u8,
}

impl Profile {
    const fn new(raw: u8, flags: u16, metadata: MetadataSupport, plain_styles: u8) -> Self {
        Self {
            flags,
            raw,
            metadata,
            plain_styles,
        }
    }

    pub(super) const fn lossless(self) -> bool {
        self.flags & F_LOSSLESS != 0
    }
    pub(super) const fn drops_attributes(self) -> bool {
        self.flags & F_DROPS_ATTRIBUTES != 0
    }
    pub(super) const fn keeps_custom_style(self) -> bool {
        self.flags & F_KEEPS_CUSTOM_STYLE != 0
    }
    pub(super) const fn simple_tables(self) -> bool {
        self.flags & F_SIMPLE_TABLES != 0
    }
    pub(super) const fn keeps_table_captions(self) -> bool {
        self.flags & F_KEEPS_TABLE_CAPTIONS != 0
    }
    pub(super) const fn math_as_text(self) -> bool {
        self.flags & F_MATH_AS_TEXT != 0
    }
    pub(super) const fn flattens_notes(self) -> bool {
        self.flags & F_FLATTENS_NOTES != 0
    }
    pub(super) const fn keeps_citations(self) -> bool {
        self.flags & F_KEEPS_CITATIONS != 0
    }
    pub(super) const fn flattens_figures(self) -> bool {
        self.flags & F_FLATTENS_FIGURES != 0
    }
    pub(super) const fn drops_images(self) -> bool {
        self.flags & F_DROPS_IMAGES != 0
    }
    pub(super) const fn drops_links(self) -> bool {
        self.flags & F_DROPS_LINKS != 0
    }
    pub(super) const fn flattens_code_blocks(self) -> bool {
        self.flags & F_FLATTENS_CODE_BLOCKS != 0
    }
    pub(super) const fn flattens_definition_lists(self) -> bool {
        self.flags & F_FLATTENS_DEFLISTS != 0
    }
    pub(super) const fn embeds_local_media(self) -> bool {
        self.flags & F_EMBEDS_LOCAL_MEDIA != 0
    }
    pub(super) fn style_info(self, kind: NodeKind) -> Option<&'static str> {
        let idx = match kind {
            NodeKind::Emph => 0,
            NodeKind::Strong => 1,
            NodeKind::Code => 2,
            NodeKind::Strikeout => 3,
            NodeKind::Underline => 4,
            NodeKind::Superscript => 5,
            NodeKind::Subscript => 6,
            NodeKind::SmallCaps => 7,
            _ => return None,
        };
        (self.plain_styles & (1u8 << idx) != 0).then(|| cold_word(39, idx))
    }
}

/// Returns the base name of a format: `gfm+raw_html` gives `gfm`, and
/// `pdf` gives `latex`, the default intermediate writer of PDF output.
fn base_name(format: &str) -> String {
    let end = format
        .bytes()
        .position(|b| b == b'+' || b == b'-')
        .unwrap_or(format.len());
    let name = format[..end].to_ascii_lowercase();
    if name == FormatId::Pdf {
        "latex".to_owned()
    } else {
        name
    }
}

fn parse_u16(s: &str) -> u16 {
    let mut n = 0u16;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            n = n.wrapping_mul(10).wrapping_add(u16::from(b - b'0'));
        }
    }
    n
}

#[cold]
#[inline(never)]
fn profile(target: &str) -> Profile {
    if let Some(spec) = weavon_data::cold::lookup(weavon_data::cold::AUDIT_PROFILES, target) {
        let mut it = spec.split(',');
        let raw = parse_u16(it.next().unwrap_or("1")) as u8;
        let flags = parse_u16(it.next().unwrap_or("0"));
        let meta = match it.next().unwrap_or("0") {
            "1" => MetadataSupport::StandardOnly,
            "2" => MetadataSupport::None,
            _ => MetadataSupport::All,
        };
        let styles = parse_u16(it.next().unwrap_or("0")) as u8;
        return Profile::new(raw, flags, meta, styles);
    }
    Profile::new(RAW_NONE, 0, MetadataSupport::All, 0)
}

/// Returns `true` when the target keeps raw content of `format`.
#[cold]
#[inline(never)]
pub(super) fn keeps_raw(target: &str, raw: u8, format: &str) -> bool {
    if raw == RAW_ANY || format.eq_ignore_ascii_case(target) {
        return true;
    }
    cold_word(40, raw as usize).split(',').any(|f| {
        !f.is_empty()
            && (f.eq_ignore_ascii_case(format)
                || (format.eq_ignore_ascii_case("tex") && f == FormatId::Latex))
    })
}

/// Applies explicit target format extension toggles (such as
/// `gfm+definition_lists` or `markdown-definition_lists`) to `profile`.
#[cold]
#[inline(never)]
fn apply_format_extensions(target_spec: &str, target: &str, profile: &mut Profile) {
    if target == FormatId::Plain {
        return;
    }
    let supported = weavon_core::supported_extensions(target);
    if !supported.contains(weavon_core::Extension::DefinitionLists) {
        return;
    }
    let spec = weavon_core::FormatSpec::parse(target_spec);
    for (enabled, ext) in &spec.changes {
        if ext.as_str() == "definition_lists" {
            if *enabled {
                profile.flags &= !F_FLATTENS_DEFLISTS;
            } else {
                profile.flags |= F_FLATTENS_DEFLISTS;
            }
        }
    }
}
