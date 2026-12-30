use super::*;
use crate::xml::El;
use alloc::{collections::BTreeSet, string::ToString};
use weavon_flow::{ReplayChooser, ReplayPolicy};
use weavon_office_metrics as metrics;
use weavon_office_pagination as pagination;

#[derive(Clone, Copy, Default)]
pub(crate) struct Compatibility {
    pub mode: CompatMode,
    pub metrics: metrics::Compat,
    pub pages: pagination::Compat,
    pub keep_float: bool,
    pub split_mark: bool,
    pub balance: bool,
    /// The spaces at the end of a line wrap (`w:wrapTrailSpaces`).
    pub wrap_spaces: bool,
    /// The spaces at the end of a line keep their underline (`w:ulTrailSpace`).
    pub underline_spaces: bool,
    pub no_balance: bool,
    pub no_expand: bool,
    pub first_fixed: bool,
}
impl Compatibility {
    pub fn read(settings: El<'_>, f: &mut Fuel) -> Result<Self> {
        let mut c = Self::default();
        let mut version = 12;
        for e in settings.child("compat").children().filter(|e| e.is_word()) {
            f.step(1)?;
            let on = e.on();
            match e.name() {
                "compatSetting" if e.attr("name") == Some("compatibilityMode") => {
                    version = e
                        .val()
                        .and_then(|s| s.parse().ok())
                        .ok_or(WordLayoutError::Invalid("compatibilityMode"))?
                }
                "usePrinterMetrics" => {
                    c.metrics.printer_dpi = if on {
                        core::num::NonZeroU16::new(600)
                    } else {
                        None
                    }
                }
                "noLeading" => c.metrics.no_leading = on,
                "doNotUseHTMLParagraphAutoSpacing" => c.metrics.no_html_spacing = on,
                "doNotBreakWrappedTables" => c.keep_float = on,
                "splitPgBreakAndParaMark" => c.split_mark = on,
                "balanceSingleByteDoubleByteWidth" => c.balance = on,
                "ulTrailSpace" => c.underline_spaces = on,
                "wrapTrailSpaces" => c.wrap_spaces = on,
                "noColumnBalance" => c.no_balance = on,
                "doNotExpandShiftReturn" => c.no_expand = on,
                "autofitToFirstFixedWidthCell" => c.first_fixed = on,
                _ => {}
            }
        }
        c.mode = match version {
            11 | 12 => CompatMode::WORD_2007,
            14 => CompatMode::WORD_2010,
            15 => CompatMode::WORD_2013,
            _ => return Err(WordLayoutError::InvalidCompatMode(version)),
        };
        c.pages = pagination::Compat::new(Some(version), c.metrics.no_html_spacing);
        Ok(c)
    }
    pub fn profile(self, digest: Digest32, f: &mut Fuel) -> Result<WordReplayProfile> {
        let modern = self.mode.aligns_table_borders();
        let mut flags = BTreeSet::new();
        for (active, id) in [
            (modern, "w.align_table_borders"),
            (modern, "w.keep_drawings_in_body"),
            (modern, "w.drop_space_after_page_break"),
            (modern, "w.split_keep_next_tail"),
            (modern, "w.row_top_border_own"),
            (self.metrics.printer_dpi.is_some(), "w.use_printer_metrics"),
            (self.metrics.no_leading, "w.no_leading"),
            (
                self.metrics.no_html_spacing,
                "w.no_html_paragraph_autospacing",
            ),
            (self.keep_float, "w.do_not_break_wrapped_tables"),
            (self.split_mark, "w.split_pg_break_and_para_mark"),
            (self.balance, "w.balance_single_byte_double_byte_width"),
            (self.wrap_spaces, "w.wrap_trail_spaces"),
            (self.underline_spaces, "w.ul_trail_space"),
            (self.no_balance, "w.no_column_balance"),
            (self.no_expand, "w.do_not_expand_shift_return"),
            (self.first_fixed, "w.autofit_first_fixed_cell"),
        ] {
            f.step(5)?;
            if active {
                f.reserve(384)?;
                flags.insert(id.to_string());
            }
        }
        Ok(WordReplayProfile::new(ReplayChooser::new(ReplayPolicy {
            compat_version: match self.mode.0 {
                12 => WordCompatVersion::Word2007,
                14 => WordCompatVersion::Word2010,
                _ => WordCompatVersion::Word2013,
            },
            compat_flags: flags.into_iter().collect(),
            font_metrics_digest_sha256: digest,
        })))
    }
}
