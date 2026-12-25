//! Bloom filter of known LaTeX control words.

const KNOWN_WORDS: &[&str] = &[
    "begin",
    "end",
    "textcolor",
    "colorbox",
    "write",
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "subparagraph",
    "item",
    "rule",
    "title",
    "author",
    "institute",
    "date",
    "subtitle",
    "address",
    "dedication",
    "extratitle",
    "lowertitleback",
    "publishers",
    "subject",
    "titlehead",
    "uppertitleback",
    "maketitle",
    "centerline",
    "caption",
    "documentclass",
    "bibliography",
    "addbibresource",
    "bibliographystyle",
    "usepackage",
    "listoffigures",
    "listoftables",
    "newtheorem",
    "theoremstyle",
    "addtocounter",
    "graphicspath",
    "setmainlanguage",
    "setdefaultlanguage",
    "lstinputlisting",
    "raggedright",
    "parbox",
    "include",
    "ExplSyntaxOn",
    "ExplSyntaxOff",
    "DeclareTitlecaseExclusions",
    "blockquote",
    "blockcquote",
    "foreignblockquote",
    "minisec",
    "endinput",
    "subfile",
    "epigraph",
    "newcolumntype",
    "newtcolorbox",
    "renewtcolorbox",
    "titleformat",
    "and",
    // definitions / xparse
    "newcommand",
    "renewcommand",
    "providecommand",
    "algnewcommand",
    "algrenewcommand",
    "DeclareRobustCommand",
    "def",
    "gdef",
    "edef",
    "xdef",
    "global",
    "let",
    "newenvironment",
    "renewenvironment",
    "provideenvironment",
    "DeclareMathOperator",
    "NewDocumentCommand",
    "RenewDocumentCommand",
    "ProvideDocumentCommand",
    "DeclareDocumentCommand",
    "NewDocumentEnvironment",
    "RenewDocumentEnvironment",
    "ProvideDocumentEnvironment",
    "DeclareDocumentEnvironment",
    "NewExpandableDocumentCommand",
    "RenewExpandableDocumentCommand",
    "ProvideExpandableDocumentCommand",
    "DeclareExpandableDocumentCommand",
    "NewCommandCopy",
    "RenewCommandCopy",
    "DeclareCommandCopy",
    "NewEnvironmentCopy",
    "RenewEnvironmentCopy",
    "DeclareEnvironmentCopy",
    // command()
    "emph",
    "textit",
    "textsl",
    "textbf",
    "underline",
    "uline",
    "ul",
    "sout",
    "st",
    "textsc",
    "textsuperscript",
    "textsubscript",
    "textsf",
    "textrm",
    "em",
    "it",
    "itshape",
    "sl",
    "slshape",
    "bf",
    "bfseries",
    "scshape",
    "small",
    "footnotesize",
    "large",
    "Large",
    "tiny",
    "scriptsize",
    "normalsize",
    "huge",
    "LARGE",
    "Huge",
    "rm",
    "hfill",
    "vfill",
    "tt",
    "ttfamily",
    "textup",
    "textmd",
    "textnormal",
    "vbox",
    "texttt",
    "mbox",
    "hbox",
    "LaTeX",
    "TeX",
    "ldots",
    "dots",
    "vdots",
    "newline",
    "NeedsTeXFormat",
    "nohyphens",
    "textnhtt",
    "nhttfamily",
    "url",
    "nolinkurl",
    "path",
    "hyperlink",
    "hypertarget",
    "hyperref",
    "href",
    "label",
    "ref",
    "vref",
    "eqref",
    "autoref",
    "cref",
    "Cref",
    "includegraphics",
    "alert",
    "hl",
    "lettrine",
    "passthrough",
    "pandocbounded",
    "faCheck",
    "faClose",
    "faTimes",
    "faRemove",
    "footnote",
    "thanks",
    "enquote",
    "foreignquote",
    "hyphenquote",
    "foreignlanguage",
    "RL",
    "LR",
    "MakeUppercase",
    "uppercase",
    "MakeLowercase",
    "lowercase",
    "MakeTitlecase",
    "NoCaseChange",
    "SI",
    "qty",
    "qtylist",
    "qtyrange",
    "si",
    "unit",
    "num",
    "ang",
    "SIlist",
    "SIrange",
    "numlist",
    "numrange",
    "ensuremath",
    // caption_term
    "figurename",
    "tablename",
    "contentsname",
    "refname",
    "abstractname",
    "proofname",
    "lstlistingname",
    "bibname",
    "chaptername",
    "partname",
    "listfigurename",
    "listtablename",
    "indexname",
    "prefacename",
    "pagename",
    "seename",
    "glossaryname",
    "enclname",
    "ccname",
    "headtoname",
    // language_command
    "textfrench",
    "textgerman",
    "textngerman",
    "textswissgerman",
    "textnswissgerman",
    "textitalian",
    "textenglish",
    "textspanish",
    // acronym_form
    "gls",
    "Gls",
    "ac",
    "glspl",
    "Glspl",
    "acp",
    "glsdesc",
    "Glsdesc",
    "acrlong",
    "Acrlong",
    "acrfull",
    "Acrfull",
    "acrshort",
    "Acrshort",
    // other_inline_command
    "centering",
    "noindent",
    "newpage",
    "clearpage",
    "pagebreak",
    "csname",
    "footnotemark",
    "footnotetext",
    "pandocfootnotemark",
    "pandocfootnotetext",
    "c",
    "v",
    "u",
    "H",
    "r",
    "k",
    "d",
    "b",
    "t",
    "verb",
    "lstinline",
    "mintinline",
    "hskip",
    "vskip",
    "kern",
    "font",
    "resizebox",
    "scalebox",
    "rotatebox",
    "adjustbox",
    "input",
    "today",
    "nocite",
    "texorpdfstring",
    "char",
    "ifdim",
    "footcite",
    // letter_symbol
    "ss",
    "o",
    "O",
    "ae",
    "AE",
    "oe",
    "OE",
    "aa",
    "AA",
    "l",
    "L",
    "i",
    "j",
    "textbackslash",
    "copyright",
    "textcopyright",
    "textregistered",
    "textdegree",
    "textasciitilde",
    "textasciicircum",
    "textquotesingle",
    "textless",
    "textgreater",
    "textquoteleft",
    "textquoteright",
    "textquotedblleft",
    "textquotedblright",
    "guillemotleft",
    "guillemotright",
    "S",
    "P",
    "pounds",
    "euro",
    "hyp",
    "bshyp",
    "fshyp",
    "dothyp",
    "colonhyp",
    "textbullet",
    "bar",
    "slash",
    "sep",
    // citation_mode / multi_citation_mode
    "cite",
    "citep",
    "citealp",
    "citetext",
    "parencite",
    "autocite",
    "Cite",
    "Parencite",
    "Autocite",
    "citet",
    "citealt",
    "textcite",
    "Textcite",
    "Citet",
    "Citep",
    "citeauthor",
    "citeyear",
    "citeyearpar",
    "cites",
    "Cites",
    "parencites",
    "Parencites",
    "autocites",
    "Autocites",
    "supercites",
    "footcites",
    "textcites",
    "Textcites",
    "pageref",
];

