//! Clean-room SCSS syntax. SASS includes its keyword lists.

mod lists;

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;
use lists::{ANNOTATIONS, AT_RULES, MEDIA_FEATURES, MEDIA_OPERATORS, OPERATORS, VALUE_KEYWORDS};
pub(super) use lists::{COLORS, COMMON_PROPERTIES, PROPERTIES, VALUES};

const FUNCTIONS: &str = "
    abs acos adjust-color alpha asin atan atan2 attr blue blur brightness calc circle clamp color
    color-mix conic-gradient contrast counter counters darken drop-shadow env fit-content grayscale
    green hsl hue hue-rotate image image-set index inset invert lighten linear-gradient local
    map-get matrix max min mix nth opacity paint path perspective polygon radial-gradient red repeat
    repeating-linear-gradient rgb rgba rotate round saturate saturation scale selector-nest sepia
    skew symbols tan translate unit url var
";
const PSEUDO_CLASSES: &str = "
    active any-link autofill checked current default defined dir disabled empty enabled first
    first-child first-of-type focus focus-visible focus-within fullscreen has host host-context
    hover in-range indeterminate invalid is lang last-child last-of-type left link local-link modal
    not nth-child nth-last-child nth-last-of-type nth-of-type only-child only-of-type optional
    out-of-range paused placeholder-shown playing read-only read-write required right root scope
    target user-invalid user-valid valid visited where
";
const SUB_PROPERTIES: &str = "
    accent action additive adjust after align alternates anchor area areas as ascent asian aspect
    attachment auto backdrop backface base basis before behavior bidi blend block block-start
    bottom-left bottom-right box box-decoration break caps caption caret cells change character
    chars clamp clip collapse color-adjust colors column combine composite composition count counter
    decoration delay depth descent distance duration east emoji emphasis empty end end-start events
    family feature feature-settings fill fill-color fill-mode fit flow forced function grow gutter
    hanging hyphenate image image-width increment indent index initial ink inline inline-style
    inside intrinsic items iteration justify kerning language last layout letter ligatures limit
    line line-clamp list math max min mix mode name numeric object optical orientation origin outset
    outside override overscroll paint palette path place play play-state pointer position-x
    position-y print property punctuation radius ratio rendering repeat reset row rows ruby rule
    scheme scroll scrollbar select self set settings shadow shape shrink side sizing skip slice
    small small-caps snap source space spacing span speak start state stop stretch stroke
    stroke-color stroke-width style synthesis tab table template text text-decoration-skip thickness
    threshold timing top-left top-right touch type underline unicode upright user value variant
    variation vertical weight white will word wrap writing
";
const VENDOR_PROPERTIES: &str = "
    -moz-box -ms-filter -ms-flex -ms-linear-gradient -ms-text-size-adjust -o-linear-gradient
    -webkit-box-reflect -webkit-linear-gradient -webkit-text-decoration-skip
    -webkit-text-size-adjust
";
const PSEUDO_ELEMENTS: &str = "
    after backdrop before cue cue-region first-letter first-line marker part placeholder selection
    slotted
";

