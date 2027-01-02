//! Build-time clean-room syntax definitions (`MIT OR Apache-2.0`).
//!
//! Each language builds into a compact [`CleanSyntax`] intermediate form that
//! `build.rs` packs into `syntaxes.bin`. At run time, `src/clean/mod.rs` decodes
//! a language at its first use.

/// Adds rows to a context builder. `Matcher => attribute, switch, options;` is
/// a rule, and a rule without a switch stays in the context.
macro_rules! rules {
    ($c:expr;) => { $c };
    ($c:expr; include $target:expr; $($rest:tt)*) => { rules!($c.include($target); $($rest)*) };
    ($c:expr; end $to:expr; $($rest:tt)*) => { rules!($c.line_end($to); $($rest)*) };
    ($c:expr; otherwise $to:expr; $($rest:tt)*) => { rules!($c.fallthrough($to); $($rest)*) };
    ($c:expr; leave $to:expr; $($rest:tt)*) => {
        rules!($c.fallthrough($to).line_end($to); $($rest)*)
    };
    ($c:expr; empty $to:expr; $($rest:tt)*) => { rules!($c.line_empty($to); $($rest)*) };
    ($c:expr; if $cond:expr => { $($then:tt)* } $(else { $($other:tt)* })?; $($rest:tt)*) => {
        rules!({
            let c = $c;
            if $cond { rules!(c; $($then)*) } else { rules!(c; $($($other)*)?) }
        }; $($rest)*)
    };
    ($c:expr; for $item:pat in ($items:expr) { $($rows:tt)* }; $($rest:tt)*) => {
        rules!($items.fold($c, |c, $item| rules!(c; $($rows)*)); $($rest)*)
    };
    ($c:expr; dynamic; $($rest:tt)*) => { rules!($c.dynamic(); $($rest)*) };
    ($c:expr; use |$name:ident| $body:expr; $($rest:tt)*) => {
        rules!({ let $name = $c; $body }; $($rest)*)
    };
    ($c:expr; use $($f:ident)::+; $($rest:tt)*) => { rules!($($f)::+($c); $($rest)*) };
    ($c:expr; use $($f:ident)::+($($arg:expr),*); $($rest:tt)*) => {
        rules!($($f)::+($c, $($arg),*); $($rest)*)
    };
    ($c:expr; words $($list:literal $attr:ident),*; $($rest:tt)*) => {
        rules!($c$(.rule(M::Kw($list), $attr, Stay))*; $($rest)*)
    };
    ($c:expr; words_i $($list:literal $attr:ident),*; $($rest:tt)*) => {
        rules!($c$(.rule(M::KwI($list), $attr, Stay))*; $($rest)*)
    };
    ($c:expr; matcher $m:expr => $attr:expr $(, $to:expr)?; $($rest:tt)*) => {
        rules!($c.rule($m, $attr, rules!(@to $($to)?)); $($rest)*)
    };
    ($c:expr; pattern $re:expr => $attr:expr $(, $to:expr)?; $($rest:tt)*) => {
        rules!($c.rule_pattern($re, $attr, rules!(@to $($to)?)); $($rest)*)
    };
    ($c:expr; ahead $re:expr => $attr:expr $(, $to:expr)?; $($rest:tt)*) => {
        rules!($c.lookahead_pattern($re, $attr, rules!(@to $($to)?)); $($rest)*)
    };
    ($c:expr; $m:ident$(($($arg:expr),*))? => $attr:expr $(, $to:expr)?; $($rest:tt)*) => {
        rules!($c.rule(M::$m$(($($arg),*))?, $attr, rules!(@to $($to)?)); $($rest)*)
    };
    ($c:expr; $m:ident$(($($arg:expr),*))? => $attr:expr, $to:expr, with $opts:expr; $($rest:tt)*) => {
        rules!($c.rule_with(M::$m$(($($arg),*))?, $attr, $to, $opts); $($rest)*)
    };
    ($c:expr; $m:ident$(($($arg:expr),*))? => $attr:expr, $to:expr, $($opt:ident$(($n:expr))?).+; $($rest:tt)*) => {
        rules!($c.rule_with(M::$m$(($($arg),*))?, $attr, $to, $crate::clean_defs::opts()$(.$opt($($n)?))+); $($rest)*)
    };
    (@to) => { Stay };
    (@to $to:expr) => { $to };
}

