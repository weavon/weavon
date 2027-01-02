//! Clean-room CSS, from the CSS specifications and black-box runs of the
//! oracle. The word lists compare without case. `Base` holds the rules of
//! the top level, `Rule` the declarations, `Selector` and `SelectorAttr`
//! the selectors: `Elixir/HEEx` and `Mustache/Handlebars (HTML)` include
//! them.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::CSS)
        .weak_delims("-")
        .list("colors", super::scss::COLORS)
        .list("functions", FUNCTIONS)
        .list("media features", MEDIA_FEATURES)
        .list("media operators", "and not only")
        .list("media types", "all print screen speech")
        .list("properties", &[super::scss::COMMON_PROPERTIES, PROPERTIES].join(" "))
        .list("value keywords", "auto inherit initial revert revert-layer unset")
        .list("values", &[super::scss::VALUES, VALUES].join(" "));
        "Normal", Normal { include "Base"; }
        "Base", Normal {
            use comments;
            include "At Rules";
            Char('{') => Normal, Push("Rule");
            Char('}') => Normal;
            include "Selector Rules";
        }
    };
    let lang = selector_contexts(lang);
    let lang = value_contexts(lang);
    at_rule_contexts(lang).unit().build()
}

fn selector_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // The selector context that `Mustache/Handlebars (HTML)` pushes: it
        // ends before the `{` of its block, which the includer opens.
        "Selector", Normal {
            use comments;
            Char('{') => Normal, Pop(1), lookahead;
            Char('}') => Normal, Pop(1);
            include "At Rules";
            include "Selector Rules";
        }
        // A selector in a block: its `{` opens a block, and its `}` also
        // ends the enclosing block.
        "Nested Selector", Normal {
            use comments;
            Char('{') => Normal, PopPush(1, "Rule");
            Char('}') => Normal, Pop(2);
            Re(r"@[\w-]+") => Import;
            include "Selector Rules";
        }
        "At Rules", Normal {
            Re(r"@(?:media|import|supports|container)\b") => Import, Push("Media Query");
            Re(r"@(?:font-face|page)\b") => Import, Push("At Declarations");
            Re(r"@keyframes\b") => Import, Push("Keyframes Name");
            Re(r"@[\w-]*") => Import, Push("At Rule");
        }
        "Selector Rules", Normal {
            Re(r"\.[\w-]+") => Function;
            Re(r"#[\w-]+") => Preprocessor;
            Re(r":nth-[\w-]*\(") => Information, Push("Nth");
            Re(r"::?[\w-]+\(") => Information, Push("Selector Parentheses");
            Str(":lang(") => Information, Push("Lang");
            Re(r"::?[\w-]*") => Information;
            Char('(') => Information, Push("Selector Parentheses");
            Char('[') => Extension, Push("SelectorAttr");
            AnyOf(">+~,*&|") => Operator;
        }
        "Selector Parentheses", Normal {
            Char(')') => Information, Pop(1);
            AnyOf("{}") => Normal, Pop(1), lookahead;
            include "Selector Rules";
        }
        // The argument of `:nth-child()` and the like: `An+B` and
        // `of` with a selector.
        "Nth", Normal {
            Char(')') => Information, Pop(1);
            AnyOf("+-") => Operator;
            Re("[0-9]+") => DecVal;
            Re(r"n\b") => DataType;
            Re(r"of\b") => Keyword;
            Re(r"[a-z]+\b") => DecVal;
            include "Selector Rules";
        }
        "Lang", Normal { Char(')') => Information, Pop(1); Re(r"[^)\s]+") => String; }
        "SelectorAttr", SpecialString {
            Char(']') => Extension, Pop(1);
            Re("[~|^$*]?=") => Operator, Push("Attribute Value");
            Re(r"[^\]~|^$*=-]+") => SpecialString;
        }
        "Attribute Value", Normal {
            Re(QUOTED_VALUE) => String, PopPush(1, "Attribute Flags");
            Re(r"[^\s\]]+\s*") => String, PopPush(1, "Attribute Flags");
            Spaces => Normal, PopPush(1, "Attribute Value After Space");
            otherwise Pop(1);
        }
        // A value without quotes after white space ends the selector.
        "Attribute Value After Space", Normal {
            Re(QUOTED_VALUE) => String, PopPush(1, "Attribute Flags");
            Re(r"[^\s\]]+\s*") => String, Pop(2);
            otherwise Pop(1);
        }
        "Attribute Flags", Normal {
            Re("[A-Za-z]") => Operator;
            Char(']') => Extension, Pop(2);
            otherwise Pop(1);
        }
    }
}

