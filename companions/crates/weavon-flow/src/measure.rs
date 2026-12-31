//! Shared exact scaled-point measurements, wrap intervals, CJK kinsoku, RTL mirroring,
//! and Knuth-Plass stream items.

use alloc::string::ToString;
use alloc::vec::Vec;
use weavon_base::fuel::{BoundedVec, Fuel};

use crate::error::FlowError;

/// Exact number of scaled points (`sp`) in one TeX point (`1 pt = 65,536 sp`).
pub const SP_PER_PT: i64 = 65_536;

/// Knuth-Plass positive infinite penalty prohibiting a break.
pub const PENALTY_INF: i64 = 10_000;

/// Knuth-Plass negative infinite penalty forcing a break.
pub const PENALTY_NEG_INF: i64 = -10_000;

/// Exact integer scaled-point measurement (`65,536 sp = 1 pt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Sp(pub i64);

impl Sp {
    /// Zero scaled points.
    pub const ZERO: Self = Self(0);

    /// Constructs scaled points from whole typographic points.
    pub const fn from_pt(pt: i64) -> Option<Self> {
        match pt.checked_mul(SP_PER_PT) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Constructs scaled points from thousandths of a point (`1,000 mpt = 1 pt`).
    pub const fn from_milli_pt(milli_pt: i64) -> Option<Self> {
        let wide = (milli_pt as i128) * (SP_PER_PT as i128);
        let rounded = if wide >= 0 {
            (wide + 500) / 1_000
        } else {
            (wide - 500) / 1_000
        };
        if rounded < (i64::MIN as i128) || rounded > (i64::MAX as i128) {
            None
        } else {
            Some(Self(rounded as i64))
        }
    }

    /// Returns the raw signed scaled-point integer.
    pub const fn raw(self) -> i64 {
        self.0
    }

    /// Checked addition in scaled points.
    pub const fn checked_add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked subtraction in scaled points.
    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {
        match self.0.checked_sub(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked multiplication by an integer scalar.
    pub const fn checked_mul(self, factor: i64) -> Option<Self> {
        match self.0.checked_mul(factor) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Exact integer scaling by basis points (`10_000 bps = 100%`), rounded to nearest
    /// (half away from zero).
    pub const fn scale_bps(self, bps: i64) -> Option<Self> {
        let wide = (self.0 as i128) * (bps as i128);
        let rounded = if wide >= 0 {
            (wide + 5_000) / 10_000
        } else {
            (wide - 5_000) / 10_000
        };
        if rounded < (i64::MIN as i128) || rounded > (i64::MAX as i128) {
            None
        } else {
            Some(Self(rounded as i64))
        }
    }
}

/// Returns the base-10 digit count of a non-negative page number (`1` for `0..=9`).
pub const fn digits_base10(mut value: u64) -> u8 {
    let mut digits: u8 = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

/// Returns `10^exp` for `exp <= 19`, or `None` on overflow.
pub const fn pow10_u64(exp: u8) -> Option<u64> {
    if exp > 19 {
        return None;
    }
    let mut out = 1_u64;
    let mut i = 0;
    while i < exp {
        out *= 10;
        i += 1;
    }
    Some(out)
}

/// Axis-aligned bounding box in scaled points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BboxSp {
    /// Horizontal left coordinate in scaled points.
    pub x: Sp,
    /// Vertical top coordinate in scaled points.
    pub y: Sp,
    /// Non-negative width in scaled points.
    pub width: Sp,
    /// Non-negative height in scaled points.
    pub height: Sp,
}

impl BboxSp {
    /// Creates a validated bounding box with non-negative dimensions.
    pub fn new(x: Sp, y: Sp, width: Sp, height: Sp) -> Result<Self, FlowError> {
        if width.0 < 0 || height.0 < 0 {
            return Err(FlowError::InvalidInput(
                "bounding box width and height must be non-negative".to_string(),
            ));
        }
        let _ = x.checked_add(width).ok_or(FlowError::ArithmeticOverflow)?;
        let _ = y.checked_add(height).ok_or(FlowError::ArithmeticOverflow)?;
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Right edge `x + width`.
    pub const fn right(self) -> Option<Sp> {
        self.x.checked_add(self.width)
    }

    /// Bottom edge `y + height`.
    pub const fn bottom(self) -> Option<Sp> {
        self.y.checked_add(self.height)
    }
}

/// Physical page margins in scaled points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageMarginsSp {
    /// Left margin in scaled points.
    pub left: Sp,
    /// Right margin in scaled points.
    pub right: Sp,
    /// Top margin in scaled points.
    pub top: Sp,
    /// Bottom margin in scaled points.
    pub bottom: Sp,
}

impl PageMarginsSp {
    /// Horizontally swaps left and right margins.
    pub const fn mirrored(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            top: self.top,
            bottom: self.bottom,
        }
    }
}

/// Text script direction for layout and mirroring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextDirection {
    /// Left-to-right primary script flow.
    Ltr,
    /// Right-to-left primary script flow.
    Rtl,
    /// Mixed bidirectional text flow.
    MixedBidi,
}

impl TextDirection {
    /// Flips `Ltr <-> Rtl` and preserves `MixedBidi`.
    pub const fn mirrored(self) -> Self {
        match self {
            Self::Ltr => Self::Rtl,
            Self::Rtl => Self::Ltr,
            Self::MixedBidi => Self::MixedBidi,
        }
    }
}

/// Two-page spread geometry in scaled points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpreadLayout {
    /// Page width in scaled points.
    pub page_width: Sp,
    /// Page height in scaled points.
    pub page_height: Sp,
    /// Physical margins of the left-hand page in the spread.
    pub left_page_margins: PageMarginsSp,
    /// Physical margins of the right-hand page in the spread.
    pub right_page_margins: PageMarginsSp,
    /// Reading direction of the spread.
    pub direction: TextDirection,
}

/// Mirrors a bounding box horizontally inside a container of width `container_width`.
///
/// Exact involution: `mirror_bbox(mirror_bbox(b, w)?, w)? == b`.
pub fn mirror_bbox(bbox: BboxSp, container_width: Sp) -> Result<BboxSp, FlowError> {
    if container_width.0 < 0 || bbox.width.0 < 0 || bbox.height.0 < 0 {
        return Err(FlowError::InvalidInput(
            "container width and box dimensions must be non-negative".to_string(),
        ));
    }
    let right = bbox
        .x
        .checked_add(bbox.width)
        .ok_or(FlowError::ArithmeticOverflow)?;
    let mirrored_x = container_width
        .checked_sub(right)
        .ok_or(FlowError::ArithmeticOverflow)?;
    Ok(BboxSp {
        x: mirrored_x,
        y: bbox.y,
        width: bbox.width,
        height: bbox.height,
    })
}

/// Mirrors a two-page spread across its binding axis.
///
/// Exact involution: `mirror_spread(mirror_spread(s)) == s`.
pub const fn mirror_spread(spread: SpreadLayout) -> SpreadLayout {
    SpreadLayout {
        page_width: spread.page_width,
        page_height: spread.page_height,
        left_page_margins: spread.right_page_margins.mirrored(),
        right_page_margins: spread.left_page_margins.mirrored(),
        direction: spread.direction.mirrored(),
    }
}

/// Mirrors table column bounding boxes in both column order and horizontal coordinates.
///
/// Exact involution: `mirror_table_columns(&mirror_table_columns(cols, w, f)?, w, f)? == cols`.
pub fn mirror_table_columns(
    columns: &[BboxSp],
    table_width: Sp,
    fuel: &mut Fuel,
) -> Result<Vec<BboxSp>, FlowError> {
    fuel.step(columns.len().max(1))?;
    let mut out = BoundedVec::new();
    out.try_reserve_exact(columns.len(), fuel)?;
    for col in columns.iter().rev() {
        out.push(mirror_bbox(*col, table_width)?, fuel)?;
    }
    Ok(out.into_vec())
}

/// Horizontal interval `[start_x, end_x]` available to place text on one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WrapInterval {
    /// Start coordinate in scaled points.
    pub start_x: Sp,
    /// End coordinate in scaled points (`end_x >= start_x`).
    pub end_x: Sp,
}

