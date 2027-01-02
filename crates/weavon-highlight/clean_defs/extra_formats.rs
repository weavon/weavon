//! Clean-room syntax definitions for structured data, config, man-page, and RTF formats:
//! ASN.1, Debian Control, desktop, mandoc, Roff, RTF, xorg.conf.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn asn1() -> Syntax {
    let lang = contexts! { Lang::new(super::ASN1)
        .weak_delims("-")
        .list("keywords", ASN1_KEYWORDS)
        .list("types", ASN1_TYPES)
        .list("constants", "FALSE TRUE");
        "Normal", Normal {
            use common::line_comment("--", "Line Comment");
            Str("/*") => Comment, Push("Block Comment");
            Char('"') => String, Push("String");
            Re(r"'[0-9A-Fa-f \t]*'[HhBb]") => BaseN;
            Str("::=") => Operator;
            words "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("{}()[].,|;:") => Operator;
        }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    common::quoted(lang, "String", '"', String, Some(("\"\"", SpecialChar))).build()
}

pub(crate) fn debian_control() -> Syntax {
    let lang = contexts! { Lang::new(super::DEBIAN_CONTROL);
        "Normal", Normal {
            Char('#') => Comment, Push("Comment"), column(0);
            Re(r"[A-Za-z0-9][A-Za-z0-9_-]*:") => Keyword, Stay, column(0);
            Re(r"\$\{[A-Za-z0-9:_-]+\}") => Variable;
            Re(r"<<|<=|>=|>>|=") => Operator;
            Re(r"<[^>\n]+>") => SpecialString;
            Re(r"[0-9][0-9.]*") => DecVal;
        }
    };
    common::line_comment_context(lang, "Comment").build()
}

pub(crate) fn desktop() -> Syntax {
    let lang = contexts! { Lang::new(super::DESKTOP)
        .list("keys", DESKTOP_KEYS)
        .list("constants", "Application Directory Link false true");
        "Normal", Normal {
            Char('#') => Comment, Push("Comment"), first_non_space;
            Re(r"\[[^\]\n]+\]") => RegionMarker, Stay, first_non_space;
            words "keys" Keyword;
            Re(r"\[[A-Za-z0-9_.@-]+\]") => Attribute;
            Char('=') => Operator, Push("Value");
            Ident => DataType;
        }
        "Value", String {
            words "constants" Constant;
            Re(r"%[fFuUdDnNickvm%]") => SpecialChar;
            Char(';') => Operator;
            end Pop(1);
        }
    };
    common::line_comment_context(lang, "Comment").build()
}