/// Adds contexts to a language. Each context is its name, its attribute and its
/// `rules!` rows.
macro_rules! contexts {
    ($lang:expr; $($name:expr, $attr:tt { $($rows:tt)* })*) => {
        $lang$(.context($name, $attr, |c| rules!(c; $($rows)*)))*
    };
}

mod apache;
mod asm;
mod awk;
mod bash;
mod bibtex;
mod c;
mod clojure;
mod cmake;
mod common;
mod cpp;
mod cs;
mod css;
mod d;
mod diff;
mod dosbat;
mod dot;
mod dtd;
mod elixir;
mod erlang;
mod extra_array_math;
mod extra_docs;
mod extra_formats;
mod extra_functional;
mod extra_scripting;
mod extra_systems;
mod extra_web_xml;
mod fsharp;
mod glsl;
mod go;
mod groovy;
mod haml;
mod hamlet;
mod haskell;
mod html;
mod ini;
mod java;
mod javadoc;
mod javascript;
mod json;
mod kotlin;
mod latex;
mod literate_haskell;
mod lua;
mod makefile;
mod markdown;
mod matlab;
mod notebook;
mod objectivec;
mod objectivecpp;
mod ocaml;
mod octave;
mod opencl;
mod perl;
mod php;
mod prolog;
mod protobuf;
mod python;
mod r;
mod rest;
mod rhtml;
mod ruby;
mod scala;
mod scss;
mod sed;
mod sql;
mod systemverilog;
mod tcl;
mod tcsh;
mod toml;
mod verilog;
mod vhdl;
mod vue;
mod xml;
mod xslt;
mod yaml;

use std::collections::{BTreeMap, BTreeSet};

use crate::token::TokenType;
use crate::xml_encode::{put_str, put_varint, token_byte};

const STANDARD_DELIMS: &str = " \n\t.():!+,-<=>%&*/;?[]^{|}~\\";

#[derive(Clone, Copy)]
pub(crate) struct Language {
    pub(crate) name: &'static str,
    pub(crate) short_name: &'static str,
    pub(crate) extensions: &'static [&'static str],
}

type Definition = (Language, fn() -> CleanSyntax);

macro_rules! definitions {
    ($($id:ident: $build:path, $name:literal, $short:literal, $extensions:expr;)*) => {
        $(const $id: Language = Language {
            name: $name,
            short_name: $short,
            extensions: $extensions,
        };)*
        pub(crate) const DEFINITIONS: &[Definition] = &[$(($id, $build)),*];
    };
}