const IDENT: M = M::Re(r"-?[\w-]+");
const VARIABLE: M = M::Re(r"\$[\w-]+");
const INTERPOLATION: M = M::Str("#{");
const ESCAPE: M = M::Re(r"\\(?:[0-9a-fA-F]{1,6}[ \t]?|.)");
const NUMBER: M = M::Re(r"(?:[0-9]*\.[0-9]+|[0-9]+)(?:[eE][+-]?[0-9]+)?");
const PSEUDO: M = M::Re(r"::?[\w-]+");
const PSEUDO_FUNCTION: M = M::Re(r"::?[\w-]+\(");

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::SCSS)
        .weak_delims("-")
        .additional_delims("@#$\"'")
        .list("annotations", ANNOTATIONS)
        .list("at-rules", AT_RULES)
        .list("colors", COLORS)
        .list("media features", MEDIA_FEATURES)
        .list("media operators", MEDIA_OPERATORS)
        .list("operators", OPERATORS)
        .list("properties", &[COMMON_PROPERTIES, PROPERTIES].join(" "))
        .list("value keywords", VALUE_KEYWORDS)
        .list("values", VALUES)
        .list("@page pseudo-classes", "blank first left recto right verso")
        .list("functions", FUNCTIONS)
        .list("loops", "from in through to")
        .list("media types", "all print screen speech")
        .list("pseudo-classes", PSEUDO_CLASSES)
        .list("pseudo-elements", PSEUDO_ELEMENTS)
        .list("special values", "false null true")
        .list("sub-properties", SUB_PROPERTIES)
        .list("vendor properties", VENDOR_PROPERTIES);
        "Normal", Normal {
            include "Common";
            Word("@media") => Import, Push("Media");
            Word("@import") => Import, Push("Media");
            Word("@page") => Import, Push("Page");
            Word("@supports") => Import, Push("Supports");
            Word("@keyframes") => Import, Push("Keyframes");
            Re(r"@(?:if|else|while)\b") => Import, Push("Condition");
            Re(r"@(?:each|for)\b") => Import, Push("Loop");
            Re(r"@(?:function|include|mixin|return|use|forward)\b") => Import, Push("Expression");
            Char('@') => Import, Push("At Rule");
            Re(r"(?<![\w-])--[\w-]+(?=[ \t]*:)") => Variable, Push("Declaration"), lookahead;
            Re(r"\$[\w-]+(?=[ \t]*:)") => Variable, Push("Declaration"), lookahead;
            Re(r"(?<![\w-])[\w-]+(?=[ \t]*:)") => Normal, Push("Property"), lookahead;
            include "Selectors";
            Char(':') => Char, Push("Value");
            matcher IDENT => Normal;
        }
        "Property", Normal {
            KwI("properties") => Keyword, PopPush(1, "Declaration");
            KwI("vendor properties") => Keyword, PopPush(1, "Declaration");
            KwI("sub-properties") => Keyword, PopPush(1, "Declaration");
            matcher IDENT => Normal, PopPush(1, "After Selector Word");
        }
        "After Selector Word", Normal {
            Re(r"::?[\w-]+(?=\(|[ \t]*[,{])") => Normal, Pop(1), lookahead;
            Str("::") => Information, PopPush(1, "Pseudo Name");
            Char(':') => Char, PopPush(1, "Value");
            Spaces => Normal;
            leave Pop(1);
        }
        "Pseudo Name", Information { Re(r"[\w-]+") => Information, Pop(1); leave Pop(1); }
        "Declaration", Normal {
            matcher VARIABLE => Variable;
            Re(r"--[\w-]+") => Variable;
            Char(':') => Char, PopPush(1, "Value");
            Spaces => Normal;
            leave Pop(1);
        }
        "Value", Normal {
            include "End Statement";
            Char('(') => Normal, Push("Map");
            include "Values";
        }
        "Map", Normal {
            Char(')') => Normal, Pop(1);
            Char('(') => Normal, Push("Map");
            include "Values";
        }
        "Expression", Normal { include "End Statement"; Word("as") => Keyword; include "Values"; }
    };
    let lang = at_rule_contexts(lang);
    let lang = selector_contexts(lang);
    let lang = value_contexts(lang);
    common::slash_comment_contexts(lang).build()
}

fn at_rule_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Condition", Normal {
            include "End Statement";
            matcher VARIABLE => Variable;
            words "operators" Operator;
            matcher NUMBER => DecVal, Push("Unit");
            include "Operators";
            include "Common";
            matcher IDENT => Normal;
        }
        "Loop", Normal {
            include "End Statement";
            matcher VARIABLE => Variable;
            words "loops" Keyword;
            matcher NUMBER => DecVal, Push("Unit");
            include "Common";
            include "Operators";
            matcher IDENT => Normal;
        }
        "At Rule", Import { Re(r"[\w-]+") => Import, Pop(1); leave Pop(1); }
        "Media", Normal {
            include "End Statement";
            include "Common";
            words_i "media types" Annotation, "media operators" Keyword;
            Char('(') => Function, Push("Media Feature");
            Str("url(") => Function, Push("Url");
            matcher IDENT => Normal;
        }
        "Media Feature", Normal {
            Char(')') => Function, Pop(1);
            words_i "media features" Keyword;
            Char(':') => Char;
            include "Values";
        }
        "Supports", Normal {
            include "End Statement";
            words_i "media operators" Keyword;
            Char('(') => Function, Push("Supports Feature");
            include "Common";
        }
        "Supports Feature", Normal {
            Char(')') => Function, Pop(1);
            KwI("properties") => Keyword, Push("Parameter Value");
            include "Values";
        }
        "Page", Normal {
            include "End Statement";
            Re(r":[\w-]+") => Information;
            include "Selectors";
        }
        "Keyframes", Normal {
            Char('{') => Normal, PopPush(1, "Keyframe Selectors");
            Char(';') => Operator, Pop(1);
            include "Common";
        }
        "Keyframe Selectors", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Keyframe Block");
            Re(r"(?<![\d.])(?:[0-9]*\.[0-9]+|[0-9]+)%") => DecVal;
            Word("from") => DecVal;
            Word("to") => DecVal;
            Char(',') => Operator;
            include "Common";
        }
        "Keyframe Block", Normal { Char('}') => Normal, Pop(1); include "Normal"; }
    }
}