fn value_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Rule", Normal {
            use comments;
            Re(r"--[\w-]+") => Variable, Push("Colon");
            Re(r"-(?:webkit|moz|ms|o)-[\w-]*") => Keyword, Push("Colon");
            KwI("properties") => Keyword, Push("Colon");
            Re(r"[\w-]+") => Normal, Push("Colon");
            Char('}') => Normal, Pop(1);
            include "At Rules";
            Re(r"[&>+~*,.#\[:]") => Normal, Push("Nested Selector"), lookahead;
        }
        "Colon", Normal {
            Spaces => Normal;
            use comments;
            Char(':') => Char, PopPush(1, "Value");
            otherwise Pop(1);
        }
        // A value ends at `;` or before the `}` of the block.
        "Value", Normal {
            Char(';') => Operator, Pop(1);
            Char('}') => Normal, Pop(1), lookahead;
            include "Value Rules";
        }
        "Value Rules", Normal {
            use comments;
            Char('"') => String, Push("Double Quoted");
            Char('\'') => String, Push("Single Quoted");
            Re("!(?:important)?") => Attribute;
            Re(HEX_COLOR) => Constant;
            use number;
            Re(r"[\w-]+\(") => Normal, Push("Function Name"), lookahead;
            Char('(') => Function, Push("Arguments");
            words_i "colors" Constant, "value keywords" BuiltIn, "values" DecVal;
            Re(r"[-+]?[0-9]+\.[\w.-]+|[uU]\+[0-9A-Fa-f-]+|[\w-]+\s*") => DecVal;
            Char(',') => Operator;
        }
        "Function Name", Normal {
            Str("url(") => Function, PopPush(1, "Url");
            Str("var(") => Function, PopPush(1, "Var");
            Str("env(") => Function, PopPush(1, "Env");
            Str("calc(") => Function, PopPush(1, "Calc");
            KwI("functions") => Function, PopPush(1, "Function Open");
            Re(r"[\w-]+") => Normal, PopPush(1, "Function Open");
        }
        "Function Open", Normal {
            Char('(') => Function, PopPush(1, "Arguments");
            otherwise Pop(1);
        }
        "Arguments", Normal {
            Char(')') => Function, Pop(1);
            AnyOf(";{") => Error, Pop(2);
            include "Value Rules";
        }
        // Only `calc()` has operators.
        "Calc", Normal {
            Char(')') => Function, Pop(1);
            Char('(') => Normal, Push("Calc Parentheses");
            Re(r"[+*/]|-(?=\s)") => Operator;
            include "Value Rules";
        }
        "Calc Parentheses", Normal {
            Char(')') => Normal, Pop(1);
            Char('(') => Normal, Push("Calc Parentheses");
            Re(r"[+*/]|-(?=\s)") => Operator;
            include "Value Rules";
        }
        "Url", Normal {
            Char(')') => Function, Pop(1);
            Re(r#""[^"]*"?|'[^']*'?"#) => String;
            Re(r#"[^\s)"'][^)]*"#) => String;
        }
        "Var", Normal {
            Char(')') => Function, Pop(1);
            Re(r"--[\w-]*") => Variable;
            AnyOf(";{") => Error, Pop(2);
            include "Value Rules";
        }
        "Env", Normal {
            Char(')') => Function, Pop(1);
            Re(r"[\w-]+") => Normal, PopPush(1, "Arguments");
        }
        "Double Quoted", String { use escapes; Char('"') => String, Pop(1); end Pop(1); }
        "Single Quoted", String { use escapes; Char('\'') => String, Pop(1); end Pop(1); }
        "Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
    }
}

fn at_rule_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // `@media`, `@import`, `@supports`, `@container`: a media query,
        // then a block of top-level rules.
        "Media Query", Normal {
            use comments;
            Char(';') => Operator, Pop(1);
            Char('{') => Normal, PopPush(1, "Block");
            Char('"') => String, Push("Double Quoted");
            Char('\'') => String, Push("Single Quoted");
            Str("url(") => Function, Push("Url");
            words_i "media operators" Keyword, "media types" Annotation;
            Char('(') => Function, Push("Media Feature");
        }
        "Media Feature", Normal {
            Char(')') => Function, Pop(1);
            Char('(') => Function, Push("Media Feature");
            KwI("media features") => Keyword, Push("Feature Colon");
            KwI("properties") => Keyword, Push("Feature Colon");
            words_i "media operators" Keyword;
            AnyOf("<>=") => Operator;
            Char(':') => Char, Push("Feature Value");
            include "Value Rules";
        }
        "Feature Colon", Normal {
            Spaces => Normal;
            Char(':') => Char, PopPush(1, "Feature Value");
            otherwise Pop(1);
        }
        "Feature Value", Normal {
            Char(')') => Function, Pop(2);
            AnyOf(";{") => Error, Pop(3);
            Re(r"hover\b") => Keyword;
            include "Value Rules";
        }
        "Block", Normal { Char('}') => Normal, Pop(1); include "Base"; }
        // `@font-face` and `@page`: declarations.
        "At Declarations", Normal {
            Char('{') => Normal, PopPush(1, "Rule");
            Char(';') => Operator, Pop(1);
            include "Selector Rules";
        }
        "Keyframes Name", Normal {
            Char('{') => Normal, PopPush(1, "Keyframes");
            Char(';') => Operator, Pop(1);
        }
        "Keyframes", Normal {
            use comments;
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Rule");
            Re(r"(?:from|to)\b|[0-9]+(?:\.[0-9]+)?%") => DecVal;
            Char(',') => Operator;
        }
        // Other at-rules continue with the selector rules.
        "At Rule", Normal {
            Char(';') => Operator, Pop(1);
            Char('{') => Normal, PopPush(1, "Rule");
            Char('"') => String, Push("Double Quoted");
            Char('\'') => String, Push("Single Quoted");
            Str("url(") => Function, Push("Url");
            Char('(') => Function, Push("Media Feature");
            include "Selector";
        }
    }
}

