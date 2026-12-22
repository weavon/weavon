//! Clean-room RHTML syntax.

use super::{Ctx, Lang, M, Switch, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::RHTML)
        .weak_delims("?!")
        .list("keywords", KEYWORDS)
        .list("functions", FUNCTIONS)
        .list("values", VALUES)
        .list("access control", &["private", "protected", "public"])
        .list(
            "attribute definitions",
            &["attr_accessor", "attr_reader", "attr_writer"],
        )
        .context("Normal", Normal, |c| {
            erb(c)
                .rule(M::Char('%'), DataType, Push("Ruby Line"))
                .rule(M::Str("<!--"), Comment, Push("Comment##HTML"))
                .rule_with(
                    M::Re(r"<!DOCTYPE[ \t]*"),
                    DataType,
                    Push("Doctype"),
                    opts().insensitive(),
                )
                .rule_with(
                    M::Re(r"<script\b"),
                    Keyword,
                    Push("Script Tag"),
                    opts().insensitive(),
                )
                .rule_with(
                    M::Re(r"<style\b"),
                    Keyword,
                    Push("Style Tag"),
                    opts().insensitive(),
                )
                .rule(M::Re(r"</?[A-Za-z][\w:.-]*"), Keyword, Push("Tag"))
                .rule(M::Re(r"<\?[^>]*>"), Keyword, Stay)
                .rule(M::Char('<'), Error, Stay)
                .include("Entity References##HTML")
        })
        .context("Doctype", Normal, |c| {
            c.rule(M::Char('>'), DataType, Pop(1))
        })
        .context("Tag", Error, |c| attributes(c, Pop(1)))
        .context("Script Tag", Error, |c| attributes(c, PopPush(1, "Script")))
        .context("Style Tag", Error, |c| attributes(c, PopPush(1, "Style")))
        .context("Attribute Value", Normal, |c| {
            erb(c)
                .rule(M::Spaces, Normal, Stay)
                .rule(M::Char('"'), String, PopPush(1, "Double Quoted Attribute"))
                .rule(M::Char('\''), String, PopPush(1, "Single Quoted Attribute"))
                .rule(M::Re(r"[^\s>]+"), String, Pop(1))
                .fallthrough(Pop(1))
        })
        .context("Double Quoted Attribute", String, |c| {
            quoted_attribute(c, '"')
        })
        .context("Single Quoted Attribute", String, |c| {
            quoted_attribute(c, '\'')
        })
        .context("Script", Normal, |c| {
            code(c, r"</script\b").include("Normal##JavaScript")
        })
        .context("Style", Normal, |c| code(c, r"</style\b").include("##CSS"))
        .context("Ruby", Extension, |c| {
            ruby(
                c.rule(M::Str("-%>"), DataType, Pop(1))
                    .rule(M::Str("%>"), DataType, Pop(1)),
            )
        })
        // The code after a `%` that is not in a tag, to the line end.
        .context("Ruby Line", Extension, |c| ruby(c).line_end(Pop(1)))
        .context("Scope", Extension, |c| {
            c.rule(M::Re(r"[A-Z][A-Z0-9_]*\b"), Constant, Pop(1))
                .rule(M::Re(r"[a-z_]\w*[?!]?"), Attribute, Pop(1))
                .fallthrough(Pop(1))
        })
        .context("Double Quoted", String, |c| {
            interpolation(c.rule(M::Re(r"\\."), String, Stay)).rule(M::Char('"'), String, Pop(1))
        })
        .context("Single Quoted", VerbatimString, |c| {
            c.rule(M::Re(r"\\[\\']"), String, Stay)
                .rule(M::Char('\''), VerbatimString, Pop(1))
        })
        .context("Command", Information, |c| {
            interpolation(c.rule(M::Re(r"\\."), Information, Stay)).rule(
                M::Char('`'),
                Information,
                Pop(1),
            )
        })
        .context("Regex", SpecialString, |c| {
            interpolation(c.rule(M::Re(r"\\."), SpecialString, Stay))
                .rule(M::Re("/[eimnoux]*"), SpecialString, Pop(1))
                .line_end(Pop(1))
        })
        .context("Interpolation", Normal, |c| {
            c.rule(M::Char('}'), SpecialChar, Pop(1))
                .include("Expr##Ruby")
        });
    LITERALS
        .iter()
        .fold(lang, |lang, literal| {
            lang.context(literal.context, literal.attribute, |c| {
                let c = c.rule(M::Re(literal.close), Other, Pop(1));
                if literal.interpolates {
                    interpolation(c)
                } else {
                    c
                }
            })
        })
        .build()
}