impl WrapInterval {
    /// Creates a validated wrap interval.
    pub fn new(start_x: Sp, end_x: Sp) -> Result<Self, FlowError> {
        if end_x < start_x {
            return Err(FlowError::InvalidInput(
                "wrap interval end_x must be >= start_x".to_string(),
            ));
        }
        Ok(Self { start_x, end_x })
    }

    /// Width of the interval in scaled points.
    pub const fn width(self) -> Option<Sp> {
        self.end_x.checked_sub(self.start_x)
    }
}

/// Computes sorted, disjoint available horizontal intervals on a vertical band
/// `[line_y_top, line_y_bottom)` inside `[measure_left, measure_right]` after subtracting
/// all vertically overlapping obstacle boxes.
pub fn available_wrap_intervals(
    line_y_top: Sp,
    line_y_bottom: Sp,
    measure_left: Sp,
    measure_right: Sp,
    obstacles: &[BboxSp],
    fuel: &mut Fuel,
) -> Result<Vec<WrapInterval>, FlowError> {
    if line_y_bottom < line_y_top || measure_right < measure_left {
        return Err(FlowError::InvalidInput(
            "invalid line band or measure interval".to_string(),
        ));
    }
    fuel.step(obstacles.len().max(1))?;
    let mut blocked: BoundedVec<(Sp, Sp)> = BoundedVec::new();
    for obs in obstacles {
        let obs_bottom = obs.bottom().ok_or(FlowError::ArithmeticOverflow)?;
        let obs_right = obs.right().ok_or(FlowError::ArithmeticOverflow)?;
        if obs_bottom <= line_y_top || obs.y >= line_y_bottom {
            continue;
        }
        let left = obs.x.max(measure_left);
        let right = obs_right.min(measure_right);
        if right > left {
            blocked.push((left, right), fuel)?;
        }
    }
    let mut blocked_vec = blocked.into_vec();
    if blocked_vec.len() > 1 {
        let rounds = (blocked_vec.len().ilog2() as usize) + 1;
        fuel.step(blocked_vec.len().saturating_mul(rounds))?;
        blocked_vec.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    let mut out = BoundedVec::new();
    let mut cursor = measure_left;
    for (b_left, b_right) in blocked_vec {
        if b_left > cursor {
            out.push(WrapInterval::new(cursor, b_left)?, fuel)?;
        }
        if b_right > cursor {
            cursor = b_right;
        }
    }
    if cursor < measure_right {
        out.push(WrapInterval::new(cursor, measure_right)?, fuel)?;
    }
    Ok(out.into_vec())
}

/// CJK kinsoku line-breaking enforcement mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KinsokuMode {
    /// Kinsoku constraints disabled.
    None,
    /// Strict JIS X 4051 / CJK kinsoku (including small kana at line start).
    Strict,
    /// Loose CJK kinsoku (major closing/opening punctuation only; permits small kana at line start).
    Loose,
}

