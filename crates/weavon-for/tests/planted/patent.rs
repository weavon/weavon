use weavon_for::CheckType as V;
use weavon_for::Element;
use weavon_for::ExtensionCheck as X;
use weavon_for::Unit;

use super::{Plant, plant_each};
use crate::support::Value::{Flag, Name, Number};
use crate::support::{Doc, v, x};

pub(crate) fn uspto() -> Doc {
    Doc::new(&[
        (v(V::PageWidth), Number(8.5, Unit::Inch)),
        (v(V::PageHeight), Number(11.0, Unit::Inch)),
        (v(V::MarginTop), Number(20.0, Unit::Millimeter)),
        (v(V::MarginLeft), Number(25.0, Unit::Millimeter)),
        (v(V::MarginRight), Number(2.0 / 2.54, Unit::Inch)),
        (v(V::MarginBottom), Number(20.0, Unit::Millimeter)),
        (v(V::FontFamily), Name("Times New Roman")),
        (v(V::LineSpacing), Name("one_and_half")),
        (x(X::Comments), Flag(false)),
        (x(X::TrackedChanges), Flag(false)),
        (x(X::ContentControls), Flag(false)),
        (x(X::CustomXml), Flag(false)),
        (x(X::FieldCodes), Name("PAGE")),
        (x(X::LocalHyperlinks), Flag(false)),
        (x(X::DuplicateParts), Flag(false)),
        (x(X::HiddenContent), Flag(false)),
        (x(X::Bookmarks), Flag(false)),
        (
            v(V::WordLimit).on(Element::Abstract),
            Number(150.0, Unit::Words),
        ),
        (x(X::ParagraphCount), Number(1.0, Unit::Count)),
        (v(V::ColumnCount), Number(1.0, Unit::Count)),
        (v(V::PageNumbers), Flag(true)),
        (
            v(V::CharLimit).on(Element::Title),
            Number(500.0, Unit::Count),
        ),
        (v(V::FontSize), Number(6.0, Unit::Point)),
        (v(V::FileFormat), Name("DOCX")),
    ])
}

pub(crate) fn uspto_plants() -> Vec<Plant> {
    plant_each(
        "uspto-docx",
        &uspto(),
        &[
            ("USPTO-01", v(V::PageHeight), Number(14.0, Unit::Inch)),
            ("USPTO-02", v(V::MarginTop), Number(19.5, Unit::Millimeter)),
            ("USPTO-03", v(V::MarginLeft), Number(24.5, Unit::Millimeter)),
            (
                "USPTO-04",
                v(V::MarginRight),
                Number(19.5, Unit::Millimeter),
            ),
            (
                "USPTO-05",
                v(V::MarginBottom),
                Number(19.5, Unit::Millimeter),
            ),
            ("USPTO-06", v(V::FontFamily), Name("Consolas")),
            ("USPTO-07", v(V::LineSpacing), Name("single")),
            ("USPTO-08", x(X::Comments), Flag(true)),
            ("USPTO-09", x(X::TrackedChanges), Flag(true)),
            ("USPTO-10", x(X::ContentControls), Flag(true)),
            ("USPTO-11", x(X::CustomXml), Flag(true)),
            ("USPTO-12", x(X::FieldCodes), Name("MERGEFIELD")),
            ("USPTO-13", x(X::LocalHyperlinks), Flag(true)),
            ("USPTO-14", x(X::DuplicateParts), Flag(true)),
            ("USPTO-15", x(X::HiddenContent), Flag(true)),
            ("USPTO-16", x(X::Bookmarks), Flag(true)),
            (
                "USPTO-17",
                v(V::WordLimit).on(Element::Abstract),
                Number(151.0, Unit::Words),
            ),
            ("USPTO-18", x(X::ParagraphCount), Number(2.0, Unit::Count)),
            ("USPTO-19", v(V::ColumnCount), Number(2.0, Unit::Count)),
            ("USPTO-20", v(V::PageNumbers), Flag(false)),
            (
                "USPTO-21",
                v(V::CharLimit).on(Element::Title),
                Number(501.0, Unit::Count),
            ),
            ("USPTO-22", v(V::FontSize), Number(5.9, Unit::Point)),
            ("USPTO-23", v(V::FileFormat), Name("PDF")),
        ],
    )
}
