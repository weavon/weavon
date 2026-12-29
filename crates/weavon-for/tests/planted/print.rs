use weavon_for::CheckType as V;
use weavon_for::ExtensionCheck as X;
use weavon_for::{FileKind, Unit};

use super::{Plant, plant_each};
use crate::support::Value::{Flag, Name, Number};
use crate::support::{Doc, v, x};

pub(crate) fn ingram() -> Doc {
    Doc::new(&[
        (v(V::FileFormat), Name("PDF/X-1a:2001")),
        (v(V::FontEmbedding), Flag(true)),
        (x(X::TotalInkCoverage), Number(240.0, Unit::Percent)),
        (v(V::ColorSpace).in_file(FileKind::Document), Name("CMYK")),
        (x(X::SpotOrIccColor), Flag(false)),
        (x(X::BleedElements), Flag(true)),
        (x(X::BleedTrimEdges), Number(0.125, Unit::Inch)),
        (x(X::BleedBindEdge), Number(0.0, Unit::Inch)),
        (v(V::ResolutionDpi), Number(300.0, Unit::Dpi)),
        (x(X::PrinterMarks), Flag(false)),
        (v(V::FileSizeLimit), Number(1536.0, Unit::Megabytes)),
        (x(X::MarginAllSides), Number(0.5, Unit::Inch)),
        (x(X::LineArtResolution), Number(600.0, Unit::Dpi)),
        (x(X::PageSpreads), Flag(false)),
    ])
}

pub(crate) fn ingram_plants() -> Vec<Plant> {
    plant_each(
        "ingramspark",
        &ingram(),
        &[
            ("IS-01", v(V::FileFormat), Name("PDF 1.7")),
            ("IS-02", v(V::FontEmbedding), Flag(false)),
            (
                "IS-03",
                x(X::TotalInkCoverage),
                Number(241.0, Unit::Percent),
            ),
            (
                "IS-04",
                v(V::ColorSpace).in_file(FileKind::Document),
                Name("RGB"),
            ),
            ("IS-05", x(X::SpotOrIccColor), Flag(true)),
            ("IS-06", x(X::BleedTrimEdges), Number(0.115, Unit::Inch)),
            ("IS-07", x(X::BleedBindEdge), Number(0.01, Unit::Inch)),
            ("IS-08", v(V::ResolutionDpi), Number(299.0, Unit::Dpi)),
            ("IS-09", x(X::PrinterMarks), Flag(true)),
            (
                "IS-10",
                v(V::FileSizeLimit),
                Number(1536.1, Unit::Megabytes),
            ),
            ("IS-11", x(X::MarginAllSides), Number(0.49, Unit::Inch)),
            ("IS-12", x(X::LineArtResolution), Number(599.0, Unit::Dpi)),
            ("IS-13", x(X::PageSpreads), Flag(true)),
        ],
    )
}

pub(crate) fn kdp() -> Doc {
    Doc::new(&[
        (x(X::TrimWidth), Number(6.0, Unit::Inch)),
        (x(X::TrimHeight), Number(9.0, Unit::Inch)),
        (v(V::PageLimit), Number(300.0, Unit::Pages)),
        (x(X::MarginInside), Number(0.5, Unit::Inch)),
        (x(X::BleedElements), Flag(true)),
        (x(X::BleedTrimEdges), Number(0.125, Unit::Inch)),
        (x(X::MarginOutside), Number(0.375, Unit::Inch)),
        (x(X::Bookmarks), Flag(false)),
        (v(V::FontEmbedding), Flag(true)),
        (v(V::FontSize), Number(7.0, Unit::Point)),
        (v(V::ResolutionDpi), Number(300.0, Unit::Dpi)),
        (x(X::Transparency), Flag(false)),
        (v(V::FileProtection), Flag(false)),
        (x(X::PrinterMarks), Flag(false)),
        (x(X::Comments), Flag(false)),
        (x(X::HiddenContent), Flag(false)),
        (v(V::FileSizeLimit), Number(650.0, Unit::Megabytes)),
        (x(X::PageSpreads), Flag(false)),
    ])
}

pub(crate) fn kdp_plants() -> Vec<Plant> {
    let mut plants = plant_each(
        "kdp",
        &kdp(),
        &[
            ("KDP-01", x(X::TrimHeight), Number(10.0, Unit::Inch)),
            ("KDP-02", x(X::MarginInside), Number(0.49, Unit::Inch)),
            ("KDP-03", x(X::BleedTrimEdges), Number(0.115, Unit::Inch)),
            ("KDP-04", x(X::MarginOutside), Number(0.365, Unit::Inch)),
            ("KDP-05", x(X::Bookmarks), Flag(true)),
            ("KDP-06", v(V::FontEmbedding), Flag(false)),
            ("KDP-07", v(V::FontSize), Number(6.9, Unit::Point)),
            ("KDP-08", v(V::ResolutionDpi), Number(299.0, Unit::Dpi)),
            ("KDP-09", x(X::Transparency), Flag(true)),
            ("KDP-10", v(V::FileProtection), Flag(true)),
            ("KDP-11", x(X::PrinterMarks), Flag(true)),
            ("KDP-12", x(X::Comments), Flag(true)),
            ("KDP-13", x(X::HiddenContent), Flag(true)),
            (
                "KDP-14",
                v(V::FileSizeLimit),
                Number(650.1, Unit::Megabytes),
            ),
            ("KDP-15", x(X::PageSpreads), Flag(true)),
        ],
    );
    for (rule, width, height) in [
        ("KDP-16", 8.25, 6.0),
        ("KDP-17", 8.5, 11.0),
        ("KDP-18", 8.27, 11.69),
    ] {
        plants.push(Plant {
            destination: "kdp",
            rule,
            submission: kdp()
                .with(x(X::TrimWidth), Number(width, Unit::Inch))
                .with(x(X::TrimHeight), Number(height, Unit::Inch))
                .with(v(V::PageLimit), Number(828.0, Unit::Pages))
                .with(x(X::MarginInside), Number(0.875, Unit::Inch)),
        });
    }
    plants
}
