//! Clean-room syntax definitions for web templates, SGML, and XML schema/UI languages:
//! ASP, ColdFusion, Django HTML Template, JSP, RELAX NG, RelaxNG-Compact, SGML, XUL.

use super::{Ctx, Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

fn xml_markup(c: Ctx) -> Ctx {
    rules! { c;
        Str("<!--") => Comment, Push("XML Comment");
        Str("<![CDATA[") => VerbatimString, Push("CDATA");
        Str("<?") => Preprocessor, Push("PI");
        Re(r"<!DOCTYPE\b") => Preprocessor, Push("Declaration");
        Re(r"<!(?:ELEMENT|ATTLIST|ENTITY|NOTATION)\b") => Preprocessor, Push("Declaration");
        Re(r"</?[A-Za-z_][A-Za-z0-9_.:-]*") => Keyword, Push("Tag");
        Re(r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z_][A-Za-z0-9_.-]*);") => DecVal;
    }
}

fn xml_support_contexts(lang: Lang) -> Lang {
    let lang = contexts! { lang;
        "XML Comment", Comment {
            Spaces => Comment;
            Str("-->") => Comment, Pop(1);
            include "##Comments";
        }
        "CDATA", VerbatimString { Str("]]>") => VerbatimString, Pop(1); }
        "PI", Preprocessor { Str("?>") => Preprocessor, Pop(1); }
        "Declaration", Preprocessor {
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Char('>') => Preprocessor, Pop(1);
        }
        "Tag", Normal {
            Str("/>") => Keyword, Pop(1);
            Char('>') => Keyword, Pop(1);
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Re(r"[A-Za-z_][A-Za-z0-9_.:-]*") => Attribute;
            Char('=') => Operator;
        }
    };
    let lang = common::quoted(lang, "Double String", '"', String, None);
    common::quoted(lang, "Single String", '\'', String, None)
}

pub(crate) fn asp() -> Syntax {
    let lang = contexts! { Lang::new(super::ASP)
        .list("keywords", ASP_KEYWORDS)
        .list("control", ASP_CONTROL)
        .list("constants", "empty false nothing null true");
        "Normal", Normal {
            Str("<%=") => Preprocessor, Push("ASP Script");
            Str("<%@") => Preprocessor, Push("ASP Script");
            Str("<%") => Preprocessor, Push("ASP Script");
            use xml_markup;
        }
        "ASP Script", Normal {
            Str("%>") => Preprocessor, Pop(1);
            Char('\'') => Comment, Push("ASP Comment");
            Char('"') => String, Push("ASP String");
            words_i "control" ControlFlow, "keywords" Keyword, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/=<>:&.,()") => Operator;
        }
    };
    let lang = common::line_comment_context(lang, "ASP Comment");
    let lang = common::quoted(lang, "ASP String", '"', String, Some(("\"\"", SpecialChar)));
    xml_support_contexts(lang).build()
}

pub(crate) fn coldfusion() -> Syntax {
    let lang = contexts! { Lang::new(super::COLDFUSION);
        "Normal", Normal {
            Str("<!---") => Comment, Push("CF Comment");
            Re(r"</?cf[A-Za-z0-9_]*") => Function, Push("Tag");
            Str("##") => SpecialChar;
            Char('#') => Variable, Push("CF Expr");
            use xml_markup;
        }
        "CF Comment", Comment {
            Spaces => Comment;
            Str("--->") => Comment, Pop(1);
            include "##Comments";
        }
        "CF Expr", Variable {
            Char('#') => Variable, Pop(1);
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Re(r"[0-9]+(?:\.[0-9]+)?") => DecVal;
            end Pop(1);
        }
    };
    xml_support_contexts(lang).build()
}

pub(crate) fn django_template() -> Syntax {
    let lang = contexts! { Lang::new(super::DJANGO_TEMPLATE)
        .list("tags", DJANGO_TAGS)
        .list("ops", "and as by in not only or");
        "Normal", Normal {
            Str("{#") => Comment, Push("Django Comment");
            Str("{%") => Preprocessor, Push("Django Tag");
            Str("{{") => Variable, Push("Django Var");
            use xml_markup;
        }
        "Django Comment", Comment {
            Spaces => Comment;
            Str("#}") => Comment, Pop(1);
            include "##Comments";
        }
        "Django Tag", Normal {
            Str("%}") => Preprocessor, Pop(1);
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            words "tags" Keyword, "ops" Operator;
            Re(r"\|[A-Za-z_][A-Za-z0-9_]*") => Function;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Variable;
            AnyOf("=<>!+-*/:.,()") => Operator;
        }
        "Django Var", Variable {
            Str("}}") => Variable, Pop(1);
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Re(r"\|[A-Za-z_][A-Za-z0-9_]*") => Function;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            AnyOf(".:()") => Operator;
        }
    };
    xml_support_contexts(lang).build()
}

