//! Clean-room syntax definitions for functional, logic, and formal languages:
//! Agda, ATS, Curry, Idris, Literate Curry, OCamllex, OCamlyacc, Pure, TLA+.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn agda() -> Syntax {
    let lang = contexts! { Lang::new(super::AGDA)
        .weak_delims("-")
        .list("keywords", AGDA_KEYWORDS)
        .list("types", "Level Prop SSet Set Set0 Set1");
        "Normal", Normal {
            use common::line_comment("--", "Line Comment");
            Str("{-#") => Preprocessor, Push("Pragma");
            Str("{-") => Comment, Push("Block Comment");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f_]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Re(r"[A-Z][A-Za-z0-9_']*") => DataType;
            Re(r"[a-z_][A-Za-z0-9_']*") => Normal;
            AnyOf("(){}[];:.,=@|\\->") => Operator;
        }
        "Pragma", Preprocessor { Str("#-}") => Preprocessor, Pop(1); }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    let lang = common::nested_comment(lang, "Block Comment", "{-", "-}");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn ats() -> Syntax {
    let lang = contexts! { Lang::new(super::ATS)
        .list("keywords", ATS_KEYWORDS)
        .list("control", "case do else for if raise sif then try when while")
        .list("types", "bool char double float int lint ptr size_t string uint void");
        "Normal", Normal {
            use common::slash_comments;
            Str("(*") => Comment, Push("ML Comment");
            Re(r"#[a-z]+") => Preprocessor, Stay, first_non_space;
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,()[]{}.@") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::nested_comment(lang, "ML Comment", "(*", "*)");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn curry() -> Syntax {
    let lang = contexts! { Lang::new(super::CURRY)
        .list("keywords", CURRY_KEYWORDS)
        .list("control", "case do else fcase if of then")
        .list("types", "Bool Char Either Float IO Int Maybe Ordering String Success");
        "Normal", Normal {
            Str("{-#") => Preprocessor, Push("Pragma");
            Str("{-") => Comment, Push("Block Comment");
            Str("--") => Comment, Push("Line Comment");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f]+|0[oO][0-7]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Re(r"[A-Z][A-Za-z0-9_']*") => DataType;
            Re(r"[a-z_][A-Za-z0-9_']*") => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}\\@") => Operator;
        }
        "Pragma", Preprocessor { Str("#-}") => Preprocessor, Pop(1); }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    let lang = common::nested_comment(lang, "Block Comment", "{-", "-}");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn idris() -> Syntax {
    let lang = contexts! { Lang::new(super::IDRIS)
        .list("keywords", IDRIS_KEYWORDS)
        .list("control", "case do else if of then")
        .list("types", "Bool Char Double IO Int Integer List Maybe Nat String Type Vect Void");
        "Normal", Normal {
            Str("|||") => Documentation, Push("Doc Comment");
            Str("--") => Comment, Push("Line Comment");
            Str("{-") => Comment, Push("Block Comment");
            Str("\"\"\"") => String, Push("Triple String");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            Re(r"%[a-z_]+") => Preprocessor, Stay, first_non_space;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[oO][0-7_]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9][0-9_]*") => DecVal;
            Re(r"[A-Z][A-Za-z0-9_']*") => DataType;
            Re(r"[a-z_][A-Za-z0-9_']*") => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}\\@") => Operator;
        }
        "Doc Comment", Documentation { Spaces => Documentation; end Pop(1); }
        "Triple String", String { Re(r"\\.") => SpecialChar; Str("\"\"\"") => String, Pop(1); }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    let lang = common::nested_comment(lang, "Block Comment", "{-", "-}");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn literate_curry() -> Syntax {
    contexts! { Lang::new(super::LITERATE_CURRY);
        "Text", Normal {
            Char('>') => Other, Push("Bird"), column(0);
            Re(r"^\\begin\{code\}") => Preprocessor, Push("LaTeX Code");
        }
        "Bird", Normal { include "Normal##Curry"; end Pop(1); }
        "LaTeX Code", Normal {
            Re(r"^\\end\{code\}") => Preprocessor, Pop(1);
            include "Normal##Curry";
        }
    }
    .build()
}

pub(crate) fn ocamllex() -> Syntax {
    let lang = contexts! { Lang::new(super::OCAMLLEX)
        .list("lex_keywords", "and as eof let parse refill rule shortest")
        .list("ocaml_keywords", OCAML_MINI_KEYWORDS);
        "Normal", Normal {
            Str("(*") => Comment, Push("Comment");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            Char('{') => Preprocessor, Push("Action");
            words "lex_keywords" Keyword, "ocaml_keywords" ControlFlow;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("|*+?()[]-=^_") => Operator;
        }
        "Action", Normal {
            Char('}') => Preprocessor, Pop(1);
            Char('{') => Normal, Push("Action Brace");
            include "Normal##Objective Caml";
        }
        "Action Brace", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Action Brace");
            include "Normal##Objective Caml";
        }
    };
    let lang = common::nested_comment(lang, "Comment", "(*", "*)");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn ocamlyacc() -> Syntax {
    let lang = contexts! { Lang::new(super::OCAMLYACC)
        .list("ocaml_keywords", OCAML_MINI_KEYWORDS);
        "Normal", Normal {
            use common::slash_comments;
            Str("(*") => Comment, Push("ML Comment");
            Str("%{") => Preprocessor, Push("Header");
            Str("%%") => RegionMarker, Stay, column(0);
            Re(r"%[a-z_]+") => Preprocessor;
            Char('{') => Preprocessor, Push("Action");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            Re(r"\$[0-9]+") => Variable;
            words "ocaml_keywords" Keyword;
            Re(r"[A-Z][A-Z0-9_]*") => Constant;
            Ident => Normal;
            AnyOf(":;|<>()") => Operator;
        }
        "Header", Normal { Str("%}") => Preprocessor, Pop(1); include "Normal##Objective Caml"; }
        "Action", Normal {
            Char('}') => Preprocessor, Pop(1);
            Char('{') => Normal, Push("Action Brace");
            include "Normal##Objective Caml";
        }
        "Action Brace", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Action Brace");
            include "Normal##Objective Caml";
        }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::nested_comment(lang, "ML Comment", "(*", "*)");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn pure() -> Syntax {
    let lang = contexts! { Lang::new(super::PURE)
        .list("keywords", PURE_KEYWORDS)
        .list("control", "case catch else if otherwise then throw when")
        .list("types", "bigint bool char double expr int long matrix pointer short string void");
        "Normal", Normal {
            use common::slash_comments;
            Re(r"#!.*") => Preprocessor, Stay, column(0);
            Char('"') => String, Push("String");
            words "control" ControlFlow, "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f]+|0[bB][01]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+L?") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}\\") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn tlaplus() -> Syntax {
    let lang = contexts! { Lang::new(super::TLAPLUS)
        .list("keywords", TLA_KEYWORDS)
        .list("constants", "BOOLEAN FALSE Int Nat Real STRING TRUE");
        "Normal", Normal {
            Str("\\*") => Comment, Push("Line Comment");
            Str("(*") => Comment, Push("Block Comment");
            Re(r"----|====") => RegionMarker;
            Char('"') => String, Push("String");
            Re(r"\\[A-Za-z]+") => Operator;
            words "keywords" Keyword, "constants" Constant;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("/\\=<>+-*#:,.()[]{}|~!&'@") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Line Comment");
    let lang = common::nested_comment(lang, "Block Comment", "(*", "*)");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

const AGDA_KEYWORDS: &str = "
    abstract codata coinductive constructor data do eta-equality field forall hiding import in
    inductive infix infixl infixr instance interleaved let macro module mutual no-eta-equality open
    overlap pattern postulate primitive private public quote quoteContext quoteGoal quoteTerm record
    renaming rewrite syntax tactic unquote unquoteDecl unquoteDef using variable where with
";

const ATS_KEYWORDS: &str = "
    absprop abstype absview absviewtype absvtype and as assume begin castfn classdec dataprop
    datasort datatype dataview dataviewtype datavtype dynload end exception extern extype extval fn
    fnx fun implement in infix infixl infixr lam let llam local macdef macrodef nonfix of op
    overload postfix praxi prefix prfn prfun prval rec ref sortdef sta stacst stadef staload static
    symintr tkindef typedef val var viewdef viewtypedef vtypedef where with withtype
";

const CURRY_KEYWORDS: &str = "
    class data default deriving external forall foreign free hiding import in infix infixl infixr
    instance let module newtype qualified type where
";

const IDRIS_KEYWORDS: &str = "
    abstract auto codata constructor covering data default dsl export forall hiding implementation
    implicit import impossible in infix infixl infixr interface let module mutual namespace
    parameters partial prefix private proof public record rewrite total using where with
";

const OCAML_MINI_KEYWORDS: &str = "
    begin else end fun function if in match rec then try type val with
";

const PURE_KEYWORDS: &str = "
    const def end extern in infix infixl infixr interface let namespace nonfix of outfix postfix
    prefix private public type using with
";

const TLA_KEYWORDS: &str = "
    ACTION ASSUME ASSUMPTION AXIOM BY CASE CHOOSE CONSTANT CONSTANTS COROLLARY DEF DEFINE DEFS
    DOMAIN ELSE ENABLED EXCEPT EXTENDS HAVE HIDE IF IN INSTANCE LAMBDA LEMMA LET LOCAL MODULE NEW
    OBVIOUS OMITTED ONLY OTHER PICK PROOF PROPOSITION PROVE QED RECURSIVE SF_ STATE SUBSET SUFFICES
    TAKE TEMPORAL THEN THEOREM UNCHANGED UNION USE VARIABLE VARIABLES WF_ WITH WITNESS
";
