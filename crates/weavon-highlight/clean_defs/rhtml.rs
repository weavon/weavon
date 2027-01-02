//! Clean-room RHTML syntax.

use super::{Ctx, Lang, M, Switch, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::RHTML)
        .weak_delims("?!")
        .list("keywords", KEYWORDS)
        .list("functions", FUNCTIONS)
        .list("values", "__FILE__ __LINE__ caller false nil self super true")
        .list("access control", "private protected public")
        .list("attribute definitions", "attr_accessor attr_reader attr_writer");
        "Normal", Normal {
            use erb;
            Char('%') => DataType, Push("Ruby Line");
            Str("<!--") => Comment, Push("Comment##HTML");
            Re(r"<!DOCTYPE[ \t]*") => DataType, Push("Doctype"), insensitive;
            Re(r"<script\b") => Keyword, Push("Script Tag"), insensitive;
            Re(r"<style\b") => Keyword, Push("Style Tag"), insensitive;
            Re(r"</?[A-Za-z][\w:.-]*") => Keyword, Push("Tag");
            Re(r"<\?[^>]*>") => Keyword;
            Char('<') => Error;
            include "Entity References##HTML";
        }
        "Doctype", Normal { Char('>') => DataType, Pop(1); }
        "Tag", Error { use attributes(Pop(1)); }
        "Script Tag", Error { use attributes(PopPush(1, "Script")); }
        "Style Tag", Error { use attributes(PopPush(1, "Style")); }
        "Attribute Value", Normal {
            use erb;
            Spaces => Normal;
            Char('"') => String, PopPush(1, "Double Quoted Attribute");
            Char('\'') => String, PopPush(1, "Single Quoted Attribute");
            Re(r"[^\s>]+") => String, Pop(1);
            otherwise Pop(1);
        }
        "Double Quoted Attribute", String { use quoted_attribute('"'); }
        "Single Quoted Attribute", String { use quoted_attribute('\''); }
        "Script", Normal { use code(r"</script\b"); include "Normal##JavaScript"; }
        "Style", Normal { use code(r"</style\b"); include "##CSS"; }
        "Ruby", Extension {
            Str("-%>") => DataType, Pop(1);
            Str("%>") => DataType, Pop(1);
            use ruby;
        }
        "Ruby Line", Extension { use ruby; end Pop(1); }
        "Scope", Extension {
            Re(r"[A-Z][A-Z0-9_]*\b") => Constant, Pop(1);
            Re(r"[a-z_]\w*[?!]?") => Attribute, Pop(1);
            otherwise Pop(1);
        }
        "Double Quoted", String {
            Re(r"\\.") => String;
            use interpolation;
            Char('"') => String, Pop(1);
        }
        "Single Quoted", VerbatimString {
            Re(r"\\[\\']") => String;
            Char('\'') => VerbatimString, Pop(1);
        }
        "Command", Information {
            Re(r"\\.") => Information;
            use interpolation;
            Char('`') => Information, Pop(1);
        }
        "Regex", SpecialString {
            Re(r"\\.") => SpecialString;
            use interpolation;
            Re("/[eimnoux]*") => SpecialString, Pop(1);
            end Pop(1);
        }
        "Interpolation", Normal { Char('}') => SpecialChar, Pop(1); include "Expr##Ruby"; }
    };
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

fn ruby(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"\s*(?:else|elsif)\b\s*") => Keyword;
        for literal in (LITERALS.iter()) { Re(literal.open) => Other, Push(literal.context); };
        // An operator can take the space before it, and `%`, `/`, `?` and
        // `:` are operators only between spaces.
        Re(r"\s#.*$") => Comment;
        Re(r"\s(?:!=?|[%/?:]\s)") => Char;
        Re(r"\s?\?\S") => DecVal;
        Spaces => Extension;
        Str("..") => Char;
        Re(r"\.[a-z_]\w*[?!]?") => Attribute;
        Str("::") => Char, Push("Scope");
        Str("%=") => Char;
        AnyOf("-+*<>=&|^~.[]{}") => Char;
        words "keywords" Keyword, "functions" Function, "values" DecVal, "access control" Attribute;
        words "attribute definitions" Other;
        Re(r"[A-Z][A-Z0-9_]+\b") => Constant;
        Re(r"[A-Z]\w+") => DataType;
        Re("0[xX][0-9a-fA-F_]+|0[bB][01_]+|0[0-7_]+") => BaseN;
        Re(r"[0-9][0-9_]*\.[0-9][0-9_]*(?:[eE][+-]?[0-9]+)?") => Float;
        Re(r"[0-9][0-9_]*") => DecVal;
        Re(r"[A-Za-z_]\w*[?!]?") => Extension;
        Re(r"@@?\w+") => Other;
        Re(r"\$(?:[A-Za-z_]\w*|[0-9]+|[^\sA-Za-z0-9_])") => Variable;
        Re(r":[A-Za-z_]\w*[?!]?") => Warning;
        Char('"') => String, Push("Double Quoted");
        Re(r"'(?:\\.|[^'\\])'") => Char;
        Char('\'') => VerbatimString, Push("Single Quoted");
        Char('`') => Information, Push("Command");
        Char('/') => SpecialString, Push("Regex");
    }
}

fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("#{"), SpecialChar, Push("Interpolation"))
        .rule(M::Re(r"#(?:@@?|\$)\w+"), SpecialChar, Stay)
}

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

/// The space before a literal is a part of the literal.
const LITERALS: [Literal; 12] = literals! {
    "[wW]", "", String, false;
    "q", "", VerbatimString, false;
    "Q?", "", String, true;
    "r", "[eimnoux]*", SpecialString, true;
};

fn erb(c: Ctx) -> Ctx {
    c.rule(M::Re(r"<%[-=]?"), DataType, Push("Ruby"))
}

fn code(c: Ctx, end: &'static str) -> Ctx {
    rules! { c;
        use end_tag(end);
        use erb;
        Char('%') => DataType, Push("Ruby Line"), first_non_space;
    }
}

/// The end tag of a `script` or `style` block. The tag ends at its `>`, as
/// the attributes of a tag do.
fn end_tag(c: Ctx, pattern: &'static str) -> Ctx {
    c.rule_with(
        M::Re(pattern),
        Keyword,
        PopPush(1, "Tag"),
        opts().insensitive(),
    )
}

fn attributes(c: Ctx, close: Switch) -> Ctx {
    rules! { c;
        Str("/>") => Keyword, Pop(1);
        Char('>') => Keyword, close;
        use erb;
        Spaces => Normal;
        Char('=') => Other, Push("Attribute Value");
    }
}

fn quoted_attribute(c: Ctx, quote: char) -> Ctx {
    rules! { c;
        Char(quote) => String, Pop(1);
        use erb;
        include "Entity References##HTML";
    }
}

const KEYWORDS: &str = "
    BEGIN END alias and begin break case class def defined? do else elsif end ensure for if in
    include module next not or redo rescue retry return then undef unless until when while yield
";

const FUNCTIONS: &str = "
    abort at_exit auto_discovery_link_tag auto_link autoload autoload? binding block_given?
    button_to cache capture catch check_box check_box_tag chomp chomp! chop chop! collection_select
    concat content_for content_tag country_options_for_select country_select current_page?
    date_select datetime_select debug define_javascript_functions distance_of_time_in_words
    draggable_element drop_receiving_element end_form_tag error_message_on error_messages_for
    escape_javascript eval evaluate_remote_response excerpt exec exit exit! fail file_field
    file_field_tag fork form form_remote_tag form_tag format getc gets global_variables gsub gsub! h
    hidden_field hidden_field_tag highlight image_path image_tag input iterator?
    javascript_include_tag javascript_tag lambda link_to link_to_function link_to_if link_to_remote
    link_to_unless link_to_unless_current load local_variables loop mail_to markdown method_missing
    number_to_currency number_to_human_size number_to_percentage number_to_phone
    number_with_delimiter number_with_precision observe_field observe_form open
    option_groups_from_collection_for_select options_for_select options_from_collection_for_select p
    password_field password_field_tag periodically_call_remote pluralize print printf proc putc puts
    radio_button radio_button_tag raise rand readline readlines render require sanitize scan select
    select_tag set_trace_func simple_format sleep sortable_element split sprintf srand
    start_form_tag stylesheet_link_tag sub sub! submit_tag submit_to_remote syscall system tag test
    text_area text_area_tag text_field text_field_tag textilize throw time_ago_in_words
    time_zone_options_for_select time_zone_select trace_var trap truncate untrace_var url_for
    visual_effect warn word_wrap
";
