use core::cmp::Ordering;
use core::fmt::Write as _;

use crate::error::{Error, Result, escape_control_chars};
use crate::ids::{Point2D, TolerancePt, normalize_zero};
use crate::model::PageAtom;
use weavon_base::{Fuel, math};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExactDec {
    neg: bool,
    limbs: Vec<u32>,
    scale: i64,
}

const BASE: u64 = 1_000_000_000;
pub(crate) const MAX_NUMBER_CHARS: usize = 4300;

pub(crate) fn shift_norm(dx: f64, dy: f64) -> f64 {
    let square = dx * dx + dy * dy;
    if square.is_normal() {
        math::sqrt(square)
    } else {
        math::hypot(dx, dy)
    }
}

pub(crate) fn with_wire_f64<R>(val: f64, f: impl FnOnce(&str) -> R) -> R {
    let clean = normalize_zero(val);
    let mut stack = StackTextBuf::new();
    if write!(stack, "{clean}").is_ok() {
        let s = stack.as_str();
        let needs_dot_zero = !s.contains('.') && !s.contains('e') && !s.contains('E');
        if !needs_dot_zero || stack.write_str(".0").is_ok() {
            return f(stack.as_str());
        }
    }
    let mut heap = format!("{clean}");
    if !heap.contains('.') && !heap.contains('e') && !heap.contains('E') {
        heap.push_str(".0");
    }
    f(&heap)
}

struct StackTextBuf {
    buf: [u8; 512],
    len: usize,
}

impl StackTextBuf {
    fn new() -> Self {
        Self {
            buf: [0; 512],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("0")
    }
}

impl core::fmt::Write for StackTextBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        if self.len + bytes.len() > self.buf.len() {
            return Err(core::fmt::Error);
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

impl ExactDec {
    pub(crate) fn zero() -> Self {
        Self {
            neg: false,
            limbs: Vec::new(),
            scale: 0,
        }
    }

    pub(crate) fn from_u64(v: u64) -> Self {
        if v == 0 {
            return Self::zero();
        }
        let mut rem = v;
        let mut limbs = Vec::with_capacity(3);
        while rem > 0 {
            limbs.push((rem % BASE) as u32);
            rem /= BASE;
        }
        let mut scale = 0i64;
        normalize_limbs(&mut limbs, &mut scale);
        Self {
            neg: false,
            limbs,
            scale,
        }
    }

    pub(crate) fn from_pow10(exp: i32) -> Self {
        Self {
            neg: false,
            limbs: vec![1],
            scale: i64::from(exp),
        }
    }

    pub(crate) fn from_wire_f64(v: f64) -> Self {
        if !v.is_finite() || v == 0.0 {
            return Self::zero();
        }
        with_wire_f64(v, |s| {
            Self::parse_json_token(s, "f64").unwrap_or_else(|_| Self::zero())
        })
    }

    pub(crate) fn to_f64(&self) -> f64 {
        if self.is_zero() {
            return 0.0;
        }
        let mut s = String::with_capacity(self.limbs.len() * 9 + 16);
        if self.neg {
            s.push('-');
        }
        if let Some((&top, rest)) = self.limbs.split_last() {
            let _ = write!(s, "{top}");
            for &limb in rest.iter().rev() {
                let _ = write!(s, "{limb:09}");
            }
        }
        if self.scale != 0 {
            let _ = write!(s, "e{}", self.scale);
        }
        s.parse::<f64>().unwrap_or(f64::INFINITY)
    }

