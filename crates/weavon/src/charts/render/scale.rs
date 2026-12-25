//! Axis scales with 1/2/5×10^k ticks, and the text of ticks and values.

pub(super) const RANGE_ERROR: &str = "the chart data range exceeds finite numeric bounds";

pub(super) struct AxisScale {
    pub(super) min: f64,
    pub(super) max: f64,
    pub(super) step: f64,
    pub(super) ticks: Vec<f64>,
}

/// Computes auto-scaled "nice" tick values with step in `{1, 2, 5} * 10^k`.
pub(super) fn compute_nice_scale(
    raw_min: f64,
    raw_max: f64,
    target_ticks: usize,
    anchor_zero: bool,
) -> crate::StrResult<AxisScale> {
    if !raw_min.is_finite() || !raw_max.is_finite() {
        return Err("the chart has non-finite numeric values".into());
    }
    let mut lo = raw_min;
    let mut hi = raw_max;
    if anchor_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let initial_span = hi - lo;
    if !initial_span.is_finite() {
        return Err(RANGE_ERROR.into());
    }
    let equal_tol = 1e-12 * lo.abs().max(hi.abs());
    if initial_span <= equal_tol {
        let delta = if lo.abs() < 1e-12 {
            1.0
        } else {
            lo.abs() * 0.2
        };
        if anchor_zero && lo >= 0.0 {
            lo = 0.0;
            hi = if raw_max == 0.0 { 1.0 } else { raw_max + delta };
        } else if anchor_zero && hi <= 0.0 {
            lo = if raw_min == 0.0 {
                -1.0
            } else {
                raw_min - delta
            };
            hi = 0.0;
        } else {
            lo -= delta;
            hi += delta;
        }
    } else if !anchor_zero {
        let pad = initial_span * 0.05;
        lo -= pad;
        hi += pad;
    }

    let range = hi - lo;
    if !lo.is_finite() || !hi.is_finite() || !range.is_finite() || range <= 0.0 {
        return Err(RANGE_ERROR.into());
    }
    let step = nice_step(range / target_ticks.max(2) as f64);
    if !step.is_finite() || step <= 0.0 {
        return Err(RANGE_ERROR.into());
    }
    let tick_min = (lo / step).floor() * step;
    let tick_max = (hi / step).ceil() * step;
    let tick_span = tick_max - tick_min;
    if !tick_min.is_finite() || !tick_max.is_finite() || !tick_span.is_finite() || tick_span <= 0.0
    {
        return Err(RANGE_ERROR.into());
    }

    let mut ticks = Vec::new();
    let mut cur = tick_min;
    let mut guard = 0usize;
    while cur <= tick_max + step * 0.25 && guard < 16 {
        let cleaned = if cur.abs() < step * 1e-6 { 0.0 } else { cur };
        ticks.push(cleaned);
        let next = cur + step;
        if !next.is_finite() || next <= cur {
            break;
        }
        cur = next;
        guard += 1;
    }
    if ticks.len() < 2 {
        ticks = vec![tick_min, tick_max];
    }
    Ok(AxisScale {
        min: tick_min,
        max: tick_max,
        step,
        ticks,
    })
}

/// Rounds `rough` up to a nice interval in `{1, 2, 5} * 10^k`.
pub(crate) fn nice_step(rough: f64) -> f64 {
    if !rough.is_finite() || rough <= 0.0 {
        return 1.0;
    }
    let exp = rough.log10().floor();
    let base = 10.0_f64.powf(exp);
    let frac = rough / base;
    let nice = if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * base
}

pub(super) fn format_tick(val: f64, step: f64) -> String {
    if !val.is_finite() || val == 0.0 || val.abs() < step * 1e-6 {
        return "0".to_owned();
    }
    let abs = val.abs();
    if abs >= 1e12 {
        return format_sci(val, step);
    }
    if abs >= 1_000_000_000.0 && step >= 100_000_000.0 {
        return format_suffix(val / 1_000_000_000.0, "B");
    }
    if abs >= 1_000_000.0 && step >= 100_000.0 {
        return format_suffix(val / 1_000_000.0, "M");
    }
    if abs >= 10_000.0 && step >= 100.0 {
        return format_suffix(val / 1_000.0, "k");
    }
    if abs < 1e-4 {
        return format_sci(val, step);
    }
    let decimals = if step >= 1.0 {
        0usize
    } else {
        ((-step.log10()).ceil().max(0.0) as usize).min(12)
    };
    let s = format!("{val:.decimals$}");
    if decimals > 0 {
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    } else {
        s
    }
}

fn format_sci(val: f64, step: f64) -> String {
    let exp = val.abs().log10().floor();
    let step_exp = if step > 0.0 && step.is_finite() {
        step.log10().floor()
    } else {
        exp
    };
    let prec = ((exp - step_exp).max(0.0) as usize).min(6);
    let raw = format!("{val:.prec$e}");
    if let Some((mantissa, exponent)) = raw.split_once('e') {
        let trimmed = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        weavon_ast::join_text!(trimmed, "e", exponent)
    } else {
        raw
    }
}

fn format_suffix(scaled: f64, suffix: &str) -> String {
    let s = format!("{scaled:.1}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    weavon_ast::join_text!(trimmed, suffix)
}

pub(super) fn format_value(v: f64) -> String {
    let abs = v.abs();
    if abs >= 1e12 || (abs > 0.0 && abs < 1e-3) {
        return format_sci(v, abs / 100.0);
    }
    let decimals = if abs < 1.0 && abs > 0.0 {
        (2.0 - abs.log10().floor()) as usize
    } else {
        2
    };
    let s = format!("{v:.decimals$}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}