/// Kinsoku break-prohibition class for a character or box boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KinsokuClass {
    /// Ordinary character with no kinsoku prohibition.
    #[default]
    Normal,
    /// Prohibited from appearing at the start of a line (gyoto kinsoku).
    LineStartForbidden,
    /// Prohibited from appearing at the end of a line (gyomatsu kinsoku).
    LineEndForbidden,
    /// Ordinary CJK ideograph permitting inter-character line breaks.
    Ideographic,
}

/// Classifies a Unicode scalar value under the selected `KinsokuMode`.
pub const fn classify_kinsoku(ch: char, mode: KinsokuMode) -> KinsokuClass {
    if matches!(mode, KinsokuMode::None) {
        return KinsokuClass::Normal;
    }
    match ch {
        '、' | '。' | '，' | '．' | '！' | '？' | '：' | '；' | '）' | '］' | '｝' | '」'
        | '』' | '】' | '》' | '〉' | '〕' | '〗' | '〙' | '〛' | '”' | '’' | '・' | 'ー'
        | 'ヽ' | 'ヾ' | 'ゝ' | 'ゞ' | '々' | '〃' | '‐' | '–' | '—' | '…' | '‥' => {
            KinsokuClass::LineStartForbidden
        }

        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ァ' | 'ィ'
        | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ' => {
            if matches!(mode, KinsokuMode::Strict) {
                KinsokuClass::LineStartForbidden
            } else {
                KinsokuClass::Ideographic
            }
        }

        '（' | '［' | '｛' | '「' | '『' | '【' | '《' | '〈' | '〔' | '〖' | '〘' | '〚' | '“'
        | '‘' | '￥' | '＄' => KinsokuClass::LineEndForbidden,

        ')' | ']' | '}' | ',' | '.' | ':' | ';' | '!' | '?' | '-' | '»' | '›' | '〻' | '〜'
        | '゠' | '‼' | '⁇' | '⁈' | '⁉' | '‽' | '｠' | '｡' | '｣' | '､' | '･' | 'ﾞ' | 'ﾟ' | '゛'
        | '゜' | '〼' | '〞' | '〟' | '％' | '%' | '°' | '℃' | '℉' | '¢' | '￠' | '‰' | '‱'
        | '′' | '″' | '‴' | '‵' | '‶' | '‷' | '⁗' | '․' | '⋯' | '―' | '～' | '﹪' | '︐' | '︑'
        | '︒' | '︓' | '︔' | '︕' | '︖' | '︘' | '︙' | '︶' | '︸' | '︺' | '︼' | '︾'
        | '﹀' | '﹂' | '﹄' | '﹈' | '﹐' | '﹑' | '﹒' | '﹔' | '﹕' | '﹖' | '﹗' | '﹚'
        | '﹜' | '﹞' | '⁆' | '⁾' | '₎' | '⌉' | '⌋' | '〉' | '❩' | '❫' | '❭' | '❯' | '❱' | '❳'
        | '❵' | '⟆' | '⟧' | '⟩' | '⟫' | '⟭' | '⟯' | '⦄' | '⦆' | '⦈' | '⦊' | '⦌' | '⦎' | '⦐'
        | '⦒' | '⦔' | '⦖' | '⦘' | '⧙' | '⧛' | '⧽' | '⸣' | '⸥' | '⸧' | '⸩' | '⹖' | '⹘' | '⹚'
        | '⹜' => KinsokuClass::LineStartForbidden,

        '(' | '[' | '{' | '｟' | '«' | '‹' | '｢' | '〝' | '$' | '£' | '€' | '¥' | '№' | '￡'
        | '￦' | '₩' | '₽' | '₹' | '﹩' | '︗' | '︵' | '︷' | '︹' | '︻' | '︽' | '︿' | '﹁'
        | '﹃' | '﹇' | '﹙' | '﹛' | '﹝' | '⁅' | '⁽' | '₍' | '⌈' | '⌊' | '〈' | '❨' | '❪'
        | '❬' | '❮' | '❰' | '❲' | '❴' | '⟅' | '⟦' | '⟨' | '⟪' | '⟬' | '⟮' | '⦃' | '⦅' | '⦇'
        | '⦉' | '⦋' | '⦍' | '⦏' | '⦑' | '⦓' | '⦕' | '⦗' | '⧘' | '⧚' | '⧼' | '⸢' | '⸤' | '⸦'
        | '⸨' | '⹕' | '⹗' | '⹙' | '⹛' => KinsokuClass::LineEndForbidden,

        '\u{b7}'
        | '\u{37e}'
        | '\u{387}'
        | '\u{589}'
        | '\u{5c6}'
        | '\u{60c}'..='\u{60d}'
        | '\u{61b}'
        | '\u{61d}'..='\u{61f}'
        | '\u{6d4}'
        | '\u{7f8}'..='\u{7f9}'
        | '\u{f0d}'..='\u{f11}'
        | '\u{f14}'
        | '\u{f3b}'
        | '\u{f3d}'
        | '\u{169c}'
        | '\u{17d6}'
        | '\u{1802}'..='\u{1803}'
        | '\u{1808}'..='\u{1809}'
        | '\u{1944}'..='\u{1945}'
        | '\u{2044}'
        | '\u{2762}'..='\u{2763}'
        | '\u{2cf9}'
        | '\u{2cfe}'
        | '\u{2e2e}'
        | '\u{2e53}'..='\u{2e54}'
        | '\u{2e60}'..='\u{2e61}'
        | '\u{2e63}'
        | '\u{a015}'
        | '\u{a60e}'
        | '\u{a876}'..='\u{a877}'
        | '\u{fd3e}'
        | '\u{10af6}'
        | '\u{115c4}'..='\u{115c5}'
        | '\u{11c71}'
        | '\u{1325b}'..='\u{1325d}'
        | '\u{13282}'
        | '\u{13287}'
        | '\u{13289}'
        | '\u{1337a}'..='\u{1337b}'
        | '\u{13438}'
        | '\u{1343d}'
        | '\u{1343f}'
        | '\u{145cf}'
        | '\u{16fe0}'..='\u{16fe3}'
        | '\u{16ff2}'..='\u{16ff3}'
        | '\u{1f679}'..='\u{1f67b}' => KinsokuClass::LineStartForbidden,

        '\u{a1}'
        | '\u{bf}'
        | '\u{f3a}'
        | '\u{f3c}'
        | '\u{169b}'
        | '\u{201a}'
        | '\u{201e}'
        | '\u{2e18}'
        | '\u{2e42}'
        | '\u{2e62}'
        | '\u{fd3f}'
        | '\u{13258}'..='\u{1325a}'
        | '\u{13286}'
        | '\u{13288}'
        | '\u{13379}'
        | '\u{1342f}'
        | '\u{13437}'
        | '\u{1343c}'
        | '\u{1343e}'
        | '\u{145ce}'
        | '\u{1e95e}'..='\u{1e95f}' => KinsokuClass::LineEndForbidden,

        'ゕ'
        | 'ゖ'
        | 'ㇰ'..='ㇿ'
        | 'ｧ'..='ｰ'
        | '\u{1b132}'
        | '\u{1b150}'..='\u{1b152}'
        | '\u{1b155}'
        | '\u{1b164}'..='\u{1b168}' => {
            if matches!(mode, KinsokuMode::Strict) {
                KinsokuClass::LineStartForbidden
            } else {
                KinsokuClass::Ideographic
            }
        }

        '\u{3040}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' => {
            KinsokuClass::Ideographic
        }
        _ => KinsokuClass::Normal,
    }
}

