//! Clean-room sed syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let delimiter = opts().dynamic();
    let lang = contexts! { Lang::new(super::SED);
        "Normal", Normal {
            use common::hash_comment;
            Re(r"([/])|\\([^\s])") => Constant, Push("Address");
            AnyOf("$!") => Function;
            Re(r"[0-9]+") => DecVal;
            Char('s') => Keyword, Push("Substitute");
            Char('y') => Keyword, Push("Transliterate");
            AnyOf("aic") => Keyword, Push("Text Start");
            AnyOf("btT") => Keyword, Push("Label Argument");
            Char(':') => ControlFlow, Push("Label Argument");
            AnyOf("rRwW") => Keyword, Push("File");
            Char('e') => Keyword, Push("Shell");
            AnyOf("dDFgGhHlnNpPqQvxz=") => Keyword;
        }
        "Address", String {
            dynamic;
            Char('1') => Constant, Pop(1), with delimiter;
            Char('2') => Constant, Pop(1), with delimiter;
            include "Pattern Rules";
            end Pop(1);
        }
        "Substitute", Normal { Re(r"(.)") => Constant, PopPush(1, "Pattern"); end Pop(1); }
        "Transliterate", Normal {
            Re(r"(.)") => Constant, PopPush(1, "Transliteration Pattern");
            end Pop(1);
        }
        "Pattern", String {
            dynamic;
            Re(r"(%1)") => Constant, PopPush(1, "Replacement"), with delimiter;
            Str(r"\(") => Char, PopPush(1, "Grouped Pattern");
            include "Pattern Rules";
            end Pop(1);
        }
        "Pattern Rules", String {
            Re(r"\\[()]") => Char;
            Re(r"\\.") => Char;
            AnyOf("^$[]") => SpecialChar;
        }
        "Grouped Pattern", String {
            Re(r"\\[0-9]|&") => SpecialChar;
            Char('|') => SpecialString;
            include "Pattern Rules";
            end Pop(1);
        }
        "Replacement", String {
            dynamic;
            Char('1') => Constant, PopPush(1, "Flags"), with delimiter;
            Re(r"\\[0-9]|&") => SpecialChar;
            Re(r"\\.") => Char;
            end Pop(1);
        }
        "Transliteration Pattern", String {
            dynamic;
            Re(r"(%1)") => Constant, PopPush(1, "Transliteration Replacement"), with delimiter;
            Re(r"\\.") => Char;
            end Pop(1);
        }
        "Transliteration Replacement", String {
            dynamic;
            Char('1') => Constant, Pop(1), with delimiter;
            Re(r"\\.") => Char;
            end Pop(1);
        }
        "Flags", Normal {
            Char('w') => DataType, PopPush(1, "File");
            Char('e') => DataType, PopPush(1, "Shell");
            AnyOf("giImMp") => DataType;
            Re(r"[0-9]+") => DecVal;
            otherwise Pop(1);
        }
        "File", BaseN { Spaces => Normal; Re(r"\S.*") => BaseN; end Pop(1); }
        "Shell", Preprocessor { end Pop(1); }
        "Label Argument", Normal {
            Spaces => Normal;
            Re(r"[^\s;]+") => ControlFlow, PopPush(1, "After Label");
            end Pop(1);
        }
        "After Label", Error { Spaces => Normal; end Pop(1); }
        "Text Start", Normal {
            Spaces => Normal;
            LineContinue('\\') => Attribute, PopPush(1, "Text");
            otherwise PopPush(1, "Text");
            end Pop(1);
        }
        "Text", Import { LineContinue('\\') => Attribute; end Pop(1); }
    };
    common::hash_comment_context(lang).build()
}
