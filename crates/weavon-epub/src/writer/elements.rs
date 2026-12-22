//! The elements and attributes that EPUB permits in the body of a page.
//!
//! EPUB 3 uses the elements of the HTML standard, and EPUB 2 the modules of
//! XHTML 1.1 that OPS 2.0.1 names.

/// What a page writes for an element.
#[derive(Clone, Copy)]
pub(super) enum Rule {
    /// The element with these attributes and the global attributes.
    Keep(&'static str),
    /// An element with another name and the CSS that keeps the look.
    Rename(&'static str, &'static str),
    /// Only the content of the element.
    Unwrap,
    /// Nothing.
    Skip,
}

use Rule::{Keep, Rename, Skip, Unwrap};

const TABLE_CELL: &str = "colspan rowspan headers";

pub(super) const GLOBAL: &str = "class title";
const GLOBAL_EPUB3: &str = "accesskey contenteditable draggable hidden inputmode itemid itemprop \
    itemref itemscope itemtype spellcheck tabindex translate epub:type role";

/// Tells whether an element of the list `own` can have the attribute.
pub(super) fn permits(own: &str, key: &str, modern: bool) -> bool {
    let lists = [own, GLOBAL, if modern { GLOBAL_EPUB3 } else { "" }];
    lists
        .iter()
        .any(|list| list.split_ascii_whitespace().any(|name| name == key))
}

pub(super) fn rule(name: &str, parent: &str, modern: bool) -> Rule {
    let misplaced = weavon_ast::match_name! { name,
        "li" => (!matches!(parent, "ul" | "ol" | "menu" | "dir")).then_some(Rename("div", "")),
        "dt" | "dd" => (parent != "dl").then_some(Rename("div", "")),
        "option" | "optgroup" => {
            (!matches!(parent, "select" | "datalist" | "optgroup")).then_some(Unwrap)
        },
        "caption" | "colgroup" | "thead" | "tbody" | "tfoot" => {
            (parent != "table").then_some(Unwrap)
        },
        "tr" => (!matches!(parent, "table" | "thead" | "tbody" | "tfoot")).then_some(Unwrap),
        "td" | "th" => (parent != "tr").then_some(Unwrap),
        "col" => (!matches!(parent, "colgroup" | "table")).then_some(Skip),
        "source" | "track" => (!matches!(parent, "audio" | "video")).then_some(Skip),
        "summary" => (parent != "details").then_some(Rename("div", "")),
        "figcaption" => (parent != "figure").then_some(Rename("div", "")),
        "rt" | "rp" => (parent != "ruby").then_some(Unwrap),
        _ => None,
    };
    misplaced.unwrap_or_else(|| base_rule(name, modern))
}

/// Returns the rule for an element in the right place.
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

/// Tells whether the start of the element ends an open paragraph.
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
            | "div"
            | "dl"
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

/// Tells whether the element holds only text and other text elements.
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

/// Returns the CSS that gives another element the look of a text element.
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

/// Tells whether the block element `parent` cannot hold the block `child`.
pub(super) fn holds_text(parent: &str, child: &str) -> bool {
    match parent {
        "p" | "pre" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "legend" => true,
        "summary" => !matches!(child, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"),
        _ => false,
    }
}

/// Returns the element that `parent` needs around the child `name`, or
/// around text when the name is empty.
pub(super) fn implied_child(parent: &str, name: &str, modern: bool) -> Option<&'static str> {
    let (child, holds): (&str, &[&str]) = match parent {
        "ul" | "ol" => ("li", &["li"]),
        "dl" => ("dd", &["dt", "dd", "div"]),
        "tr" => ("td", &["td", "th"]),
        "thead" | "tbody" | "tfoot" => ("tr", &["tr"]),
        "table" => (
            "tr",
            &[
                "caption", "colgroup", "col", "thead", "tbody", "tfoot", "tr",
            ],
        ),
        "blockquote" if !modern && !is_block(name) => ("p", &[]),
        _ => return None,
    };
    (!holds.contains(&name)).then_some(child)
}

/// Returns the open elements that the start of an element ends, and the
/// elements that limit the search.
pub(super) fn ends(name: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match name {
        "li" => (&["li"], &["ul", "ol", "menu", "dir"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "td" | "th" => (&["td", "th"], &["table"]),
        "tr" => (&["tr", "caption", "colgroup"], &["table"]),
        "thead" | "tbody" | "tfoot" => (
            &["thead", "tbody", "tfoot", "caption", "colgroup"],
            &["table"],
        ),
        "option" | "optgroup" => (&["option"], &["select", "datalist"]),
        "rt" | "rp" => (&["rt", "rp"], &["ruby"]),
        _ if is_block(name) => (&["p"], &["td", "th", "caption", "button", "object"]),
        _ => (&[], &[]),
    }
}