/// Returns whether a line break is legally permitted between `prev` and `next` under `mode`.
pub const fn can_break_between(prev: char, next: char, mode: KinsokuMode) -> bool {
    if matches!(mode, KinsokuMode::None) {
        return true;
    }
    let prev_class = classify_kinsoku(prev, mode);
    let next_class = classify_kinsoku(next, mode);
    !matches!(prev_class, KinsokuClass::LineEndForbidden)
        && !matches!(next_class, KinsokuClass::LineStartForbidden)
}

/// Non-breakable box item in a Knuth-Plass stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BoxItem {
    /// Natural advance width in scaled points.
    pub width: Sp,
    /// Kinsoku class of the leading edge of this box.
    pub kinsoku_start: KinsokuClass,
    /// Kinsoku class of the trailing edge of this box.
    pub kinsoku_end: KinsokuClass,
    /// Count of characters covered by this box (for tracking calculations).
    pub char_count: u32,
}

impl BoxItem {
    /// Creates an ordinary box with `Normal` kinsoku edges.
    pub const fn new(width: Sp, char_count: u32) -> Self {
        Self {
            width,
            kinsoku_start: KinsokuClass::Normal,
            kinsoku_end: KinsokuClass::Normal,
            char_count,
        }
    }
}

/// Stretchable and shrinkable glue item in a Knuth-Plass stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlueItem {
    /// Natural width in scaled points.
    pub width: Sp,
    /// Maximum stretchability in scaled points.
    pub stretch: Sp,
    /// Maximum shrinkability in scaled points.
    pub shrink: Sp,
}

