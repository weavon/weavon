//! Clean-room XSLT syntax.

use super::{Ctx, Lang, M, Switch, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::XSLT)
        .weak_delims(":-")
        .list("elements", ELEMENTS)
        .list("xpath attributes", XPATH_ATTRIBUTES);
        "Normal", Normal {
            Str("<!--") => Comment, Push("Comment##HTML");
            Str("<?") => Function, Push("Processing Instruction");
            Re(r"</?(?=[A-Za-z_])") => Keyword, Push("Element");
            include "Entity References##HTML";
        }
        "Element", Keyword {
            Kw("elements") => BuiltIn, PopPush(1, "Stylesheet Tag");
            Re(r"[A-Za-z_][\w.-]*") => Keyword, PopPush(1, "Tag");
            otherwise Pop(1);
        }
        "Stylesheet Tag", Other {
            Spaces => Other;
            Kw("xpath attributes") => Other, Push("XPath Equals");
            use attributes(M::Re("/?>"), Keyword);
        }
        "Tag", Other { use attributes(M::Re("/?>"), Keyword); }
        "Processing Instruction", Keyword { Ident => Keyword, PopPush(1, "Processing Attributes"); }
        "Processing Attributes", Other { use attributes(M::Str("?>"), Function); }
        "XPath Equals", Other {
            Spaces => Other;
            Char('=') => Other, PopPush(1, "XPath Value");
            otherwise Pop(1);
        }
        "XPath Value", Other {
            Spaces => Other;
            Char('"') => Variable, PopPush(1, "Double XPath");
            Char('\'') => Variable, PopPush(1, "Single XPath");
            otherwise Pop(1);
        }
        "Double XPath", Variable { use xpath('"', '\'', "Single String"); }
        "Single XPath", Variable { use xpath('\'', '"', "Double String"); }
        "Double String", String { use string('"', Pop(1)); }
        "Single String", String { use string('\'', Pop(1)); }
    }
    .build()
}

fn attributes(c: Ctx, end: M, attr: TokenType) -> Ctx {
    rules! { c;
        matcher end => attr, Pop(1);
        Char('"') => String, Push("Double String");
        Char('\'') => String, Push("Single String");
    }
}

fn xpath(c: Ctx, outer: char, inner: char, target: &'static str) -> Ctx {
    rules! { c;
        Char(inner) => String, Push(target);
        Char(outer) => Variable, Pop(1);
        include "Entity References##HTML";
    }
}

fn string(c: Ctx, quote: char, close: Switch) -> Ctx {
    c.rule(M::Char(quote), String, close)
        .include("Entity References##HTML")
}

const ELEMENTS: &str = "
    xsl:apply-imports xsl:apply-templates xsl:attribute xsl:call-template xsl:choose xsl:comment
    xsl:copy xsl:copy-of xsl:element xsl:for-each xsl:for-each-group xsl:function xsl:if xsl:import
    xsl:include xsl:key xsl:message xsl:namespace xsl:number xsl:otherwise xsl:output xsl:param
    xsl:result-document xsl:sequence xsl:sort xsl:stylesheet xsl:template xsl:text xsl:transform
    xsl:value-of xsl:variable xsl:when xsl:with-param
";

const XPATH_ATTRIBUTES: &str = "
    count from group-adjacent group-by group-ending-with group-starting-with match select test use
    value
";