definitions! {
    ABC: extra_docs::abc, "ABC", "abc", &["*.abc"];
    ACTIONSCRIPT: extra_scripting::actionscript, "ActionScript", "actionscript", &["*.as"];
    ADA: extra_systems::ada, "Ada", "ada", &["*.adb", "*.ads", "*.ada", "*.a"];
    AGDA: extra_functional::agda, "Agda", "agda", &["*.agda"];
    APACHE: apache::syntax, "Apache Configuration", "apache", &[];
    ASN1: extra_formats::asn1, "ASN.1", "asn1", &["*.asn", "*.asn1"];
    ASP: extra_web_xml::asp, "ASP", "asp", &["*.asp"];
    ATS: extra_functional::ats, "ATS", "ats", &["*.dats", "*.sats", "*.hats"];
    AWK: awk::syntax, "AWK", "awk", &["*.awk"];
    BASH: bash::syntax, "Bash",
        "bash",
        &[
            "*.sh",
            "*.bash",
            "*.ebuild",
            "*.eclass",
            "*.exheres-0",
            "*.exlib",
        ];
    BIBTEX: bibtex::syntax, "BibTeX", "bibtex", &["*.bib"];
    BOO: extra_scripting::boo, "Boo", "boo", &["*.boo"];
    C: c::syntax, "C", "c", &["*.c", "*.h"];
    CPP: cpp::syntax, "C++",
            "cpp",
            &["*.cpp", "*.hpp", "*.cc", "*.hh", "*.cxx", "*.hxx", "*.H", "*.h++", "*.ccm", "*.cppm", "*.cxxm", "*.hcc", "*.inl", "*.ixx", "*.moc", "*.mpp", "*.pde"];
    CLOJURE: clojure::syntax, "Clojure", "clojure", &["*.clj", "*.cljs", "*.cljc"];
    CMAKE: cmake::syntax, "CMake", "cmake", &["*.cmake"];
    COLDFUSION: extra_web_xml::coldfusion, "ColdFusion", "coldfusion", &["*.cfm", "*.cfc", "*.cfml", "*.dbm"];
    CONTEXT: extra_docs::context_tex, "ConTeXt", "context", &["*.mkiv", "*.mkxl", "*.ctx", "*.mklx", "*.mkvi"];
    CRYSTAL: extra_scripting::crystal, "Crystal", "crystal", &["*.cr"];
    CURRY: extra_functional::curry, "Curry", "curry", &["*.curry"];
    GCC: cpp::gcc_extensions, "GCCExtensions", "gcc", &[];
    ISO_CPP: cpp::iso_cpp, "ISO C++", "isocpp", &["*.cu", "*.cuh", "*.ino"];
    CS: cs::syntax, "C#", "cs", &["*.cs", "*.ashx"];
    CSS: css::syntax, "CSS", "css", &["*.css"];
    D: d::syntax, "D", "d", &["*.d", "*.di", "*.DI"];
    DEBIAN_CONTROL: extra_formats::debian_control, "Debian Control", "debiancontrol", &[];
    DESKTOP: extra_formats::desktop, "desktop", "desktop", &["*.desktop", "*.kdelnk"];
    DIFF: diff::syntax, "Diff", "diff", &["*.diff", "*.patch", "*.rej", "*patch"];
    DJANGO_TEMPLATE: extra_web_xml::django_template, "Django HTML Template", "djangotemplate", &["*.htm"];
    DOSBAT: dosbat::syntax, "MS-DOS Batch", "dosbat", &["*.bat", "*.cmd"];
    DOT: dot::syntax, "dot", "dot", &["*.dot"];
    DTD: dtd::syntax, "DTD", "dtd", &["*.dtd"];
    EIFFEL: extra_systems::eiffel, "Eiffel", "eiffel", &["*.e"];
    ELIXIR: elixir::syntax, "Elixir", "elixir", &["*.ex", "*.exs"];
    ERLANG: erlang::syntax, "Erlang", "erlang", &["*.erl"];
    FASM: asm::fasm, "Intel x86 (FASM)", "fasm", &["*.fasm", "*.asm", "*.inc"];
    FSHARP: fsharp::syntax, "FSharp", "fsharp", &["*.fs", "*.fsi", "*.fsx"];
    GAP: extra_array_math::gap, "GAP", "gap", &["*.g", "*.gi", "*.gap", "*.gd"];
    GDSCRIPT: extra_scripting::gdscript, "GDScript", "gdscript", &["*.godot", "*.GODOT"];
    GLSL: glsl::syntax, "GLSL", "glsl", &["*.glsl", "*.vert", "*.frag", "*.geom", "*.gs", "*.tcs", "*.tes", "*.vs"];
    GNUASSEMBLER: asm::gnu_assembler, "GNU Assembler", "gnuassembler", &["*.s", "*.S"];
    GO: go::syntax, "Go", "go", &["*.go"];
    GROOVY: groovy::syntax, "Groovy", "groovy", &["*.groovy", "*.gradle", "*.gvy"];
    HAML: haml::syntax, "Haml", "haml", &["*.haml"];
    HAMLET: hamlet::syntax, "Hamlet", "hamlet", &["*.hamlet"];
    HASKELL: haskell::syntax, "Haskell", "haskell", &["*.hs", "*.chs"];
    HTML: html::syntax, "HTML", "html", &["*.html", "*.shtml", "*.shtm", "*.aspx"];
    IDL: extra_systems::idl, "IDL", "idl", &["*.idl"];
    IDRIS: extra_functional::idris, "Idris", "idris", &["*.idr"];
    INI: ini::syntax, "INI Files", "ini", &["*.ini", "*.cfg", "*.pls", "*.kcfgc"];
    J: extra_array_math::j_lang, "J", "j", &["*.ijs", "*.ijt", "*.ijx"];
    JAVA: java::syntax, "Java", "java", &["*.java"];
    JAVADOC: javadoc::syntax, "Javadoc", "javadoc", &[];
    JAVASCRIPT: javascript::syntax, "JavaScript", "javascript", javascript::EXTENSIONS;
    JIRA: extra_docs::jira, "Jira", "jira", &["*.jira"];
    JSON: json::syntax, "JSON",
        "json",
        &["*.json", "*.geojson", "*.gltf", "*.jsonl", "*.ndjson", "*.cast", "*.theme"];
    JSP: extra_web_xml::jsp, "JSP", "jsp", &["*.jsp"];
    K: extra_array_math::k_lang, "K", "k", &["*.k"];
    KOTLIN: kotlin::syntax, "Kotlin", "kotlin", &["*.kt", "*.kts"];
    LATEX: latex::syntax, "LaTeX",
        "latex",
        &[
            "*.tex", "*.ltx", "*.dtx", "*.sty", "*.cls", "*.bbx", "*.cbx", "*.lbx", "*.tikz",
            "*.pgf",
        ];
    LEX: extra_systems::lex, "Lex/Flex", "lex", &["*.l", "*.lex", "*.flex"];
    LILYPOND: extra_docs::lilypond, "LilyPond", "lilypond", &["*.ly", "*.ily", "*.ILY", "*.LY", "*.LYI", "*.lyi"];
    LITERATE_CURRY: extra_functional::literate_curry, "Literate Curry", "literatecurry", &["*.lcurry"];
    LITERATE_HASKELL: literate_haskell::syntax, "Literate Haskell", "literatehaskell", &["*.lhs"];
    LUA: lua::syntax, "Lua", "lua", &["*.lua", "*.rockspec"];
    MAKEFILE: makefile::syntax, "Makefile", "makefile", &["*.mk"];
    MANDOC: extra_formats::mandoc, "mandoc", "mandoc", &["*.1", "*.1m", "*.2", "*.3", "*.3x", "*.4", "*.5", "*.6", "*.7", "*.8", "*.tmac"];
    MARKDOWN: markdown::syntax, "Markdown", "markdown", &["*.md", "*.markdown", "*.mmd"];
    MATHEMATICA: extra_array_math::mathematica, "Mathematica", "mathematica", &["*.nb"];
    MATLAB: matlab::syntax, "Matlab", "matlab", &["*.m", "*.M"];
    MAXIMA: extra_array_math::maxima, "Maxima", "maxima", &["*.mac", "*.DEM", "*.MAC", "*.dem"];
    MEDIAWIKI: extra_docs::mediawiki, "MediaWiki", "mediawiki", &["*.mediawiki"];
    MESON: extra_scripting::meson, "Meson", "meson", &["meson.build", "meson_options.txt"];
    METAFONT: extra_docs::metafont, "Metafont", "metafont", &["*.mf", "*.mp", "*.mps"];
    MODULA3: extra_systems::modula3, "Modula-3", "modula3", &["*.m3", "*.i3", "*.mg", "*.ig"];
    MONOBASIC: extra_systems::monobasic, "MonoBasic", "monobasic", &["*.vb"];
    NASM: asm::nasm, "Intel x86 (NASM)", "nasm", &["*.nasm"];
    NOWEB: extra_docs::noweb, "noweb", "noweb", &["*.nw", "*.w"];
    OBJECTIVEC: objectivec::syntax, "Objective-C", "objectivec", &["*.m"];
    OBJECTIVECPP: objectivecpp::syntax, "Objective-C++", "objectivecpp", &["*.mm"];
    OCAML: ocaml::syntax, "Objective Caml", "ocaml", &["*.ml", "*.mli"];
    OCAMLLEX: extra_functional::ocamllex, "Objective Caml Ocamllex", "ocamllex", &["*.mll"];
    OCAMLYACC: extra_functional::ocamlyacc, "Objective Caml Ocamlyacc", "ocamlyacc", &["*.mly"];
    OCTAVE: octave::syntax, "Octave", "octave", &["*.octave", "*.m"];
    OPENCL: opencl::syntax, "OpenCL", "opencl", &["*.cl"];
    PASCAL: extra_systems::pascal, "Pascal", "pascal", &["*.p", "*.pas", "*.pp"];
    PERL: perl::syntax, "Perl", "perl", &["*.pl", "*.PL", "*.pm"];
    PHP: php::syntax, "PHP/PHP",
        "php",
        &["*.php"];
    PIKE: extra_scripting::pike, "Pike", "pike", &["*.pike"];
    POSTSCRIPT: extra_scripting::postscript, "PostScript", "postscript", &["*.ps", "*.eps", "*.ai"];
    POVRAY: extra_scripting::povray, "POV-Ray", "povray", &["*.pov"];
    PROLOG: prolog::syntax, "Prolog", "prolog", &["*.prolog", "*.pro", "*.dcg"];
    PROTOBUF: protobuf::syntax, "Protobuf", "protobuf", &["*.proto"];
    PURE: extra_functional::pure, "Pure", "pure", &["*.pure"];
    PUREBASIC: extra_systems::purebasic, "PureBasic", "purebasic", &["*.pb", "*.pbi"];
    PYTHON: python::syntax, "Python", "python", &["*.py", "*.pyi", "*.pyw", "*.sage"];
    Q: extra_array_math::q_lang, "Q", "q", &["*.q"];
    QUARTO: notebook::quarto, "Quarto", "quarto", &["*.qmd", "*.QMD", "*.Qmd"];
    R: r::syntax, "R Script", "r", &["*.r", "*.R"];
    RELAXNG: extra_web_xml::relaxng, "RELAX NG", "relaxng", &["*.rng", "*.RNG"];
    RELAXNG_COMPACT: extra_web_xml::relaxng_compact, "RelaxNG-Compact", "relaxngcompact", &["*.rnc"];
    REST: rest::syntax, "reStructuredText", "rest", &["*.rst", "*.rest"];
    RHTML: rhtml::syntax, "Ruby/Rails/RHTML", "rhtml", &["*.rhtml", "*.erb"];
    RMARKDOWN: notebook::rmarkdown, "R Markdown", "rmarkdown", &["*.Rmd", "*.rmd", "*.RMD"];
    ROFF: extra_formats::roff, "Roff", "roff", &["*.roff"];
    RTF: extra_formats::rtf, "RTF", "rtf", &["*.rtf"];
    RUBY: ruby::syntax, "Ruby",
        "ruby",
        &["*.rb", "*.rjs", "*.rxml", "*.gemspec", "*.rake"];
    SCALA: scala::syntax, "Scala", "scala", &["*.scala", "*.sbt"];
    SCI: extra_array_math::scilab, "scilab", "sci", &["*.sci", "*.sce"];
    SCSS: scss::syntax, "SCSS", "scss", &["*.scss"];
    SED: sed::syntax, "sed", "sed", &["*.sed"];
    SGML: extra_web_xml::sgml, "SGML", "sgml", &["*.sgml"];
    SQL: sql::sql, "SQL", "sql", sql::EXTENSIONS;
    MYSQL: sql::mysql, "SQL (MySQL)", "sqlmysql", sql::EXTENSIONS;
    POSTGRESQL: sql::postgresql, "SQL (PostgreSQL)", "sqlpostgresql", sql::EXTENSIONS;
    STATA: extra_array_math::stata, "Stata", "stata", &["*.do", "*.ado", "*.ADO", "*.DO", "*.DOH", "*.doh"];
    SYSTEMVERILOG: systemverilog::syntax, "SystemVerilog", "systemverilog", &["*.sv", "*.svh"];
    TCL: tcl::syntax, "Tcl/Tk", "tcl", &["*.tcl", "*.tk"];
    TCSH: tcsh::syntax, "Tcsh", "tcsh", &["*.tcsh", "*.csh"];
    TEXINFO: extra_docs::texinfo, "Texinfo", "texinfo", &["*.texi", "*.texinfo"];
    TEXTILE: extra_docs::textile, "Textile", "textile", &["*.textile"];
    TLAPLUS: extra_functional::tlaplus, "TLA+", "tlaplus", &["*.tla"];
    TOML: toml::syntax, "TOML", "toml", &["*.toml", "*.conf", "*.cnf", "*.rc", "*.cf"];
    VERILOG: verilog::syntax, "Verilog", "verilog", &["*.v", "*.vl", "*.V"];
    VHDL: vhdl::syntax, "VHDL", "vhdl", &["*.vhd", "*.vhdl"];
    VUE: vue::syntax, "Vue", "vue", &["*.vue"];
    XML: xml::syntax, "XML",
        "xml",
        &["*.xml", "*.xsd", "*.svg", "*.rss", "*.xbel", "*.xspf", "*.wsdl", "*.ui", "*.rdf", "*.docbook", "*.kcfg", "*.qrc", "*.page", "*.sch", "*.brd", "*.dae", "*.daml", "*.fb2"];
    XORG: extra_formats::xorg, "xorg.conf", "xorg", &["xorg.conf"];
    XSLT: xslt::syntax, "xslt", "xslt", &["*.xsl", "*.xslt"];
    XUL: extra_web_xml::xul, "XUL", "xul", &["*.xul", "*.xbl"];
    YACC: extra_systems::yacc, "Yacc/Bison", "yacc", &["*.y", "*.yy", "*.yacc", "*.ypp"];
    YAML: yaml::syntax, "YAML", "yaml", &["*.yaml", "*.yml", "*.ksy"];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Switch {
    Stay,
    Pop(u8),
    Push(&'static str),
    PopPush(u8, &'static str),
}

#[derive(Clone)]
enum CleanSwitch {
    Stay,
    Pop(u8),
    Push(String),
    PopPush(u8, String),
}

impl From<Switch> for CleanSwitch {
    fn from(s: Switch) -> Self {
        match s {
            Switch::Stay => Self::Stay,
            Switch::Pop(n) => Self::Pop(n),
            Switch::Push(t) => Self::Push(t.to_string()),
            Switch::PopPush(n, t) => Self::PopPush(n, t.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum M {
    Char(char),
    Char2(char, char),
    AnyOf(&'static str),
    Str(&'static str),
    Word(&'static str),
    Re(&'static str),
    Kw(&'static str),
    KwI(&'static str),
    LineContinue(char),
    Spaces,
    Ident,
    Int,
    Float,
}

enum CleanMatcher {
    Char(char),
    Char2(char, char),
    AnyOf(String),
    Str(String),
    Word(String),
    Re(String),
    Kw(String),
    KwI(String),
    LineContinue(char),
    Spaces,
    Ident,
    Int,
    Float,
}

impl From<M> for CleanMatcher {
    fn from(m: M) -> Self {
        match m {
            M::Char(c) => Self::Char(c),
            M::Char2(c, d) => Self::Char2(c, d),
            M::AnyOf(s) => Self::AnyOf(s.to_string()),
            M::Str(s) => Self::Str(s.to_string()),
            M::Word(s) => Self::Word(s.to_string()),
            M::Re(s) => Self::Re(s.to_string()),
            M::Kw(s) => Self::Kw(s.to_string()),
            M::KwI(s) => Self::KwI(s.to_string()),
            M::LineContinue(c) => Self::LineContinue(c),
            M::Spaces => Self::Spaces,
            M::Ident => Self::Ident,
            M::Int => Self::Int,
            M::Float => Self::Float,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RuleOpts {
    first_non_space: bool,
    column: Option<usize>,
    dynamic: bool,
    insensitive: bool,
    lookahead: bool,
}

impl RuleOpts {
    pub(crate) const fn first_non_space(mut self) -> RuleOpts {
        self.first_non_space = true;
        self
    }

    pub(crate) const fn column(mut self, n: usize) -> RuleOpts {
        self.column = Some(n);
        self
    }

    pub(crate) const fn dynamic(mut self) -> RuleOpts {
        self.dynamic = true;
        self
    }

    pub(crate) const fn insensitive(mut self) -> RuleOpts {
        self.insensitive = true;
        self
    }

    pub(crate) const fn lookahead(mut self) -> RuleOpts {
        self.lookahead = true;
        self
    }
}

pub(crate) const fn opts() -> RuleOpts {
    RuleOpts {
        first_non_space: false,
        column: None,
        dynamic: false,
        insensitive: false,
        lookahead: false,
    }
}

enum CleanRule {
    Include(String),
    Match {
        matcher: CleanMatcher,
        attr: TokenType,
        then: CleanSwitch,
        opts: RuleOpts,
    },
}

struct CleanContext {
    name: String,
    attr: TokenType,
    line_end: CleanSwitch,
    line_empty: Option<CleanSwitch>,
    fallthrough: Option<CleanSwitch>,
    dynamic: bool,
    rules: Vec<CleanRule>,
}

enum CleanList {
    Words(Vec<String>),
    Include { syntax: String, list: String },
}

pub(crate) struct CleanSyntax {
    added_delims: String,
    removed_delims: String,
    lists: BTreeMap<String, CleanList>,
    contexts: Vec<CleanContext>,
}

pub(crate) struct Lang {
    delims: BTreeSet<char>,
    lists: BTreeMap<String, CleanList>,
    contexts: Vec<CleanContext>,
}

impl Lang {
    pub(crate) fn new(_language: Language) -> Lang {
        Lang {
            delims: STANDARD_DELIMS.chars().collect(),
            lists: BTreeMap::new(),
            contexts: Vec::new(),
        }
    }

    pub(crate) fn additional_delims(mut self, chars: &str) -> Lang {
        self.delims.extend(chars.chars());
        self
    }

    pub(crate) fn weak_delims(mut self, chars: &str) -> Lang {
        for c in chars.chars() {
            self.delims.remove(&c);
        }
        self
    }

    pub(crate) fn list(mut self, name: &str, words: &str) -> Lang {
        let mut items: Vec<String> = words.split_whitespace().map(str::to_string).collect();
        items.sort();
        items.dedup();
        self.lists.insert(name.to_string(), CleanList::Words(items));
        self
    }

    pub(crate) fn list_include(mut self, name: &str, syntax: &str, list: &str) -> Lang {
        self.lists.insert(
            name.to_string(),
            CleanList::Include {
                syntax: syntax.to_string(),
                list: list.to_string(),
            },
        );
        self
    }

    pub(crate) fn context(
        mut self,
        name: &str,
        attr: TokenType,
        f: impl FnOnce(Ctx) -> Ctx,
    ) -> Lang {
        let ctx = Ctx(CleanContext {
            name: name.to_string(),
            attr,
            line_end: CleanSwitch::Stay,
            line_empty: None,
            fallthrough: None,
            dynamic: false,
            rules: Vec::new(),
        });
        self.contexts.push(f(ctx).0);
        self
    }

    pub(crate) fn build(self) -> CleanSyntax {
        let standard: BTreeSet<char> = STANDARD_DELIMS.chars().collect();
        let added_delims: String = self.delims.difference(&standard).copied().collect();
        let removed_delims: String = standard.difference(&self.delims).copied().collect();
        CleanSyntax {
            added_delims,
            removed_delims,
            lists: self.lists,
            contexts: self.contexts,
        }
    }
}

pub(crate) struct Ctx(CleanContext);

impl Ctx {
    pub(crate) fn rule(self, m: M, attr: TokenType, then: Switch) -> Ctx {
        self.rule_with(m, attr, then, opts())
    }

    pub(crate) fn rule_with(mut self, m: M, attr: TokenType, then: Switch, o: RuleOpts) -> Ctx {
        self.0.rules.push(CleanRule::Match {
            matcher: m.into(),
            attr,
            then: then.into(),
            opts: o,
        });
        self
    }

    pub(crate) fn rule_pattern(self, pattern: String, attr: TokenType, then: Switch) -> Ctx {
        self.rule_pattern_with(pattern, attr, then, opts())
    }

    pub(crate) fn lookahead_pattern(self, pattern: String, attr: TokenType, then: Switch) -> Ctx {
        self.rule_pattern_with(pattern, attr, then, opts().lookahead())
    }

    pub(crate) fn rule_pattern_with(
        mut self,
        pattern: String,
        attr: TokenType,
        then: Switch,
        opts: RuleOpts,
    ) -> Ctx {
        self.0.rules.push(CleanRule::Match {
            matcher: CleanMatcher::Re(pattern),
            attr,
            then: then.into(),
            opts,
        });
        self
    }

    pub(crate) fn include(mut self, target: &'static str) -> Ctx {
        self.0.rules.push(CleanRule::Include(target.to_string()));
        self
    }

    pub(crate) fn line_end(mut self, s: Switch) -> Ctx {
        self.0.line_end = s.into();
        self
    }

    pub(crate) fn line_empty(mut self, s: Switch) -> Ctx {
        self.0.line_empty = Some(s.into());
        self
    }

    pub(crate) fn fallthrough(mut self, s: Switch) -> Ctx {
        self.0.fallthrough = Some(s.into());
        self
    }

    pub(crate) fn dynamic(mut self) -> Ctx {
        self.0.dynamic = true;
        self
    }
}

impl CleanSyntax {
    /// Encodes this syntax into a compact binary stream for zlib compression.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        // Header flags: bit 0 = 0 (clean-room metadata).
        out.push(0);
        put_str(&mut out, &self.added_delims);
        put_str(&mut out, &self.removed_delims);
        put_varint(&mut out, self.lists.len() as u64);
        for (name, list) in &self.lists {
            put_str(&mut out, name);
            match list {
                CleanList::Words(words) => {
                    out.push(0);
                    let joined = words.join("\0");
                    put_str(&mut out, &joined);
                }
                CleanList::Include { syntax, list } => {
                    out.push(1);
                    put_varint(&mut out, 1);
                    out.push(1);
                    put_str(&mut out, syntax);
                    put_str(&mut out, list);
                }
            }
        }
        put_varint(&mut out, self.contexts.len() as u64);
        for ctx in &self.contexts {
            put_str(&mut out, &ctx.name);
            out.push(token_byte(ctx.attr));
            let has_fallthrough = ctx.fallthrough.is_some();
            let ctx_flags = u8::from(has_fallthrough)
                | (u8::from(ctx.dynamic) << 1)
                | (u8::from(ctx.line_empty.is_some()) << 2)
                | (u8::from(has_fallthrough) << 3);
            out.push(ctx_flags);
            put_switch(&mut out, &ctx.line_end);
            if let Some(empty) = &ctx.line_empty {
                put_switch(&mut out, empty);
            }
            if let Some(fall) = &ctx.fallthrough {
                put_switch(&mut out, fall);
            }
            put_varint(&mut out, ctx.rules.len() as u64);
            for rule in &ctx.rules {
                encode_rule(&mut out, rule);
            }
        }
        out
    }
}

fn encode_rule(out: &mut Vec<u8>, rule: &CleanRule) {
    match rule {
        CleanRule::Include(target) => {
            out.push(13);
            put_str(out, target);
        }
        CleanRule::Match {
            matcher,
            attr,
            then,
            opts,
        } => {
            let mut column = opts.column;
            match matcher {
                CleanMatcher::Char(c) => {
                    out.push(0);
                    put_varint(out, u64::from(*c as u32));
                }
                CleanMatcher::Char2(c, d) => {
                    out.push(1);
                    put_varint(out, u64::from(*c as u32));
                    put_varint(out, u64::from(*d as u32));
                }
                CleanMatcher::AnyOf(s) => {
                    out.push(2);
                    put_str(out, s);
                }
                CleanMatcher::Str(s) => {
                    out.push(3);
                    put_str(out, s);
                }
                CleanMatcher::Word(s) => {
                    out.push(4);
                    put_str(out, s);
                }
                CleanMatcher::Re(s) => {
                    out.push(5);
                    if let Some(rest) = s.strip_prefix('^') {
                        column = Some(0);
                        put_str(out, rest);
                    } else {
                        put_str(out, s);
                    }
                }
                CleanMatcher::Kw(s) => {
                    out.push(6);
                    put_str(out, s);
                }
                CleanMatcher::KwI(s) => {
                    out.push(7);
                    put_str(out, s);
                }
                CleanMatcher::LineContinue(c) => {
                    out.push(8);
                    put_varint(out, u64::from(*c as u32));
                }
                CleanMatcher::Spaces => out.push(9),
                CleanMatcher::Ident => out.push(10),
                CleanMatcher::Int => out.push(11),
                CleanMatcher::Float => out.push(12),
            }
            out.push(token_byte(*attr));
            let flags = u8::from(opts.first_non_space)
                | (u8::from(opts.dynamic) << 1)
                | (u8::from(opts.insensitive) << 2)
                | (u8::from(opts.lookahead) << 3)
                | (u8::from(column.is_some()) << 4);
            out.push(flags);
            if let Some(col) = column {
                put_varint(out, col as u64);
            }
            put_switch(out, then);
        }
    }
}

fn put_switch(out: &mut Vec<u8>, switch: &CleanSwitch) {
    match switch {
        CleanSwitch::Stay => out.push(0),
        CleanSwitch::Pop(n) => {
            out.push(1);
            out.push(*n);
        }
        CleanSwitch::Push(target) => {
            out.push(2);
            put_str(out, target);
        }
        CleanSwitch::PopPush(n, target) => {
            out.push(3);
            out.push(*n);
            put_str(out, target);
        }
    }
}
