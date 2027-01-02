//! Clean-room Java, from the Java Language Specification and black-box
//! runs of the oracle. Java gives the Javadoc tokens itself. The class
//! list holds the class names of the Java SE 6, 8 and 21 indexes that the
//! oracle highlights.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

macro_rules! tags {
    () => {
        concat!(
            "(?:author|deprecated|exception|hidden|param|provides|return|see|serial",
            "|serialData|serialField|since|spec|throws|uses|version)"
        )
    };
}

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::JAVA)
        .list("classes", include_str!("java_classes.txt"))
        .list("control flow", CONTROL_FLOW)
        .list("keywords", KEYWORDS)
        .list("types", "boolean byte char const double final float int long short static var void");
        "Normal", Normal {
            Re(r"/\*\*(?![*/])") => Comment, Push("Javadoc");
            Str("/*") => Comment, Push("Block Comment");
            Str("//") => Comment, Push("Line Comment");
            Str("\"\"\"") => String, Push("Text Block");
            Char('"') => String, Push("String");
            Re(CHAR) => Char;
            Char('\'') => Error;
            Re(r"package\b") => Keyword, Push("Import Path");
            Re(r"import\b") => Keyword, Push("Import");
            Re(r"@(?:interface\b|[A-Za-z_$][\w$]*)?") => Attribute;
            Re(BASE_N) => BaseN;
            Re(FLOAT) => Float;
            Re("[0-9][0-9_]*[lL]?") => DecVal;
            Re(r"non-sealed\b") => Keyword;
            Str("...") => Keyword;
            words "keywords" Keyword, "control flow" ControlFlow, "types" DataType, "classes" BuiltIn;
            Re(r"[A-Za-z_$][\w$]*(?=\s*\()") => Function;
            Re(r"[A-Za-z_$][\w$]*") => Normal;
            Str("::") => Operator;
            Char('.') => Operator, Push("Member");
            AnyOf("!%&()*+,-/:;<=>?[]^{|}~") => Operator;
        }
        // A name after `.` is a function, also a class name.
        "Member", Normal { Re(r"[A-Za-z_$][\w$]*") => Function, Pop(1); otherwise Pop(1); }
        "Import", Normal {
            Spaces => Normal;
            Re(r"static\b") => Keyword, PopPush(1, "Import Path");
            otherwise PopPush(1, "Import Path");
        }
        "Import Path", Import {
            Char(';') => Operator, Pop(1);
            AnyOf(".*") => Operator;
            end Pop(1);
        }
        "Line Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
        "String", String { Re(ESCAPE) => SpecialChar; Char('"') => String, Pop(1); end Pop(1); }
        "Text Block", String { Re(ESCAPE) => SpecialChar; Str("\"\"\"") => String, Pop(1); }
        // Javadoc: names and white space are text, other characters are
        // comment. Before the first block tag, the white space before a
        // block tag is comment too.
        "Javadoc", Comment {
            Re(concat!(r"[ \t]+(?=@", tags!(), r"\b)")) => Comment;
            Re(concat!("@", tags!(), r"\b")) => Annotation, PopPush(1, "Javadoc Block Tags"), lookahead;
            use javadoc;
        }
        "Javadoc Block Tags", Comment { use javadoc; }
        "Javadoc Line Start", Normal { Spaces => Normal; otherwise Pop(1); }
        // The name after `@param`, with comment white space around it.
        "Javadoc Param", Comment {
            Re(r"[ \t]+") => Comment;
            Re(r"\S+") => Annotation, PopPush(1, "Javadoc Param End");
            end Pop(1);
        }
        "Javadoc Param End", Comment { Re(r"[ \t]+") => Comment, Pop(1); leave Pop(1); }
        "Javadoc See", Normal {
            Str("*/") => Comment, Pop(1), lookahead;
            use javadoc_markup;
            Re(r"[^\w\s]") => Annotation;
            end Pop(1);
        }
        "Javadoc Link", Normal {
            Str("*/") => Comment, Pop(1), lookahead;
            Char('}') => Annotation, Pop(1);
            Re(r"[^\w\s]") => Annotation;
        }
        "Javadoc Tag Name", Keyword {
            Re(r"[A-Za-z][\w-]*") => Keyword, PopPush(1, "Javadoc Tag");
            otherwise Pop(1);
        }
        "Javadoc Tag", Other {
            Char('=') => Operator;
            Re(r#""[^"]*"|'[^']*'"#) => String;
            Re("/?>") => DataType, Pop(1);
            Str("*/") => Comment, Pop(1), lookahead;
        }
    }
        .build()
}

/// The Javadoc rules after the description rules.
fn javadoc(c: Ctx) -> Ctx {
    rules! { c;
        Str("*/") => Comment, Pop(1);
        Re(r"\*(?!/)") => Comment, Push("Javadoc Line Start"), first_non_space;
        Re(r"@(?:param|throws|exception)\b") => Annotation, Push("Javadoc Param");
        Re(r"@see\b") => Annotation, Push("Javadoc See");
        Re(concat!("@", tags!(), r"\b")) => Annotation;
        Re(r"\{@(?:link|linkplain|value)\b") => Annotation, Push("Javadoc Link");
        Re(r"\{@\w+[^}]*\}?") => Annotation;
        use javadoc_markup;
        include "##Comments";
        Spaces => Normal;
        Re(r"[A-Za-z_]\w*") => Normal;
    }
}

fn javadoc_markup(c: Ctx) -> Ctx {
    c.rule(M::Re("</?(?=[A-Za-z])"), DataType, Push("Javadoc Tag Name"))
        .rule(
            M::Re(r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z]\w*);"),
            DecVal,
            Stay,
        )
}

const CHAR: &str = r"'(?:\\u[0-9A-Fa-f]{4}|\\[0-7]{1,3}|\\.|[^'\\])'";

const ESCAPE: &str = r#"\\(?:u[0-9A-Fa-f]{4}|[0-7]{1,3}|[btnfrs"'\\])"#;

const BASE_N: &str = "0[xX][0-9A-Fa-f_]+[lL]?|0[bB][01_]+[lL]?|0[0-7_]+[lL]?";

const FLOAT: &str = concat!(
    r"(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][-+]?[0-9]+)?[fFdD]?",
    r"|[0-9][0-9_]*(?:[eE][-+]?[0-9]+[fFdD]?|[fFdD])"
);

const CONTROL_FLOW: &str = "
    assert break case catch continue do else finally for goto if return switch throw try while yield
";

const KEYWORDS: &str = "
    abstract class default enum extends false implements import instanceof interface native new
    non-sealed null package permits private protected public record sealed strictfp super
    synchronized this throws transient true volatile
";
