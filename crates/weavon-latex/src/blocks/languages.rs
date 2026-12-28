use super::*;

/// The language names that the highlighter of the oracle knows
/// (`pandoc --list-highlight-languages`).
const LANGUAGES: &str = "\
    abc abnf actionscript ada agda apache asciidoc asn1 asp ats awk bash bibtex boo c \
    cabal changelog clojure cmake cobol coffee coldfusion comments commonlisp context \
    cpp crystal cs css csv curry d dart debiancontrol default desktop diff \
    djangotemplate dockerfile dosbat dot doxygen doxygenlua dtd eiffel elixir elixireex \
    elixirheex elm email erlang fasm fortranfixed fortranfree fsharp gap gcc gdscript \
    gleam glsl gnuassembler go gpr graphql groovy haml hamlet haskell haxe html idl \
    idris ini isocpp j java javadoc javascript javascriptreact jinja jira json jsp julia \
    k kotlin latex lex lilypond literatecurry literatehaskell llvm logfile lua m4 \
    makefile mandoc markdown mathematica matlab maxima mediawiki mermaid meson metafont \
    mips modelines modula2 modula3 monobasic mustache nasm nginx nim ninja nix noweb \
    objectivec objectivecpp ocaml ocamllex ocamlyacc octave odin opencl orgmode pascal \
    perl php pike postscript povray powershell prolog protobuf pure purebasic purescript \
    python q qml quarto r racket raku rdoc relaxng relaxngcompact rest rhtml rmarkdown \
    roff rtf ruby rust sas sass scala scheme sci scss sed sgml sml sparql spdxcomments \
    sql sqlmysql sqlpostgresql stan stata swift systemverilog tcl tcsh terraform texinfo \
    textile tlaplus todo toml typescript typst verilog vhdl vue xml xorg xslt xul yacc \
    yaml zig zsh";

/// The `listings` names of languages, from black-box tests of the oracle
/// with `--listings`. A row is `CLASS=NAME`, or `NAME` alone when the class is
/// the name in lower case. `tools/listings.py` makes this table.
const LISTINGS_LANGUAGES: &str = "\
    ABAP ACM ACMscript ACSL Ada Algol Ant Assembler Awk bash C c++={C++} CIL Clean Cobol \
    command.com={command.com} commonlisp=Lisp Comsol cpp={C++} cs=C csh Delphi Eiffel \
    Elan elisp erlang Euphoria Fortran GAP GCL gnuassembler=Assembler Gnuplot Go hansl \
    Haskell HTML IDL inform Java JVMIS ksh latex=TeX Lingo Lisp LLVM Logo Lua make \
    makefile=make Mathematica Matlab Mercury MetaPost Miranda Mizar ML \
    modula2={Modula-2} monobasic=Basic MuPAD NASTRAN objectivec=C ocaml=Caml OCL Octave \
    OORexx Oz Pascal Perl PHP Plasm PostScript POV Prolog Promela PSTricks \
    purebasic=Basic Python R Reduce Rexx RSL Ruby S SAS Scala Scilab sh SHELXL Simula \
    SPARQL SQL Swift tcl TeX VBScript Verilog VHDL VRML XML XSLT";

/// Each class with its `listings` name, without regard to the case of the class.
fn listings_rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    LISTINGS_LANGUAGES
        .split(' ')
        .map(|row| row.split_once('=').unwrap_or((row, row)))
}

/// Returns the `listings` language of the first class that has one.
pub(crate) fn listings_language(attr: &Attr) -> Option<&'static str> {
    attr.classes.iter().find_map(|class| {
        listings_rows()
            .find(|(known, _)| known.eq_ignore_ascii_case(class))
            .map(|(_, name)| name)
    })
}

pub(crate) fn listings_attributes(attr: &Attr) -> impl Iterator<Item = (&str, &str)> {
    attr.attributes.iter().filter_map(|(key, value)| {
        (!weavon_ast::is_name!(key.as_str(), "exports" | "tangle" | "results"))
            .then_some((key.as_str(), value.as_str()))
    })
}

/// Splits code into lines. A final newline gives no empty line.
pub(super) fn code_lines(code: &str) -> impl Iterator<Item = &str> {
    code.strip_suffix('\n').unwrap_or(code).split('\n')
}

/// Returns `true` for the classes that ask for line numbers.
pub(crate) fn has_number_lines(attr: &Attr) -> bool {
    attr.has_class("numberLines") || attr.has_class("number-lines")
}

/// Returns `true` when the highlighter knows the language name.
pub(crate) fn is_known_language(name: &str) -> bool {
    LANGUAGES
        .split(' ')
        .any(|known| known.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_tables_match_their_fingerprints() {
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for name in LANGUAGES.split(' ') {
            assert!(is_known_language(name), "{name}");
            for byte in name.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0xc01e_7ec8_9366_7429);
        let mut lfp: u64 = 0xcbf2_9ce4_8422_2325;
        for (class, name) in listings_rows() {
            let class = class.to_ascii_lowercase();
            let attr = Attr::new("", vec![weavon_ast::Text::new(&class)], vec![]);
            assert_eq!(listings_language(&attr), Some(name));
            for byte in class
                .bytes()
                .chain([0xFF])
                .chain(name.bytes())
                .chain([0xFF])
            {
                lfp = (lfp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(lfp, 0x0124_1fd0_ecc2_63a8);
        assert!(is_known_language("Python"));
        assert!(!is_known_language("zzzz"));
    }
}
