//! Clean-room syntax definitions for document, music, typesetting, and wiki markup languages:
//! ABC, ConTeXt, Jira, LilyPond, MediaWiki, Metafont, noweb, Texinfo, Textile.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn abc() -> Syntax {
    let lang = contexts! { Lang::new(super::ABC);
        "Normal", Normal {
            Re(r"%%[A-Za-z0-9_-]+") => Preprocessor, Stay, column(0);
            Char('%') => Comment, Push("Comment");
            Re(r"[A-Za-z]:") => Keyword, Stay, column(0);
            Char('"') => String, Push("String");
            Re(r"\|:|:\||::|\|\||\|\]|\[\||\|") => Operator;
            Re(r"[0-9]+(?:/[0-9]*)?|/[0-9]*") => DecVal;
            Re(r"[_^=]?[A-Ga-gzZxX][,']*") => Variable;
            AnyOf("()[]{}-<>~.!+") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn context_tex() -> Syntax {
    let lang = contexts! { Lang::new(super::CONTEXT);
        "Normal", Normal {
            use common::line_comment("%", "Comment");
            Str("$$") => SpecialString, Push("Display Math");
            Char('$') => SpecialString, Push("Inline Math");
            Re(r"\\(?:start|stop)[A-Za-z]+") => ControlFlow;
            Re(r"\\(?:setup|define|use|enable|disable)[A-Za-z]+") => Keyword;
            Re(r"\\[A-Za-z@]+|\\.") => Function;
            AnyOf("{}[]&~^_") => Operator;
        }
        "Display Math", SpecialString {
            Str("$$") => SpecialString, Pop(1);
            Re(r"\\[A-Za-z]+|\\.") => Keyword;
        }
        "Inline Math", SpecialString {
            Char('$') => SpecialString, Pop(1);
            Re(r"\\[A-Za-z]+|\\.") => Keyword;
            end Pop(1);
        }
    };
    common::line_comment_context(lang, "Comment").build()
}

pub(crate) fn jira() -> Syntax {
    contexts! { Lang::new(super::JIRA);
        "Normal", Normal {
            Re(r"h[1-6]\.") => Keyword, Stay, column(0);
            Str("bq.") => Keyword, Stay, column(0);
            Re(r"[#*+-]+ ") => Operator, Stay, column(0);
            Str("||") => Operator, Stay, column(0);
            Str("{{") => VerbatimString, Push("Mono");
            Re(r"\{[a-zA-Z][a-zA-Z0-9_-]*(?::[^}\n]*)?\}") => Preprocessor;
            Char('[') => SpecialString, Push("Link");
            AnyOf("*_+-^~|") => Operator;
        }
        "Mono", VerbatimString { Str("}}") => VerbatimString, Pop(1); end Pop(1); }
        "Link", SpecialString { Char(']') => SpecialString, Pop(1); end Pop(1); }
    }
    .build()
}

pub(crate) fn lilypond() -> Syntax {
    let lang = contexts! { Lang::new(super::LILYPOND)
        .weak_delims("\\-")
        .list("keywords", LILYPOND_KEYWORDS);
        "Normal", Normal {
            Str("%{") => Comment, Push("Block Comment");
            Char('%') => Comment, Push("Line Comment");
            Char('"') => String, Push("String");
            words "keywords" Keyword;
            Re(r"\\[A-Za-z][A-Za-z0-9_-]*") => Function;
            Re(r"##[tf]") => Constant;
            Re(r"#'?[A-Za-z0-9_-]+") => Preprocessor;
            Re(r"[0-9]+(?:\.[0-9]+)?") => DecVal;
            AnyOf("{}<>()[]|~^_=*:/\\") => Operator;
        }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("%}") => Comment, Pop(1);
            include "##Comments";
        }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn mediawiki() -> Syntax {
    contexts! { Lang::new(super::MEDIAWIKI);
        "Normal", Normal {
            Str("<!--") => Comment, Push("Comment");
            Re(r"={1,6}[^=\n]+={1,6}") => Keyword, Stay, column(0);
            Re(r"[*#:;]+") => Operator, Stay, column(0);
            Re(r"\{\||\|\-|\|\}|[!|]") => Operator, Stay, column(0);
            Str("{{{") => Variable, Push("Param");
            Str("{{") => Preprocessor, Push("Template");
            Str("[[") => SpecialString, Push("Link");
            Re(r"__[A-Z]+__") => Preprocessor;
            Re(r"</?[A-Za-z][A-Za-z0-9-]*[^>]*>") => Function;
            Re(r"'{2,5}") => Operator;
        }
        "Comment", Comment {
            Spaces => Comment;
            Str("-->") => Comment, Pop(1);
            include "##Comments";
        }
        "Param", Variable { Str("}}}") => Variable, Pop(1); }
        "Template", Preprocessor { Str("}}") => Preprocessor, Pop(1); Char('|') => Operator; }
        "Link", SpecialString { Str("]]") => SpecialString, Pop(1); Char('|') => Operator; }
    }
    .build()
}

pub(crate) fn metafont() -> Syntax {
    let lang = contexts! { Lang::new(super::METAFONT)
        .list("keywords", METAFONT_KEYWORDS)
        .list("types", "boolean numeric pair path pen picture string transform")
        .list("constants", "false nullpen nullpicture pencircle true");
        "Normal", Normal {
            use common::line_comment("%", "Comment");
            Char('"') => String, Push("String");
            words "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/=<>:;,()[]{}#&@.") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, None).build()
}

pub(crate) fn noweb() -> Syntax {
    let lang = contexts! { Lang::new(super::NOWEB);
        "Normal", Normal {
            Str("<<") => RegionMarker, Push("Chunk Header"), column(0);
            Char('%') => Comment, Push("Comment");
            Str("[[") => VerbatimString, Push("Inline Code");
            Re(r"\\[A-Za-z@]+") => Keyword;
        }
        "Chunk Header", RegionMarker {
            Str(">>=") => RegionMarker, PopPush(1, "Code Chunk");
            end Pop(1);
        }
        "Code Chunk", Normal {
            Char('@') => RegionMarker, Pop(1), column(0);
            Str("<<") => Variable, Push("Chunk Ref");
            Str("//") => Comment, Push("Line Comment");
            Str("/*") => Comment, Push("Block Comment");
            Char('"') => String, Push("String");
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
        "Chunk Ref", Variable { Str(">>") => Variable, Pop(1); end Pop(1); }
        "Inline Code", VerbatimString { Str("]]") => VerbatimString, Pop(1); end Pop(1); }
    };
    let lang = common::line_comment_context(lang, "Comment");
    let lang = common::slash_comment_contexts(lang);
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn texinfo() -> Syntax {
    let lang = contexts! { Lang::new(super::TEXINFO)
        .weak_delims("@")
        .list("keywords", TEXINFO_KEYWORDS);
        "Normal", Normal {
            Re(r"@c(?:omment)?(?=[ \t]|$)") => Comment, Push("Comment");
            Re(r"@[@{}.:*!]") => SpecialChar;
            words "keywords" Keyword;
            Re(r"@[A-Za-z][A-Za-z0-9-]*") => Function;
            AnyOf("{}") => Operator;
        }
    };
    common::line_comment_context(lang, "Comment").build()
}

pub(crate) fn textile() -> Syntax {
    contexts! { Lang::new(super::TEXTILE);
        "Normal", Normal {
            Re(r"(?:h[1-6]|p|bq|bc|pre|notextile|table|fn[0-9]+)\.{1,2}") => Keyword, Stay, column(0);
            Re(r"[*#]+ ") => Operator, Stay, column(0);
            Char('@') => VerbatimString, Push("Code");
            Re(r"</?[A-Za-z][A-Za-z0-9-]*[^>]*>") => Function;
            Re(r"\[[0-9]+\]") => DecVal;
            AnyOf("*_+-^~|!?") => Operator;
        }
        "Code", VerbatimString { Char('@') => VerbatimString, Pop(1); end Pop(1); }
    }
        .build()
}

const LILYPOND_KEYWORDS: &str = r"
    \absolute \addlyrics \alternative \bar \book \bookpart \chordmode \clef \context \drummode
    \figuremode \fixed \header \include \key \language \layout \lyricmode \lyricsto \markup
    \markuplist \midi \new \once \override \paper \partial \relative \repeat \revert \score
    \sequential \set \simultaneous \tempo \time \times \transpose \tuplet \tweak \unset \version
    \with
";

const METAFONT_KEYWORDS: &str = "
    addto also and atleast begingroup contour controls cull curl cycle def delimiters display
    doublepath else elseif end enddef endfor endgroup exitif exitunless expandafter expr fi for
    forever forsuffixes if input interim let message newinternal not or outer pickup primary
    primarydef save secondary secondarydef shipout show special step suffix tension tertiary
    tertiarydef text to until vardef withpen withweight
";

const TEXINFO_KEYWORDS: &str = "
    @anchor @appendix @author @bye @chapter @cindex @clear @code @command @contents @copying @deffn
    @defmac @defun @defvar @dfn @display @email @emph @end @enumerate @env @example @file @findex
    @format @heading @ifdocbook @ifhtml @ifinfo @ifnottex @iftex @ifxml @ignore @include
    @insertcopying @itemize @kbd @key @kindex @lisp @macro @menu @node @option @pindex @printindex
    @pxref @quotation @ref @samp @section @set @setfilename @settitle @strong @subheading
    @subsection @subsubsection @subtitle @table @tindex @title @titlepage @top @unnumbered @uref
    @url @value @var @verbatim @vindex @xref
";
