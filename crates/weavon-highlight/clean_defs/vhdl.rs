//! Clean-room VHDL syntax.

use super::{Ctx, Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::VHDL)
        .list("keywords", KEYWORDS)
        .list("types", TYPES)
        .list("control", CONTROL)
        .list("other", "attribute constant downto others signal to variable");
        "Normal", Normal {
            Re(r"end(?:[ \t]+\w+)?(?:[ \t]+\w+)?[ \t]*;") => ControlFlow, Stay, insensitive;
            Re(r"(?:entity|architecture|component|configuration|package)\b") => ControlFlow, Push("Declaration"), insensitive;
            Re(r"process\b") => SpecialChar, Push("Process"), insensitive;
            include "Code";
        }
        "Process", Normal {
            Re(r"end[ \t]+process\b(?:[ \t]+\w+)?[ \t]*;") => SpecialChar, Pop(1), insensitive;
            Word("begin") => SpecialChar, Stay, insensitive;
            Re(r"end(?:[ \t]+\w+)?[ \t]*;") => ControlFlow, Stay, insensitive;
            include "Code";
        }
        "Declaration", Normal { Spaces => Normal; Ident => DecVal, Pop(1); otherwise Pop(1); }
        "Code", Normal { use code; }
        "Entity Name", Normal { Spaces => Normal; Ident => Function, Pop(1); otherwise Pop(1); }
        "Type", Normal { Word("is") => Other, Pop(1), insensitive; include "Code"; end Pop(1); }
        "Choice", Normal {
            Spaces => Normal;
            Word("others") => Keyword, Pop(1), insensitive;
            otherwise Pop(1);
        }
        "Based Value", Normal {
            Char('#') => Other, Pop(1);
            Re(r"[0-9a-fA-F_]+") => BaseN;
            Char('.') => Other;
            otherwise Pop(1);
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r#""""#, String))).build()
}

fn code(c: Ctx) -> Ctx {
    rules! { c;
        use common::line_comment("--", "Comment");
        Word("of") => Keyword, Push("Entity Name"), insensitive;
        Word("type") => Other, Push("Type"), insensitive;
        Word("when") => ControlFlow, Push("Choice"), insensitive;
        words_i "control" ControlFlow, "types" DataType, "other" Other, "keywords" Keyword;
        Re(r"'[^']'") => BaseN;
        Char('"') => String, Push("String");
        Re(r"[0-9][0-9_]*") => DecVal;
        Re(r"[eE][+-]?[0-9]+") => Float;
        Char('#') => Other, Push("Based Value");
        Re(r"<=|>=|:=|=>|/=|\*\*") => Other;
        AnyOf(".:=,*+-&/<>") => Other;
        Ident => Normal;
    }
}

const KEYWORDS: &str = "
    abs access after alias all and array assert block body buffer bus context disconnect else end
    failure falling_edge false file generate generic group guarded impure in inertial inout is label
    library linkage literal map mod nand new nor not note null of on open or out port postponed
    procedure process protected pure range record register reject rem report rising_edge rol ror
    select severity shared sla sll sra srl subtype transport true unaffected units until use wait
    warning with xnor xor
";

const TYPES: &str = "
    bit bit_vector boolean character integer natural positive real severity_level signed std_logic
    std_logic_vector string time unsigned
";

const CONTROL: &str = "
    begin case component configuration else elsif exit for generic if loop next package port return
    then while
";