    pub(crate) fn is_integer(&self) -> bool {
        self.scale >= 0
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    pub(crate) fn parse_json_token(raw: &str, path: &str) -> Result<Self> {
        let bytes = raw.as_bytes();
        if bytes.is_empty() {
            return Err(Error::InvalidNumber {
                path: escape_control_chars(path),
                detail: "empty number token".to_string(),
            });
        }
        let mut idx = 0usize;
        let neg = if bytes[idx] == b'-' {
            idx += 1;
            true
        } else {
            false
        };

        let mut digits = Vec::with_capacity(bytes.len());
        let mut frac_digits: i64 = 0;
        let mut seen_dot = false;
        let mut exp: i64 = 0;

        while idx < bytes.len() {
            match bytes[idx] {
                b'0'..=b'9' => {
                    digits.push(bytes[idx] - b'0');
                    if seen_dot {
                        frac_digits = frac_digits.saturating_add(1);
                    }
                    idx += 1;
                }
                b'.' if !seen_dot => {
                    seen_dot = true;
                    idx += 1;
                }
                b'e' | b'E' => {
                    idx += 1;
                    let exp_neg = if idx < bytes.len() && bytes[idx] == b'-' {
                        idx += 1;
                        true
                    } else {
                        if idx < bytes.len() && bytes[idx] == b'+' {
                            idx += 1;
                        }
                        false
                    };
                    let mut acc: i64 = 0;
                    let mut saw = false;
                    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                        saw = true;
                        acc = acc
                            .saturating_mul(10)
                            .saturating_add(i64::from(bytes[idx] - b'0'));
                        idx += 1;
                    }
                    if !saw || idx != bytes.len() {
                        return Err(Error::InvalidNumber {
                            path: escape_control_chars(path),
                            detail: format!(
                                "malformed exponent in '{}'",
                                escape_control_chars(raw)
                            ),
                        });
                    }
                    exp = if exp_neg { -acc } else { acc };
                    break;
                }
                _ => {
                    return Err(Error::InvalidNumber {
                        path: escape_control_chars(path),
                        detail: format!(
                            "unexpected byte in number '{}'",
                            escape_control_chars(raw)
                        ),
                    });
                }
            }
        }

        if !(-1_000_000_000_000_000_026..=999_999_999_999_999_999).contains(&exp) {
            return Err(Error::InvalidNumber {
                path: path.to_string(),
                detail: "decimal exponent out of range".into(),
            });
        }
        let first_nz = digits.iter().position(|&d| d != 0);
        let Some(start) = first_nz else {
            return Ok(Self::zero());
        };
        let mut end = digits.len();
        let mut trailing_zeros: i64 = 0;
        while end > start && digits[end - 1] == 0 {
            end -= 1;
            trailing_zeros = trailing_zeros.saturating_add(1);
        }

        let sig = &digits[start..end];
        let scale_i64 = exp
            .saturating_sub(frac_digits)
            .saturating_add(trailing_zeros);
        let eff_exp = scale_i64.saturating_add(sig.len() as i64 - 1);

        if eff_exp > 308 {
            return Err(Error::InvalidNumber {
                path: escape_control_chars(path),
                detail: format!(
                    "exponent out of finite IEEE-754 range in '{}'",
                    escape_control_chars(raw)
                ),
            });
        }

        let mut limbs = Vec::with_capacity(sig.len().div_ceil(9));
        let mut pos = sig.len();
        while pos > 0 {
            let chunk_start = pos.saturating_sub(9);
            let mut val = 0u32;
            for &d in &sig[chunk_start..pos] {
                val = val * 10 + u32::from(d);
            }
            limbs.push(val);
            pos = chunk_start;
        }
        trim_limbs(&mut limbs);

        Ok(Self {
            neg,
            limbs,
            scale: scale_i64,
        })
    }

    /// Parse a JSON number token as an exact non-negative `u64` integer matching JSON Schema
    /// Draft 2020-12 (`1`, `1.0`, `-0`, `1e2` are exact integers; `1.5`, `1e-401` are rejected
    /// as non-integers; `-1`, `-1.0` are rejected as negative).
    pub(crate) fn parse_exact_nonneg_u64(raw: &str, path: &str) -> Result<u64> {
        let dec = Self::parse_json_token(raw, path)?;
        if dec.neg || dec.scale < 0 {
            return Err(Error::SchemaViolation {
                path: path.to_string(),
                detail: "expected a non-negative integer".into(),
            });
        }
        limbs_to_u64(&dec.limbs)
            .and_then(|v| v.checked_mul(10u64.checked_pow(dec.scale as u32)?))
            .ok_or_else(|| Error::InvalidNumber {
                path: path.to_string(),
                detail: "integer exceeds u64".into(),
            })
    }

