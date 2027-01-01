use super::*;

/// Compact classification of the hottest OOXML local element names, packed into
/// 7 bits of [`ElemData::attr_meta`] for O(1) integer dispatch without slice compares.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KnownTag {
    Other = 0,
    P,
    R,
    T,
    B,
    I,
    U,
    Br,
    Cr,
    Tr,
    Tc,
    Jc,
    PPr,
    RPr,
    Tbl,
    Tab,
    Ins,
    Del,
    Sdt,
    Ind,
    Sym,
    Ilvl,
    PBdr,
    Pict,
    TcPr,
    TrPr,
    PgSz,
    Body,
    NumPr,
    NumId,
    TblPr,
    Style,
    PgMar,
    PStyle,
    RStyle,
    RFonts,
    SectPr,
    MoveTo,
    Object,
    Strike,
    FldChar,
    DelText,
    Drawing,
    TblGrid,
    FramePr,
    DStrike,
    MoveFrom,
    SmartTag,
    Footnote,
    Endnote,
    Hyperlink,
    InstrText,
    FldSimple,
    CustomXml,
    SmallCaps,
    Caps,
    VertAlign,
    Highlight,
    SdtContent,
    SdtPr,
    BookmarkStart,
    CommentRangeStart,
    CommentRangeEnd,
    FootnoteReference,
    EndnoteReference,
    SoftHyphen,
    NoBreakHyphen,
    DelInstrText,
    OMath,
    OMathPara,
    AlternateContent,
    Choice,
    Fallback,
    Rtl,
}

const _: () = assert!(KnownTag::Rtl as u32 <= KNOWN_TAG_MASK);

const ALL_TAGS: [KnownTag; 74] = [
    KnownTag::Other,
    KnownTag::P,
    KnownTag::R,
    KnownTag::T,
    KnownTag::B,
    KnownTag::I,
    KnownTag::U,
    KnownTag::Br,
    KnownTag::Cr,
    KnownTag::Tr,
    KnownTag::Tc,
    KnownTag::Jc,
    KnownTag::PPr,
    KnownTag::RPr,
    KnownTag::Tbl,
    KnownTag::Tab,
    KnownTag::Ins,
    KnownTag::Del,
    KnownTag::Sdt,
    KnownTag::Ind,
    KnownTag::Sym,
    KnownTag::Ilvl,
    KnownTag::PBdr,
    KnownTag::Pict,
    KnownTag::TcPr,
    KnownTag::TrPr,
    KnownTag::PgSz,
    KnownTag::Body,
    KnownTag::NumPr,
    KnownTag::NumId,
    KnownTag::TblPr,
    KnownTag::Style,
    KnownTag::PgMar,
    KnownTag::PStyle,
    KnownTag::RStyle,
    KnownTag::RFonts,
    KnownTag::SectPr,
    KnownTag::MoveTo,
    KnownTag::Object,
    KnownTag::Strike,
    KnownTag::FldChar,
    KnownTag::DelText,
    KnownTag::Drawing,
    KnownTag::TblGrid,
    KnownTag::FramePr,
    KnownTag::DStrike,
    KnownTag::MoveFrom,
    KnownTag::SmartTag,
    KnownTag::Footnote,
    KnownTag::Endnote,
    KnownTag::Hyperlink,
    KnownTag::InstrText,
    KnownTag::FldSimple,
    KnownTag::CustomXml,
    KnownTag::SmallCaps,
    KnownTag::Caps,
    KnownTag::VertAlign,
    KnownTag::Highlight,
    KnownTag::SdtContent,
    KnownTag::SdtPr,
    KnownTag::BookmarkStart,
    KnownTag::CommentRangeStart,
    KnownTag::CommentRangeEnd,
    KnownTag::FootnoteReference,
    KnownTag::EndnoteReference,
    KnownTag::SoftHyphen,
    KnownTag::NoBreakHyphen,
    KnownTag::DelInstrText,
    KnownTag::OMath,
    KnownTag::OMathPara,
    KnownTag::AlternateContent,
    KnownTag::Choice,
    KnownTag::Fallback,
    KnownTag::Rtl,
];

impl KnownTag {
    #[inline]
    pub(super) fn from_bits(bits: u8) -> Self {
        ALL_TAGS
            .get(usize::from(bits))
            .copied()
            .unwrap_or(Self::Other)
    }
}

