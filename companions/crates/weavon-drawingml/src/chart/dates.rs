use super::*;

#[derive(Clone, Copy)]
enum Unit {
    Days,
    Months,
    Years,
}
impl Unit {
    fn parse(s: &str, default: Self) -> Self {
        match s {
            "days" => Self::Days,
            "months" => Self::Months,
            "years" => Self::Years,
            _ => default,
        }
    }
    fn months(self) -> i64 {
        match self {
            Self::Days => 0,
            Self::Months => 1,
            Self::Years => 12,
        }
    }
}

fn month_start(index: i64, date1904: bool) -> i64 {
    let y = index.div_euclid(12);
    let m = index.rem_euclid(12) as usize;
    let before = |year: i64| {
        let n = year - 1;
        n * 365 + n.div_euclid(4) - n.div_euclid(100) + n.div_euclid(400)
    };
    let mut days = before(y) + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][m];
    if m >= 2 && before(y + 1) - before(y) == 366 {
        days += 1;
    }
    if date1904 {
        days - before(1904)
    } else {
        days - before(1900) + 1 + i64::from(index >= 1900 * 12 + 2)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Calendar {
    date1904: bool,
    month: i64,
    day: f64,
    major: Unit,
    minor: Unit,
}

impl Calendar {
    pub(super) fn new(node: Node<'_>, scale: &mut axes::Scale, date1904: bool) -> Result<Self> {
        let base = Unit::parse(node.val("baseTimeUnit"), Unit::Days);
        let major = Unit::parse(node.val("majorTimeUnit"), base);
        let minor = Unit::parse(node.val("minorTimeUnit"), base);
        let (mut lo, mut hi) = (0, 10000 * 12);
        let start = |i| month_start(i, date1904) as f64;
        if scale.min < start(lo) || scale.max >= start(hi) {
            return Err(InvalidChart("date range"));
        }
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if start(mid) <= scale.min {
                lo = mid
            } else {
                hi = mid
            }
        }
        if node.child("majorUnit").is_none() {
            let days = match major {
                Unit::Days => 1.,
                Unit::Months => 30.4375,
                Unit::Years => 365.25,
            };
            scale.major = axes::nice(((scale.max - scale.min) / days / 5.).max(1.));
        }
        if node.child("minorUnit").is_none() {
            scale.minor = if major.months() == minor.months() {
                (scale.major / 5.).max(1.)
            } else {
                1.
            };
        }
        Ok(Self {
            date1904,
            month: lo,
            day: scale.min - start(lo),
            major,
            minor,
        })
    }

    pub(super) fn at(self, origin: f64, count: f64, minor: bool) -> f64 {
        let unit = if minor { self.minor } else { self.major };
        if matches!(unit, Unit::Days) {
            return origin + count;
        }
        let delta = count * unit.months() as f64;
        if delta > 120000. {
            return f64::INFINITY;
        }
        let month = self.month + delta as i64;
        let start = month_start(month, self.date1904);
        let length = (month_start(month + 1, self.date1904) - start) as f64;
        start as f64
            + (self.day as i64 as f64).min(length - 1.)
            + self.day % 1.
            + delta % 1. * length
    }
}