    fn magnitude(&self) -> i64 {
        self.limbs.last().map_or(i64::MIN, |hi| {
            self.scale + (self.limbs.len() as i64 - 1) * 9 + i64::from(hi.ilog10())
        })
    }

    pub(crate) fn ceil_div_u64(&self, divisor: u64) -> Option<u64> {
        if self.is_zero() || self.neg || divisor == 0 {
            return None;
        }
        let (whole_limbs, has_frac) = if self.scale >= 0 {
            if self.scale > 25 {
                return None;
            }
            (shift_pow10(&self.limbs, self.scale as u32), false)
        } else {
            let k = (-self.scale) as u32;
            div_pow10_with_rem_flag(&self.limbs, k)
        };

        let (q_limbs, rem) = div_limbs_by_u64(&whole_limbs, divisor);
        let q = limbs_to_u64(&q_limbs)?;
        if rem > 0 || has_frac {
            q.checked_add(1)
        } else {
            Some(q)
        }
    }

    pub(crate) fn abs(&self) -> Self {
        Self {
            neg: false,
            limbs: self.limbs.clone(),
            scale: self.scale,
        }
    }

    pub(crate) fn sub(&self, rhs: &Self) -> Self {
        let neg_rhs = Self {
            neg: !rhs.neg && !rhs.is_zero(),
            limbs: rhs.limbs.clone(),
            scale: rhs.scale,
        };
        self.add(&neg_rhs)
    }

    pub(crate) fn add(&self, rhs: &Self) -> Self {
        if self.is_zero() {
            return rhs.clone();
        }
        if rhs.is_zero() {
            return self.clone();
        }
        if self.scale.abs_diff(rhs.scale) > (4 * MAX_NUMBER_CHARS) as u64 {
            return if self.magnitude() > rhs.magnitude() {
                self.clone()
            } else {
                rhs.clone()
            };
        }
        let target_scale = self.scale.min(rhs.scale);
        let a = shift_pow10(&self.limbs, (self.scale - target_scale) as u32);
        let b = shift_pow10(&rhs.limbs, (rhs.scale - target_scale) as u32);
        if self.neg == rhs.neg {
            let mut sum = add_limbs(&a, &b);
            let mut scale = target_scale;
            normalize_limbs(&mut sum, &mut scale);
            Self {
                neg: self.neg && !sum.is_empty(),
                limbs: sum,
                scale,
            }
        } else {
            match cmp_limbs(&a, &b) {
                Ordering::Equal => Self::zero(),
                Ordering::Greater => {
                    let mut diff = sub_limbs(&a, &b);
                    let mut scale = target_scale;
                    normalize_limbs(&mut diff, &mut scale);
                    Self {
                        neg: self.neg,
                        limbs: diff,
                        scale,
                    }
                }
                Ordering::Less => {
                    let mut diff = sub_limbs(&b, &a);
                    let mut scale = target_scale;
                    normalize_limbs(&mut diff, &mut scale);
                    Self {
                        neg: rhs.neg,
                        limbs: diff,
                        scale,
                    }
                }
            }
        }
    }

    pub(crate) fn mul(&self, rhs: &Self) -> Self {
        if self.is_zero() || rhs.is_zero() {
            return Self::zero();
        }
        let mut prod = vec![0u32; self.limbs.len() + rhs.limbs.len()];
        for (i, &a) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in rhs.limbs.iter().enumerate() {
                let cur = u64::from(prod[i + j]) + u64::from(a) * u64::from(b) + carry;
                prod[i + j] = (cur % BASE) as u32;
                carry = cur / BASE;
            }
            if carry > 0 {
                prod[i + rhs.limbs.len()] = carry as u32;
            }
        }
        let mut scale = self.scale + rhs.scale;
        normalize_limbs(&mut prod, &mut scale);
        Self {
            neg: self.neg ^ rhs.neg,
            limbs: prod,
            scale,
        }
    }

    pub(crate) fn square(&self) -> Self {
        self.mul(self)
    }

