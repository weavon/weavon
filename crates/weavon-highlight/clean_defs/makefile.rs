//! Clean-room Makefile syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const FUNCTIONS: &str = "
    abspath addprefix addsuffix and basename call dir error eval filter filter-out findstring
    firstword flavor foreach if info join lastword notdir or origin patsubst realpath shell sort
    strip subst suffix value warning wildcard word wordlist words
";
const SPECIAL_TARGETS: &str = "
    .DEFAULT .DELETE_ON_ERROR .EXPORT_ALL_VARIABLES .IGNORE .INTERMEDIATE .LOW_RESOLUTION_TIME
    .NOTPARALLEL .ONESHELL .PHONY .POSIX .PRECIOUS .SECONDARY .SECONDEXPANSION .SILENT .SUFFIXES
    .WAIT
";
const ASSIGNMENT: M = M::Re(r":::=|::=|[:+?!]?=");
const END_MARKER: M = M::LineContinue('\\');

pub(crate) fn syntax() -> Syntax {
    let start = opts().first_non_space();
    let lang = contexts! { Lang::new(super::MAKEFILE)
        .weak_delims(".-")
        .list("control", "else endif ifdef ifeq ifndef ifneq")
        .list("functions", FUNCTIONS)
        .list("special targets", SPECIAL_TARGETS)
        .list("directives", "include override private sinclude vpath");
        "Normal", Normal {
            use common::hash_comment;
            Re(r"^\t[ \t]*") => Normal, Push("Recipe Start");
            Word("define") => Keyword, Push("Define Header"), with start;
            Re(r"(?:un)?export\b|undefine\b") => Keyword, Push("Export"), with start;
            Word("-include") => Keyword, Push("Directive"), with start;
            Kw("directives") => Keyword, Push("Directive"), with start;
            Kw("control") => ControlFlow, Push("Conditional"), with start;
            Re(r"[^\s:#=+?!]+(?=[ \t]*(?::::?=|[:+?!]?=))") => DataType, Push("Assignment"), with start;
            Kw("special targets") => Other, Push("Special Target"), with start;
            Re(r"[^:#=]+?::?(?!=)") => DecVal, Push("Prerequisites"), with start;
            include "Expansions";
        }
        "Directive", Normal { include "Expansions"; use common::hash_comment; end Pop(1); }
        "Conditional", Normal {
            use common::hash_comment;
            words "control" ControlFlow;
            include "Expansions";
            end Pop(1);
        }
        "Assignment", Normal { matcher ASSIGNMENT => Char, PopPush(1, "Value"); end Pop(1); }
        "Export", DataType {
            use common::hash_comment;
            matcher ASSIGNMENT => Char, PopPush(1, "Value");
            include "Expansions";
            end Pop(1);
        }
        "Value", String {
            use common::hash_comment;
            matcher END_MARKER => Char;
            include "Expansions";
            end Pop(1);
        }
        "Special Target", Other {
            Char(':') => Other, PopPush(1, "Prerequisites");
            Spaces => Normal;
            otherwise Pop(1);
        }
        "Prerequisites", DataType {
            use common::hash_comment;
            Char(';') => Char, PopPush(1, "Recipe Start");
            matcher ASSIGNMENT => Char, PopPush(1, "Value");
            matcher END_MARKER => Char;
            include "Expansions";
            end Pop(1);
        }
        "Recipe Start", Normal {
            Spaces => Normal;
            AnyOf("@-") => Char, PopPush(1, "Recipe");
            otherwise PopPush(1, "Recipe Text");
            end Pop(1);
        }
        "Recipe Text", Normal { use common::hash_comment; include "Expansions"; end Pop(1); }
        "Recipe", Function {
            use common::hash_comment;
            matcher END_MARKER => Char;
            Char('"') => String, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
            include "Expansions";
            end Pop(1);
        }
        "Double Quote", String { Char('"') => String, Pop(1); include "Expansions"; end Pop(1); }
        "Single Quote", String { Char('\'') => String, Pop(1); include "Expansions"; end Pop(1); }
        "Define Header", Normal {
            Spaces => Normal;
            matcher ASSIGNMENT => Char;
            Re(r"[^\s:=]+") => DataType;
            end PopPush(1, "Define Body");
        }
        "Define Body", String {
            Word("endef") => Keyword, Pop(1), with start;
            Word("define") => Keyword, Push("Define Header"), with start;
            include "Expansions";
        }
        "Expansions", Normal {
            Str("$(") => Char, Push("Paren Start");
            Str("${") => Char, Push("Brace Start");
            Re(r"\$[^\s]") => Char;
        }
        "Paren Start", DataType {
            Kw("functions") => Keyword, PopPush(1, "Function Args");
            otherwise PopPush(1, "Paren Reference");
        }
        "Brace Start", DataType {
            Kw("functions") => Keyword, PopPush(1, "Brace Args");
            otherwise PopPush(1, "Brace Reference");
        }
        "Paren Reference", DataType {
            Char(')') => Char, Pop(1);
            Char(':') => Keyword, PopPush(1, "Paren Substitution");
            Spaces => Error;
            include "Expansions";
        }
        "Brace Reference", DataType {
            Char('}') => Char, Pop(1);
            Char(':') => Keyword, PopPush(1, "Brace Substitution");
            Spaces => Error;
            include "Expansions";
        }
        "Paren Substitution", SpecialString { Char(')') => Char, Pop(1); include "Substitution"; }
        "Brace Substitution", SpecialString { Char('}') => Char, Pop(1); include "Substitution"; }
        "Substitution", SpecialString { Char('=') => Keyword; include "Expansions"; }
        "Function Args", String {
            Char(')') => Char, Pop(1);
            Char(',') => Keyword;
            include "Expansions";
        }
        "Brace Args", String {
            Char('}') => Char, Pop(1);
            Char(',') => Keyword;
            include "Expansions";
        }
    };
    common::hash_comment_context(lang).build()
}
