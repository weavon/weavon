use super::*;
/// CIE L*a*b* color (D65 2-degree standard observer).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabColor {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

/// Convert 8-bit sRGB `[r, g, b]` to CIE Lab (D65) using deterministic pure-Rust math.
pub fn srgb_u8_to_lab(rgb: [u8; 3]) -> LabColor {
    let r = srgb8_to_linear(rgb[0]);
    let g = srgb8_to_linear(rgb[1]);
    let b = srgb8_to_linear(rgb[2]);

    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;

    let fx = lab_f(x / 0.95047);
    let fy = lab_f(y / 1.00000);
    let fz = lab_f(z / 1.08883);

    LabColor {
        l: 116.0 * fy - 16.0,
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

#[inline]
pub(super) fn lab_f(t: f64) -> f64 {
    const EPSILON: f64 = 216.0 / 24389.0;
    const KAPPA: f64 = 24389.0 / 27.0;
    if t > EPSILON {
        cbrt(t)
    } else {
        (KAPPA * t + 16.0) / 116.0
    }
}

#[inline]
pub(super) fn c7_ratio_sqrt(c: f64) -> f64 {
    let seventh = |v: f64| {
        let square = v * v;
        square * square * square * v
    };
    const POW25_7: f64 = 6_103_515_625.0;
    if c <= 0.0 {
        0.0
    } else if c <= 1e10 {
        let c7 = seventh(c);
        sqrt(c7 / (c7 + POW25_7))
    } else {
        let inv = 25.0 / c;
        let inv7 = seventh(inv);
        sqrt(1.0 / (1.0 + inv7))
    }
}

/// Sharma-Wu-Dalal (2005) CIEDE2000 perceptual color difference (`kL = kC = kH = 1.0`)
/// using deterministic pure-Rust math.
///
/// Returns `f64::NAN` if any input component is non-finite (`NaN` or infinite).
pub fn ciede2000(c1: LabColor, c2: LabColor) -> f64 {
    if !c1.l.is_finite()
        || !c1.a.is_finite()
        || !c1.b.is_finite()
        || !c2.l.is_finite()
        || !c2.a.is_finite()
        || !c2.b.is_finite()
    {
        return f64::NAN;
    }

    let c1_ab = hypot(c1.a, c1.b);
    let c2_ab = hypot(c2.a, c2.b);
    let c_bar = 0.5 * (c1_ab + c2_ab);
    let g = 0.5 * (1.0 - c7_ratio_sqrt(c_bar));

    let a1p = (1.0 + g) * c1.a;
    let a2p = (1.0 + g) * c2.a;
    let c1p = hypot(a1p, c1.b);
    let c2p = hypot(a2p, c2.b);

    let hue = |a: f64, b: f64| {
        if a == 0.0 && b == 0.0 {
            return 0.0;
        }
        let degrees = atan2(b, a).to_degrees();
        if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        }
    };
    let h1p = hue(a1p, c1.b);
    let h2p = hue(a2p, c2.b);

    let d_lp = c2.l - c1.l;
    let d_cp = c2p - c1p;
    let d_hp_deg = if c1p == 0.0 || c2p == 0.0 {
        0.0
    } else {
        let diff = h2p - h1p;
        if diff.abs() <= 180.0 {
            diff
        } else if diff > 180.0 {
            diff - 360.0
        } else {
            diff + 360.0
        }
    };
    let c1p_c2p_sqrt = sqrt(c1p) * sqrt(c2p);
    let d_hp = 2.0 * c1p_c2p_sqrt * sin((0.5 * d_hp_deg).to_radians());

    let lp_bar = 0.5 * (c1.l + c2.l);
    let cp_bar = 0.5 * (c1p + c2p);
    let hp_bar = if c1p == 0.0 || c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        0.5 * (h1p + h2p)
    } else if h1p + h2p < 360.0 {
        0.5 * (h1p + h2p + 360.0)
    } else {
        0.5 * (h1p + h2p - 360.0)
    };

    let t = 1.0 - 0.17 * cos((hp_bar - 30.0).to_radians())
        + 0.24 * cos((2.0 * hp_bar).to_radians())
        + 0.32 * cos((3.0 * hp_bar + 6.0).to_radians())
        - 0.20 * cos((4.0 * hp_bar - 63.0).to_radians());

    let theta_arg = (hp_bar - 275.0) / 25.0;
    let d_theta = if theta_arg.abs() > 40.0 {
        0.0
    } else {
        30.0 * exp(-(theta_arg * theta_arg))
    };
    let r_c = 2.0 * c7_ratio_sqrt(cp_bar);
    let lp_delta = lp_bar - 50.0;
    let s_l = if lp_delta.abs() > 1e150 {
        1.0 + 0.015 * lp_delta.abs()
    } else {
        let lp50 = lp_delta * lp_delta;
        1.0 + (0.015 * lp50) / sqrt(20.0 + lp50)
    };
    let s_c = 1.0 + 0.045 * cp_bar;
    let s_h = 1.0 + 0.015 * cp_bar * t;
    let r_t = -sin((2.0 * d_theta).to_radians()) * r_c;

    let dl = d_lp / s_l;
    let dc = d_cp / s_c;
    let dh = d_hp / s_h;
    if !dl.is_finite() || !dc.is_finite() || !dh.is_finite() || !r_t.is_finite() {
        return f64::NAN;
    }
    let rad = dl * dl + dc * dc + dh * dh + r_t * dc * dh;
    if rad.is_nan() {
        return f64::NAN;
    }
    if !rad.is_finite() {
        return f64::NAN;
    }
    if rad <= 0.0 {
        0.0
    } else {
        normalize_zero(sqrt(rad))
    }
}

