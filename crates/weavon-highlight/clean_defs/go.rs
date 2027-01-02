//! Clean-room Go, from the Go programming language specification and
//! black-box runs of the oracle. `Org Mode` includes the start context.
//! Names are plain text; each operator and bracket is an operator. The word
//! lists hold the predeclared names of the specification that the oracle
//! highlights with each attribute.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::GO)
        .list("keywords", "chan const func import interface map package range struct type var")
        .list("control flow", CONTROL_FLOW)
        .list("types", TYPES)
        .list("builtins", BUILTINS)
        .list("constants", "false iota nil true");
        "Normal", Normal {
            Str("//") => Comment, Push("Comment");
            Str("/*") => Comment, Push("Block Comment");
            Char('"') => String, Push("String");
            Char('`') => String, Push("Raw String");
            Re(r"'(?:\\[^']*|[^'\\])'") => Char;
            words "keywords" Keyword, "control flow" ControlFlow, "types" DataType, "builtins" BuiltIn;
            words "constants" Other;
            Re(r"[A-Za-z_\x{80}-\x{10FFFF}][\w\x{80}-\x{10FFFF}]*") => Normal;
            Re(concat!(r"(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][-+]?[0-9]+)?", r"|[0-9][0-9_]*[eE][-+]?[0-9]+")) => Float, Push("Imaginary");
            Re(r"0[xX](?:_?[0-9A-Fa-f][0-9A-Fa-f_]*(?:\.[0-9A-Fa-f_]*)?|\.[0-9A-Fa-f][0-9A-Fa-f_]*)[pP][-+]?[0-9][0-9_]*") => Float, Push("Imaginary");
            Re("0[xX][0-9A-Fa-f_]+|0[oO][0-7_]+|0[bB][01_]+|0[0-7_]+") => BaseN, Push("Imaginary");
            Re("[0-9][0-9_]*") => DecVal, Push("Imaginary");
            AnyOf("+-*/%&|^<>=!:;,.()[]{}~") => Operator;
        }
        // The `i` of an imaginary number.
        "Imaginary", Normal { Re(r"i\b") => BuiltIn, Pop(1); leave Pop(1); }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
        "String", String {
            Re(r#"\\(?:[abfnrtv\\'"]|[0-7]{3}|x[0-9A-Fa-f]{2}|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8})"#) => Char;
            Char('"') => String, Pop(1);
            end Pop(1);
        }
        "Raw String", String { Char('`') => String, Pop(1); }
    }
        .build()
}

const CONTROL_FLOW: &str = "
    break case continue default defer else fallthrough for go goto if return select switch
";

const TYPES: &str = "
    any bool byte comparable complex128 complex64 error float32 float64 int int16 int32 int64 int8
    rune string uint uint16 uint32 uint64 uint8 uintptr
";

const BUILTINS: &str = "
    append cap close complex copy delete imag len make new panic print println real recover
";