pub(crate) fn jsp() -> Syntax {
    let lang = contexts! { Lang::new(super::JSP)
        .list("keywords", JSP_JAVA_KEYWORDS)
        .list("types", "Object String boolean byte char double float int long short void");
        "Normal", Normal {
            Str("<%--") => Comment, Push("JSP Comment");
            Str("<%@") => Preprocessor, Push("JSP Script");
            Str("<%!") => Preprocessor, Push("JSP Script");
            Str("<%=") => Preprocessor, Push("JSP Script");
            Str("<%") => Preprocessor, Push("JSP Script");
            Str("${") => Variable, Push("EL Expr");
            Str("#{") => Variable, Push("EL Expr");
            Re(r"</?jsp:[A-Za-z_][A-Za-z0-9_.-]*") => Function, Push("Tag");
            use xml_markup;
        }
        "JSP Comment", Comment {
            Spaces => Comment;
            Str("--%>") => Comment, Pop(1);
            include "##Comments";
        }
        "JSP Script", Normal {
            use common::slash_comments;
            Str("%>") => Preprocessor, Pop(1);
            Char('"') => String, Push("Java String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "keywords" Keyword, "types" DataType;
            Re(r"[0-9]+\.[0-9]+") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
        "EL Expr", Variable {
            Char('}') => Variable, Pop(1);
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Re(r"[0-9]+(?:\.[0-9]+)?") => DecVal;
            AnyOf("+-*/%=<>!&|?:.()[]") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::quoted(
        lang,
        "Java String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    );
    xml_support_contexts(lang).build()
}

pub(crate) fn relaxng() -> Syntax {
    let lang = contexts! { Lang::new(super::RELAXNG);
        "Normal", Normal { use xml_markup; }
    };
    xml_support_contexts(lang).build()
}

pub(crate) fn relaxng_compact() -> Syntax {
    let lang = contexts! { Lang::new(super::RELAXNG_COMPACT)
        .list("keywords", RNC_KEYWORDS);
        "Normal", Normal {
            use common::hash_comment;
            Str("\"\"\"") => String, Push("Triple Double");
            Str("'''") => String, Push("Triple Single");
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            words "keywords" Keyword;
            Ident => Normal;
            AnyOf("=|&,*+?-~(){}[]:") => Operator;
        }
        "Triple Double", String { Str("\"\"\"") => String, Pop(1); }
        "Triple Single", String { Str("'''") => String, Pop(1); }
    };
    let lang = common::hash_comment_context(lang);
    let lang = common::quoted(lang, "Double String", '"', String, None);
    common::quoted(lang, "Single String", '\'', String, None).build()
}

pub(crate) fn sgml() -> Syntax {
    let lang = contexts! { Lang::new(super::SGML);
        "Normal", Normal { use xml_markup; }
    };
    xml_support_contexts(lang).build()
}

pub(crate) fn xul() -> Syntax {
    let lang = contexts! { Lang::new(super::XUL);
        "Normal", Normal { use xml_markup; }
    };
    xml_support_contexts(lang).build()
}

const ASP_KEYWORDS: &str = "
    and byref byval call class const dim end explicit function in is mod new not option or preserve
    private property public redim rem set sub with xor
";

const ASP_CONTROL: &str = "
    case do each else elseif error exit for if loop next on resume select step then to until wend
    while
";

const DJANGO_TAGS: &str = "
    autoescape block comment csrf_token cycle debug elif else empty endautoescape endblock
    endcomment endfilter endfor endif endifchanged endspaceless endverbatim endwith extends filter
    firstof for if ifchanged include load lorem now regroup resetcycle spaceless templatetag url
    verbatim widthratio with
";

const JSP_JAVA_KEYWORDS: &str = "
    break case catch class continue default do else extends false final finally for if implements
    import instanceof interface new null package private protected public return static super switch
    this throw throws true try while
";

const RNC_KEYWORDS: &str = "
    attribute datatypes default div element empty external grammar include inherit list mixed
    namespace notAllowed parent start string text token
";
