use super::*;
#[inline]
pub(super) fn box_dist2(qx: f64, qy: f64, min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> f64 {
    let dx = if qx < min_x {
        min_x - qx
    } else if qx > max_x {
        qx - max_x
    } else {
        0.0
    };
    let dy = if qy < min_y {
        min_y - qy
    } else if qy > max_y {
        qy - max_y
    } else {
        0.0
    };
    dx * dx + dy * dy
}

pub(super) fn cmp_discrete_key(a: &PageAtom, b: &PageAtom) -> Ordering {
    a.kind().cmp(&b.kind()).then_with(|| match (a, b) {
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
        ) => t1
            .cmp(t2)
            .then_with(|| gc1.cmp(gc2))
            .then_with(|| f1.cmp(f2))
            .then_with(|| o1.cmp(o2)),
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
        ) => p1
            .tag()
            .cmp(&p2.tag())
            .then_with(|| s1.cmp(s2))
            .then_with(|| d1.cmp(d2))
            .then_with(|| c1.cmp(c2)),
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
        ) => w1
            .cmp(w2)
            .then_with(|| h1.cmp(h2))
            .then_with(|| d1.cmp(d2))
            .then_with(|| c1.cmp(c2)),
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
        ) => r1.cmp(r2).then_with(|| d1.cmp(d2)),
        _ => Ordering::Equal,
    })
}

pub(super) fn cmp_f64_array<const N: usize>(a: [f64; N], b: [f64; N]) -> Ordering {
    for i in 0..N {
        match normalize_zero(a[i]).total_cmp(&normalize_zero(b[i])) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    Ordering::Equal
}

pub(super) fn cmp_kind_floats(a: &PageAtom, b: &PageAtom) -> Ordering {
    match (a, b) {
        (
            PageAtom::GlyphRun {
                font_size_pt: fs1,
                advance_pt: adv1,
                ..
            },
            PageAtom::GlyphRun {
                font_size_pt: fs2,
                advance_pt: adv2,
                ..
            },
        ) => cmp_f64_array([*fs1, *adv1], [*fs2, *adv2]),
        (PageAtom::VectorPath { paint_op: p1, .. }, PageAtom::VectorPath { paint_op: p2, .. }) => {
            match (p1.stroke_width_pt(), p2.stroke_width_pt()) {
                (None, None) => Ordering::Equal,
                (Some(w1), Some(w2)) => normalize_zero(w1).total_cmp(&normalize_zero(w2)),
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
            }
        }
        (
            PageAtom::RasterImage {
                effective_dpi: d1, ..
            },
            PageAtom::RasterImage {
                effective_dpi: d2, ..
            },
        ) => normalize_zero(*d1).total_cmp(&normalize_zero(*d2)),
        _ => Ordering::Equal,
    }
}

#[inline]
pub(super) fn fnv_mix(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[inline]
pub(super) fn fnv_f64(h: u64, v: f64) -> u64 {
    fnv_mix(h, &normalize_zero(v).to_le_bytes())
}

pub(super) fn hash_exact_full(atom: &PageAtom, clip_sig: ClipSig) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv_mix(h, &[atom.kind() as u8]);
    h = fnv_mix(h, &clip_sig.depth.to_le_bytes());
    h = fnv_mix(h, &clip_sig.hash.to_le_bytes());
    match atom {
        PageAtom::GlyphRun {
            text,
            glyph_count,
            font_id,
            outline_digest_sha256,
            font_size_pt,
            advance_pt,
            ..
        } => {
            h = fnv_mix(h, text.as_bytes());
            h = fnv_mix(h, &glyph_count.to_le_bytes());
            h = fnv_mix(h, font_id.as_str().as_bytes());
            h = fnv_mix(h, outline_digest_sha256.as_bytes());
            h = fnv_f64(h, *font_size_pt);
            h = fnv_f64(h, *advance_pt);
        }
        PageAtom::VectorPath {
            paint_op,
            segment_count,
            path_digest_sha256,
            color_space,
            ..
        } => {
            h = fnv_mix(h, &[paint_op.tag(), *color_space as u8]);
            h = fnv_mix(h, &segment_count.to_le_bytes());
            h = fnv_mix(h, path_digest_sha256.as_bytes());
            if let Some(w) = paint_op.stroke_width_pt() {
                h = fnv_f64(h, w);
            }
        }
        PageAtom::RasterImage {
            pixel_width,
            pixel_height,
            pixel_digest_sha256,
            color_space,
            effective_dpi,
            ..
        } => {
            h = fnv_mix(h, &[*color_space as u8]);
            h = fnv_mix(h, &pixel_width.to_le_bytes());
            h = fnv_mix(h, &pixel_height.to_le_bytes());
            h = fnv_mix(h, pixel_digest_sha256.as_bytes());
            h = fnv_f64(h, *effective_dpi);
        }
        PageAtom::Clip {
            clip_rule,
            path_digest_sha256,
            ..
        } => {
            h = fnv_mix(h, &[*clip_rule as u8]);
            h = fnv_mix(h, path_digest_sha256.as_bytes());
        }
    }
    for v in atom.linear_transform() {
        h = fnv_f64(h, v);
    }
    for v in atom.canonical_point().as_array() {
        h = fnv_f64(h, v);
    }
    for v in atom.bbox_pt().as_array() {
        h = fnv_f64(h, v);
    }
    h
}

pub(super) fn cmp_exact_full(a: &PageAtom, b: &PageAtom) -> Ordering {
    cmp_discrete_key(a, b)
        .then_with(|| cmp_f64_array(a.linear_transform(), b.linear_transform()))
        .then_with(|| cmp_kind_floats(a, b))
        .then_with(|| {
            cmp_f64_array(
                a.canonical_point().as_array(),
                b.canonical_point().as_array(),
            )
        })
        .then_with(|| cmp_f64_array(a.bbox_pt().as_array(), b.bbox_pt().as_array()))
}

pub(super) fn cmp_point(a: &PageAtom, b: &PageAtom) -> Ordering {
    let pa = a.canonical_point();
    let pb = b.canonical_point();
    pa.x()
        .total_cmp(&pb.x())
        .then_with(|| pa.y().total_cmp(&pb.y()))
}