/// A `/* */` comment; `//` is an error to the end of the line.
fn comments(c: Ctx) -> Ctx {
    c.rule(M::Str("/*"), Comment, Push("Comment"))
        .rule(M::Re("//.*"), Error, Stay)
}

fn escapes(c: Ctx) -> Ctx {
    c.rule(M::Re(r"\\(?:[0-9A-Fa-f]{1,6}|.)"), SpecialChar, Stay)
}

/// A number before a word delimiter, and its unit.
fn number(c: Ctx) -> Ctx {
    c.rule(M::Re(NUMBER), DecVal, Push("Unit"))
}

impl Lang {
    /// The context of the unit after a number.
    fn unit(self) -> Lang {
        contexts! { self;
            "Unit", Normal { Re(UNIT) => DataType, Pop(1); otherwise Pop(1); }
        }
    }
}

const NUMBER: &str = concat!(
    r"[-+]?\.?[0-9]+(?:\.[0-9]+){0,2}(?:[eE][-+]?[0-9]+)?",
    r"(?=(?:%|cap|ch|cm|cqb|cqh|cqi|cqmax|cqmin|cqw|deg|dpcm|dpi|dppx|em|ex|fr|grad|Hz|ic|in",
    r"|kHz|lh|mm|ms|pc|pt|px|Q|rad|rem|rlh|s|turn|vb|vh|vi|vmax|vmin|vw|x)?(?![\w-]|\.[0-9]))"
);

/// The units that the oracle highlights after a number.
const UNIT: &str = concat!(
    r"(?:%|cap|ch|cm|cqb|cqh|cqi|cqmax|cqmin|cqw|deg|dpcm|dpi|dppx|em|ex|fr|grad|Hz|ic|in",
    r"|kHz|lh|mm|ms|pc|pt|px|Q|rad|rem|rlh|s|turn|vb|vh|vi|vmax|vmin|vw|x)(?![\w-])"
);

const HEX_COLOR: &str = "#(?:[0-9A-Fa-f]{8}|[0-9A-Fa-f]{6}|[0-9A-Fa-f]{4}|[0-9A-Fa-f]{3})";

/// A quoted value of an attribute selector, with the white space after it.
const QUOTED_VALUE: &str = r#"(?:"[^"]*"|'[^']*')\s*"#;

const FUNCTIONS: &str = "
    abs acos annotation asin atan atan2 attr blur brightness calc character-variant circle clamp
    color color-mix conic-gradient contrast cos counter counters cross-fade device-cmyk drop-shadow
    ellipse env exp fit-content format grayscale hsl hsla hue-rotate hwb hypot image image-set inset
    invert lab lch linear-gradient local log matrix matrix3d max min minmax mod oklab oklch opacity
    ornaments paint path perspective polygon pow radial-gradient rem repeat repeating-conic-gradient
    repeating-linear-gradient repeating-radial-gradient rgb rgba rotate rotate3d rotateX rotateY
    rotateZ round saturate scale scale3d scaleX scaleY scaleZ sepia sign sin skew skewX skewY sqrt
    styleset stylistic swash symbols tan tech translate translate3d translateX translateY translateZ
    url var
";

const MEDIA_FEATURES: &str = "
    -webkit-device-pixel-ratio any-hover any-pointer aspect-ratio color color-gamut color-index
    display-mode dynamic-range forced-colors grid height hover inverted-colors max-height max-width
    min-height min-width monochrome orientation overflow-block overflow-inline pointer
    prefers-color-scheme prefers-contrast prefers-reduced-motion resolution scripting update
    video-dynamic-range width
";

const PROPERTIES: &str = "font-synthesis-position page-orientation size-adjust";

const VALUES: &str = "false fit-content max-content true";
