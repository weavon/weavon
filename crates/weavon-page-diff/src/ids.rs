use core::fmt;
use core::str::FromStr;
use weavon_base::hash::{Digest32, Sha256};

use crate::error::{Error, Result};

/// Lowercase 64-character SHA-256 hex digest matching RFC 6 `Sha256Hex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sha256Hex(Digest32);

impl Sha256Hex {
    /// Construct from raw 32-byte digest.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Digest32::from_bytes(bytes))
    }

    /// Construct from a `weavon_base::hash::Digest32`.
    pub const fn from_digest(digest: Digest32) -> Self {
        Self(digest)
    }

    /// Compute SHA-256 of an in-memory byte slice.
    pub fn of_bytes(data: &[u8]) -> Self {
        Self(Sha256::digest(data))
    }

    /// Parse strictly 64 lowercase hexadecimal ASCII characters without trailing newline.
    pub fn parse(s: &str) -> Result<Self> {
        if s.len() != 64 {
            return Err(Error::InvalidIdentifier {
                kind: "Sha256Hex",
                detail: format!(
                    "expected 64 lowercase hex characters, got length {}",
                    s.len()
                ),
            });
        }
        Digest32::from_hex(s)
            .map(Self)
            .map_err(|_| Error::InvalidIdentifier {
                kind: "Sha256Hex",
                detail: "contains non-lowercase-hex byte".to_string(),
            })
    }

    /// Borrow the underlying 32-byte digest.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }

    /// Return the underlying `Digest32`.
    pub const fn as_digest(&self) -> Digest32 {
        self.0
    }

    /// Format as a 64-character lowercase hexadecimal string.
    pub fn to_hex_string(&self) -> String {
        format!("{}", self.0)
    }
}