/// Convenience helper computing CIEDE2000 directly between two 8-bit sRGB pixels.
pub fn srgb_delta_e00(rgb1: [u8; 3], rgb2: [u8; 3]) -> f64 {
    if rgb1 == rgb2 {
        return 0.0;
    }
    ciede2000(srgb_u8_to_lab(rgb1), srgb_u8_to_lab(rgb2))
}

/// Summary of one differing tile returned by [`diff_tiles`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileDiff {
    pub tile_x: u32,
    pub tile_y: u32,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub different_pixels: u64,
    pub max_channel_delta: u8,
    pub max_delta_e00: Option<f64>,
}

/// Result of tile-based content-preservation diffing on two RGB surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct TileDiffReport {
    pub tile_size_px: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    pub metrics: PageRasterMetrics,
    pub differing_tiles: Vec<TileDiff>,
}

/// Compare two RGB surfaces tile-by-tile, returning exact [`PageRasterMetrics`] and
/// every differing tile's pixel coordinates and color deltas.
pub fn diff_tiles(
    input: &RgbSurface,
    reference: &RgbSurface,
    tile_size_px: u32,
    compute_delta_e00: bool,
    fuel: &mut Fuel,
) -> Result<TileDiffReport> {
    if input.width != reference.width || input.height != reference.height {
        return Err(Error::RasterError {
            detail: format!(
                "surface dimension mismatch: {}x{} vs {}x{}",
                input.width, input.height, reference.width, reference.height
            ),
        });
    }
    if input.dpi != reference.dpi {
        return Err(Error::RasterError {
            detail: format!("surface DPI mismatch: {} vs {}", input.dpi, reference.dpi),
        });
    }
    if tile_size_px == 0 {
        return Err(Error::RasterError {
            detail: "tile_size_px must be >= 1".to_string(),
        });
    }

    let w = input.width;
    let h = input.height;
    let tiles_x = w.div_ceil(tile_size_px);
    let tiles_y = h.div_ceil(tile_size_px);

    let mut total_diff = 0u64;
    let mut global_max_delta = 0u8;
    let mut global_max_de = 0.0f64;
    let mut differing_tiles: BoundedVec<TileDiff> = BoundedVec::new();

    for ty in 0..tiles_y {
        let y0 = ty * tile_size_px;
        let y1 = (y0 + tile_size_px).min(h);
        for tx in 0..tiles_x {
            let x0 = tx * tile_size_px;
            let x1 = (x0 + tile_size_px).min(w);
            let tile_pixels = (x1 - x0) as usize * (y1 - y0) as usize;
            fuel.step(tile_pixels)?;

            let mut tile_diff = 0u64;
            let mut tile_max_delta = 0u8;
            let mut tile_max_de = 0.0f64;

            for y in y0..y1 {
                let row_start = y as usize * w as usize;
                for x in x0..x1 {
                    let off = (row_start + x as usize) * 3;
                    let p1 = [input.data[off], input.data[off + 1], input.data[off + 2]];
                    let p2 = [
                        reference.data[off],
                        reference.data[off + 1],
                        reference.data[off + 2],
                    ];
                    if p1 != p2 {
                        tile_diff += 1;
                        let d = p1[0]
                            .abs_diff(p2[0])
                            .max(p1[1].abs_diff(p2[1]))
                            .max(p1[2].abs_diff(p2[2]));
                        if d > tile_max_delta {
                            tile_max_delta = d;
                        }
                        if compute_delta_e00 {
                            let de = srgb_delta_e00(p1, p2);
                            if de > tile_max_de {
                                tile_max_de = de;
                            }
                        }
                    }
                }
            }

            if tile_diff > 0 {
                total_diff += tile_diff;
                if tile_max_delta > global_max_delta {
                    global_max_delta = tile_max_delta;
                }
                if compute_delta_e00 && tile_max_de > global_max_de {
                    global_max_de = tile_max_de;
                }
                differing_tiles.push(
                    TileDiff {
                        tile_x: tx,
                        tile_y: ty,
                        x0,
                        y0,
                        x1,
                        y1,
                        different_pixels: tile_diff,
                        max_channel_delta: tile_max_delta,
                        max_delta_e00: compute_delta_e00.then_some(normalize_zero(tile_max_de)),
                    },
                    fuel,
                )?;
            }
        }
    }

    let metrics = PageRasterMetrics {
        dpi: input.dpi,
        total_pixels: u64::from(w) * u64::from(h),
        different_pixels: total_diff,
        max_channel_delta: global_max_delta,
        max_delta_e00: compute_delta_e00.then_some(normalize_zero(global_max_de)),
        plate_mismatches: None,
    };
    metrics.validate("raster")?;

    Ok(TileDiffReport {
        tile_size_px,
        tiles_x,
        tiles_y,
        metrics,
        differing_tiles: differing_tiles.into_vec(),
    })
}