/// Fast length-bucketed lookup for hot OOXML local element names using inline
/// integer/byte compares so `opt-level = "z"` never emits out-of-line `bcmp` calls.
pub(super) fn classify_local_tag(bytes: &[u8]) -> KnownTag {
    match bytes.len() {
        1 => match bytes[0] {
            b'r' => KnownTag::R,
            b't' => KnownTag::T,
            b'p' => KnownTag::P,
            b'b' => KnownTag::B,
            b'i' => KnownTag::I,
            b'u' => KnownTag::U,
            _ => KnownTag::Other,
        },
        2 => match u16::from_ne_bytes([bytes[0], bytes[1]]) {
            x if x == u16::from_ne_bytes(*b"br") => KnownTag::Br,
            x if x == u16::from_ne_bytes(*b"cr") => KnownTag::Cr,
            x if x == u16::from_ne_bytes(*b"tr") => KnownTag::Tr,
            x if x == u16::from_ne_bytes(*b"tc") => KnownTag::Tc,
            x if x == u16::from_ne_bytes(*b"jc") => KnownTag::Jc,
            _ => KnownTag::Other,
        },
        3 => match (bytes[0], bytes[1], bytes[2]) {
            (b'r', b'P', b'r') => KnownTag::RPr,
            (b'r', b't', b'l') => KnownTag::Rtl,
            (b'p', b'P', b'r') => KnownTag::PPr,
            (b't', b'b', b'l') => KnownTag::Tbl,
            (b't', b'a', b'b') => KnownTag::Tab,
            (b'i', b'n', b's') => KnownTag::Ins,
            (b'd', b'e', b'l') => KnownTag::Del,
            (b's', b'd', b't') => KnownTag::Sdt,
            (b'i', b'n', b'd') => KnownTag::Ind,
            (b's', b'y', b'm') => KnownTag::Sym,
            _ => KnownTag::Other,
        },
        4 => match u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) {
            x if x == u32::from_ne_bytes(*b"ilvl") => KnownTag::Ilvl,
            x if x == u32::from_ne_bytes(*b"pBdr") => KnownTag::PBdr,
            x if x == u32::from_ne_bytes(*b"pict") => KnownTag::Pict,
            x if x == u32::from_ne_bytes(*b"tcPr") => KnownTag::TcPr,
            x if x == u32::from_ne_bytes(*b"trPr") => KnownTag::TrPr,
            x if x == u32::from_ne_bytes(*b"pgSz") => KnownTag::PgSz,
            x if x == u32::from_ne_bytes(*b"body") => KnownTag::Body,
            x if x == u32::from_ne_bytes(*b"caps") => KnownTag::Caps,
            _ => KnownTag::Other,
        },
        5 => {
            let head = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let tail = bytes[4];
            if head == u32::from_ne_bytes(*b"numP") && tail == b'r' {
                KnownTag::NumPr
            } else if head == u32::from_ne_bytes(*b"numI") && tail == b'd' {
                KnownTag::NumId
            } else if head == u32::from_ne_bytes(*b"oMat") && tail == b'h' {
                KnownTag::OMath
            } else if head == u32::from_ne_bytes(*b"tblP") && tail == b'r' {
                KnownTag::TblPr
            } else if head == u32::from_ne_bytes(*b"styl") && tail == b'e' {
                KnownTag::Style
            } else if head == u32::from_ne_bytes(*b"pgMa") && tail == b'r' {
                KnownTag::PgMar
            } else if head == u32::from_ne_bytes(*b"sdtP") && tail == b'r' {
                KnownTag::SdtPr
            } else {
                KnownTag::Other
            }
        }
        6 => {
            let head = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let tail = u16::from_ne_bytes([bytes[4], bytes[5]]);
            if tail == u16::from_ne_bytes(*b"le") {
                if head == u32::from_ne_bytes(*b"rSty") {
                    KnownTag::RStyle
                } else if head == u32::from_ne_bytes(*b"pSty") {
                    KnownTag::PStyle
                } else {
                    KnownTag::Other
                }
            } else if head == u32::from_ne_bytes(*b"rFon") && tail == u16::from_ne_bytes(*b"ts") {
                KnownTag::RFonts
            } else if head == u32::from_ne_bytes(*b"sect") && tail == u16::from_ne_bytes(*b"Pr") {
                KnownTag::SectPr
            } else if head == u32::from_ne_bytes(*b"move") && tail == u16::from_ne_bytes(*b"To") {
                KnownTag::MoveTo
            } else if head == u32::from_ne_bytes(*b"obje") && tail == u16::from_ne_bytes(*b"ct") {
                KnownTag::Object
            } else if head == u32::from_ne_bytes(*b"stri") && tail == u16::from_ne_bytes(*b"ke") {
                KnownTag::Strike
            } else if head == u32::from_ne_bytes(*b"Choi") && tail == u16::from_ne_bytes(*b"ce") {
                KnownTag::Choice
            } else {
                KnownTag::Other
            }
        }
        _ => classify_local_tag_long(bytes),
    }
}

#[inline(never)]
fn classify_local_tag_long(bytes: &[u8]) -> KnownTag {
    let Ok(name) = std::str::from_utf8(bytes) else {
        return KnownTag::Other;
    };
    weavon_ast::match_name! { name,
        "fldChar" => KnownTag::FldChar,
        "delText" => KnownTag::DelText,
        "drawing" => KnownTag::Drawing,
        "tblGrid" => KnownTag::TblGrid,
        "framePr" => KnownTag::FramePr,
        "dstrike" => KnownTag::DStrike,
        "endnote" => KnownTag::Endnote,
        "moveFrom" => KnownTag::MoveFrom,
        "smartTag" => KnownTag::SmartTag,
        "footnote" => KnownTag::Footnote,
        "Fallback" => KnownTag::Fallback,
        "hyperlink" => KnownTag::Hyperlink,
        "instrText" => KnownTag::InstrText,
        "fldSimple" => KnownTag::FldSimple,
        "oMathPara" => KnownTag::OMathPara,
        "customXml" => KnownTag::CustomXml,
        "smallCaps" => KnownTag::SmallCaps,
        "vertAlign" => KnownTag::VertAlign,
        "highlight" => KnownTag::Highlight,
        "sdtContent" => KnownTag::SdtContent,
        "softHyphen" => KnownTag::SoftHyphen,
        "delInstrText" => KnownTag::DelInstrText,
        "bookmarkStart" => KnownTag::BookmarkStart,
        "noBreakHyphen" => KnownTag::NoBreakHyphen,
        "commentRangeEnd" => KnownTag::CommentRangeEnd,
        "endnoteReference" => KnownTag::EndnoteReference,
        "AlternateContent" => KnownTag::AlternateContent,
        "commentRangeStart" => KnownTag::CommentRangeStart,
        "footnoteReference" => KnownTag::FootnoteReference,
        _ => KnownTag::Other,
    }
}
