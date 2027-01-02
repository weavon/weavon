//! Clean-room Lua, from the Lua 5.4 reference manual and black-box runs of
//! the oracle. `SAS` includes the start context `Normal`. `end` is a
//! keyword when it closes a function and control flow when it closes a
//! block, so each `function`, `if` and `do` pushes a context. The word
//! lists hold the names of the manual that the oracle highlights.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::LUA)
        .weak_delims(".")
        .additional_delims("#\"'")
        .list("end", "end")
        .list("block", "do if")
        .list("repeat", "repeat")
        .list("until", "until")
        .list("function", "function")
        .list("local", "local")
        .list("keywords", "and global in not or")
        .list("control flow", CONTROL_FLOW)
        .list("functions", FUNCTIONS)
        .list("deprecated", DEPRECATED)
        .list("constants", CONSTANTS)
        .list("metamethods", METAMETHODS);
        "Normal", Normal { words "end" ControlFlow; use code; }
        "Function", Normal { Kw("end") => Keyword, Pop(1); use code; }
        "Block", Normal { Kw("end") => ControlFlow, Pop(1); use code; }
        "Repeat", Normal { Kw("until") => ControlFlow, Pop(1); words "end" ControlFlow; use code; }
        // The names after `local` are variables, also the names of the lists.
        "Local", Normal {
            Spaces => Normal;
            Kw("function") => Keyword, PopPush(1, "Function");
            Re(CONSTANT) => Constant, PopPush(1, "Local Rest");
            Re(r"[A-Za-z_][A-Za-z0-9_]*") => Variable, PopPush(1, "Local Rest");
            leave Pop(1);
        }
        "Local Rest", Normal {
            Spaces => Normal;
            Re("<(?:const|close)>") => Attribute;
            Re(r"<\w+>") => Error;
            Char(',') => Operator, PopPush(1, "Local");
            leave Pop(1);
        }
        // The first token after a line with an open string is an error.
        "Open String", Normal {
            Str("--") => Comment, PopPush(1, "Comment");
            Re(r#"\s+|[A-Za-z_][A-Za-z0-9_]*|[^\s"'()]+"#) => Error, Pop(1);
            otherwise Pop(1);
        }
        "Number Suffix", Normal { Re(r"\w+") => Error, Pop(1); }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            dynamic;
            Re(r"\]%1\]") => Comment, Pop(1), dynamic;
            Spaces => Comment;
            include "##Comments";
        }
        "Long String", VerbatimString { dynamic; Re(r"\]%1\]") => VerbatimString, Pop(1), dynamic; }
        "String", String {
            Re(ESCAPE) => SpecialChar;
            LineContinue('\\') => SpecialChar;
            Char('\\') => Error;
            Char('"') => String, Pop(1);
            end PopPush(1, "Open String");
        }
        "String SQ", String {
            Re(ESCAPE) => SpecialChar;
            LineContinue('\\') => SpecialChar;
            Char('\\') => Error;
            Char('\'') => String, Pop(1);
            end PopPush(1, "Open String");
        }
    }
    .build()
}

