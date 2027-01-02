//! Clean-room Tcl/Tk syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const COMMANDS: &str = "
    after append apply array bell binary bind break button canvas chan checkbutton clock close
    concat coroutine destroy dict encoding entry env eof error eval exec expr fblocked fconfigure
    fcopy file fileevent flush focus format frame gets glob global grid incr info interp join label
    lappend lassign lindex linsert list listbox llength lmap load lrange lrepeat lreplace lreverse
    lsearch lset lsort menu message namespace open pack package pid place proc puts pwd radiobutton
    read regexp regsub rename scale scan scrollbar seek set socket source split string subst
    tailcall tell text time tk toplevel trace unknown unset update uplevel upvar variable vwait wm
";
const CONTROL: &str = "
    catch continue else elseif exit for foreach if return switch throw try while yield yieldto
";
const OPTIONS: &str = "
    default exists forget get ifneeded name names present provide require vcompare versions
    vsatisfies x y
";

const VARIABLE: M = M::Re(r"\$(?:\{[^{}]+\}|(?:\w|::)+)");

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::TCL)
        .additional_delims(":")
        .weak_delims("-")
        .list("commands", COMMANDS)
        .list("control", CONTROL)
        .list("options", OPTIONS);
        "Normal", Normal {
            Char('#') => Comment, Push("Hash Comment"), first_non_space;
            Char(';') => Normal, Push("Command Start");
            Spaces => Normal;
            matcher VARIABLE => DataType;
            AnyOf("{}[]") => Keyword;
            Char('"') => String, Push("String");
            Re(r"\\.") => Char;
            Re(r"(?<!\w)(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"(?<!\w)[0-9]+") => DecVal;
            Re(r"::|==|!=|<=|>=|&&|\|\||\*\*|[:+*/%<>=!&|^~]") => Operator;
            include "Words";
        }
        "Command Start", Normal {
            Spaces => Normal;
            Char('#') => Comment, PopPush(1, "Hash Comment");
            leave Pop(1);
        }
        "Words", Normal {
            use common::word_list_rules(&[("control", ControlFlow), ("commands", Keyword), ("options", Other)]);
        }
        "String", String {
            Char('"') => String, Pop(1);
            Re(r"\\.") => Char;
            matcher VARIABLE => DataType;
        }
    };
    common::hash_comment_context(lang).build()
}