#[cold]
fn ruby(c: Ctx) -> Ctx {
    let c = c.rule(M::Re(r"\s*(?:else|elsif)\b\s*"), Keyword, Stay);
    let c = LITERALS.iter().fold(c, |c, literal| {
        c.rule(M::Re(literal.open), Other, Push(literal.context))
    });
    // An operator can take the space before it, and `%`, `/`, `?` and
    // `:` are operators only between spaces.
    c.rule(M::Re(r"\s#.*$"), Comment, Stay)
        .rule(M::Re(r"\s(?:!=?|[%/?:]\s)"), Char, Stay)
        .rule(M::Re(r"\s?\?\S"), DecVal, Stay)
        .rule(M::Spaces, Extension, Stay)
        .rule(M::Str(".."), Char, Stay)
        .rule(M::Re(r"\.[a-z_]\w*[?!]?"), Attribute, Stay)
        .rule(M::Str("::"), Char, Push("Scope"))
        .rule(M::Str("%="), Char, Stay)
        .rule(M::AnyOf("-+*<>=&|^~.[]{}"), Char, Stay)
        .rule(M::Kw("keywords"), Keyword, Stay)
        .rule(M::Kw("functions"), Function, Stay)
        .rule(M::Kw("values"), DecVal, Stay)
        .rule(M::Kw("access control"), Attribute, Stay)
        .rule(M::Kw("attribute definitions"), Other, Stay)
        .rule(M::Re(r"[A-Z][A-Z0-9_]+\b"), Constant, Stay)
        .rule(M::Re(r"[A-Z]\w+"), DataType, Stay)
        .rule(
            M::Re("0[xX][0-9a-fA-F_]+|0[bB][01_]+|0[0-7_]+"),
            BaseN,
            Stay,
        )
        .rule(
            M::Re(r"[0-9][0-9_]*\.[0-9][0-9_]*(?:[eE][+-]?[0-9]+)?"),
            Float,
            Stay,
        )
        .rule(M::Re(r"[0-9][0-9_]*"), DecVal, Stay)
        .rule(M::Re(r"[A-Za-z_]\w*[?!]?"), Extension, Stay)
        .rule(M::Re(r"@@?\w+"), Other, Stay)
        .rule(
            M::Re(r"\$(?:[A-Za-z_]\w*|[0-9]+|[^\sA-Za-z0-9_])"),
            Variable,
            Stay,
        )
        .rule(M::Re(r":[A-Za-z_]\w*[?!]?"), Warning, Stay)
        .rule(M::Char('"'), String, Push("Double Quoted"))
        .rule(M::Re(r"'(?:\\.|[^'\\])'"), Char, Stay)
        .rule(M::Char('\''), VerbatimString, Push("Single Quoted"))
        .rule(M::Char('`'), Information, Push("Command"))
        .rule(M::Char('/'), SpecialString, Push("Regex"))
}

#[cold]
fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("#{"), SpecialChar, Push("Interpolation"))
        .rule(M::Re(r"#(?:@@?|\$)\w+"), SpecialChar, Stay)
}

/// A `%` literal.
struct Literal {
    open: &'static str,
    close: &'static str,
    context: &'static str,
    attribute: TokenType,
    interpolates: bool,
}

macro_rules! literals {
    ($($kind:literal, $flags:literal, $attribute:ident, $interpolates:literal;)*) => {
        [$(
            literals!(@one $kind, r"\(", r"\)", $flags, " Parentheses", $attribute, $interpolates),
            literals!(@one $kind, r"\[", r"\]", $flags, " Brackets", $attribute, $interpolates),
            literals!(@one $kind, r"\{", r"\}", $flags, " Braces", $attribute, $interpolates),
        )*]
    };
    (@one $kind:literal, $open:literal, $close:literal, $flags:literal, $name:literal,
        $attribute:ident, $interpolates:literal) => {
        Literal {
            open: concat!(r"\s?%", $kind, $open),
            close: concat!($close, $flags),
            context: concat!($kind, $name),
            attribute: $attribute,
            interpolates: $interpolates,
        }
    };
}

/// The `%` literals; the space before a literal is a part of it.
const LITERALS: [Literal; 12] = literals! {
    "[wW]", "", String, false;
    "q", "", VerbatimString, false;
    "Q?", "", String, true;
    "r", "[eimnoux]*", SpecialString, true;
};

#[cold]
fn erb(c: Ctx) -> Ctx {
    c.rule(M::Re(r"<%[-=]?"), DataType, Push("Ruby"))
}