/// The hash reads only the start of a word, because a word in the input has no
/// length limit.
#[inline(always)]
const fn fnv1a_64(bytes: &[u8]) -> u64 {
    let len = if bytes.len() < 64 { bytes.len() } else { 64 };
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut i = 0;
    while i < len {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

const KNOWN_WORD_FILTER: [u64; 32] = {
    let mut bits = [0u64; 32];
    let mut i = 0;
    while i < KNOWN_WORDS.len() {
        let h = fnv1a_64(KNOWN_WORDS[i].as_bytes());
        let b1 = (h as usize) & 2047;
        let b2 = ((h >> 11) as usize) & 2047;
        bits[b1 >> 6] |= 1u64 << (b1 & 63);
        bits[b2 >> 6] |= 1u64 << (b2 & 63);
        i += 1;
    }
    bits
};

/// Fast conservative Bloom filter over every control word that has special
/// handling in inline, block, definition, or argument-grammar dispatch.
/// Returning `false` guarantees the command goes straight to `unknown_inline`.
#[inline(always)]
pub fn is_maybe_known_word(bytes: &[u8]) -> bool {
    is_maybe_known_word_for(bytes, true)
}

/// Like [`is_maybe_known_word`], scoped to whether native polyglossia/babel
/// `text<language>` commands are active.
#[inline(always)]
pub fn is_maybe_known_word_for(bytes: &[u8], native_features: bool) -> bool {
    if native_features && bytes.len() > 4 && bytes.starts_with(b"text") && bytes != b"textbar" {
        return true;
    }
    let h = fnv1a_64(bytes);
    let b1 = (h as usize) & 2047;
    let b2 = ((h >> 11) as usize) & 2047;
    (KNOWN_WORD_FILTER[b1 >> 6] & (1u64 << (b1 & 63))) != 0
        && (KNOWN_WORD_FILTER[b2 >> 6] & (1u64 << (b2 & 63))) != 0
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn known_word_filter_has_no_false_negatives() {
        for &word in KNOWN_WORDS {
            assert!(
                is_maybe_known_word(word.as_bytes()),
                "known word {word:?} missed Bloom filter"
            );
            assert!(
                is_maybe_known_word_for(word.as_bytes(), false),
                "known word {word:?} missed non-native Bloom filter"
            );
        }
        assert!(!is_maybe_known_word_for(b"textbar", false));
        assert!(!is_maybe_known_word_for(b"textbar", true));
        assert!(!is_maybe_known_word_for(b"tightlist", false));
        assert!(!is_maybe_known_word_for(b"NormalTok", false));
    }

    #[test]
    fn each_sectioning_name_is_a_known_word() {
        for (name, _) in crate::parse::SectionUnit::NAMES {
            assert!(
                KNOWN_WORDS.contains(&name),
                "{name:?} is not in KNOWN_WORDS"
            );
        }
    }
}