/// Per-separation-plate comparison result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlateChannelDiff {
    pub plate_name: String,
    pub different_pixels: u64,
    pub max_channel_delta: u8,
}

/// Complete multi-plate separation comparison report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlateDiffReport {
    pub total_pixels: u64,
    pub union_different_pixels: u64,
    pub max_channel_delta: u8,
    pub plate_mismatches: u64,
    pub per_plate: Vec<PlateChannelDiff>,
}

/// Compare two multi-plate separation buffers pixel-by-pixel under `Fuel`.
pub fn compare_plates(
    input: &PlateSurface,
    reference: &PlateSurface,
    fuel: &mut Fuel,
) -> Result<PlateDiffReport> {
    if input.width != reference.width || input.height != reference.height {
        return Err(Error::RasterError {
            detail: format!(
                "plate surface dimension mismatch: {}x{} vs {}x{}",
                input.width, input.height, reference.width, reference.height
            ),
        });
    }
    if input.dpi != reference.dpi {
        return Err(Error::RasterError {
            detail: format!(
                "plate surface DPI mismatch: {} vs {}",
                input.dpi, reference.dpi
            ),
        });
    }
    if input.plate_names != reference.plate_names {
        return Err(Error::RasterError {
            detail: format!(
                "plate set mismatch: {:?} vs {:?}",
                input.plate_names, reference.plate_names
            ),
        });
    }

    let px_count = checked_pixel_bytes(input.width, input.height, 1)?;
    let n_plates = input.plates.len();
    fuel.step(px_count.saturating_mul(n_plates))?;

    let mut per_plate_diff: BoundedVec<u64> = BoundedVec::new();
    per_plate_diff.try_reserve_exact(n_plates, fuel)?;
    let mut per_plate_max: BoundedVec<u8> = BoundedVec::new();
    per_plate_max.try_reserve_exact(n_plates, fuel)?;
    for _ in 0..n_plates {
        per_plate_diff.push(0, fuel)?;
        per_plate_max.push(0, fuel)?;
    }
    let mut union_diff = 0u64;
    let mut global_max = 0u8;

    for idx in 0..px_count {
        let mut any_diff = false;
        for p in 0..n_plates {
            let a = input.plates[p][idx];
            let b = reference.plates[p][idx];
            if a != b {
                any_diff = true;
                per_plate_diff[p] += 1;
                let d = a.abs_diff(b);
                if d > per_plate_max[p] {
                    per_plate_max[p] = d;
                }
                if d > global_max {
                    global_max = d;
                }
            }
        }
        if any_diff {
            union_diff += 1;
        }
    }

    let mut plate_mismatches = 0u64;
    let mut per_plate: BoundedVec<PlateChannelDiff> = BoundedVec::new();
    per_plate.try_reserve_exact(n_plates, fuel)?;
    for p in 0..n_plates {
        if per_plate_diff[p] > 0 {
            plate_mismatches += 1;
        }
        per_plate.push(
            PlateChannelDiff {
                plate_name: input.plate_names[p].clone(),
                different_pixels: per_plate_diff[p],
                max_channel_delta: per_plate_max[p],
            },
            fuel,
        )?;
    }

    Ok(PlateDiffReport {
        total_pixels: px_count as u64,
        union_different_pixels: union_diff,
        max_channel_delta: global_max,
        plate_mismatches,
        per_plate: per_plate.into_vec(),
    })
}