impl GlueItem {
    /// Place this glue after a discretionary penalty to cancel the preceding
    /// glue's stretch when the line continues. A taken break skips both the
    /// cancellation and its natural width at the next line start.
    pub fn cancel_stretch(self, width: Sp) -> Result<Self, FlowError> {
        if self.stretch.0 < 0 {
            return Err(FlowError::InvalidInput(
                "negative source stretch".to_string(),
            ));
        }
        Ok(Self {
            width,
            stretch: Sp(-self.stretch.0),
            shrink: Sp::ZERO,
        })
    }

    /// Creates a validated glue item with non-negative stretch and shrink.
    pub fn new(width: Sp, stretch: Sp, shrink: Sp) -> Result<Self, FlowError> {
        if stretch.0 < 0 || shrink.0 < 0 {
            return Err(FlowError::InvalidInput(
                "glue stretch and shrink must be non-negative".to_string(),
            ));
        }
        Ok(Self {
            width,
            stretch,
            shrink,
        })
    }
}

/// Explicit breakpoint penalty item in a Knuth-Plass stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PenaltyItem {
    /// Width appended to the line if a break is taken here (for example a hyphen width).
    pub width: Sp,
    /// Penalty cost (`>= PENALTY_INF` forbids breaking; `<= PENALTY_NEG_INF` forces breaking).
    pub penalty: i64,
    /// Whether consecutive breaks at flagged penalties incur the flagged demerit.
    pub flagged: bool,
}