    pub(crate) fn cmp_exact(&self, other: &Self) -> Ordering {
        if self.is_zero() && other.is_zero() {
            return Ordering::Equal;
        }
        if self.neg != other.neg {
            return if self.neg {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let order = self.magnitude().cmp(&other.magnitude());
        if order != Ordering::Equal {
            return if self.neg { order.reverse() } else { order };
        }
        let target_scale = self.scale.min(other.scale);
        let a = shift_pow10(&self.limbs, (self.scale - target_scale) as u32);
        let b = shift_pow10(&other.limbs, (other.scale - target_scale) as u32);
        let mag = cmp_limbs(&a, &b);
        if self.neg { mag.reverse() } else { mag }
    }
}

pub(crate) struct AtomExactDec {
    pub(crate) bbox: [ExactDec; 4],
    pub(crate) linear: [ExactDec; 4],
    pub(crate) origin: Option<[ExactDec; 2]>,
    pub(crate) font_size: Option<ExactDec>,
    pub(crate) advance: Option<ExactDec>,
    pub(crate) stroke_width: Option<ExactDec>,
    pub(crate) effective_dpi: Option<ExactDec>,
}

impl AtomExactDec {
    pub(crate) fn from_atom(atom: &PageAtom) -> Self {
        let b = atom.bbox_pt().as_array();
        let bbox = [
            ExactDec::from_wire_f64(b[0]),
            ExactDec::from_wire_f64(b[1]),
            ExactDec::from_wire_f64(b[2]),
            ExactDec::from_wire_f64(b[3]),
        ];
        let l = atom.linear_transform();
        let linear = [
            ExactDec::from_wire_f64(l[0]),
            ExactDec::from_wire_f64(l[1]),
            ExactDec::from_wire_f64(l[2]),
            ExactDec::from_wire_f64(l[3]),
        ];
        match atom {
            PageAtom::GlyphRun {
                origin_pt,
                font_size_pt,
                advance_pt,
                ..
            } => Self {
                bbox,
                linear,
                origin: Some([
                    ExactDec::from_wire_f64(origin_pt.x()),
                    ExactDec::from_wire_f64(origin_pt.y()),
                ]),
                font_size: Some(ExactDec::from_wire_f64(*font_size_pt)),
                advance: Some(ExactDec::from_wire_f64(*advance_pt)),
                stroke_width: None,
                effective_dpi: None,
            },
            PageAtom::VectorPath { paint_op, .. } => Self {
                bbox,
                linear,
                origin: None,
                font_size: None,
                advance: None,
                stroke_width: paint_op.stroke_width_pt().map(ExactDec::from_wire_f64),
                effective_dpi: None,
            },
            PageAtom::RasterImage { effective_dpi, .. } => Self {
                bbox,
                linear,
                origin: None,
                font_size: None,
                advance: None,
                stroke_width: None,
                effective_dpi: Some(ExactDec::from_wire_f64(*effective_dpi)),
            },
            PageAtom::Clip { .. } => Self {
                bbox,
                linear,
                origin: None,
                font_size: None,
                advance: None,
                stroke_width: None,
                effective_dpi: None,
            },
        }
    }
}

pub(crate) struct ExactPairOutcome {
    pub(crate) is_same: bool,
    pub(crate) derived_dx: ExactDec,
    pub(crate) derived_dy: ExactDec,
}

pub(crate) fn evaluate_pair_exact(
    in_atom: &PageAtom,
    in_dec: &AtomExactDec,
    ref_atom: &PageAtom,
    ref_dec: &AtomExactDec,
    tol_dec: &ExactDec,
    lp: &str,
    fuel: &mut weavon_base::Fuel,
) -> Result<ExactPairOutcome> {
    let span = |a: &ExactDec, b: &ExactDec| {
        let gap = if a.is_zero() || b.is_zero() {
            0
        } else {
            a.scale.abs_diff(b.scale).min((4 * MAX_NUMBER_CHARS) as u64) as usize
        };
        a.limbs.len().max(b.limbs.len()) + gap.div_ceil(9)
    };
    let mut work = 32;
    for (a, b) in in_dec
        .bbox
        .iter()
        .zip(&ref_dec.bbox)
        .chain(in_dec.linear.iter().zip(&ref_dec.linear))
    {
        work += span(a, b);
    }
    fn coord(d: &AtomExactDec, k: usize) -> &ExactDec {
        d.origin.as_ref().map_or(&d.bbox[k], |o| &o[k])
    }
    for k in 0..2 {
        let n = span(coord(in_dec, k), coord(ref_dec, k)) + 1;
        work += n * n;
    }
    fuel.step(work + tol_dec.limbs.len().pow(2))?;
    if in_atom.kind() != ref_atom.kind() {
        return Err(Error::SemanticViolation {
            path: lp.to_string(),
            detail: "paired atoms have different kinds".to_string(),
        });
    }

    let bdx0 = in_dec.bbox[0].sub(&ref_dec.bbox[0]);
    let bdy0 = in_dec.bbox[1].sub(&ref_dec.bbox[1]);
    let bdx1 = in_dec.bbox[2].sub(&ref_dec.bbox[2]);
    let bdy1 = in_dec.bbox[3].sub(&ref_dec.bbox[3]);

    let (derived_dx, derived_dy) = if let (Some(io), Some(ro)) = (&in_dec.origin, &ref_dec.origin) {
        (io[0].sub(&ro[0]), io[1].sub(&ro[1]))
    } else {
        (bdx0.clone(), bdy0.clone())
    };

    let is_same = if tol_dec.is_zero() {
        derived_dx.is_zero() && derived_dy.is_zero()
    } else {
        let dist2 = derived_dx.square().add(&derived_dy.square());
        let tol2 = tol_dec.square();
        dist2.cmp_exact(&tol2) != Ordering::Greater
    };
    let exact_zero = tol_dec.is_zero() && is_same;
    let eps_1e9 = ExactDec::from_pow10(-9);
    let eps_1e6 = ExactDec::from_pow10(-6);

    for i in 0..4 {
        let diff = in_dec.linear[i].sub(&ref_dec.linear[i]).abs();
        let bad = if exact_zero {
            !diff.is_zero()
        } else {
            diff.cmp_exact(&eps_1e9) == Ordering::Greater
        };
        if bad {
            return Err(Error::SemanticViolation {
                path: lp.to_string(),
                detail: "linear transform mismatch between input and reference".to_string(),
            });
        }
    }

    match (in_atom, ref_atom) {
        (
            PageAtom::GlyphRun {
                text: t1,
                glyph_count: gc1,
                font_id: f1,
                outline_digest_sha256: o1,
                ..
            },
            PageAtom::GlyphRun {
                text: t2,
                glyph_count: gc2,
                font_id: f2,
                outline_digest_sha256: o2,
                ..
            },
        ) => {
            if t1 != t2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "glyph_run text mismatch between input and reference".to_string(),
                });
            }
            if gc1 != gc2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "glyph_run glyph_count mismatch between input and reference"
                        .to_string(),
                });
            }
            if f1 != f2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "glyph_run font_id mismatch between input and reference".to_string(),
                });
            }
            if o1 != o2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "glyph_run outline_digest_sha256 mismatch between input and reference"
                        .to_string(),
                });
            }
            check_opt_dec_eq(
                in_dec.font_size.as_ref(),
                ref_dec.font_size.as_ref(),
                exact_zero,
                &eps_1e6,
                lp,
                "glyph_run font_size_pt",
            )?;
            check_opt_dec_eq(
                in_dec.advance.as_ref(),
                ref_dec.advance.as_ref(),
                exact_zero,
                &eps_1e6,
                lp,
                "glyph_run advance_pt",
            )?;
        }
        (
            PageAtom::VectorPath {
                paint_op: p1,
                segment_count: s1,
                path_digest_sha256: d1,
                color_space: c1,
                ..
            },
            PageAtom::VectorPath {
                paint_op: p2,
                segment_count: s2,
                path_digest_sha256: d2,
                color_space: c2,
                ..
            },
        ) => {
            if p1.tag() != p2.tag() {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "vector_path paint_op mismatch between input and reference".to_string(),
                });
            }
            if s1 != s2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "vector_path segment_count mismatch between input and reference"
                        .to_string(),
                });
            }
            if d1 != d2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "vector_path path_digest_sha256 mismatch between input and reference"
                        .to_string(),
                });
            }
            if c1 != c2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "vector_path color_space mismatch between input and reference"
                        .to_string(),
                });
            }
            check_opt_dec_eq(
                in_dec.stroke_width.as_ref(),
                ref_dec.stroke_width.as_ref(),
                exact_zero,
                &eps_1e6,
                lp,
                "vector_path stroke_width_pt",
            )?;
        }
        (
            PageAtom::RasterImage {
                pixel_width: w1,
                pixel_height: h1,
                pixel_digest_sha256: d1,
                color_space: c1,
                ..
            },
            PageAtom::RasterImage {
                pixel_width: w2,
                pixel_height: h2,
                pixel_digest_sha256: d2,
                color_space: c2,
                ..
            },
        ) => {
            if w1 != w2 || h1 != h2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "raster_image pixel dimensions mismatch between input and reference"
                        .to_string(),
                });
            }
            if d1 != d2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "raster_image pixel_digest_sha256 mismatch between input and reference"
                        .to_string(),
                });
            }
            if c1 != c2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "raster_image color_space mismatch between input and reference"
                        .to_string(),
                });
            }
            check_opt_dec_eq(
                in_dec.effective_dpi.as_ref(),
                ref_dec.effective_dpi.as_ref(),
                exact_zero,
                &eps_1e6,
                lp,
                "raster_image effective_dpi",
            )?;
        }
        (
            PageAtom::Clip {
                clip_rule: r1,
                path_digest_sha256: d1,
                ..
            },
            PageAtom::Clip {
                clip_rule: r2,
                path_digest_sha256: d2,
                ..
            },
        ) => {
            if r1 != r2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "clip clip_rule mismatch between input and reference".to_string(),
                });
            }
            if d1 != d2 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "clip path_digest_sha256 mismatch between input and reference"
                        .to_string(),
                });
            }
        }
        _ => {
            return Err(Error::SemanticViolation {
                path: lp.to_string(),
                detail: "paired atoms have different kinds".to_string(),
            });
        }
    }

    let corner_eps = if exact_zero {
        ExactDec::zero()
    } else {
        eps_1e6
    };

    if in_dec.origin.is_some() {
        if bdx0.sub(&derived_dx).abs().cmp_exact(&corner_eps) == Ordering::Greater
            || bdy0.sub(&derived_dy).abs().cmp_exact(&corner_eps) == Ordering::Greater
            || bdx1.sub(&derived_dx).abs().cmp_exact(&corner_eps) == Ordering::Greater
            || bdy1.sub(&derived_dy).abs().cmp_exact(&corner_eps) == Ordering::Greater
        {
            return Err(Error::SemanticViolation {
                path: lp.to_string(),
                detail: "glyph_run bbox_pt displacement disagrees with origin_pt displacement"
                    .to_string(),
            });
        }
    } else if bdx1.sub(&bdx0).abs().cmp_exact(&corner_eps) == Ordering::Greater
        || bdy1.sub(&bdy0).abs().cmp_exact(&corner_eps) == Ordering::Greater
    {
        return Err(Error::SemanticViolation {
            path: lp.to_string(),
            detail: format!(
                "{} bbox_pt dimensions changed; not a pure translation",
                in_atom.kind().as_str()
            ),
        });
    }

    Ok(ExactPairOutcome {
        is_same,
        derived_dx,
        derived_dy,
    })
}