/// Combined RGB tile preservation + optional separation plate diff for one page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRasterComparison {
    pub metrics: PageRasterMetrics,
    pub tile_report: TileDiffReport,
    pub plate_report: Option<PlateDiffReport>,
}

/// Compare two page renders (RGB tiles, optional CIEDE2000, and optional separation plates)
/// producing a validated RFC 6 [`PageRasterMetrics`] where `different_pixels` is the exact
/// pixelwise union of RGB and plate changes.
pub fn compare_pages_raster(
    input_rgb: &RgbSurface,
    reference_rgb: &RgbSurface,
    plates: Option<(&PlateSurface, &PlateSurface)>,
    tile_size_px: u32,
    compute_delta_e00: bool,
    fuel: &mut Fuel,
) -> Result<PageRasterComparison> {
    let tile_report = diff_tiles(
        input_rgb,
        reference_rgb,
        tile_size_px,
        compute_delta_e00,
        fuel,
    )?;
    let mut metrics = tile_report.metrics;

    let plate_report = if let Some((p_in, p_ref)) = plates {
        if p_in.width != input_rgb.width
            || p_in.height != input_rgb.height
            || p_in.dpi != input_rgb.dpi
        {
            return Err(Error::RasterError {
                detail: "plate surface dimensions or DPI disagree with RGB surface".to_string(),
            });
        }
        let pr = compare_plates(p_in, p_ref, fuel)?;
        metrics.plate_mismatches = Some(pr.plate_mismatches);

        let px_count = checked_pixel_bytes(input_rgb.width, input_rgb.height, 1)?;
        fuel.step(px_count)?;
        let n_plates = p_in.plates.len();
        let mut union_diff = 0u64;
        for idx in 0..px_count {
            let off = idx * 3;
            let rgb_diff = input_rgb.data[off] != reference_rgb.data[off]
                || input_rgb.data[off + 1] != reference_rgb.data[off + 1]
                || input_rgb.data[off + 2] != reference_rgb.data[off + 2];
            let differs =
                rgb_diff || (0..n_plates).any(|p| p_in.plates[p][idx] != p_ref.plates[p][idx]);
            if differs {
                union_diff += 1;
            }
        }
        metrics.different_pixels = union_diff;
        if pr.max_channel_delta > metrics.max_channel_delta {
            metrics.max_channel_delta = pr.max_channel_delta;
        }
        Some(pr)
    } else {
        None
    };

    metrics.validate("raster")?;
    Ok(PageRasterComparison {
        metrics,
        tile_report,
        plate_report,
    })
}
