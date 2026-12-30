use crate::{Coordinate, Estimate, Figure, Rect, RefusalReason, TextSpan, geometry::EPS};
use RefusalReason::{AmbiguousAxes, BrokenAxis, MissingTicks, UncalibratedAxis};
use std::collections::BTreeSet;

/// Relationship between a coordinate and a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// Equal steps represent equal differences.
    Linear,
    /// Equal steps represent equal ratios.
    Log10,
    /// Each tick identifies a distinct category.
    Categorical,
}

/// Unit indicated by the tick labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// No explicit unit.
    Plain,
    /// Values use the printed percent scale.
    Percent,
    /// The symbol does not identify a specific national currency.
    Currency(char),
    /// Gregorian dates, in days since 1970-01-01.
    Date,
}

/// A printed tick label and the position of its mark.
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    /// Position in PDF points.
    pub position: f64,
    /// Original text.
    pub label: String,
    /// Numeric value, if any.
    pub value: Option<f64>,
}

/// A fitted axis. The output interval includes the maximum fit residual.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    /// Scale that fits all labelled ticks.
    pub scale: Scale,
    /// Unit shared by all ticks.
    pub unit: Unit,
    /// Ticks in spatial order.
    pub ticks: Vec<Tick>,
    /// Maximum deviation in PDF points.
    pub residual: f64,
    /// Full position quantum for four significant digits across the axis.
    pub quantum: f64,
    pub(crate) range: (f64, f64),
    origin: f64,
    intercept: f64,
    slope: f64,
}

fn date(s: &str) -> Option<f64> {
    if s.len() != 10
        || !s.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            _ => c.is_ascii_digit(),
        })
    {
        return None;
    }
    let mut year = s[..4].parse::<i32>().ok()?;
    let month = s[5..7].parse::<i32>().ok()?;
    let day = s[8..].parse::<i32>().ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max = match month {
        2 => 28 + i32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year <= 0 || day < 1 || day > max {
        return None;
    }
    year -= i32::from(month <= 2);
    let month = if month <= 2 { month + 9 } else { month - 3 };
    Some(f64::from(
        year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day - 719469,
    ))
}

pub(crate) fn parse_tick(text: &str) -> Option<(f64, Unit)> {
    let s = text.trim().replace('−', "-");
    if let Some(days) = date(&s) {
        return Some((days, Unit::Date));
    }
    let (sign, s) = s.strip_prefix('-').map_or((1., s.as_str()), |s| (-1., s));
    let (s, unit) = if let Some(v) = s.strip_suffix('%') {
        (v, Unit::Percent)
    } else if let Some(c @ ('$' | '€' | '¥' | '£' | '₹')) = s.chars().next() {
        (&s[c.len_utf8()..], Unit::Currency(c))
    } else {
        (s, Unit::Plain)
    };
    let s = s.trim();
    if s.contains(',') {
        let mut groups = s.split('.').next()?.split(',');
        let first = groups.next()?;
        if !(1..=3).contains(&first.len())
            || !first.bytes().all(|c| c.is_ascii_digit())
            || groups.any(|g| g.len() != 3 || !g.bytes().all(|c| c.is_ascii_digit()))
            || s.split_once('.').is_some_and(|(_, f)| f.contains(','))
        {
            return None;
        }
    }
    let s = s.replace(',', "");
    let v = if let Some((coefficient, exponent)) = s.split_once("10^") {
        let factor = if coefficient.is_empty() {
            1.
        } else {
            coefficient
                .trim_end()
                .strip_suffix('×')?
                .trim()
                .parse::<f64>()
                .ok()?
        };
        factor * 10f64.powi(exponent.parse().ok()?)
    } else {
        if sign < 0. && s.starts_with(['-', '+']) {
            return None;
        }
        s.parse::<f64>().ok()?
    } * sign;
    if v == 0.
        && s.split(['e', 'E', '×'])
            .next()?
            .bytes()
            .any(|b| matches!(b, b'1'..=b'9'))
    {
        return None;
    }
    (v.is_finite() && v.abs() <= 1e30 && (v == 0. || v.abs() >= 1e-28)).then_some((v, unit))
}

