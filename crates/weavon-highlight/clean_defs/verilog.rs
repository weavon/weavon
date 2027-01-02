//! Clean-room Verilog, from IEEE 1364 and black-box runs of the oracle.
//!
//! The oracle puts the IEEE 1364 keywords in four classes. Block and
//! control words are `ControlFlow`, and net, variable, gate and port words
//! are `DataType`. Drive strengths are `BaseN`, and the other words are
//! `Keyword`. A directive at column 0 is `Preprocessor` to the end of its
//! line. Comments inside it are `Comment`, and quoted or angle paths are
//! `Float`. A directive word elsewhere is `Preprocessor` alone. A `$name`
//! is `BuiltIn`, a name before `(` is `Function`, a `.name` chain is
//! `Attribute`, and the label after `begin :` or `fork :` is `DataType`.
//! As the first text of a line, names up to a `:` (such as `IDLE:` or
//! `A, B:`) are `DecVal`. Based numbers take a lowercase base letter only,
//! and `*` is not an operator.

use super::{Ctx, Lang, M, Switch, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::VERILOG)
        .weak_delims("$")
        .list("control", CONTROL)
        .list("keywords", KEYWORDS)
        .list("types", TYPES)
        .list("strengths", STRENGTHS);
        "Normal", Normal {
            use common::slash_comments;
            Re(r"`[A-Za-z_]\w*") => Preprocessor, Push("Directive"), column(0);
            Re(r"`[A-Za-z_]\w*") => Preprocessor;
            Re(r"(?:begin|fork)\s*:") => ControlFlow, Push("Block Name");
            words "control" ControlFlow, "keywords" Keyword, "types" DataType, "strengths" BaseN;
            Re(r"[A-Za-z_][\w \t,]*:") => DecVal, Stay, first_non_space;
            Re(SYSTEM_NAME) => BuiltIn;
            Re(FUNCTION) => Function;
            Char('"') => String, Push("String");
            include "Numbers";
            Re(r"\.[A-Za-z_][\w$]*") => Attribute;
            Ident => Normal;
            AnyOf(OPERATORS) => Operator;
        }
        "Directive", Preprocessor { use directive(PopPush(1, "Continued Line")); }
        "String", String {
            Re(ESCAPE) => Char;
            LineContinue('\\') => String, PopPush(1, "Continued Line");
            Char('"') => String, Pop(1);
            end Pop(1);
        }
        "Continued Line", Normal { end Pop(1); }
        "Block Name", DataType { Re(r"[\w$]+") => DataType, Pop(1); end Pop(1); }
        "Numbers", Normal { use numbers; }
    };
    common::slash_comment_contexts(lang).build()
}

pub(super) const ESCAPE: &str = r#"\\(?:[abefnrtv?"'\\]|0[0-7]*|[xX][0-9a-fA-F]+)"#;

pub(super) const SYSTEM_NAME: &str = r"\$[A-Za-z_][\w$]*";

pub(super) const FUNCTION: &str = r"[A-Za-z_]\w*(?=\s*\()";

pub(super) const OPERATORS: &str = "!%&()+,-:;<=>?@[]^{}|~/";

/// The rules of the rest of a line after a directive at column 0. A final
/// `\` takes the switch `continued`.
pub(super) fn directive(c: Ctx, continued: Switch) -> Ctx {
    rules! { c;
        Str("//") => Comment, PopPush(1, "Line Comment");
        Str("/*") => Comment, Push("Block Comment");
        Re(r#""[^"]*""#) => Float;
        Re(r"<[^>]*>") => Float;
        LineContinue('\\') => Preprocessor, continued;
        end Pop(1);
    }
}

pub(super) fn numbers(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"[0-9_]*'b[01xXzZ_]+") => BaseN;
        Re(r"[0-9_]*'o[0-7xXzZ_]+") => BaseN;
        Re(r"[0-9_]*'d[0-9xXzZ_]+") => BaseN;
        Re(r"[0-9_]*'h[0-9a-fA-FxXzZ_]+") => BaseN;
        Re(r"#[0-9_]+") => BaseN;
        Float => Float;
        Int => DecVal;
    }
}

const CONTROL: &str = "
    always begin case casex casez config default else end endcase endconfig endfunction endgenerate
    endmodule endspecify endtable endtask for forever fork function generate if initial join
    macromodule module repeat specify table task while
";

const KEYWORDS: &str = "
    assign cell deassign defparam design disable edge force ifnone instance liblist library negedge
    posedge release specparam use wait
";

const TYPES: &str = "
    and automatic buf bufif0 bufif1 cmos event genvar inout input integer localparam nand nmos nor
    not notif0 notif1 or output parameter pmos pulldown pullup rcmos real realtime reg rnmos rpmos
    rtran rtranif0 rtranif1 scalared signed supply0 supply1 time tran tranif0 tranif1 tri tri0 tri1
    triand trior trireg vectored wand wire wor xnor xor
";

const STRENGTHS: &str = "highz0 highz1 large medium pull0 pull1 small strong0 strong1 weak0 weak1";
