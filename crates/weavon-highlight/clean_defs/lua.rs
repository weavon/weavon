//! Clean-room Lua, from the Lua 5.4 reference manual and black-box runs of
//! the oracle. `SAS` includes the start context `Normal`. `end` is a
//! keyword when it closes a function and control flow when it closes a
//! block, so each `function`, `if` and `do` pushes a context. The word
//! lists hold the names of the manual that the oracle highlights.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    Lang::new(super::LUA)
        .weak_delims(".")
        .additional_delims("#\"'")
        .list("end", &["end"])
        .list("block", &["do", "if"])
        .list("repeat", &["repeat"])
        .list("until", &["until"])
        .list("function", &["function"])
        .list("local", &["local"])
        .list("keywords", KEYWORDS)
        .list("control flow", CONTROL_FLOW)
        .list("functions", FUNCTIONS)
        .list("deprecated", DEPRECATED)
        .list("constants", CONSTANTS)
        .list("metamethods", METAMETHODS)
        .context("Normal", Normal, |c| {
            code(c.rule(M::Kw("end"), ControlFlow, Stay))
        })
        .context("Function", Normal, |c| {
            code(c.rule(M::Kw("end"), Keyword, Pop(1)))
        })
        .context("Block", Normal, |c| {
            code(c.rule(M::Kw("end"), ControlFlow, Pop(1)))
        })
        .context("Repeat", Normal, |c| {
            code(
                c.rule(M::Kw("until"), ControlFlow, Pop(1))
                    .rule(M::Kw("end"), ControlFlow, Stay),
            )
        })
        // The names after `local` are variables, also the names of the lists.
        .context("Local", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Kw("function"), Keyword, PopPush(1, "Function"))
                .rule(M::Re(CONSTANT), Constant, PopPush(1, "Local Rest"))
                .rule(
                    M::Re(r"[A-Za-z_][A-Za-z0-9_]*"),
                    Variable,
                    PopPush(1, "Local Rest"),
                )
                .fallthrough(Pop(1))
                .line_end(Pop(1))
        })
        .context("Local Rest", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Re("<(?:const|close)>"), Attribute, Stay)
                .rule(M::Re(r"<\w+>"), Error, Stay)
                .rule(M::Char(','), Operator, PopPush(1, "Local"))
                .fallthrough(Pop(1))
                .line_end(Pop(1))
        })
        // The first token after a line with an open string is an error.
        .context("Open String", Normal, |c| {
            c.rule(M::Str("--"), Comment, PopPush(1, "Comment"))
                .rule(
                    M::Re(r#"\s+|[A-Za-z_][A-Za-z0-9_]*|[^\s"'()]+"#),
                    Error,
                    Pop(1),
                )
                .fallthrough(Pop(1))
        })
        .context("Number Suffix", Normal, |c| {
            c.rule(M::Re(r"\w+"), Error, Pop(1))
        })
        .context("Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .include("##Comments")
                .line_end(Pop(1))
        })
        .context("Block Comment", Comment, |c| {
            c.dynamic()
                .rule_with(M::Re(r"\]%1\]"), Comment, Pop(1), opts().dynamic())
                .rule(M::Spaces, Comment, Stay)
                .include("##Comments")
        })
        .context("Long String", VerbatimString, |c| {
            c.dynamic()
                .rule_with(M::Re(r"\]%1\]"), VerbatimString, Pop(1), opts().dynamic())
        })
        .context("String", String, |c| {
            c.rule(M::Re(ESCAPE), SpecialChar, Stay)
                .rule(M::LineContinue('\\'), SpecialChar, Stay)
                .rule(M::Char('\\'), Error, Stay)
                .rule(M::Char('"'), String, Pop(1))
                .line_end(PopPush(1, "Open String"))
        })
        .context("String SQ", String, |c| {
            c.rule(M::Re(ESCAPE), SpecialChar, Stay)
                .rule(M::LineContinue('\\'), SpecialChar, Stay)
                .rule(M::Char('\\'), Error, Stay)
                .rule(M::Char('\''), String, Pop(1))
                .line_end(PopPush(1, "Open String"))
        })
        .build()
}

