use crate::date::CivilDate;
use crate::json::{Fields, Json};
use crate::names::{NonEmptyText, wire_enum};

wire_enum! {
    /// How the numbers of a period were prepared.
    pub enum PeriodBasis {
        /// As first reported.
        AsReported => "as_reported",
        /// Restated in a later report.
        Restated => "restated",
        /// Pro forma.
        ProForma => "pro_forma",
        /// Preliminary.
        Preliminary => "preliminary",
        /// Revised.
        Revised => "revised",
        /// Seasonally adjusted.
        SeasonallyAdjusted => "seasonally_adjusted",
        /// Not seasonally adjusted.
        NotSeasonallyAdjusted => "not_seasonally_adjusted",
    }
}

/// The time that a quantity is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Period {
    span: Span,
    basis: Option<PeriodBasis>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Span {
    Unspecified,
    Instant {
        date: CivilDate,
        label: Option<NonEmptyText>,
    },
    Interval {
        start: CivilDate,
        end: CivilDate,
        label: Option<NonEmptyText>,
    },
    Named {
        label: NonEmptyText,
        year: Option<u16>,
        quarter: Option<u8>,
        month: Option<u8>,
    },
}

impl Period {
    /// A period that the document does not state.
    pub const UNSPECIFIED: Self = Period {
        span: Span::Unspecified,
        basis: None,
    };

    /// Returns the one day `date`.
    pub const fn instant(date: CivilDate, label: Option<NonEmptyText>) -> Self {
        Period {
            span: Span::Instant { date, label },
            basis: None,
        }
    }

    /// Returns the days from `start` to `end`, or `None` when `end` is before
    /// `start`.
    pub fn interval(start: CivilDate, end: CivilDate, label: Option<NonEmptyText>) -> Option<Self> {
        (start <= end).then_some(Period {
            span: Span::Interval { start, end, label },
            basis: None,
        })
    }

    /// Returns the period that the document calls `label`, or `None` when the
    /// year is not from 1800 to 2200 or the quarter or month does not exist.
    pub fn named(
        label: NonEmptyText,
        year: Option<u16>,
        quarter: Option<u8>,
        month: Option<u8>,
    ) -> Option<Self> {
        let valid = year.is_none_or(|year| (1800..=2200).contains(&year))
            && quarter.is_none_or(|quarter| (1..=4).contains(&quarter))
            && month.is_none_or(|month| (1..=12).contains(&month));
        valid.then_some(Period {
            span: Span::Named {
                label,
                year,
                quarter,
                month,
            },
            basis: None,
        })
    }

    /// Sets how the numbers were prepared.
    #[must_use]
    pub const fn with_basis(mut self, basis: PeriodBasis) -> Self {
        self.basis = Some(basis);
        self
    }

    /// Returns how the numbers were prepared.
    pub const fn basis(&self) -> Option<PeriodBasis> {
        self.basis
    }

    pub(super) fn is_stated(&self) -> bool {
        self.span != Span::Unspecified
    }

    pub(super) fn is_stated_and_differs_from(&self, other: &Self) -> bool {
        self.is_stated() && other.is_stated() && self.span != other.span
    }

    pub(super) fn json(&self) -> Json {
        let kind = |kind: &str| Fields::default().with("kind", Json::text(kind));
        let label = |label: &Option<NonEmptyText>| label.as_ref().map(Json::text);
        let fields = match &self.span {
            Span::Unspecified => kind("unspecified"),
            Span::Instant { date, label: name } => kind("instant")
                .with("date", Json::text(date))
                .with_some("label", label(name)),
            Span::Interval {
                start,
                end,
                label: name,
            } => kind("interval")
                .with("start", Json::text(start))
                .with("end", Json::text(end))
                .with_some("label", label(name)),
            Span::Named {
                label,
                year,
                quarter,
                month,
            } => kind("named")
                .with("label", Json::text(label))
                .with_some("year", year.map(|year| Json::Integer(year.into())))
                .with_some(
                    "quarter",
                    quarter.map(|quarter| Json::Integer(quarter.into())),
                )
                .with_some("month", month.map(|month| Json::Integer(month.into()))),
        };
        fields
            .with_some("basis", self.basis.map(Json::text))
            .object()
    }
}