fn selector_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Selectors", Normal {
            matcher PSEUDO_FUNCTION => Information, Push("Pseudo Arguments");
            matcher PSEUDO => Information;
            Char('(') => Information, Push("Pseudo Arguments");
            Re(r"\.(?:[\w-]+|(?=#\{))") => Function;
            Re(r"#[-\w]+") => Preprocessor;
            Re(r"%[\w-]+") => BuiltIn;
            Char('[') => Extension, Push("Selector Attribute");
            AnyOf(",;") => Operator;
            include "Operators";
        }
        "Pseudo Arguments", Normal {
            Char(')') => Information, Pop(1);
            include "Common";
            include "Selectors";
        }
        "Selector Attribute", Normal {
            Char(']') => Extension, Pop(1);
            Re(r"[~|^$*]?=") => Operator;
            include "Common";
            matcher IDENT => SpecialString;
        }
        "End Statement", Normal {
            Char(';') => Operator, Pop(1);
            Char('{') => Normal, Pop(1);
            Char('}') => Normal, Pop(1), lookahead;
        }
    }
}

fn value_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Values", Normal {
            include "Common";
            Str("url(") => Function, Push("Url");
            Re(r"(?<![\w-])[A-Za-z_-][\w-]*\.(?=[A-Za-z_])") => Normal;
            Re(r"(?<![\w-])[A-Za-z_-][\w-]*\(") => Function, Push("Function");
            Re(concat!(r"#[0-9a-fA-F]{8}\b|#[0-9a-fA-F]{6}\b", r"|#[0-9a-fA-F]{4}\b|#[0-9a-fA-F]{3}\b")) => Constant;
            matcher NUMBER => DecVal, Push("Unit");
            matcher VARIABLE => Variable;
            Word("revert-layer") => BuiltIn;
            words "value keywords" BuiltIn;
            words_i "values" DecVal, "colors" Constant;
            Char(',') => Operator;
            include "Operators";
            matcher IDENT => Normal;
        }
        "Function", Normal {
            Char(')') => Function, Pop(1);
            matcher VARIABLE => Variable, Push("Parameter Value");
            Char('(') => Normal, Push("Map");
            include "Values";
        }
        "Parameter Value", Normal { Char(':') => Char, Pop(1); Spaces => Normal; leave Pop(1); }
        "Unit", Normal {
            Re(concat!(r"%(?![\d.])|(?:ch|cm|deg|dpi|dpcm|dppx|em|ex|fr|grad|Hz|in|kHz|mm", r"|ms|pc|pt|px|rad|rem|s|turn|vh|vmax|vmin|vw)\b")) => DataType, Pop(1);
            leave Pop(1);
        }
        "Url", Normal {
            Char(')') => Function, Pop(1);
            Spaces => Normal;
            include "Common";
            Re(r#"[^\s'")#][^)"'#]*"#) => String;
        }
        "Operators", Normal { Re(r"==|!=|<=|>=|&&|\|\||[!+*/%<>=~&-]") => Operator; }
        "Common", Normal {
            use common::slash_comments;
            matcher INTERPOLATION => Operator, Push("Interpolation");
            Char('"') => String, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
            Re(r"!(?:default|global|important|optional)\b") => Attribute;
        }
        "Interpolation", Normal {
            Char('}') => Operator, Pop(1);
            include "Values";
            Char(':') => Char;
        }
        "Double Quote", String {
            Char('"') => String, Pop(1);
            matcher ESCAPE => SpecialChar;
            matcher INTERPOLATION => Operator, Push("Interpolation");
            end Pop(1);
        }
        "Single Quote", String {
            Char('\'') => String, Pop(1);
            matcher ESCAPE => SpecialChar;
            matcher INTERPOLATION => Operator, Push("Interpolation");
            end Pop(1);
        }
    }
}