/// The rules of code in each block.
#[cold]
fn code(c: Ctx) -> Ctx {
    c.rule(M::Re("^#!.*"), Comment, Stay)
        .include("##DoxygenLua")
        .rule(M::Re(r"--\[(=*)\["), Comment, Push("Block Comment"))
        .rule(M::Str("--"), Comment, Push("Comment"))
        .rule(M::Re(r"\[(=*)\["), VerbatimString, Push("Long String"))
        .rule(M::Char('"'), String, Push("String"))
        .rule(M::Char('\''), String, Push("String SQ"))
        .rule(M::Kw("function"), Keyword, Push("Function"))
        .rule(M::Kw("block"), ControlFlow, Push("Block"))
        .rule(M::Kw("repeat"), ControlFlow, Push("Repeat"))
        .rule(M::Kw("local"), Keyword, Push("Local"))
        .rule(M::Re(r"(?:false|nil|true)(?![\w`$])"), Keyword, Stay)
        .rule(M::Kw("keywords"), Keyword, Stay)
        .rule(M::Kw("control flow"), ControlFlow, Stay)
        .rule(M::Kw("functions"), Function, Stay)
        .rule(M::Kw("deprecated"), Error, Stay)
        .rule(M::Kw("constants"), Variable, Stay)
        .rule(M::Kw("metamethods"), BuiltIn, Stay)
        .rule(
            M::Re(r#"[A-Za-z_][A-Za-z0-9_]*(?=\s*(?:[({"']|\[=*\[))"#),
            Normal,
            Stay,
        )
        .rule(M::Re(CONSTANT), Constant, Stay)
        .rule(M::Re(r"[A-Za-z_][A-Za-z0-9_]*"), Variable, Stay)
        .rule(M::Re(NUMBER_WITH_SUFFIX), DecVal, Push("Number Suffix"))
        .rule(M::Re(NUMBER), DecVal, Stay)
        .rule(M::Re(r"[-+.!]=|\+\+"), Error, Stay)
        .rule(M::AnyOf("+-*/%^#&~|<>=(){}[];:,."), Operator, Stay)
}

/// A name in upper case.
const CONSTANT: &str = r"[A-Z_][A-Z0-9_]*\b";

macro_rules! number {
    () => {
        concat!(
            r"0[xX](?:[0-9A-Fa-f]+\.?[0-9A-Fa-f]*|\.[0-9A-Fa-f]+)(?:[pP][-+]?[0-9]+)?",
            r"|(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]*)?"
        )
    };
}

/// A number. All numbers are decimal values.
const NUMBER: &str = number!();

/// A number with letters after it.
const NUMBER_WITH_SUFFIX: &str = concat!("(?>", number!(), r")(?=\w)");

/// An escape sequence of a string.
const ESCAPE: &str = r#"\\(?:x[0-9A-Fa-f]{2}|[0-9]{1,3}|u\{[0-9A-Fa-f]+\}|[abfnrtvz\\"'])"#;

const KEYWORDS: &[&str] = &["and", "global", "in", "not", "or"];

const CONTROL_FLOW: &[&str] = &[
    "break", "do", "else", "elseif", "end", "for", "goto", "if", "repeat", "return", "then",
    "until", "while",
];

const FUNCTIONS: &[&str] = &[
    "assert",
    "byte",
    "char",
    "close",
    "collectgarbage",
    "commit",
    "concat",
    "connect",
    "coroutine.close",
    "coroutine.create",
    "coroutine.isyieldable",
    "coroutine.resume",
    "coroutine.running",
    "coroutine.status",
    "coroutine.wrap",
    "coroutine.yield",
    "debug.debug",
    "debug.gethook",
    "debug.getinfo",
    "debug.getlocal",
    "debug.getmetatable",
    "debug.getregistry",
    "debug.getupvalue",
    "debug.getuservalue",
    "debug.sethook",
    "debug.setlocal",
    "debug.setmetatable",
    "debug.setupvalue",
    "debug.setuservalue",
    "debug.traceback",
    "debug.upvalueid",
    "debug.upvaluejoin",
    "dofile",
    "dump",
    "error",
    "escape",
    "execute",
    "fetch",
    "files",
    "find",
    "flush",
    "format",
    "getmetatable",
    "gmatch",
    "gsub",
    "insert",
    "io.close",
    "io.flush",
    "io.input",
    "io.lines",
    "io.open",
    "io.output",
    "io.popen",
    "io.read",
    "io.stderr",
    "io.stdin",
    "io.stdout",
    "io.tmpfile",
    "io.type",
    "io.write",
    "ipairs",
    "len",
    "lfs",
    "lines",
    "load",
    "loadfile",
    "lower",
    "match",
    "math.abs",
    "math.acos",
    "math.asin",
    "math.atan",
    "math.ceil",
    "math.cos",
    "math.deg",
    "math.exp",
    "math.floor",
    "math.fmod",
    "math.huge",
    "math.log",
    "math.max",
    "math.min",
    "math.modf",
    "math.rad",
    "math.random",
    "math.randomseed",
    "math.sin",
    "math.sqrt",
    "math.tan",
    "math.tointeger",
    "math.type",
    "move",
    "next",
    "os.clock",
    "os.date",
    "os.difftime",
    "os.execute",
    "os.exit",
    "os.getenv",
    "os.remove",
    "os.rename",
    "os.setlocale",
    "os.time",
    "os.tmpname",
    "pack",
    "package.loadlib",
    "package.searchpath",
    "packsize",
    "pairs",
    "pcall",
    "print",
    "rawequal",
    "rawget",
    "rawlen",
    "rawset",
    "read",
    "remove",
    "rep",
    "require",
    "reverse",
    "rollback",
    "seek",
    "select",
    "setmetatable",
    "setvbuf",
    "sort",
    "string.byte",
    "string.char",
    "string.dump",
    "string.find",
    "string.format",
    "string.gmatch",
    "string.gsub",
    "string.len",
    "string.lower",
    "string.match",
    "string.pack",
    "string.packsize",
    "string.rep",
    "string.reverse",
    "string.sub",
    "string.unpack",
    "string.upper",
    "sub",
    "table.concat",
    "table.insert",
    "table.move",
    "table.pack",
    "table.remove",
    "table.sort",
    "table.unpack",
    "tonumber",
    "tostring",
    "type",
    "unpack",
    "upper",
    "utf8.char",
    "utf8.codepoint",
    "utf8.codes",
    "utf8.len",
    "utf8.offset",
    "warn",
    "write",
    "xpcall",
    "zip",
];

const DEPRECATED: &[&str] = &[
    "_LOADED",
    "__ipairs",
    "foreach",
    "foreachi",
    "loadstring",
    "math.atan2",
    "math.cosh",
    "math.frexp",
    "math.ldexp",
    "math.log10",
    "math.pow",
    "math.sinh",
    "math.tanh",
    "string.gfind",
    "table.foreach",
    "table.foreachi",
    "table.getn",
    "table.setn",
];

const CONSTANTS: &[&str] = &[
    "_ENV",
    "_G",
    "_VERSION",
    "LUA_CPATH",
    "LUA_PATH",
    "math.maxinteger",
    "math.mininteger",
    "math.pi",
    "package.config",
    "package.cpath",
    "package.loaded",
    "package.path",
    "package.preload",
    "package.searchers",
    "utf8.charpattern",
];

const METAMETHODS: &[&str] = &[
    "__add",
    "__band",
    "__bnot",
    "__bor",
    "__bxor",
    "__call",
    "__close",
    "__concat",
    "__div",
    "__eq",
    "__gc",
    "__idiv",
    "__index",
    "__le",
    "__len",
    "__lt",
    "__metatable",
    "__mod",
    "__mode",
    "__mul",
    "__name",
    "__newindex",
    "__pairs",
    "__pow",
    "__shl",
    "__shr",
    "__sub",
    "__tostring",
    "__unm",
];
