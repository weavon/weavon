#![forbid(unsafe_code)]

mod exact;
pub use exact::{SignTest, paired_sign_95, ratio, rounded};
use std::collections::{BTreeMap, BTreeSet};
pub use weavon_base::{
    BudgetError, Fuel,
    hash::{Digest32, Sha256},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Invalid,
    Alias,
    MissingEvidence,
    Ambiguous,
    Readback,
    Cycle(Vec<String>),
    SharedRoot(String),
    Unrepresentable,
    Formula(String),
    Package(weavon_opc_kernel::Error),
    Reanalyze,
    Indeterminate,
    ReadOnly,
    StaleCachedValue {
        node_id: String,
        cached: Option<String>,
        computed: String,
    },
}
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<weavon_opc_kernel::Error> for Error {
    fn from(e: weavon_opc_kernel::Error) -> Self {
        match e {
            weavon_opc_kernel::Error::Budget(b) => Self::Budget(b),
            _ => Self::Package(e),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub fn budget() -> Fuel {
    Fuel::new(536_870_912, 800_000_000, 96)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tie {
    HalfEven,
    HalfAwayFromZero,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Flat,
}
impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Flat => "flat",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Number(i128),
    Test(SignTest),
    Claim {
        text: String,
        direction: Direction,
        claims_significance: bool,
    },
    Citation {
        text: String,
        edition: Digest32,
        support: Digest32,
    },
    Unavailable,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    XlsxCell,
    WorkbookImport,
    Formula(String),
    DocxTableCell,
    PptxChartPoint { series: u32, point: u32 },
    TexMacroOrValue,
    PdfExtractedValue,
    IxbrlFact,
    StatisticalAssertion,
    DocxProseClaim,
    Citation,
}
impl Kind {
    pub fn root(&self) -> bool {
        matches!(self, Self::XlsxCell | Self::IxbrlFact)
    }
    pub fn numeric(&self) -> bool {
        !matches!(
            self,
            Self::StatisticalAssertion | Self::DocxProseClaim | Self::Citation
        )
    }
    pub fn wire(&self) -> &'static str {
        match self {
            Self::XlsxCell => "source_cell",
            Self::IxbrlFact => "ixbrl_fact",
            Self::Formula(_) => "formula",
            Self::PptxChartPoint { .. } => "chart_datum",
            Self::StatisticalAssertion => "statistical_assertion",
            Self::DocxProseClaim => "prose_claim",
            Self::Citation => "citation",
            _ => "table_cell",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub locator: String,
    pub kind: Kind,
    pub unit_id: String,
    pub scale: i8,
}
impl Site {
    pub fn file(&self) -> &str {
        self.locator.split_once('#').map_or("", |p| p.0)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub site: Site,
    pub value: Value,
}
pub type Nodes = BTreeMap<String, Node>;
pub type Derivations = BTreeSet<(String, String)>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub raw_text: BTreeMap<String, String>,
    pub nodes: Nodes,
    pub derivations: Derivations,
    pub uncached_formulas: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Sum,
    Difference,
    Ratio,
    Unsupported,
    Copy,
    Plot,
    Rounded {
        precision: u8,
        display_scale_pow10: i8,
        tie_rule: Tie,
    },
    SignTest,
    Describes,
    Cites,
}
impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Difference => "difference",
            Self::Ratio => "ratio",
            Self::Unsupported => "unsupported",
            Self::Copy => "copy",
            Self::Plot => "plot",
            Self::Rounded { .. } => "rounded",
            Self::SignTest => "sign_test",
            Self::Describes => "describes",
            Self::Cites => "cites",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authority {
    Formula,
    Confirmed { reviewer: String },
    History(Box<History>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub target: String,
    pub inputs: Vec<String>,
    pub rule: Rule,
    pub authority: Authority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Alert {
    CitationReview,
    DirectionFlip,
    InsufficientSample,
    ProseMismatch,
    SignificanceFlip,
    SignificanceMismatch,
    StaleWorkbookCache,
    TextReview,
    UnsupportedFormula,
    UpstreamBlocked,
}
impl Alert {
    pub fn name(self) -> &'static str {
        match self {
            Self::CitationReview => "citation_review",
            Self::DirectionFlip => "direction_flip",
            Self::InsufficientSample => "insufficient_sample",
            Self::ProseMismatch => "prose_mismatch",
            Self::SignificanceFlip => "significance_flip",
            Self::SignificanceMismatch => "significance_mismatch",
            Self::StaleWorkbookCache => "stale_workbook_cache",
            Self::TextReview => "text_review",
            Self::UnsupportedFormula => "unsupported_formula",
            Self::UpstreamBlocked => "upstream_blocked",
        }
    }
    pub fn reviewable(self) -> bool {
        matches!(
            self,
            Self::CitationReview | Self::DirectionFlip | Self::SignificanceFlip | Self::TextReview
        )
    }
}
pub type Alerts = BTreeSet<(String, Alert)>;

mod calc;
mod fold;
mod graph;
mod history;
mod inverse;
pub use graph::{Evaluation, evaluate};
pub use history::History;
mod store;
mod wire;
pub use store::*;
mod bind;
mod publish;
pub use publish::*;
mod native;
mod number;
mod office;
mod pdf;
pub use native::{Host, Native, display};
pub use number::coefficient;
pub use office::pptx_private_texts;
pub use wire::CHECKER_VERSION;
