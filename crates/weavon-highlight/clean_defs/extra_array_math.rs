//! Clean-room syntax definitions for array, computer-algebra, and statistical languages:
//! GAP, J, K, Mathematica, Maxima, Q, Scilab, Stata.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn gap() -> Syntax {
    let lang = contexts! { Lang::new(super::GAP)
        .list("keywords", GAP_KEYWORDS)
        .list("control", "break continue do elif else fi for if od repeat return then until while")
        .list("constants", "fail false infinity true");
        "Normal", Normal {
            use common::hash_comment;
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "control" ControlFlow, "keywords" Keyword, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/^=<>:.,;()[]{}!~") => Operator;
        }
    };
    let lang = common::hash_comment_context(lang);
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn j_lang() -> Syntax {
    let lang = contexts! { Lang::new(super::J)
        .weak_delims(".")
        .list("control", J_CONTROL);
        "Normal", Normal {
            use common::line_comment("NB.", "Comment");
            Char('\'') => String, Push("String");
            words "control" ControlFlow;
            Re(r"(?:for|goto|label)_[A-Za-z0-9_]+\.") => ControlFlow;
            Re(r"[0-9]+b[0-9A-Za-z.]+") => BaseN;
            Re(r"_?[0-9]+\.[0-9]+(?:[eEjJpP]_?[0-9.]+)?") => Float;
            Re(r"_?[0-9]+") => DecVal;
            Str("=:") => Operator;
            Str("=.") => Operator;
            Ident => Normal;
            AnyOf("+-*%^$=<>~|,.#:;!@&?/{}[]()\\\"") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '\'', String, Some(("''", SpecialChar))).build()
}

pub(crate) fn k_lang() -> Syntax {
    let lang = contexts! { Lang::new(super::K)
        .list("control", "do if while");
        "Normal", Normal {
            Char('/') => Comment, Push("Comment"), first_non_space;
            Re(r"[ \t]+/") => Comment, Push("Comment");
            Re(r"\\[a-zA-Z]+") => Preprocessor, Stay, column(0);
            Char('"') => String, Push("String");
            Re(r"`[A-Za-z0-9_.]*") => Constant;
            words "control" ControlFlow;
            Re(r"0x[0-9A-Fa-f]+") => BaseN;
            Re(r"0[nNwW]") => Constant;
            Re(r"[0-9]+\.[0-9]*(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*%^$=<>~|,.#:;!@&?/'\\()[]{}") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn mathematica() -> Syntax {
    let lang = contexts! { Lang::new(super::MATHEMATICA)
        .list("builtins", MATHEMATICA_BUILTINS)
        .list("constants", "All Automatic E False I Infinity None Null Pi True");
        "Normal", Normal {
            Str("(*") => Comment, Push("Comment");
            Char('"') => String, Push("String");
            Re(r"##?[0-9]*") => Variable;
            words "builtins" BuiltIn, "constants" Constant;
            Re(r"[0-9]+\^\^[0-9A-Za-z.]+") => BaseN;
            Re(r"[0-9]+\.[0-9]*(?:\*\^[+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Re(r"[A-Za-z$][A-Za-z0-9$`]*") => Normal;
            AnyOf("+-*/^=<>!&|?:;,.()[]{}@~_") => Operator;
        }
    };
    let lang = common::nested_comment(lang, "Comment", "(*", "*)");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn maxima() -> Syntax {
    let lang = contexts! { Lang::new(super::MAXIMA)
        .weak_delims("%")
        .list("keywords", MAXIMA_KEYWORDS)
        .list("builtins", MAXIMA_BUILTINS)
        .list("constants", "%e %gamma %i %phi %pi false ind inf infinity minf true und");
        "Normal", Normal {
            Str("/*") => Comment, Push("Comment");
            Char('"') => String, Push("String");
            words "keywords" Keyword, "builtins" BuiltIn, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+(?:[eEbB][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/^=<>#:;,$()[]{}!~'") => Operator;
        }
    };
    let lang = common::nested_comment(lang, "Comment", "/*", "*/");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn q_lang() -> Syntax {
    let lang = contexts! { Lang::new(super::Q)
        .list("keywords", Q_KEYWORDS);
        "Normal", Normal {
            Char('/') => Comment, Push("Comment"), first_non_space;
            Re(r"[ \t]+/") => Comment, Push("Comment");
            Re(r"\\[a-zA-Z]+") => Preprocessor, Stay, column(0);
            Char('"') => String, Push("String");
            Re(r"`[A-Za-z0-9_.:/]*") => Constant;
            words "keywords" Keyword;
            Re(r"0x[0-9A-Fa-f]+") => BaseN;
            Re(r"0[nNwW][bhijefcspmdznuvt]?") => Constant;
            Re(r"[0-9]{4}\.[0-9]{2}\.[0-9]{2}") => DecVal;
            Re(r"[0-9]+\.[0-9]*(?:[eE][+-]?[0-9]+)?[ef]?") => Float;
            Re(r"[0-9]+[bhijefcspmdznuvt]?") => DecVal;
            Ident => Normal;
            AnyOf("+-*%^$=<>~|,.#:;!@&?/'\\()[]{}") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn scilab() -> Syntax {
    let lang = contexts! { Lang::new(super::SCI)
        .weak_delims("%")
        .list("keywords", SCILAB_KEYWORDS)
        .list("constants", "%F %T %e %eps %f %i %inf %io %nan %pi %s %t %z");
        "Normal", Normal {
            use common::slash_comments;
            words "keywords" Keyword, "constants" Constant;
            Char('"') => String, Push("Double String");
            Re(r"(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:[eEdD][+-]?[0-9]+)?") => Float, Push("After Value");
            Ident => Normal, Push("After Value");
            AnyOf(")]}") => Normal, Push("After Value");
            Char('\'') => String, Push("Single String");
            AnyOf("+-*/\\^=<>~&|:;,()[]{}.@") => Operator;
        }
        "After Value", Normal { Char('\'') => Operator; otherwise Pop(1); }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::quoted(
        lang,
        "Double String",
        '"',
        String,
        Some(("\"\"", SpecialChar)),
    );
    common::quoted(
        lang,
        "Single String",
        '\'',
        String,
        Some(("''", SpecialChar)),
    )
    .build()
}

pub(crate) fn stata() -> Syntax {
    let lang = contexts! { Lang::new(super::STATA)
        .list("keywords", STATA_KEYWORDS)
        .list("types", "byte double float int long str strL");
        "Normal", Normal {
            use common::slash_comments;
            Char('*') => Comment, Push("Star Comment"), first_non_space;
            Str("`\"") => String, Push("Compound String");
            Char('"') => String, Push("String");
            Re(r"`[A-Za-z_][A-Za-z0-9_]*'") => Variable;
            Re(r"\$\{?[A-Za-z_][A-Za-z0-9_]*\}?") => Variable;
            words "keywords" Keyword, "types" DataType;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/^=<>!&|~?:;,.()[]{}") => Operator;
        }
        "Compound String", String { Str("\"'") => String, Pop(1); }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::line_comment_context(lang, "Star Comment");
    common::quoted(lang, "String", '"', String, None).build()
}

const GAP_KEYWORDS: &str = "
    Assert Info TryNextMethod and atomic end function in local mod not or readonly readwrite rec
";

const J_CONTROL: &str = "
    assert. break. case. catch. catchd. catcht. continue. do. else. elseif. end. fcase. for. if.
    return. select. throw. try. while. whilst.
";

const MATHEMATICA_BUILTINS: &str = "
    Append Apply Association Begin BeginPackage Block Break Cases Catch Continue D Do End EndPackage
    Expand Factor First Flatten For FullSimplify Function Graphics Grid If Integrate Join Last
    Length Limit List Map MatrixForm Module Most N Part Plot Prepend Print Product Rest Return Rule
    Select Series Simplify Solve Sort Sum Switch Table Throw Which While With
";

const MAXIMA_KEYWORDS: &str = "
    and do else elseif for from if in not or step then thru unless while
";

const MAXIMA_BUILTINS: &str = "
    block define diff ev expand factor integrate kill limit load local makelist map matrix plot2d
    plot3d print ratsimp return simplify solve subst sum taylor trigsimp
";

const Q_KEYWORDS: &str = "
    abs acos aj aj0 all and any asc asin asof atan attr avg avgs bin binr by ceiling cols cor cos
    count cov cross csv cut delete deltas desc dev differ distinct div do each ej ema enlist eval
    except exec exit exp fby fills first flip floor from get group hclose hcount hdel hopen hsym
    iasc idesc if ij in insert inter inv key keys last like lj load log lower lsq ltrim mavg max
    maxs mcount md5 mdev med meta min mins mmax mmin mmu mod msum neg next not null or over parse
    peach pj prd prds prev prior rand rank ratios raze read0 read1 reciprocal reverse rotate rtrim
    save scan scov sdev select set show signum sin sqrt ss ssr string sublist sum sums sv system
    tables tan til trim type uj ungroup union update upper upsert value var vs wavg where while
    within wj wsum xasc xbar xcol xcols xdesc xexp xgroup xkey xlog xprev xrank
";

const SCILAB_KEYWORDS: &str = "
    abort break case catch clear continue do else elseif end endfunction for function global if
    pause quit resume return select then try while
";

const STATA_KEYWORDS: &str = "
    append assert by bysort capture cd clear collapse confirm continue count describe di display do
    drop egen else end ereturn estimates exit expand export foreach format forvalues gen generate
    global graph help if import in infile input keep label levelsof list local log logit macro mata
    matrix merge nobreak noisily order preserve probit program quietly recode reg regress rename
    replace reshape restore return sample save scalar set sort sreturn sum summarize syntax sysuse
    tab table tabulate tempname tempvar test twoway use version webuse while xtreg xtset
";