fn check_opt_dec_eq(
    a: Option<&ExactDec>,
    b: Option<&ExactDec>,
    exact_zero: bool,
    eps: &ExactDec,
    lp: &str,
    label: &str,
) -> Result<()> {
    match (a, b) {
        (None, None) => Ok(()),
        (Some(x), Some(y)) => {
            let diff = x.sub(y).abs();
            let bad = if exact_zero {
                !diff.is_zero()
            } else {
                diff.cmp_exact(eps) == Ordering::Greater
            };
            if bad {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: format!("{label} mismatch between input and reference"),
                });
            }
            Ok(())
        }
        _ => Err(Error::SemanticViolation {
            path: lp.to_string(),
            detail: format!("{label} presence mismatch"),
        }),
    }
}

fn trim_limbs(limbs: &mut Vec<u32>) {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

fn normalize_limbs(limbs: &mut Vec<u32>, scale: &mut i64) {
    trim_limbs(limbs);
    if limbs.is_empty() {
        *scale = 0;
        return;
    }
    while limbs.first() == Some(&0) {
        limbs.remove(0);
        *scale += 9;
    }
    while limbs[0].is_multiple_of(10) {
        div_small_in_place(limbs, 10);
        *scale += 1;
        trim_limbs(limbs);
    }
}

fn div_small_in_place(limbs: &mut [u32], divisor: u64) {
    let mut rem = 0u64;
    for limb in limbs.iter_mut().rev() {
        let cur = rem * BASE + u64::from(*limb);
        *limb = (cur / divisor) as u32;
        rem = cur % divisor;
    }
}

fn div_limbs_by_u64(limbs: &[u32], divisor: u64) -> (Vec<u32>, u64) {
    let mut out = vec![0u32; limbs.len()];
    let mut rem = 0u64;
    for i in (0..limbs.len()).rev() {
        let cur = rem * BASE + u64::from(limbs[i]);
        out[i] = (cur / divisor) as u32;
        rem = cur % divisor;
    }
    trim_limbs(&mut out);
    (out, rem)
}

fn div_pow10_with_rem_flag(limbs: &[u32], k: u32) -> (Vec<u32>, bool) {
    let drop_limbs = (k / 9) as usize;
    let rem_pow = k % 9;
    if drop_limbs >= limbs.len() {
        return (Vec::new(), !limbs.is_empty());
    }
    let mut has_rem = limbs[..drop_limbs].iter().any(|&v| v != 0);
    let mut shifted = limbs[drop_limbs..].to_vec();
    if rem_pow > 0 {
        let factor = 10u64.pow(rem_pow);
        let (q, r) = div_limbs_by_u64(&shifted, factor);
        if r != 0 {
            has_rem = true;
        }
        shifted = q;
    }
    trim_limbs(&mut shifted);
    (shifted, has_rem)
}

fn limbs_to_u64(limbs: &[u32]) -> Option<u64> {
    let mut acc = 0u64;
    for &limb in limbs.iter().rev() {
        acc = acc.checked_mul(BASE)?.checked_add(u64::from(limb))?;
    }
    Some(acc)
}

fn shift_pow10(limbs: &[u32], pow: u32) -> Vec<u32> {
    if limbs.is_empty() || pow == 0 {
        return limbs.to_vec();
    }
    let whole_limbs = (pow / 9) as usize;
    let rem_pow = pow % 9;
    let factor = 10u64.pow(rem_pow);
    let mut out = Vec::with_capacity(whole_limbs + limbs.len() + 1);
    out.resize(whole_limbs, 0);
    let mut carry = 0u64;
    for &limb in limbs {
        let cur = u64::from(limb) * factor + carry;
        out.push((cur % BASE) as u32);
        carry = cur / BASE;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    trim_limbs(&mut out);
    out
}

fn cmp_limbs(a: &[u32], b: &[u32]) -> Ordering {
    match a.len().cmp(&b.len()) {
        Ordering::Equal => {
            for (&x, &y) in a.iter().rev().zip(b.iter().rev()) {
                match x.cmp(&y) {
                    Ordering::Equal => {}
                    ord => return ord,
                }
            }
            Ordering::Equal
        }
        ord => ord,
    }
}

fn add_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let max_len = a.len().max(b.len());
    let mut out = Vec::with_capacity(max_len + 1);
    let mut carry = 0u64;
    for i in 0..max_len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        let sum = u64::from(av) + u64::from(bv) + carry;
        out.push((sum % BASE) as u32);
        carry = sum / BASE;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    out
}

fn sub_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (i, &a_limb) in a.iter().enumerate() {
        let av = i64::from(a_limb);
        let bv = i64::from(b.get(i).copied().unwrap_or(0));
        let mut diff = av - bv - borrow;
        if diff < 0 {
            diff += BASE as i64;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(diff as u32);
    }
    trim_limbs(&mut out);
    out
}

pub(crate) struct PairedAtomCheck<'a> {
    pub(crate) in_atom: &'a PageAtom,
    pub(crate) in_dec: &'a AtomExactDec,
    pub(crate) ref_atom: &'a PageAtom,
    pub(crate) ref_dec: &'a AtomExactDec,
    pub(crate) is_same: bool,
    pub(crate) tolerance_pt: TolerancePt,
    pub(crate) tol_dec: &'a ExactDec,
    pub(crate) shift_pt: Point2D,
    pub(crate) norm: f64,
    pub(crate) norm_dec: &'a ExactDec,
    pub(crate) rep_shift: &'a [ExactDec; 2],
    pub(crate) lp: &'a str,
}

