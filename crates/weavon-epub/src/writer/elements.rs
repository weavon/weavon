//! The elements and attributes that EPUB permits in the body of a page.
//!
//! EPUB 3 uses the elements of the HTML standard, and EPUB 2 the modules of
//! XHTML 1.1 that OPS 2.0.1 names.

type AttributeNames = &'static str;
type ElementName = &'static str;
type Css = &'static str;

#[derive(Clone, Copy)]
pub(super) enum Rule {
    Keep(AttributeNames),
    Rename(ElementName, Css),
    Unwrap,
    Skip,
}

use Rule::{Keep, Rename, Skip, Unwrap};

const TABLE_CELL: &str = "colspan rowspan headers";

pub(super) const GLOBAL: &str = "class title";
pub(super) const GLOBAL_EPUB3: &str = "accesskey contenteditable draggable hidden inputmode \
    itemid itemprop itemref itemscope itemtype spellcheck tabindex translate epub:type role";

pub(super) fn has_word(words: &str, word: &str) -> bool {
    !word.is_empty() && words.split(' ').any(|other| other == word)
}

/// Returns the rule of an element in its parent. `base` is its [`base_rule`].
pub(super) fn rule(name: &str, parent: &str, base: Rule) -> Rule {
    let block = Rename("div", "");
    let (parents, misplaced) = weavon_ast::match_name! { name,
        "li" => ("ul ol menu dir", block),
        "dt" | "dd" => ("dl", block),
        "option" | "optgroup" => ("select datalist optgroup", Unwrap),
        "caption" | "colgroup" | "thead" | "tbody" | "tfoot" => ("table", Unwrap),
        "tr" => ("table thead tbody tfoot", Unwrap),
        "td" | "th" => ("tr", Unwrap),
        "col" => ("colgroup table", Skip),
        "source" | "track" => ("audio video", Skip),
        "summary" => ("details", block),
        "figcaption" => ("figure", block),
        "rt" | "rp" => ("ruby", Unwrap),
        _ => return base,
    };
    if has_word(parents, parent) {
        base
    } else {
        misplaced
    }
}

pub(super) fn base_rule(name: &str, modern: bool) -> Rule {
    if modern { epub3(name) } else { epub2(name) }
}

fn epub3(name: &str) -> Rule {
    weavon_ast::match_name! { name,
        "abbr" | "address" | "article" | "aside" | "b" | "bdi" | "bdo" | "br" | "caption"
        | "cite" | "code" | "datalist" | "dd" | "dfn" | "div" | "dl" | "dt" | "em"
        | "figcaption" | "figure" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        | "header" | "hgroup" | "hr" | "i" | "kbd" | "legend" | "main" | "mark" | "nav"
        | "noscript" | "p" | "pre" | "rp" | "rt" | "ruby" | "s" | "samp"
        | "section" | "small" | "span" | "strong" | "sub" | "summary" | "sup" | "table"
        | "tbody" | "template" | "tfoot" | "thead" | "tr" | "u" | "ul" | "var" | "wbr" => Keep(""),
        "a" => Keep("download href hreflang referrerpolicy rel target type"),
        "audio" | "video" => {
            Keep("autoplay controls crossorigin height loop muted playsinline poster preload src width")
        },
        "blockquote" | "q" | "del" | "ins" => Keep("datetime"),
        "button" | "fieldset" | "input" | "label" | "optgroup" | "option" | "output"
        | "select" | "textarea" => {
            Keep("autocomplete checked cols disabled for label max maxlength min minlength multiple name pattern placeholder readonly required rows selected size step type value wrap")
        },
        "canvas" => Keep("height width"),
        "col" | "colgroup" => Keep("span"),
        "data" | "li" => Keep("value"),
        "details" | "dialog" => Keep("open"),
        "embed" => Keep("height src type width"),
        "img" => Keep("alt decoding height loading src width"),
        "meter" | "progress" => Keep("high low max min optimum value"),
        "ol" => Keep("reversed start type"),
        "script" => Keep("async defer src type"),
        "source" => Keep("media src type"),
        "td" => Keep(TABLE_CELL),
        "th" => Keep("abbr colspan headers rowspan scope"),
        "time" => Keep("datetime"),
        "track" => Keep("default kind label src srclang"),
        "acronym" => Rename("abbr", ""),
        "big" => Rename("span", "font-size: larger"),
        "center" => Rename("div", "text-align: center"),
        "dir" | "menu" => Rename("ul", ""),
        "form" => Rename("div", ""),
        "strike" => Rename("s", ""),
        "tt" => Rename("code", ""),
        "font" | "nobr" => Rename("span", ""),
        "area" | "iframe" | "link" | "style" | "title" => Skip,
        _ => Unwrap,
    }
}

