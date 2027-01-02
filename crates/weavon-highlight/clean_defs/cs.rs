//! Clean-room C#, from the C# language specification and black-box runs of
//! the oracle. `Org Mode` includes the start context. One class holds the
//! keywords and the control flow words. A name after `.` or before `(` is a
//! function. The word lists hold the keywords of the specification that the
//! oracle highlights with each attribute.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

/// A name.
macro_rules! name {
    () => {
        r"[A-Za-z_\x{80}-\x{10FFFF}][\w\x{80}-\x{10FFFF}]*"
    };
}

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::CS)
        .list("keywords", KEYWORDS)
        .list("types", TYPES);
        "Normal", Normal {
            Str("///") => Comment, Push("Doc Comment");
            Str("//") => Comment, Push("Comment");
            Str("/*") => Comment, Push("Block Comment");
            Re(r"#\s*(?:region|endregion)\b.*") => DecVal, Stay, first_non_space;
            Re(r"#(?:if|elif|else|endif|define|undef|error|warning|line)\b") => Keyword, Stay, first_non_space;
            Char('"') => String, Push("String");
            Re(r"'(?:\\.|[^'\\])'") => Char;
            Re(r"(?:get|set)\b(?=\s*(?:[;{]|=>))") => Keyword;
            Re(r"yield\b(?=\s+(?:return|break)\b)") => Keyword;
            words "keywords" Keyword, "types" DataType;
            Re(concat!(name!(), r"(?=\s*\()")) => Function;
            Re(name!()) => Normal;
            Re(r"(?:[0-9]*\.[0-9]+(?:[eE][-+]?[0-9]+)?|[0-9]+\.)[fFdDmM]?|[0-9]+[fFmM]") => Float;
            Re("0[xX][0-9A-Fa-f]+") => BaseN;
            Re("[0-9]+(?:[uU][lL]?|[lL][uU]?)?") => DecVal;
            Char('.') => Operator, Push("Member");
            AnyOf("+-*/%&|^!~<>=?:;,()[]{}") => Operator;
        }
        // After `.`: a name is a function.
        "Member", Normal { Char('.') => Operator; Re(name!()) => Function, Pop(1); leave Pop(1); }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
        // XML documentation: tags are keywords.
        "Doc Comment", Comment {
            Spaces => Comment;
            Re(r"</?[\w.:-]+") => Keyword, Push("Doc Tag");
            include "##Comments";
            end Pop(1);
        }
        "Doc Tag", Normal {
            Re(r"/?>") => Keyword, Pop(1);
            Re(r"\s*[\w.:-]+\s*=") => Other;
            Re(r#""[^"]*"|'[^']*'"#) => DataType;
            end Pop(1);
        }
        "String", String { Re(r"\\.") => SpecialChar; Char('"') => String, Pop(1); end Pop(1); }
    }
        .build()
}

const KEYWORDS: &str = "
    abstract as base break case catch checked class continue default delegate do else enum event
    explicit extern false finally fixed for foreach goto if implicit in interface internal is lock
    namespace new null operator out override params private protected public readonly ref return
    sealed sizeof stackalloc static struct switch this throw true try typeof unchecked unsafe using
    virtual while
";

const TYPES: &str = "
    bool byte char const decimal double float int long object sbyte short string uint ulong ushort
    var void
";
