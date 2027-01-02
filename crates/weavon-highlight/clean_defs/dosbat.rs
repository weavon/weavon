//! Clean-room MS-DOS Batch syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const BUILTINS: &str = "
    assoc break call cd chdir cls color copy date del dir echo endlocal erase exit ftype md mkdir
    move path pause popd prompt pushd rd ren rename rmdir set setlocal shift start time title type
    ver verify vol
";
const VARIABLE: M = M::Re(r"[A-Za-z_][A-Za-z_0-9]*");

pub(crate) fn syntax() -> Syntax {
    let start = opts().first_non_space();
    let insensitive = opts().insensitive();
    let lang = contexts! { Lang::new(super::DOSBAT)
        .list("builtins", BUILTINS)
        .list("control", "else for goto if")
        .list("keywords", "attrib chcp fc find findstr help more sort subst tree xcopy");
        "Normal", Normal {
            Str("::") => Comment, Push("Comment"), with start;
            Re(r":[^\s:]*") => Other, Push("Label"), with start;
            include "Commands";
        }
        "Commands", Normal {
            Word("rem") => Comment, Push("Comment"), with insensitive;
            Re(r"\becho[ \t]+(?:off|on)\b") => BuiltIn, Stay, with insensitive;
            Word("set") => BuiltIn, Push("Set"), with insensitive;
            Word("for") => ControlFlow, Push("For"), with insensitive;
            Word("if") => ControlFlow, Push("If"), with insensitive;
            Word("goto") => ControlFlow, Push("Label"), with insensitive;
            Word("call") => BuiltIn, Push("Label"), with insensitive;
            words_i "control" ControlFlow, "builtins" BuiltIn, "keywords" Keyword;
            include "Arguments";
        }
        "Arguments", Normal {
            include "Expansions";
            Char('"') => String, Push("String");
            Re(r"(?<!\S)/[a-zA-Z?]\b") => Attribute;
            Re(r"(?<![0-9])[0-9]+[<>]+&?[0-9]*|[<>]+&?[0-9]*|==|&&|\|\||[()@&|]") => Keyword;
        }
        "Set", Normal {
            Spaces => Normal;
            Word("/a") => Attribute, PopPush(1, "Arithmetic"), with insensitive;
            Word("/p") => Attribute, Stay, with insensitive;
            Char('"') => String, PopPush(1, "Quoted Set");
            Re(r#"[^\s="%]+(?==)"#) => Variable, Pop(1);
            Re(r"[^&|()\s][^&|()]*") => Error, Pop(1);
            end Pop(1);
        }
        "Quoted Set", String {
            Re(r#"[^="%]+(?==)"#) => Variable;
            Char('=') => Normal, PopPush(1, "String");
            Char('"') => String, Pop(1);
            end Pop(1);
        }
        "Arithmetic", Normal {
            Char('"') => String, Push("Quoted Arithmetic");
            include "Arithmetic Rules";
            end Pop(1);
        }
        "Quoted Arithmetic", Normal {
            Char('"') => String, Pop(1);
            include "Arithmetic Rules";
            end Pop(2);
        }
        "Arithmetic Rules", Normal {
            include "Expansions";
            Re(r"0[xX][0-9a-fA-F]+") => BaseN;
            Int => DecVal;
            Re(r"(?:<<|>>|[+*/%&^|=-])=?|[~!()]") => Operator;
            matcher VARIABLE => Variable;
        }
        "If", Normal {
            Word("not") => Keyword, Stay, with insensitive;
            Word("defined") => Attribute, Push("Defined"), with insensitive;
            Re(r"\b(?:exist|errorlevel|cmdextversion)\b") => Attribute, Stay, with insensitive;
            Int => DecVal;
            include "Commands";
            end Pop(1);
        }
        "Defined", Normal {
            Spaces => Normal;
            matcher VARIABLE => Variable, Pop(1);
            otherwise Pop(1);
            end Pop(2);
        }
        "For", Normal {
            Re(r"%%[A-Za-z0-9]") => Variable;
            Word("in") => Keyword, Stay, with insensitive;
            Word("do") => Keyword, Pop(1), with insensitive;
            include "Arguments";
            end Pop(1);
        }
        "Label", Normal { Spaces => Normal; Re(r"[^\s&|()]+") => Other, Pop(1); leave Pop(1); }
        "String", String { Char('"') => String, Pop(1); include "Expansions"; end Pop(1); }
        "Expansions", Normal {
            Re(r"\^.") => SpecialChar;
            Re(r"%%(?=[A-Za-z0-9])") => SpecialChar, Push("Parameter");
            Re(r"%~[A-Za-z]*(?=[0-9*])") => Preprocessor, Push("Parameter");
            Re(r"%(?!%)(?=[0-9*])") => Preprocessor, Push("Parameter");
            Re(r"%(?!%)(?=[A-Za-z_][A-Za-z_0-9]*%)") => Preprocessor, Push("Percent Variable");
            Re(r"!(?=[A-Za-z_][A-Za-z_0-9]*!)") => Preprocessor, Push("Delayed Variable");
        }
        "Parameter", Variable { Re(r".") => Variable, Pop(1); }
        "Percent Variable", Variable { Char('%') => Preprocessor, Pop(1); end Pop(1); }
        "Delayed Variable", Variable { Char('!') => Preprocessor, Pop(1); end Pop(1); }
    };
    common::line_comment_context(lang, "Comment").build()
}