impl Axis {
    /// Calibrate an axis from labelled positions and the two frame edges.
    pub fn calibrate(
        start: f64,
        end: f64,
        mut labels: Vec<(f64, String)>,
    ) -> Result<Self, RefusalReason> {
        if labels.len() < 2 {
            return Err(MissingTicks);
        }
        if labels.len() > 512
            || labels
                .iter()
                .any(|(_, s)| s.len() > crate::geometry::MAX_TEXT)
        {
            return Err(RefusalReason::BudgetExceeded);
        }
        if !start.is_finite() || !end.is_finite() || !(1.0..=2e7).contains(&(end - start)) {
            return Err(UncalibratedAxis);
        }
        labels.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut ticks = Vec::new();
        let mut unit = None;
        let mut names = BTreeSet::new();
        let mut previous = start - 1.;
        for (position, label) in labels {
            if !position.is_finite()
                || position < start - EPS
                || position > end + EPS
                || position - previous <= EPS
                || label.trim().is_empty()
                || !names.insert(label.clone())
            {
                return Err(BrokenAxis);
            }
            previous = position;
            let parsed = parse_tick(&label);
            if let Some((_, u)) = parsed {
                if unit.is_some_and(|old| old != u) {
                    return Err(UncalibratedAxis);
                }
                unit = Some(u);
            }
            ticks.push(Tick {
                position,
                label,
                value: parsed.map(|p| p.0),
            });
        }
        let quantum = 10f64.powf((end - start).log10().floor() - 3.);
        let mut axis = Self {
            ticks,
            range: (start, end),
            scale: Scale::Categorical,
            unit: unit.unwrap_or(Unit::Plain),
            quantum,
            residual: 0.,
            origin: start,
            intercept: 0.,
            slope: 0.,
        };
        if unit.is_none() {
            if axis.ticks.iter().all(|t| {
                t.label
                    .starts_with(|c: char| c.is_ascii_digit() || "+-−.".contains(c))
            }) {
                return Err(UncalibratedAxis);
            }
            return Ok(axis);
        }
        let values: Vec<_> = axis
            .ticks
            .iter()
            .map(|t| t.value.ok_or(UncalibratedAxis))
            .collect::<Result<_, _>>()?;
        let ascending = values[1] > values[0];
        if values
            .windows(2)
            .any(|w| w[0] == w[1] || (w[1] > w[0]) != ascending)
        {
            return Err(BrokenAxis);
        }
        if values.len() == 2
            && values.iter().all(|v| *v > 0.)
            && axis.ticks.iter().any(|t| t.label.contains(['e', 'E', '^']))
        {
            return Err(UncalibratedAxis);
        }
        if axis.fit(&values, Scale::Linear) {
            return Ok(axis);
        }
        if values.len() >= 3 && axis.unit != Unit::Date && values.iter().all(|v| *v > 0.) {
            let logs = values.iter().map(|v| v.log10()).collect::<Vec<_>>();
            if axis.fit(&logs, Scale::Log10) {
                return Ok(axis);
            }
        }
        Err(UncalibratedAxis)
    }
    fn fit(&mut self, values: &[f64], scale: Scale) -> bool {
        let n = values.len() as f64;
        self.origin = self.ticks.iter().map(|t| t.position).sum::<f64>() / n;
        self.intercept = values.iter().sum::<f64>() / n;
        let mut covariance = 0.;
        let mut variance = 0.;
        for (t, v) in self.ticks.iter().zip(values) {
            let d = t.position - self.origin;
            covariance += d * (v - self.intercept);
            variance += d * d;
        }
        self.slope = covariance / variance;
        self.scale = scale;
        self.residual = self
            .ticks
            .iter()
            .zip(values)
            .map(|(t, v)| ((v - self.intercept) / self.slope + self.origin - t.position).abs())
            .fold(0., f64::max);
        self.slope.is_finite()
            && self.slope != 0.
            && self.residual <= self.quantum * 0.5 + 1e-7
            && [self.range.0, self.range.1]
                .iter()
                .all(|p| self.estimate(*p).is_some())
    }
    pub(crate) fn zero(&self) -> Option<f64> {
        (self.scale == Scale::Linear).then_some(self.origin - self.intercept / self.slope)
    }
    fn value(&self, p: f64) -> f64 {
        let v = (p - self.origin).mul_add(self.slope, self.intercept);
        if self.scale == Scale::Log10 {
            10f64.powf(v)
        } else {
            v
        }
    }
    pub(crate) fn estimate(&self, p: f64) -> Option<Estimate> {
        if self.scale == Scale::Categorical
            || !(self.range.0 - EPS..=self.range.1 + EPS).contains(&p)
        {
            return None;
        }
        let radius = self.quantum / 2. + self.residual;
        let (a, b) = (self.value(p - radius), self.value(p + radius));
        let e = Estimate {
            value: self.value(p),
            low: a.min(b),
            high: a.max(b),
        };
        (e.valid()
            && e.low.abs().max(e.high.abs()) <= 1e31
            && (self.scale != Scale::Log10 || e.low > 0.)
            && e.low < e.high)
            .then_some(e)
    }
    pub(crate) fn closest(&self, p: f64) -> Option<&Tick> {
        let i = self.ticks.partition_point(|t| t.position < p);
        let a = i.checked_sub(1).and_then(|j| self.ticks.get(j));
        let b = self.ticks.get(i);
        match (a, b) {
            (Some(a), Some(b)) => {
                let d = (p - a.position) - (b.position - p);
                if d.abs() <= EPS {
                    None
                } else if d < 0. {
                    Some(a)
                } else {
                    Some(b)
                }
            }
            _ => a.or(b),
        }
    }
    /// Convert a position inside the frame. A tie between categories has no result.
    pub fn to_data(&self, p: f64) -> Option<Coordinate> {
        if !(self.range.0 - EPS..=self.range.1 + EPS).contains(&p) {
            return None;
        }
        match self.scale {
            Scale::Categorical => Some(Coordinate::Category(self.closest(p)?.label.clone())),
            _ => self.estimate(p).map(Coordinate::Number),
        }
    }
}