impl PenaltyItem {
    /// Creates a penalty item.
    pub const fn new(width: Sp, penalty: i64, flagged: bool) -> Self {
        Self {
            width,
            penalty,
            flagged,
        }
    }

    /// Creates a zero-width forced break (`PENALTY_NEG_INF`).
    pub const fn forced_break() -> Self {
        Self {
            width: Sp::ZERO,
            penalty: PENALTY_NEG_INF,
            flagged: false,
        }
    }

    /// Creates a zero-width break prohibition (`PENALTY_INF`).
    pub const fn prohibit_break() -> Self {
        Self {
            width: Sp::ZERO,
            penalty: PENALTY_INF,
            flagged: false,
        }
    }
}

/// Single item in a Knuth-Plass paragraph stream shared by both `Optimize` and `Replay` choosers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamItem {
    /// Non-breakable content box.
    Box(BoxItem),
    /// Elastic inter-word or inter-item glue.
    Glue(GlueItem),
    /// Explicit breakpoint opportunity, prohibition, or forced break.
    Penalty(PenaltyItem),
}

/// Bounded micro-typography adjustments expressed in exact integer units.
///
/// - `hz_scale_min_bps..=hz_scale_max_bps` lies within `[9500, 10500]` (`[95.0%, 105.0%]`).
/// - `tracking_min_milli_em..=tracking_max_milli_em` lies within `[-50, 50]` (`[-0.05 em, 0.05 em]`).
/// - `leading_min_bps..=leading_max_bps` lies within `[8500, 12000]` (`[85.0%, 120.0%]`).
///
/// One-sided intervals (such as `10100..=10300` or `10..=20`) are valid per RFC 13.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactMicroTypographyBounds {
    /// Minimum horizontal glyph scale in basis points (`9_500..=10_500`).
    pub hz_scale_min_bps: i32,
    /// Maximum horizontal glyph scale in basis points (`9_500..=10_500`).
    pub hz_scale_max_bps: i32,
    /// Minimum letter-spacing tracking in milli-em (`-50..=50`).
    pub tracking_min_milli_em: i32,
    /// Maximum letter-spacing tracking in milli-em (`-50..=50`).
    pub tracking_max_milli_em: i32,
    /// Minimum leading scale in basis points (`8_500..=12_000`).
    pub leading_min_bps: i32,
    /// Maximum leading scale in basis points (`8_500..=12_000`).
    pub leading_max_bps: i32,
}

impl Default for ExactMicroTypographyBounds {
    fn default() -> Self {
        Self {
            hz_scale_min_bps: 10_000,
            hz_scale_max_bps: 10_000,
            tracking_min_milli_em: 0,
            tracking_max_milli_em: 0,
            leading_min_bps: 10_000,
            leading_max_bps: 10_000,
        }
    }
}

