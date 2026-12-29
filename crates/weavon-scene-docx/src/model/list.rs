//! Lists: their definitions, their instances and the marks of the items.

use std::collections::BTreeMap;

use super::props::{ParaProps, RunProps, names};
use crate::units::{ListLevel, SignedTwips};

/// The definition of a list (`w:abstractNum`): the format of each level.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListDef {
    /// The levels, from the outermost one. The writer uses the first nine.
    pub levels: Vec<LevelDef>,
}

/// One level of a list (`w:lvl`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelDef {
    /// The kind of number, or [`NumberFormat::Bullet`].
    pub format: NumberFormat,
    /// The first number.
    pub start: u32,
    /// The mark. `%1` is the number of the first level, `%2` of the second.
    pub text: String,
    /// What comes after the mark.
    pub suffix: Suffix,
    /// Each number in the mark is decimal (`w:isLgl`).
    pub legal: bool,
    /// The numbers of this level restart after an item of this level. `None`
    /// restarts after an item of each level above, as Word does.
    pub restart_after: Option<ListLevel>,
    /// The indents of the items.
    pub para: ParaProps,
    /// The format of the mark.
    pub run: RunProps,
}

names! {
    /// The kind of number of a list or of the page numbers (`ST_NumberFormat`).
    NumberFormat {
        /// 1, 2, 3.
        Decimal = "decimal",
        /// 01, 02, 03.
        DecimalZero = "decimalZero",
        /// i, ii, iii.
        LowerRoman = "lowerRoman",
        /// I, II, III.
        UpperRoman = "upperRoman",
        /// a, b, c.
        LowerLetter = "lowerLetter",
        /// A, B, C.
        UpperLetter = "upperLetter",
        /// 1st, 2nd, 3rd.
        Ordinal = "ordinal",
        /// One, Two, Three.
        CardinalText = "cardinalText",
        /// First, Second, Third.
        OrdinalText = "ordinalText",
        /// Chinese numbers.
        ChineseCounting = "chineseCounting",
        /// Japanese numbers.
        JapaneseCounting = "japaneseCounting",
        /// Korean numbers.
        KoreanCounting = "koreanCounting",
        /// Numbers in a circle.
        DecimalCircle = "decimalEnclosedCircle",
        /// Arabic letters.
        ArabicAlpha = "arabicAlpha",
        /// Hebrew letters.
        Hebrew = "hebrew1",
        /// Thai numbers.
        ThaiNumbers = "thaiNumbers",
        /// Hindi numbers.
        HindiNumbers = "hindiNumbers",
        /// A bullet: the text of the level is the mark.
        Bullet = "bullet",
        /// No number.
        None = "none",
    }
}

names! {
    /// What comes after the mark of a list item (`w:suff`).
    Suffix {
        /// A tab.
        Tab = "tab",
        /// A space.
        Space = "space",
        /// Nothing.
        Nothing = "nothing",
    }
}

/// The step between two list levels, half an inch.
const STEP: i32 = 720;
/// The hanging indent of a mark, a quarter of an inch.
const HANG: i32 = -360;

impl LevelDef {
    /// A level with the usual indent of its depth.
    pub fn new(level: ListLevel, format: NumberFormat, text: impl Into<String>) -> Self {
        Self {
            format,
            start: 1,
            text: text.into(),
            suffix: Suffix::Tab,
            legal: false,
            restart_after: None,
            para: ParaProps {
                indent_start: Some(SignedTwips::new(STEP * (i32::from(level.get()) + 1))),
                indent_first: Some(SignedTwips::new(HANG)),
                ..ParaProps::default()
            },
            run: RunProps::default(),
        }
    }
}

impl ListDef {
    /// A bullet list. The bullets are in the fonts of the text, so the file
    /// needs no symbol font.
    pub fn bullets() -> Self {
        let level = |level: ListLevel| {
            let mark = match level.get() % 3 {
                0 => "\u{2022}",
                1 => "\u{25E6}",
                _ => "\u{25AA}",
            };
            LevelDef::new(level, NumberFormat::Bullet, mark)
        };
        Self {
            levels: ListLevel::all().map(level).collect(),
        }
    }

    /// A numbered list. `before` and `after` go around each number, for example
    /// `(` and `)`.
    pub fn numbered(format: NumberFormat, before: &str, after: &str) -> Self {
        let level = |level: ListLevel| {
            let number = level.get() + 1;
            LevelDef::new(level, format, format!("{before}%{number}{after}"))
        };
        Self {
            levels: ListLevel::all().map(level).collect(),
        }
    }
}

/// The index of a list in [`SceneDoc::lists`](crate::SceneDoc::lists).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ListIx(pub u32);

/// A list of the document (`w:num`). Two lists can share a definition, and
/// each one counts its own items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    /// The index of the definition in
    /// [`SceneDoc::list_defs`](crate::SceneDoc::list_defs).
    pub def: u32,
    /// The first number of a level, where it is not that of the definition.
    pub starts: BTreeMap<ListLevel, u32>,
}

/// A list and a level of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListRef {
    /// The list.
    pub list: ListIx,
    /// The level.
    pub level: ListLevel,
}