pub(crate) fn verify_paired_atom_exact(chk: &PairedAtomCheck<'_>, fuel: &mut Fuel) -> Result<()> {
    let PairedAtomCheck {
        shift_pt,
        norm,
        norm_dec,
        lp,
        tol_dec,
        tolerance_pt,
        is_same,
        ..
    } = *chk;
    if !norm.is_finite() || norm < 0.0 {
        return Err(Error::InvalidNumber {
            path: format!("{lp}.shift_norm_pt"),
            detail: "expected a non-negative finite shift".into(),
        });
    }
    let computed_norm = shift_norm(shift_pt.x(), shift_pt.y());
    if (norm - computed_norm).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{lp}.shift_norm_pt"),
            detail: format!(
                "{norm} disagrees with hypot({}, {}) = {computed_norm}",
                shift_pt.x(),
                shift_pt.y()
            ),
        });
    }

    if is_same {
        if tolerance_pt.is_zero() {
            if shift_pt.x() != 0.0 || shift_pt.y() != 0.0 || norm != 0.0 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "'same' requires exact zero shift when tolerance_pt == 0.0".to_string(),
                });
            }
        } else if norm_dec.cmp_exact(tol_dec) == Ordering::Greater {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.shift_norm_pt"),
                detail: format!(
                    "'same' shift {norm} exceeds tolerance_pt {}",
                    tolerance_pt.value()
                ),
            });
        }
    } else if norm_dec.cmp_exact(tol_dec) != Ordering::Greater {
        return Err(Error::SemanticViolation {
            path: format!("{lp}.shift_norm_pt"),
            detail: format!(
                "'moved' shift {norm} must exceed tolerance_pt {}",
                tolerance_pt.value()
            ),
        });
    }

    let zero = ExactDec::zero();
    let outcome = evaluate_pair_exact(
        chk.in_atom,
        chk.in_dec,
        chk.ref_atom,
        chk.ref_dec,
        if is_same && tolerance_pt.is_zero() {
            &zero
        } else {
            tol_dec
        },
        chk.lp,
        fuel,
    )?;

    if chk.is_same && !outcome.is_same {
        return Err(Error::SemanticViolation {
            path: chk.lp.to_string(),
            detail: format!(
                "derived displacement exceeds tolerance_pt {}",
                chk.tolerance_pt.value()
            ),
        });
    }
    if !chk.is_same && outcome.is_same {
        return Err(Error::SemanticViolation {
            path: chk.lp.to_string(),
            detail: format!(
                "derived displacement must exceed tolerance_pt {}",
                chk.tolerance_pt.value()
            ),
        });
    }

    let eps_1e9 = ExactDec::from_pow10(-9);
    if chk.rep_shift[0]
        .sub(&outcome.derived_dx)
        .abs()
        .cmp_exact(&eps_1e9)
        == Ordering::Greater
        || chk.rep_shift[1]
            .sub(&outcome.derived_dy)
            .abs()
            .cmp_exact(&eps_1e9)
            == Ordering::Greater
    {
        return Err(Error::SemanticViolation {
            path: format!("{}.shift_pt", chk.lp),
            detail: "reported shift_pt disagrees with derived displacement".to_string(),
        });
    }
    Ok(())
}