fn epub2(name: &str) -> Rule {
    weavon_ast::match_name! { name,
        "abbr" | "acronym" | "address" | "b" | "bdo" | "big" | "blockquote" | "br" | "caption"
        | "cite" | "code" | "dd" | "dfn" | "div" | "dl" | "dt" | "em" | "h1" | "h2" | "h3"
        | "h4" | "h5" | "h6" | "hr" | "i" | "kbd" | "li" | "ol" | "p" | "pre" | "q" | "samp"
        | "small" | "span" | "strong" | "sub" | "sup" | "tbody" | "thead" | "tr" | "tt"
        | "ul" | "var" => Keep(""),
        "a" => Keep("accesskey href hreflang rel rev tabindex type"),
        "col" | "colgroup" => Keep("span"),
        "del" | "ins" => Keep("datetime"),
        "img" => Keep("alt height src width"),
        "table" => Keep("summary"),
        "td" => Keep(TABLE_CELL),
        "th" => Keep("abbr colspan headers rowspan scope"),
        // XHTML 1.1 has the foot of a table before the body.
        "tfoot" => Rename("tbody", ""),
        "article" | "aside" | "audio" | "details" | "dialog" | "fieldset" | "figcaption"
        | "figure" | "footer" | "form" | "header" | "hgroup" | "main" | "nav" | "section"
        | "summary" | "video" => Rename("div", ""),
        "center" => Rename("div", "text-align: center"),
        "dir" | "menu" => Rename("ul", ""),
        "mark" => Rename("span", "background-color: yellow"),
        "s" | "strike" => Rename("del", ""),
        "u" => Rename("span", "text-decoration: underline"),
        "annotation" | "area" | "button" | "canvas" | "iframe" | "link" | "script" | "select" | "source"
        | "style" | "template" | "textarea" | "title" | "track" | "wbr" => Skip,
        _ => Unwrap,
    }
}

pub(super) fn is_void(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub(super) fn is_block(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "details"
            | "dialog"
            | "dir"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "ul"
    )
}

pub(super) fn is_text_element(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "abbr"
            | "acronym"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "cite"
            | "code"
            | "data"
            | "dfn"
            | "em"
            | "i"
            | "kbd"
            | "label"
            | "mark"
            | "q"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "tt"
            | "u"
            | "var"
    )
}

pub(super) fn text_look(name: &str) -> &'static str {
    weavon_ast::match_name! { name,
        "b" | "strong" => "font-weight: bold",
        "cite" | "dfn" | "em" | "i" | "var" => "font-style: italic",
        "big" => "font-size: larger",
        "code" | "kbd" | "samp" | "tt" => "font-family: monospace",
        "mark" => "background-color: yellow",
        "s" => "text-decoration: line-through",
        "small" => "font-size: smaller",
        "u" => "text-decoration: underline",
        _ => "",
    }
}

pub(super) fn refuses_block(parent: &str, child: &str) -> bool {
    has_word("p pre h1 h2 h3 h4 h5 h6 legend", parent)
        || (parent == "summary" && !has_word("h1 h2 h3 h4 h5 h6", child))
}

/// The name that stands for text in place of an element.
pub(super) const TEXT: &str = "";

pub(super) fn implied_child(parent: &str, name: &str, modern: bool) -> Option<&'static str> {
    let (child, holds) = weavon_ast::match_name! { parent,
        "ul" | "ol" => ("li", "li"),
        "dl" => ("dd", "dt dd div"),
        "tr" => ("td", "td th"),
        "thead" | "tbody" | "tfoot" => ("tr", "tr"),
        "table" => ("tr", "caption colgroup col thead tbody tfoot tr"),
        "blockquote" => return (!modern && !is_block(name)).then_some("p"),
        _ => return None,
    };
    (!has_word(holds, name)).then_some(child)
}

/// Returns the open elements that end at the start of an element, and the
/// elements that hide more of them.
pub(super) fn ends_and_limits(name: &str, block: bool) -> (&'static str, &'static str) {
    weavon_ast::match_name! { name,
        "li" => ("li", "ul ol menu dir"),
        "dt" | "dd" => ("dt dd", "dl"),
        "td" | "th" => ("td th", "table"),
        "tr" => ("tr caption colgroup", "table"),
        "thead" | "tbody" | "tfoot" => ("thead tbody tfoot caption colgroup", "table"),
        "option" | "optgroup" => ("option", "select datalist"),
        "rt" | "rp" => ("rt rp", "ruby"),
        _ => if block {
            ("p", "td th caption button object")
        } else {
            ("", "")
        },
    }
}