/// The content of a `script` or `style` element.
#[cold]
fn code(c: Ctx, end: &'static str) -> Ctx {
    erb(end_tag(c, end)).rule_with(
        M::Char('%'),
        DataType,
        Push("Ruby Line"),
        opts().first_non_space(),
    )
}

/// The end tag of a `script` or `style` block. The tag ends at its `>`, as
/// the attributes of a tag do.
#[cold]
fn end_tag(c: Ctx, pattern: &'static str) -> Ctx {
    c.rule_with(
        M::Re(pattern),
        Keyword,
        PopPush(1, "Tag"),
        opts().insensitive(),
    )
}

#[cold]
fn attributes(c: Ctx, close: Switch) -> Ctx {
    erb(c
        .rule(M::Str("/>"), Keyword, Pop(1))
        .rule(M::Char('>'), Keyword, close))
    .rule(M::Spaces, Normal, Stay)
    .rule(M::Char('='), Other, Push("Attribute Value"))
}

#[cold]
fn quoted_attribute(c: Ctx, quote: char) -> Ctx {
    erb(c.rule(M::Char(quote), String, Pop(1))).include("Entity References##HTML")
}

const KEYWORDS: &[&str] = &[
    "BEGIN", "END", "alias", "and", "begin", "break", "case", "class", "def", "defined?", "do",
    "else", "elsif", "end", "ensure", "for", "if", "in", "include", "module", "next", "not", "or",
    "redo", "rescue", "retry", "return", "then", "undef", "unless", "until", "when", "while",
    "yield",
];

const FUNCTIONS: &[&str] = &[
    "abort",
    "at_exit",
    "auto_discovery_link_tag",
    "auto_link",
    "autoload",
    "autoload?",
    "binding",
    "block_given?",
    "button_to",
    "cache",
    "capture",
    "catch",
    "check_box",
    "check_box_tag",
    "chomp",
    "chomp!",
    "chop",
    "chop!",
    "collection_select",
    "concat",
    "content_for",
    "content_tag",
    "country_options_for_select",
    "country_select",
    "current_page?",
    "date_select",
    "datetime_select",
    "debug",
    "define_javascript_functions",
    "distance_of_time_in_words",
    "draggable_element",
    "drop_receiving_element",
    "end_form_tag",
    "error_message_on",
    "error_messages_for",
    "escape_javascript",
    "eval",
    "evaluate_remote_response",
    "excerpt",
    "exec",
    "exit",
    "exit!",
    "fail",
    "file_field",
    "file_field_tag",
    "fork",
    "form",
    "form_remote_tag",
    "form_tag",
    "format",
    "getc",
    "gets",
    "global_variables",
    "gsub",
    "gsub!",
    "h",
    "hidden_field",
    "hidden_field_tag",
    "highlight",
    "image_path",
    "image_tag",
    "input",
    "iterator?",
    "javascript_include_tag",
    "javascript_tag",
    "lambda",
    "link_to",
    "link_to_function",
    "link_to_if",
    "link_to_remote",
    "link_to_unless",
    "link_to_unless_current",
    "load",
    "local_variables",
    "loop",
    "mail_to",
    "markdown",
    "method_missing",
    "number_to_currency",
    "number_to_human_size",
    "number_to_percentage",
    "number_to_phone",
    "number_with_delimiter",
    "number_with_precision",
    "observe_field",
    "observe_form",
    "open",
    "option_groups_from_collection_for_select",
    "options_for_select",
    "options_from_collection_for_select",
    "p",
    "password_field",
    "password_field_tag",
    "periodically_call_remote",
    "pluralize",
    "print",
    "printf",
    "proc",
    "putc",
    "puts",
    "radio_button",
    "radio_button_tag",
    "raise",
    "rand",
    "readline",
    "readlines",
    "render",
    "require",
    "sanitize",
    "scan",
    "select",
    "select_tag",
    "set_trace_func",
    "simple_format",
    "sleep",
    "sortable_element",
    "split",
    "sprintf",
    "srand",
    "start_form_tag",
    "stylesheet_link_tag",
    "sub",
    "sub!",
    "submit_tag",
    "submit_to_remote",
    "syscall",
    "system",
    "tag",
    "test",
    "text_area",
    "text_area_tag",
    "text_field",
    "text_field_tag",
    "textilize",
    "throw",
    "time_ago_in_words",
    "time_zone_options_for_select",
    "time_zone_select",
    "trace_var",
    "trap",
    "truncate",
    "untrace_var",
    "url_for",
    "visual_effect",
    "warn",
    "word_wrap",
];

const VALUES: &[&str] = &[
    "__FILE__", "__LINE__", "caller", "false", "nil", "self", "super", "true",
];
