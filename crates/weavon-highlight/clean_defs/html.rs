//! Clean-room HTML, from the HTML Living Standard and black-box runs of
//! the oracle. The start context only includes `FindHTML`, which holds the
//! rules of text; `FindEntityRefs` holds the character references and the
//! `<` error of attribute values.
//! `Elixir/HEEx` includes both. `<style>` holds CSS and `<script>`
//! JavaScript.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

/// The end of an element name.
macro_rules! end {
    () => {
        r"(?![\w.:-])"
    };
}

/// A name of an element.
macro_rules! name {
    () => {
        r"[A-Za-z_:][\w.:-]*"
    };
}

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::HTML);
        "Start", Normal { include "FindHTML"; }
        "FindHTML", Normal {
            Str("<!--") => Comment, Push("Comment");
            Str("<!DOCTYPE") => DataType, Push("Doctype"), insensitive;
            Str("<?") => Error, Push("Processing Instruction");
            Str("<!") => Error, Push("Bang");
            Re(concat!("<(?=(?i:script)", end!(), ")")) => DataType, Push("Script Tag");
            Re(concat!("<(?=(?i:style)", end!(), ")")) => DataType, Push("Style Tag");
            Re(concat!("<(?=(?i:textarea|title)", end!(), ")")) => DataType, Push("Raw Text Tag");
            Re(concat!("</(?=", name!(), ")")) => DataType, Push("End Tag");
            Re(concat!("<(?=", name!(), ")")) => DataType, Push("Tag");
            include "FindEntityRefs";
        }
        // Character references, and `<` as an error. Text, attribute values
        // and the double-quoted values of `Elixir/HEEx` include them.
        "FindEntityRefs", Normal { Char('<') => Error; include "Entity References"; }
        // A name of 2 or more letters and digits with `;`, or one of the
        // legacy names without `;` (a prefix match: `&amp1`).
        "Entity References", Normal {
            Re("&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z][A-Za-z0-9]+);") => DecVal;
            pattern format!("&(?:{})", LEGACY_ENTITIES.join("|")) => DecVal;
            Char('&') => Error;
        }
        "Comment", Comment {
            Spaces => Comment;
            Str("-->") => Comment, Pop(1);
            include "##Comments";
        }
        "Doctype", Normal { Char('>') => DataType, Pop(1); Re(r#""[^"]*"|'[^']*'"#) => String; }
        "Processing Instruction", Comment { Str("?>") => Comment, Pop(1); }
        "Bang", Comment { Char('>') => Comment, Pop(1); }
        "Tag", Keyword {
            Re(NAMES_TO_WORD_END) => Keyword, PopPush(1, "Attributes");
            Re(name!()) => Keyword, PopPush(1, "Attributes");
        }
        "Attributes", Other { use attributes(Pop(1)); }
        "Attribute Value", Normal {
            Spaces => Normal;
            Char('"') => String, PopPush(1, "Double Quoted");
            Char('\'') => String, PopPush(1, "Single Quoted");
            Re(r"[^\s>]") => String, PopPush(1, "Unquoted"), lookahead;
            otherwise Pop(1);
        }
        // In a value, `<` is an error.
        "Unquoted", String {
            AnyOf("<\"'`=") => Error;
            include "Entity References";
            Re(r#"[^\s<>&"'`=]+"#) => String;
            leave Pop(1);
        }
        "Double Quoted", String { Char('"') => String, Pop(1); include "FindEntityRefs"; }
        "Single Quoted", String { Char('\'') => String, Pop(1); include "FindEntityRefs"; }
        "End Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "End Tag Rest"); }
        "End Tag Rest", Error { Spaces => Normal; Char('>') => DataType, Pop(1); }
        // `<textarea>` and `<title>` hold text and character references.
        "Raw Text Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "Raw Text Attributes"); }
        "Raw Text Attributes", Other { use attributes(PopPush(1, "Raw Text")); }
        "Raw Text", Normal {
            Re(concat!("</(?=(?i:textarea|title)", end!(), ")")) => DataType, PopPush(1, "End Tag");
            include "Entity References";
        }
        "Style Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "Style Attributes"); }
        "Style Attributes", Other { use attributes(PopPush(1, "Style")); }
        "Style", Normal {
            Re(concat!("</(?=(?i:style)", end!(), ")")) => DataType, PopPush(1, "End Tag");
            include "##CSS";
        }
        // `<script>`: the value of `type` chooses the content. ` type=`
        // is one token.
        "Script Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "Script Attributes"); }
        "Script Attributes", Other {
            Re(r"\s+type=") => Other, Push("Script Type");
            Re(r"\s+type(?=\s*=)") => Other, Push("Script Type Equals");
            use attributes(PopPush(1, "Script"));
        }
        "Script Type Equals", Normal {
            Spaces => Normal;
            Char('=') => Other, PopPush(1, "Script Type");
        }
        "Script Type", Normal {
            Spaces => Normal;
            Re(r#""text/html"|'text/html'"#) => String, PopPush(2, "Script HTML Attributes");
            Re(r#""text/x-handlebars-template"|'text/x-handlebars-template'"#) => String, PopPush(2, "Script Template Attributes");
            Re(r#""[^"]*"|'[^']*'|[^\s>]+"#) => String, Pop(1);
            otherwise Pop(1);
        }
        "Script HTML Attributes", Other { use attributes(PopPush(1, "Script HTML")); }
        "Script Template Attributes", Other { use attributes(PopPush(1, "Script Template")); }
        "Script", Normal {
            use script_end;
            Str("//") => Comment, Push("Script Comment");
            include "Normal##JavaScript";
        }
        // `</script` ends a `//` comment of the script.
        "Script Comment", Comment {
            Re(concat!("</(?i:script)", end!())) => Comment, Pop(1), lookahead;
            Spaces => Comment;
            include "##Comments";
            end Pop(1);
        }
        "Script HTML", Normal { use script_end; include "FindHTML"; }
        "Script Template", Normal {
            use script_end;
            Re("<[^>]*>") => Keyword;
            include "Entity References";
        }
    }
        .build()
}

/// The attributes of a start tag. `close` is the switch at `>`.
fn attributes(c: Ctx, close: super::Switch) -> Ctx {
    rules! { c;
        Re("/?>") => DataType, close;
        Char('=') => Operator, Push("Attribute Value");
        Spaces => Other;
        Re(r"[A-Za-z_:*#(\[][\w.:*#()\[\]-]*") => Other;
        Re(r"[0-9]\w*|\S") => Error;
    }
}

/// The end tag of a script.
fn script_end(c: Ctx) -> Ctx {
    c.rule(
        M::Re(concat!("</(?=(?i:script)", end!(), ")")),
        DataType,
        PopPush(1, "End Tag"),
    )
}

const NAMES_TO_WORD_END: &str = concat!(
    r"(?i:article|aside|details|div|dl|figure|footer|header|main|math|nav|ol|pre|section|svg",
    r"|table|ul)\b"
);

/// The names that the oracle accepts without `;`.
const LEGACY_ENTITIES: &[&str] = &[
    "AElig", "AMP", "Aacute", "Acirc", "Agrave", "Aring", "Atilde", "Auml", "COPY", "Ccedil",
    "ETH", "Eacute", "Ecirc", "Egrave", "Euml", "GT", "Iacute", "Icirc", "Igrave", "Iuml", "LT",
    "Ntilde", "Oacute", "Ocirc", "Ograve", "Oslash", "Otilde", "Ouml", "QUOT", "REG", "THORN",
    "Uacute", "Ucirc", "Ugrave", "Uuml", "Yacute", "aacute", "acirc", "acute", "aelig", "agrave",
    "amp", "aring", "atilde", "auml", "brvbar", "ccedil", "cedil", "cent", "copy", "curren", "deg",
    "divide", "eacute", "ecirc", "egrave", "eth", "euml", "frac12", "frac14", "frac34", "gt",
    "iacute", "icirc", "iexcl", "igrave", "iquest", "iuml", "laquo", "lt", "macr", "micro",
    "middot", "nbsp", "not", "ntilde", "oacute", "ocirc", "ograve", "ordf", "ordm", "oslash",
    "otilde", "ouml", "para", "plusmn", "pound", "quot", "raquo", "reg", "sect", "shy", "sup1",
    "sup2", "sup3", "szlig", "thorn", "times", "uacute", "ucirc", "ugrave", "uml", "uuml",
    "yacute", "yen", "yuml",
];