pub(crate) fn mandoc() -> Syntax {
    let lang = contexts! { Lang::new(super::MANDOC)
        .list("macros", MANDOC_MACROS);
        "Normal", Normal {
            Re(r#"[.'][ \t]*\\""#) => Comment, Push("Comment"), column(0);
            Str("\\#") => Comment, Push("Comment");
            Re(r"[.'][ \t]*") => Operator, Push("Macro Line"), column(0);
            Re(r"\\(?:f[A-Za-z]|f\[[^\]]*\]|\*\[[^\]]*\]|\(..|.)") => SpecialChar;
        }
        "Macro Line", Normal {
            Str("\\\"") => Comment, PopPush(1, "Comment");
            Char('"') => String, Push("String");
            words "macros" Keyword;
            Re(r"\\(?:f[A-Za-z]|f\[[^\]]*\]|\*\[[^\]]*\]|\(..|.)") => SpecialChar;
            Re(r"-[A-Za-z0-9]+") => Attribute;
            end Pop(1);
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn roff() -> Syntax {
    let lang = contexts! { Lang::new(super::ROFF)
        .list("requests", ROFF_REQUESTS);
        "Normal", Normal {
            Re(r#"[.'][ \t]*\\""#) => Comment, Push("Comment"), column(0);
            Str("\\#") => Comment, Push("Comment");
            Re(r"[.'][ \t]*") => Operator, Push("Request"), column(0);
            Re(r"\\(?:f[A-Za-z]|f\[[^\]]*\]|\*\[[^\]]*\]|n\[[^\]]*\]|\[[^\]]*\]|\(..|.)") => SpecialChar;
        }
        "Request", Normal {
            Str("\\\"") => Comment, PopPush(1, "Comment");
            Char('"') => String, Push("String");
            words "requests" Keyword;
            Re(r"[+-]?[0-9]+(?:\.[0-9]+)?[icpPvmun]?") => DecVal;
            Re(r"\\(?:f[A-Za-z]|f\[[^\]]*\]|\*\[[^\]]*\]|n\[[^\]]*\]|\[[^\]]*\]|\(..|.)") => SpecialChar;
            end Pop(1);
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn rtf() -> Syntax {
    contexts! { Lang::new(super::RTF);
        "Normal", Normal {
            Re(r"\\'[0-9A-Fa-f]{2}") => SpecialChar;
            Str("\\*") => Preprocessor;
            Re(r"\\[a-zA-Z]+(?:-?[0-9]+)?") => Keyword;
            Re(r"\\.") => SpecialChar;
            AnyOf("{}") => Operator;
        }
    }
    .build()
}

pub(crate) fn xorg() -> Syntax {
    let lang = contexts! { Lang::new(super::XORG)
        .list("sections", "endsection endsubsection section subsection")
        .list("keywords", XORG_KEYWORDS)
        .list("constants", "false no off on true yes");
        "Normal", Normal {
            use common::hash_comment;
            Char('"') => String, Push("String");
            words_i "sections" RegionMarker, "keywords" Keyword, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
        }
    };
    let lang = common::hash_comment_context(lang);
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

const ASN1_KEYWORDS: &str = "
    ABSENT ALL APPLICATION AUTOMATIC BEGIN BY CHOICE CLASS COMPONENT COMPONENTS CONSTRAINED
    CONTAINING DEFAULT DEFINED DEFINITIONS ENCODED END EXCEPT EXPLICIT EXPORTS EXTENSIBILITY FROM
    IDENTIFIED IMPLICIT IMPLIED IMPORTS INCLUDES INSTANCE INTERSECTION MAX MIN MINUS-INFINITY OF
    OPTIONAL PATTERN PDV PLUS-INFINITY PRESENT PRIVATE SEQUENCE SET SETTINGS SIZE SYNTAX TAGS UNION
    UNIQUE UNIVERSAL WITH
";

const ASN1_TYPES: &str = "
    BIT BMPString BOOLEAN CHARACTER DATE DATE-TIME DURATION EMBEDDED ENUMERATED EXTERNAL
    GeneralString GeneralizedTime GraphicString IA5String INTEGER ISO646String NULL NumericString
    OBJECT OCTET OID-IRI ObjectDescriptor PrintableString REAL RELATIVE-OID RELATIVE-OID-IRI STRING
    T61String TIME TIME-OF-DAY TeletexString UTCTime UTF8String UniversalString VideotexString
    VisibleString
";

const DESKTOP_KEYS: &str = "
    Actions Categories Comment DBusActivatable Exec GenericName Hidden Icon Implements Keywords
    MimeType Name NoDisplay NotShowIn OnlyShowIn Path PrefersNonDefaultGPU SingleMainWindow
    StartupNotify StartupWMClass Terminal TryExec Type URL Version
";

const MANDOC_MACROS: &str = "
    An Aq Ar At Bd Bl Bq Brq Bx Cm Dd Dl Dq Dt Dv Dx Ed El Em Er Ev Ex Fa Fc Fl Fn Fo Ft Fx Ic In It
    Lb Li Lk Lp Mt Nd Nm No Ns Nx Oc Oo Op Os Ox Pa Pp Pq Ql Qq Re Rs Rv Sh Sq Ss St Sx Sy Ta Ux Va
    Vt Xr
";

const ROFF_REQUESTS: &str = "
    B BI BR EE EN EQ EX I IB IP IR LP ME MT OP P PE PP PS RB RE RI RS SB SH SM SS SY TE TH TP TS UE
    UR YS ab ad af am as bp br ce de de1 do ds el fi ft hy ie if ig in ll mso na ne nf nh nr pl po
    ps rj rm rn rr so sp ta ti tm tr vs while
";

const XORG_KEYWORDS: &str = "
    boardname busid defaultdepth depth device disable display dri driver extensions files fontpath
    horizsync identifier inputclass inputdevice load matchdriver matchiskeyboard matchispointer
    matchistouchpad matchproduct matchvendor modeline modes module modulepath monitor option
    outputclass screen serverflags serverlayout usemodes vendorname vertrefresh viewport virtual
";