/// The rules of code in each block.
fn code(c: Ctx) -> Ctx {
    rules! { c;
        Re("^#!.*") => Comment;
        include "##DoxygenLua";
        Re(r"--\[(=*)\[") => Comment, Push("Block Comment");
        Str("--") => Comment, Push("Comment");
        Re(r"\[(=*)\[") => VerbatimString, Push("Long String");
        Char('"') => String, Push("String");
        Char('\'') => String, Push("String SQ");
        Kw("function") => Keyword, Push("Function");
        Kw("block") => ControlFlow, Push("Block");
        Kw("repeat") => ControlFlow, Push("Repeat");
        Kw("local") => Keyword, Push("Local");
        Re(r"(?:false|nil|true)(?![\w`$])") => Keyword;
        words "keywords" Keyword, "control flow" ControlFlow, "functions" Function, "deprecated" Error;
        words "constants" Variable, "metamethods" BuiltIn;
        Re(r#"[A-Za-z_][A-Za-z0-9_]*(?=\s*(?:[({"']|\[=*\[))"#) => Normal;
        Re(CONSTANT) => Constant;
        Re(r"[A-Za-z_][A-Za-z0-9_]*") => Variable;
        Re(NUMBER_WITH_SUFFIX) => DecVal, Push("Number Suffix");
        Re(NUMBER) => DecVal;
        Re(r"[-+.!]=|\+\+") => Error;
        AnyOf("+-*/%^#&~|<>=(){}[];:,.") => Operator;
    }
}

const CONSTANT: &str = r"[A-Z_][A-Z0-9_]*\b";

macro_rules! number {
    () => {
        concat!(
            r"0[xX](?:[0-9A-Fa-f]+\.?[0-9A-Fa-f]*|\.[0-9A-Fa-f]+)(?:[pP][-+]?[0-9]+)?",
            r"|(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]*)?"
        )
    };
}

/// A hexadecimal number also has the type `DecVal`, as in Pandoc.
const NUMBER: &str = number!();

const NUMBER_WITH_SUFFIX: &str = concat!("(?>", number!(), r")(?=\w)");

/// An escape sequence of a string.
const ESCAPE: &str = r#"\\(?:x[0-9A-Fa-f]{2}|[0-9]{1,3}|u\{[0-9A-Fa-f]+\}|[abfnrtvz\\"'])"#;

const CONTROL_FLOW: &str = "break do else elseif end for goto if repeat return then until while";

const FUNCTIONS: &str = "
    assert byte char close collectgarbage commit concat connect coroutine.close coroutine.create
    coroutine.isyieldable coroutine.resume coroutine.running coroutine.status coroutine.wrap
    coroutine.yield debug.debug debug.gethook debug.getinfo debug.getlocal debug.getmetatable
    debug.getregistry debug.getupvalue debug.getuservalue debug.sethook debug.setlocal
    debug.setmetatable debug.setupvalue debug.setuservalue debug.traceback debug.upvalueid
    debug.upvaluejoin dofile dump error escape execute fetch files find flush format getmetatable
    gmatch gsub insert io.close io.flush io.input io.lines io.open io.output io.popen io.read
    io.stderr io.stdin io.stdout io.tmpfile io.type io.write ipairs len lfs lines load loadfile
    lower match math.abs math.acos math.asin math.atan math.ceil math.cos math.deg math.exp
    math.floor math.fmod math.huge math.log math.max math.min math.modf math.rad math.random
    math.randomseed math.sin math.sqrt math.tan math.tointeger math.type move next os.clock os.date
    os.difftime os.execute os.exit os.getenv os.remove os.rename os.setlocale os.time os.tmpname
    pack package.loadlib package.searchpath packsize pairs pcall print rawequal rawget rawlen rawset
    read remove rep require reverse rollback seek select setmetatable setvbuf sort string.byte
    string.char string.dump string.find string.format string.gmatch string.gsub string.len
    string.lower string.match string.pack string.packsize string.rep string.reverse string.sub
    string.unpack string.upper sub table.concat table.insert table.move table.pack table.remove
    table.sort table.unpack tonumber tostring type unpack upper utf8.char utf8.codepoint utf8.codes
    utf8.len utf8.offset warn write xpcall zip
";

const DEPRECATED: &str = "
    _LOADED __ipairs foreach foreachi loadstring math.atan2 math.cosh math.frexp math.ldexp
    math.log10 math.pow math.sinh math.tanh string.gfind table.foreach table.foreachi table.getn
    table.setn
";

const CONSTANTS: &str = "
    _ENV _G _VERSION LUA_CPATH LUA_PATH math.maxinteger math.mininteger math.pi package.config
    package.cpath package.loaded package.path package.preload package.searchers utf8.charpattern
";

const METAMETHODS: &str = "
    __add __band __bnot __bor __bxor __call __close __concat __div __eq __gc __idiv __index __le
    __len __lt __metatable __mod __mode __mul __name __newindex __pairs __pow __shl __shr __sub
    __tostring __unm
";
