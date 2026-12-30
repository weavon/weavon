//! Reads the fields of a request.

use weavon_office_layout_rules::CompatMode;
use weavon_office_layout_rules::table_layout::PreferredWidth;
use weavon_office_layout_rules::units::Twips;

/// The integer in `field`, or zero.
pub(crate) fn int(field: Option<&&str>) -> i64 {
    field.and_then(|text| text.parse().ok()).unwrap_or(0)
}

/// The length in `field`, or `None` for `-`.
pub(crate) fn twips(field: Option<&&str>) -> Option<Twips> {
    field.and_then(|text| text.parse().ok()).map(Twips)
}

/// `auto`, `<n>dxa` or `<n>pct`.
pub(crate) fn width(field: Option<&&str>) -> PreferredWidth {
    let text = field.copied().unwrap_or("auto");
    if let Some(value) = text.strip_suffix("dxa").and_then(|v| v.parse().ok()) {
        PreferredWidth::Fixed(Twips(value))
    } else if let Some(value) = text.strip_suffix("pct").and_then(|v| v.parse().ok()) {
        PreferredWidth::Percent(value)
    } else {
        PreferredWidth::Auto
    }
}

pub(crate) fn compat_mode(field: Option<&&str>) -> CompatMode {
    CompatMode(u8::try_from(int(field)).unwrap_or(12))
}