impl FromStr for Sha256Hex {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl fmt::Display for Sha256Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Namespaced deterministic matcher or layout rule ID (`^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_-]*)+$`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(String);

impl RuleId {
    /// Validate and construct a `RuleId`.
    pub fn parse(s: &str) -> Result<Self> {
        if !is_valid_rule_id(s) {
            return Err(Error::InvalidIdentifier {
                kind: "RuleId",
                detail: "must match ^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_-]*)+$".to_string(),
            });
        }
        Ok(Self(s.to_string()))
    }

    /// Borrow the validated identifier string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_valid_rule_id(s: &str) -> bool {
    let mut parts = s.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    let fb = first.as_bytes();
    if fb.is_empty() || !fb[0].is_ascii_lowercase() {
        return false;
    }
    if !fb[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    {
        return false;
    }
    let mut rest_count = 0usize;
    for part in parts {
        rest_count += 1;
        let pb = part.as_bytes();
        if pb.is_empty() || !pb[0].is_ascii_lowercase() {
            return false;
        }
        if !pb[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
        {
            return false;
        }
    }
    rest_count >= 1
}

impl FromStr for RuleId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Canonical page atom identifier (`^a_[a-z0-9_]{1,62}$`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AtomId(String);

impl AtomId {
    /// Validate and construct an `AtomId`.
    pub fn parse(s: &str) -> Result<Self> {
        let b = s.as_bytes();
        if b.len() < 3
            || b.len() > 64
            || b[0] != b'a'
            || b[1] != b'_'
            || !b[2..]
                .iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
        {
            return Err(Error::InvalidIdentifier {
                kind: "AtomId",
                detail: "must match ^a_[a-z0-9_]{1,62}$".to_string(),
            });
        }
        Ok(Self(s.to_string()))
    }

    /// Borrow the validated identifier string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for AtomId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl fmt::Display for AtomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Checked semantic owner identifier (`^[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}$`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OwnerId(String);

impl OwnerId {
    /// Validate and construct an `OwnerId`.
    pub fn parse(s: &str) -> Result<Self> {
        let b = s.as_bytes();
        if b.is_empty()
            || b.len() > 128
            || !b[0].is_ascii_alphanumeric()
            || !b[1..].iter().all(|c| {
                c.is_ascii_alphanumeric() || matches!(*c, b'_' | b'.' | b':' | b'/' | b'-')
            })
        {
            return Err(Error::InvalidIdentifier {
                kind: "OwnerId",
                detail: "must match ^[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}$".to_string(),
            });
        }
        Ok(Self(s.to_string()))
    }

    /// Borrow the validated identifier string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for OwnerId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl fmt::Display for OwnerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Non-blank single-line identifier without control characters (`0x00..=0x1f`, `0x7f`) or newlines.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SingleLineIdentifier(String);

impl SingleLineIdentifier {
    /// Validate and construct a `SingleLineIdentifier`.
    pub fn parse(s: &str) -> Result<Self> {
        if s.is_empty() {
            return Err(Error::InvalidIdentifier {
                kind: "SingleLineIdentifier",
                detail: "must be non-empty".to_string(),
            });
        }
        if !s.chars().any(|c| !c.is_whitespace()) {
            return Err(Error::InvalidIdentifier {
                kind: "SingleLineIdentifier",
                detail: "must contain at least one non-whitespace character".to_string(),
            });
        }
        if s.bytes().any(|b| b <= 0x1f || b == 0x7f) {
            return Err(Error::InvalidIdentifier {
                kind: "SingleLineIdentifier",
                detail: "must not contain control characters or newlines".to_string(),
            });
        }
        Ok(Self(s.to_string()))
    }

    /// Borrow the validated identifier string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for SingleLineIdentifier {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl fmt::Display for SingleLineIdentifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Finite 2D coordinate or displacement in PDF points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point2D {
    x: f64,
    y: f64,
}

impl Point2D {
    /// Zero point `[0.0, 0.0]`.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// Validate finiteness and construct a `Point2D`.
    pub fn new(x: f64, y: f64) -> Result<Self> {
        if !x.is_finite() || !y.is_finite() {
            return Err(Error::InvalidGeometry {
                path: "Point2D".to_string(),
                detail: "coordinates must be finite".to_string(),
            });
        }
        Ok(Self {
            x: normalize_zero(x),
            y: normalize_zero(y),
        })
    }

    /// Construct from a 2-element array.
    pub fn from_array(xy: [f64; 2]) -> Result<Self> {
        Self::new(xy[0], xy[1])
    }

    /// Return the x coordinate.
    pub const fn x(self) -> f64 {
        self.x
    }

    /// Return the y coordinate.
    pub const fn y(self) -> f64 {
        self.y
    }

    /// Return `[x, y]`.
    pub const fn as_array(self) -> [f64; 2] {
        [self.x, self.y]
    }
}

/// Ordered finite bounding box `[x0, y0, x1, y1]` in PDF points (`x0 <= x1` and `y0 <= y1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bbox {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Bbox {
    /// Validate finiteness and coordinate ordering (`x0 <= x1`, `y0 <= y1`).
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Result<Self> {
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            return Err(Error::InvalidGeometry {
                path: "Bbox".to_string(),
                detail: "bbox coordinates must be finite".to_string(),
            });
        }
        if x0 > x1 || y0 > y1 {
            return Err(Error::InvalidGeometry {
                path: "Bbox".to_string(),
                detail: format!("requires x0 <= x1 and y0 <= y1, got [{x0}, {y0}, {x1}, {y1}]"),
            });
        }
        Ok(Self {
            x0: normalize_zero(x0),
            y0: normalize_zero(y0),
            x1: normalize_zero(x1),
            y1: normalize_zero(y1),
        })
    }

    /// Construct from a 4-element array `[x0, y0, x1, y1]`.
    pub fn from_array(coords: [f64; 4]) -> Result<Self> {
        Self::new(coords[0], coords[1], coords[2], coords[3])
    }

    /// Lower-left x coordinate.
    pub const fn x0(self) -> f64 {
        self.x0
    }

    /// Lower-left y coordinate.
    pub const fn y0(self) -> f64 {
        self.y0
    }

    /// Upper-right x coordinate.
    pub const fn x1(self) -> f64 {
        self.x1
    }

    /// Upper-right y coordinate.
    pub const fn y1(self) -> f64 {
        self.y1
    }

    /// Box width (`x1 - x0`).
    pub fn width(self) -> f64 {
        self.x1 - self.x0
    }

    /// Box height (`y1 - y0`).
    pub fn height(self) -> f64 {
        self.y1 - self.y0
    }

    /// Lower-left corner as a `Point2D`.
    pub const fn lower_left(self) -> Point2D {
        Point2D {
            x: self.x0,
            y: self.y0,
        }
    }

    /// Return `[x0, y0, x1, y1]`.
    pub const fn as_array(self) -> [f64; 4] {
        [self.x0, self.y0, self.x1, self.y1]
    }

    /// Translate all four corners by `(dx, dy)`.
    pub fn translate(self, dx: f64, dy: f64) -> Result<Self> {
        Self::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }
}

/// Finite 2D PDF affine matrix `[a, b, c, d, e, f]` mapping `(x, y)` to `(a*x + c*y + e, b*x + d*y + f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix2D([f64; 6]);

impl Matrix2D {
    /// Identity affine matrix `[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]`.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// Validate all six entries are finite and construct a `Matrix2D`.
    pub fn new(entries: [f64; 6]) -> Result<Self> {
        if entries.iter().any(|v| !v.is_finite()) {
            return Err(Error::InvalidGeometry {
                path: "Matrix2D".to_string(),
                detail: "affine transform entries must be finite".to_string(),
            });
        }
        Ok(Self([
            normalize_zero(entries[0]),
            normalize_zero(entries[1]),
            normalize_zero(entries[2]),
            normalize_zero(entries[3]),
            normalize_zero(entries[4]),
            normalize_zero(entries[5]),
        ]))
    }

    /// Return all six matrix entries `[a, b, c, d, e, f]`.
    pub const fn as_array(self) -> [f64; 6] {
        self.0
    }

    /// Return the 2x2 linear part `[a, b, c, d]`.
    pub const fn linear(self) -> [f64; 4] {
        [self.0[0], self.0[1], self.0[2], self.0[3]]
    }

    /// Apply this affine transform to `(x, y)`.
    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// Return the inverse matrix when invertible (`|det| > 1e-18`).
    pub fn invert(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() <= 1e-18 {
            return None;
        }
        let inv = 1.0 / det;
        let ia = d * inv;
        let ib = -b * inv;
        let ic = -c * inv;
        let id = a * inv;
        let ie = -(ia * e + ic * f);
        let if_ = -(ib * e + id * f);
        Self::new([ia, ib, ic, id, ie, if_]).ok()
    }
}

/// Displacement tolerance in PDF points, bounded to `[0.0, 72.0]` with exact `0.0` permitted.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct TolerancePt(f64);

impl TolerancePt {
    /// Exact zero-point tolerance (`0.0 pt`).
    pub const ZERO: Self = Self(0.0);

    /// Maximum permitted tolerance (`72.0 pt`).
    pub const MAX_PT: f64 = 72.0;

    /// Validate that `pt` is finite and in `[0.0, 72.0]`.
    pub fn new(pt: f64) -> Result<Self> {
        if !pt.is_finite() || !(0.0..=Self::MAX_PT).contains(&pt) {
            return Err(Error::InvalidNumber {
                path: "tolerance_pt".to_string(),
                detail: format!("tolerance_pt must be finite in [0.0, 72.0], got {pt}"),
            });
        }
        Ok(Self(normalize_zero(pt)))
    }

    /// Return the scalar tolerance in PDF points.
    pub const fn value(self) -> f64 {
        self.0
    }

    /// Return `true` when tolerance is exact zero (`0.0`).
    pub const fn is_zero(self) -> bool {
        self.0 == 0.0
    }
}

/// Bounded displacement tolerance for independent semantic owner-recovery verification (`[0.0, 1.0] pt`).
///
/// Kept strictly separate from a document's `TolerancePt` (up to `72.0 pt`) so a permissive
/// comparison tolerance cannot mask wrong data-point coordinates during GC08 recovery.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct RecoveryTolerancePt(f64);

impl RecoveryTolerancePt {
    /// Exact zero-point recovery tolerance (`0.0 pt`).
    pub const ZERO: Self = Self(0.0);

    /// Default tight recovery tolerance (`0.05 pt`).
    pub const DEFAULT: Self = Self(0.05);

    /// Maximum permitted recovery tolerance (`1.0 pt`).
    pub const MAX_PT: f64 = 1.0;

    /// Maximum permitted `RecoveryTolerancePt` instance (`1.0 pt`).
    pub const MAX: Self = Self(Self::MAX_PT);

    /// Validate that `pt` is finite and in `[0.0, 1.0]`.
    pub fn new(pt: f64) -> Result<Self> {
        if !pt.is_finite() || !(0.0..=Self::MAX_PT).contains(&pt) {
            return Err(Error::InvalidNumber {
                path: "recovery_tolerance_pt".to_string(),
                detail: format!("recovery_tolerance_pt must be finite in [0.0, 1.0], got {pt}"),
            });
        }
        Ok(Self(normalize_zero(pt)))
    }

    /// Return the scalar tolerance in PDF points.
    pub const fn value(self) -> f64 {
        self.0
    }

    /// Convert to a [`TolerancePt`] for exact atom matching.
    pub const fn as_tolerance_pt(self) -> TolerancePt {
        TolerancePt(self.0)
    }
}

#[inline]
pub(crate) fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}