impl ExactMicroTypographyBounds {
    /// Returns true iff all fields satisfy the RFC 13 micro-typography bounds and ordering.
    pub const fn is_valid(self) -> bool {
        self.hz_scale_min_bps >= 9_500
            && self.hz_scale_max_bps <= 10_500
            && self.hz_scale_min_bps <= self.hz_scale_max_bps
            && self.tracking_min_milli_em >= -50
            && self.tracking_max_milli_em <= 50
            && self.tracking_min_milli_em <= self.tracking_max_milli_em
            && self.leading_min_bps >= 8_500
            && self.leading_max_bps <= 12_000
            && self.leading_min_bps <= self.leading_max_bps
    }

    /// Validates and constructs micro-typography bounds matching RFC 13 limits.
    pub fn new(
        hz_scale_min_bps: i32,
        hz_scale_max_bps: i32,
        tracking_min_milli_em: i32,
        tracking_max_milli_em: i32,
        leading_min_bps: i32,
        leading_max_bps: i32,
    ) -> Result<Self, FlowError> {
        if !(9_500..=10_500).contains(&hz_scale_min_bps)
            || !(9_500..=10_500).contains(&hz_scale_max_bps)
            || hz_scale_min_bps > hz_scale_max_bps
        {
            return Err(FlowError::InvalidInput(
                "hz_scale bounds must lie within 9500..=10500 with min <= max".to_string(),
            ));
        }
        if !(-50..=50).contains(&tracking_min_milli_em)
            || !(-50..=50).contains(&tracking_max_milli_em)
            || tracking_min_milli_em > tracking_max_milli_em
        {
            return Err(FlowError::InvalidInput(
                "tracking bounds must lie within -50..=50 milli-em with min <= max".to_string(),
            ));
        }
        if !(8_500..=12_000).contains(&leading_min_bps)
            || !(8_500..=12_000).contains(&leading_max_bps)
            || leading_min_bps > leading_max_bps
        {
            return Err(FlowError::InvalidInput(
                "leading bounds must lie within 8500..=12000 with min <= max".to_string(),
            ));
        }
        Ok(Self {
            hz_scale_min_bps,
            hz_scale_max_bps,
            tracking_min_milli_em,
            tracking_max_milli_em,
            leading_min_bps,
            leading_max_bps,
        })
    }
}

/// Builds a Knuth-Plass stream from CJK text with `kinsoku` break penalties enforced.
pub fn build_cjk_stream(
    text: &str,
    char_width: Sp,
    mode: KinsokuMode,
    fuel: &mut Fuel,
) -> Result<Vec<StreamItem>, FlowError> {
    if char_width.0 <= 0 {
        return Err(FlowError::InvalidInput(
            "character width must be positive".to_string(),
        ));
    }
    let mut chars = BoundedVec::new();
    for ch in text.chars() {
        fuel.step(1)?;
        chars.push(ch, fuel)?;
    }
    fuel.step(chars.len().max(1))?;
    let mut items = BoundedVec::new();
    items.try_reserve_exact(chars.len().saturating_mul(2).saturating_add(2), fuel)?;
    for (idx, &ch) in chars.iter().enumerate() {
        let cls = classify_kinsoku(ch, mode);
        items.push(
            StreamItem::Box(BoxItem {
                width: char_width,
                kinsoku_start: cls,
                kinsoku_end: cls,
                char_count: 1,
            }),
            fuel,
        )?;
        if let Some(&next) = chars.get(idx + 1) {
            if can_break_between(ch, next, mode) {
                items.push(
                    StreamItem::Penalty(PenaltyItem::new(Sp::ZERO, 0, false)),
                    fuel,
                )?;
            } else {
                items.push(StreamItem::Penalty(PenaltyItem::prohibit_break()), fuel)?;
            }
        }
    }
    items.push(
        StreamItem::Glue(GlueItem::new(Sp::ZERO, Sp(10_000 * SP_PER_PT), Sp::ZERO)?),
        fuel,
    )?;
    items.push(StreamItem::Penalty(PenaltyItem::forced_break()), fuel)?;
    Ok(items.into_vec())
}