pub(crate) type Segment = (crate::Point, crate::Point);
pub(crate) fn frames(segments: &[Segment]) -> Result<Vec<Rect>, RefusalReason> {
    let mut horizontal = Vec::new();
    let mut vertical = Vec::new();
    for &(a, b) in segments {
        let r = Rect::from_points(a, b);
        if r.width() >= 20. && r.height() < 1e-5 {
            horizontal.push(r)
        }
        if r.height() >= 20. && r.width() < 1e-5 {
            vertical.push(r)
        }
    }
    if horizontal.len().saturating_mul(vertical.len()) > 2_000_000 {
        return Err(RefusalReason::BudgetExceeded);
    }
    let mut result = Vec::new();
    for h in horizontal {
        for v in &vertical {
            if (v.left - h.left).abs() <= EPS && (v.bottom - h.bottom).abs() <= EPS {
                let frame = Rect::new(h.left, v.bottom, h.right, v.top);
                if !result.iter().any(|r: &Rect| r.same(frame)) {
                    result.push(frame)
                }
                if result.len() > 128 {
                    return Err(RefusalReason::BudgetExceeded);
                }
            }
        }
    }
    result.sort_by(|a, b| (b.width() * b.height()).total_cmp(&(a.width() * a.height())));
    Ok(result)
}
fn marks(frame: Rect, segments: &[Segment], x: bool) -> Vec<f64> {
    let (start, end) = frame.range(x);
    let (base, far) = frame.range(!x);
    let mut out = Vec::new();
    for (a, b) in segments {
        let (lo, hi) = Rect::from_points(*a, *b).range(!x);
        let p = a.at(x);
        if (a.at(x) - b.at(x)).abs() < 1e-5
            && (start - EPS..=end + EPS).contains(&p)
            && ((lo - base).abs() <= EPS || (hi - base).abs() <= EPS)
            && ((hi - lo <= 16. && hi - lo >= 0.3) || (hi - far).abs() <= EPS)
        {
            out.push(p)
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() <= EPS);
    out
}
fn candidates(frame: Rect, span: &TextSpan, x: bool, far: bool) -> bool {
    let c = span.bounds.center();
    let p = c.at(x);
    let (lo, hi) = frame.range(x);
    let (base, other) = frame.range(!x);
    let gap = if far {
        c.at(!x) - other
    } else {
        base - c.at(!x)
    };
    let tolerance = if x {
        span.bounds.width().min(18.) / 2.
    } else {
        4.
    };
    gap > 0. && gap <= if x { 24. } else { 48. } && p >= lo - tolerance && p <= hi + tolerance
}
pub(crate) fn detect(
    fig: &Figure,
    frame: Rect,
    segments: &[Segment],
    x: bool,
) -> Result<Axis, RefusalReason> {
    let (start, end) = frame.range(x);
    let marks = marks(frame, segments, x);
    if marks.len() > 2048 {
        return Err(RefusalReason::BudgetExceeded);
    }
    let mut labels: Vec<(f64, &TextSpan)> = Vec::new();
    let mut opposite = 0;
    for span in &fig.text {
        let p = span.bounds.center().at(x);
        let i = marks.partition_point(|v| *v < p);
        let nearest = marks[i.saturating_sub(1)..(i + 1).min(marks.len())]
            .iter()
            .min_by(|a, b| (*a - p).abs().total_cmp(&(*b - p).abs()))
            .copied();
        let tolerance = if x {
            (span.bounds.width() * 0.3).clamp(3., 9.)
        } else {
            3.5
        };
        let aligned = nearest.filter(|m| (m - p).abs() <= tolerance);
        if candidates(frame, span, x, true) && parse_tick(&span.text).is_some() {
            opposite += 1
        }
        if !candidates(frame, span, x, false) {
            continue;
        }
        if !x && span.bounds.height() > span.bounds.width() * 2.5 && span.text.chars().count() > 3 {
            continue;
        }
        let gap = if x {
            frame.bottom - span.bounds.top
        } else {
            frame.left - span.bounds.right
        };
        if gap > 16. {
            continue;
        }
        match aligned {
            Some(pos) => labels.push((pos, span)),
            None if parse_tick(&span.text).is_some() => return Err(UncalibratedAxis),
            None => {}
        }
    }
    if opposite >= 2 {
        return Err(AmbiguousAxes);
    }
    if x && labels
        .iter()
        .filter(|(_, span)| parse_tick(&span.text).is_some())
        .count()
        >= 2
    {
        let closest = labels
            .iter()
            .filter(|(_, span)| parse_tick(&span.text).is_some())
            .map(|(_, s)| s.bounds.bottom)
            .fold(f64::NEG_INFINITY, f64::max);
        labels.retain(|(_, span)| span.bounds.top >= closest || parse_tick(&span.text).is_some());
    }
    labels.sort_by(|(p, a), (q, b)| p.total_cmp(q).then(b.bounds.top.total_cmp(&a.bounds.top)));
    let mut joined: Vec<(f64, String)> = Vec::new();
    let mut bottom = 0.;
    for (pos, span) in labels {
        if let Some((_, label)) = joined.last_mut().filter(|(p, _)| *p == pos) {
            if !x
                || parse_tick(label).is_some()
                || parse_tick(&span.text).is_some()
                || span.bounds.top > bottom + 0.5
                || bottom - span.bounds.top > 4.
            {
                return Err(BrokenAxis);
            }
            if label.len() + span.text.len() + 1 > crate::geometry::MAX_TEXT {
                return Err(RefusalReason::BudgetExceeded);
            }
            label.push(' ');
            label.push_str(&span.text);
        } else {
            joined.push((pos, span.text.clone()));
        }
        bottom = span.bounds.bottom;
    }
    Axis::calibrate(start, end, joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fit(labels: [&str; 3]) -> Result<Axis, RefusalReason> {
        Axis::calibrate(
            0.,
            300.,
            [0., 150., 300.]
                .into_iter()
                .zip(labels.map(String::from))
                .collect(),
        )
    }
    #[test]
    fn calendar_and_leap_day() -> Result<(), RefusalReason> {
        let axis = fit(["2024-02-28", "2024-02-29", "2024-03-01"])?;
        assert_eq!(axis.unit, Unit::Date);
        assert_eq!(axis.ticks[1].value, Some(19782.));
        assert!(fit(["2023-02-28", "2023-02-29", "2023-03-01"]).is_err());
        Ok(())
    }
    #[test]
    fn units_and_scientific_notation() -> Result<(), RefusalReason> {
        assert_eq!(fit(["$0", "$1,000", "$2,000"])?.unit, Unit::Currency('$'));
        assert_eq!(fit(["−5%", "0%", "5%"])?.unit, Unit::Percent);
        assert_eq!(fit(["1e-2", "1e-1", "1"])?.scale, Scale::Log10);
        assert_eq!(fit(["10^0", "10^1", "10^2"])?.scale, Scale::Log10);
        assert!(fit(["1%", "2", "3%"]).is_err());
        assert!(fit(["0", "1,2", "2"]).is_err());
        Ok(())
    }
    #[test]
    fn reversed_axis_and_tied_category() -> Result<(), RefusalReason> {
        let axis = fit(["30", "15", "0"])?;
        let n = axis
            .to_data(100.)
            .and_then(|v| v.number())
            .ok_or(UncalibratedAxis)?;
        assert!((n.low - 19.995).abs() < 1e-9 && (n.high - 20.005).abs() < 1e-9);
        assert_eq!(fit(["A", "B", "C"])?.to_data(75.), None);
        assert!(axis.to_data(350.).is_none());
        Ok(())
    }
    #[test]
    fn position_noise_increases_interval() -> Result<(), RefusalReason> {
        let a = Axis::calibrate(
            0.,
            300.,
            vec![(0., "0".into()), (150.03, "15".into()), (300., "30".into())],
        )?;
        assert!(a.residual > 0.019 && a.residual < 0.021);
        assert!(a.estimate(150.).ok_or(UncalibratedAxis)?.uncertainty() > 0.0069);
        Ok(())
    }
}
