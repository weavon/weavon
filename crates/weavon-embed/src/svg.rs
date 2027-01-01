use crate::Result;
use std::rc::Rc;
use weavon_ast::slicing::SliceExt as _;

use weavon_archive::media::sha1_hex;
use weavon_core::shared::has_byte;
use weavon_tagsoup::{
    AttrRange, BorrowedAttr, BorrowedTokenKind as TokenKind, BorrowedTokens, tokenize_borrowed,
};

use crate::fetch::{DEADLINE_CHECK_TOKENS, Fetcher, Resource};
use crate::index::Index;
use crate::render::render;
use crate::{attribute, value};

type Attributes<'a> = Vec<BorrowedAttr<'a>>;

#[derive(Default)]
pub(crate) struct Inliner {
    images: Vec<Image>,
}

struct Image {
    position: usize,
    attributes: AttrRange,
    resource: Rc<Resource>,
    has_close: bool,
}

pub(crate) struct Replacement<'a> {
    pub(crate) position: usize,
    pub(crate) tokens: Vec<TokenKind<'a>>,
    pub(crate) attrs: Attributes<'a>,
}

pub(crate) fn source<'a>(attributes: &'a [BorrowedAttr<'_>]) -> Option<&'a str> {
    let classes = attribute(attributes, "class")?;
    if classes
        .split_whitespace()
        .any(|class| class == "inline-svg")
    {
        attribute(attributes, "src")
    } else {
        None
    }
}

enum CachedSvg<'a> {
    Inline(Attributes<'a>),
    Passive(Option<String>),
}

#[cold]
#[inline(never)]
fn passive_img<'a>(
    image_attributes: &[BorrowedAttr<'a>],
    uri: Option<&str>,
    has_close: bool,
) -> (Vec<TokenKind<'a>>, Attributes<'a>) {
    let mut attrs = Vec::new();
    for (name, value) in image_attributes {
        if name != "src" {
            attrs.push((name.clone(), value.clone()));
        } else if let Some(uri) = uri {
            attrs.push((name.clone(), uri.to_owned().into()));
        }
    }
    let len = attrs.len() as u32;
    let mut tokens = vec![TokenKind::Open("img".into(), AttrRange { start: 0, len })];
    if has_close {
        tokens.push(TokenKind::Close("img".into()));
    }
    (tokens, attrs)
}

#[inline(never)]
fn matches_ci_list(value: &str, list: &str) -> bool {
    list.split('\0')
        .any(|item| value.eq_ignore_ascii_case(item))
}

#[cold]
#[inline(never)]
fn is_dangerous_svg_href(value: &str) -> bool {
    let mut buf = [0u8; 12];
    let mut len = 0usize;
    for b in value.bytes() {
        if b.is_ascii_control() || b.is_ascii_whitespace() {
            continue;
        }
        if b == b':' {
            let Ok(scheme) = std::str::from_utf8(&buf[..len]) else {
                return false;
            };
            return matches_ci_list(scheme, "javascript\0vbscript\0data");
        }
        if matches!(b, b'/' | b'?' | b'#') || len >= buf.len() {
            return false;
        }
        buf[len] = b;
        len += 1;
    }
    false
}

fn is_safe_svg_element(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() > 19 || !bytes.is_ascii() {
        return false;
    }
    let mut buf = [0u8; 19];
    for (dst, &src) in buf.iter_mut().zip(bytes) {
        *dst = src.to_ascii_lowercase();
    }
    let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) else {
        return false;
    };
    weavon_ast::is_name!(
        lower,
        "a" | "circle"
            | "clippath"
            | "defs"
            | "desc"
            | "ellipse"
            | "feblend"
            | "fecolormatrix"
            | "fecomponenttransfer"
            | "fecomposite"
            | "feconvolvematrix"
            | "fediffuselighting"
            | "fedisplacementmap"
            | "fedistantlight"
            | "fedropshadow"
            | "feflood"
            | "fefunca"
            | "fefuncb"
            | "fefuncg"
            | "fefuncr"
            | "fegaussianblur"
            | "femerge"
            | "femergenode"
            | "femorphology"
            | "feoffset"
            | "fepointlight"
            | "fespecularlighting"
            | "fespotlight"
            | "fetile"
            | "feturbulence"
            | "filter"
            | "g"
            | "line"
            | "lineargradient"
            | "marker"
            | "mask"
            | "metadata"
            | "path"
            | "pattern"
            | "polygon"
            | "polyline"
            | "radialgradient"
            | "rect"
            | "stop"
            | "style"
            | "svg"
            | "switch"
            | "symbol"
            | "text"
            | "textpath"
            | "title"
            | "tspan"
            | "use"
            | "view"
    )
}

#[cold]
#[inline(never)]
fn contains_active_svg_content(
    source: &str,
    tokens: &[TokenKind<'_>],
    attrs: &[BorrowedAttr<'_>],
    strict_style_case: bool,
) -> bool {
    if crate::contains_tag(source, b"<![cdata[") {
        return true;
    }
    let mut style_tag: Option<&str> = None;
    let mut html_integration_tag: Option<&str> = None;
    for token in tokens {
        match token {
            TokenKind::Open(name, range) => {
                if html_integration_tag.is_some()
                    || style_tag.is_some()
                    || !is_safe_svg_element(name)
                {
                    return true;
                }
                let is_use = name.eq_ignore_ascii_case("use");
                if name.eq_ignore_ascii_case("style") {
                    style_tag = Some(name.as_ref());
                } else if name.eq_ignore_ascii_case("desc") || name.eq_ignore_ascii_case("title") {
                    html_integration_tag = Some(name.as_ref());
                }
                let has_active_attr =
                    attrs
                        .get(range.as_range())
                        .unwrap_or_default()
                        .iter()
                        .any(|(k, v)| {
                            (k.len() >= 2 && k.as_bytes()[..2].eq_ignore_ascii_case(b"on"))
                                || (matches_ci_list(k, "href\0xlink:href\0src\0action\0formaction")
                                    && (is_dangerous_svg_href(v)
                                        || (is_use && !v.trim_start().starts_with('#'))))
                        });
                if has_active_attr {
                    return true;
                }
            }
            TokenKind::Close(name) => {
                if !is_safe_svg_element(name) {
                    return true;
                }
                if style_tag.is_some() {
                    if !name.eq_ignore_ascii_case("style")
                        || (strict_style_case && style_tag != Some(name.as_ref()))
                    {
                        return true;
                    }
                    style_tag = None;
                } else if let Some(open) = html_integration_tag {
                    if !open.eq_ignore_ascii_case(name) {
                        return true;
                    }
                    html_integration_tag = None;
                } else if name.eq_ignore_ascii_case("style")
                    || name.eq_ignore_ascii_case("desc")
                    || name.eq_ignore_ascii_case("title")
                {
                    return true;
                }
            }
            TokenKind::Text(text)
                if style_tag.is_some() && (has_byte(text, b'<') || text.contains("-->")) =>
            {
                return true;
            }
            TokenKind::Comment(text)
                if style_tag.is_some()
                    || html_integration_tag.is_some()
                    || has_byte(text, b'<')
                    || has_byte(text, b'>') =>
            {
                return true;
            }
            _ => {}
        }
    }
    style_tag.is_some() || html_integration_tag.is_some()
}

impl Inliner {
    pub(crate) fn push(
        &mut self,
        position: usize,
        attributes: AttrRange,
        resource: Rc<Resource>,
        has_close: bool,
    ) {
        self.images.push(Image {
            position,
            attributes,
            resource,
            has_close,
        });
    }

    #[inline(never)]
    pub(crate) fn expand<'a>(
        &'a self,
        attrs: &[BorrowedAttr<'a>],
        fetcher: &mut Fetcher<'_>,
    ) -> Result<Vec<Replacement<'a>>> {
        let mut index = Index::default();
        let mut definitions: Vec<CachedSvg<'_>> = Vec::new();
        let mut replacements = Vec::with_capacity(self.images.len());
        let mut rendered = String::new();
        let strict_style_case = fetcher.is_native() || fetcher.is_sandboxed();
        for image in self.images.iter().rev() {
            fetcher.check_deadline()?;
            let image_attributes = attrs.get(image.attributes.as_range()).unwrap_or_default();
            let bytes = &image.resource.bytes;
            let digest = image.resource.digest.get_or_init(|| sha1_hex(bytes));
            let definition = index
                .position_or_insert(digest.as_str().into())
                .map(|found| definitions.at(found));
            let (tokens, attrs) = match definition {
                Some(CachedSvg::Inline(root)) => duplicate(image_attributes, root),
                Some(CachedSvg::Passive(uri)) => {
                    passive_img(image_attributes, uri.as_deref(), image.has_close)
                }
                None => match parse(bytes) {
                    Some((svg_source, svg_range, mut tokens, mut attrs)) => {
                        if contains_active_svg_content(
                            svg_source,
                            &tokens,
                            &attrs,
                            strict_style_case,
                        ) {
                            let uri = crate::data_uri::data_uri("image/svg+xml", bytes)?;
                            let res = passive_img(image_attributes, Some(&uri), image.has_close);
                            definitions.push(CachedSvg::Passive(Some(uri)));
                            res
                        } else {
                            let svg_attributes =
                                attrs.get(svg_range.as_range()).unwrap_or_default();
                            let id = value(image_attributes, "id")
                                .or_else(|| value(svg_attributes, "id"))
                                .cloned()
                                .unwrap_or_else(|| {
                                    weavon_ast::join_text!("svg_", &digest[..20]).into()
                                });
                            let start = vec![("id".into(), id.clone())];
                            let mut root = merge(start, image_attributes, svg_attributes);
                            dimensions(&mut root);
                            let mut prefixed = 0;
                            for (step, token) in tokens.at(1..).iter().enumerate() {
                                if step.is_multiple_of(DEADLINE_CHECK_TOKENS) {
                                    fetcher.check_deadline()?;
                                }
                                if let TokenKind::Open(_, range) = token {
                                    let attributes =
                                        attrs.get_mut(range.as_range()).unwrap_or_default();
                                    prefix_references(attributes, &id, &mut prefixed, fetcher)?;
                                }
                            }
                            definitions.push(CachedSvg::Inline(root.clone()));
                            tokens[0] = open("svg", root, &mut attrs);
                            (tokens, attrs)
                        }
                    }
                    None => {
                        definitions.push(CachedSvg::Passive(None));
                        passive_img(image_attributes, None, image.has_close)
                    }
                },
            };
            rendered.clear();
            render(&tokens, &attrs, &mut None, &mut rendered);
            fetcher.charge(rendered.len())?;
            replacements.push(Replacement {
                position: image.position,
                tokens,
                attrs,
            });
        }
        replacements.reverse();
        Ok(replacements)
    }
}

fn open<'a>(
    name: &'a str,
    mut attributes: Attributes<'a>,
    table: &mut Attributes<'a>,
) -> TokenKind<'a> {
    let range = AttrRange {
        start: table.len() as u32,
        len: attributes.len() as u32,
    };
    table.append(&mut attributes);
    TokenKind::Open(name.into(), range)
}

fn parse(bytes: &[u8]) -> Option<(&str, AttrRange, Vec<TokenKind<'_>>, Attributes<'_>)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let BorrowedTokens { tokens, attrs } = tokenize_borrowed(text);
    let mut root = None;
    let mut start_byte = 0usize;
    let mut depth = 0usize;
    let mut kept = Vec::new();
    for token in tokens {
        match &token.kind {
            TokenKind::Open(name, range) if name == "svg" => {
                if root.is_none() {
                    root = Some(*range);
                    start_byte = token.start_byte();
                }
                depth += 1;
            }
            TokenKind::Close(name) if name == "svg" && depth > 0 => depth -= 1,
            _ => {}
        }
        if let Some(root) = root {
            let end_byte = token.end_byte();
            kept.push(token.kind);
            if depth == 0 {
                let source = text.get(start_byte..end_byte).unwrap_or(text);
                return Some((source, root, kept, attrs));
            }
        }
    }
    None
}

fn duplicate<'a>(
    attributes: &[BorrowedAttr<'a>],
    root: &[BorrowedAttr<'a>],
) -> (Vec<TokenKind<'a>>, Attributes<'a>) {
    let href = weavon_ast::join_text!("#", attribute(root, "id").unwrap_or_default());
    let mut attrs = Vec::new();
    let tokens = vec![
        open("svg", merge(Vec::new(), attributes, root), &mut attrs),
        open(
            "use",
            vec![
                ("href".into(), href.into()),
                ("width".into(), "100%".into()),
                ("height".into(), "100%".into()),
            ],
            &mut attrs,
        ),
        TokenKind::Close("use".into()),
        TokenKind::Close("svg".into()),
    ];
    (tokens, attrs)
}

fn merge<'a>(
    mut merged: Attributes<'a>,
    image: &[BorrowedAttr<'a>],
    fallback: &[BorrowedAttr<'a>],
) -> Attributes<'a> {
    let classes = value(fallback, "class").map(|classes| match attribute(image, "class") {
        Some(first) => weavon_ast::join_text!(first, " ", classes.as_ref()).into(),
        None => classes.clone(),
    });
    let mut names = Index::default();
    if attribute(image, "role").is_none() {
        merged.push(("role".into(), "img".into()));
    }
    if attribute(image, "aria-label").is_none()
        && let Some(alt) = value(image, "alt").filter(|alt| !alt.is_empty())
    {
        names.position_or_insert("aria-label".into());
        merged.push(("aria-label".into(), alt.clone()));
    }
    for (name, value) in image {
        if !weavon_ast::is_name!(name.as_ref(), "src" | "id" | "class") {
            names.position_or_insert(name.as_ref().into());
            merged.push((name.clone(), value.clone()));
        }
    }
    for (name, value) in fallback {
        if !weavon_ast::is_name!(
            name.as_ref(),
            "id" | "role" | "class" | "version" | "xmlns" | "xmlns:xlink"
        ) && names.position_or_insert(name.as_ref().into()).is_none()
        {
            merged.push((name.clone(), value.clone()));
        }
    }
    if let Some(classes) = classes {
        merged.push(("class".into(), classes));
    }
    merged
}

fn dimensions(attributes: &mut Attributes<'_>) {
    let width = attribute(attributes, "width");
    let height = attribute(attributes, "height");
    let view_box = attribute(attributes, "viewBox");
    match (width, height, view_box) {
        (Some(width), Some(height), None)
            if weavon_data::parse_u32(width).is_some()
                && weavon_data::parse_u32(height).is_some() =>
        {
            attributes.push((
                "viewBox".into(),
                weavon_ast::join_text!("0 0 ", width, " ", height).into(),
            ));
        }
        (None, None, Some(view_box)) => {
            let mut fields = view_box.split_whitespace().skip(2);
            if let (Some(width), Some(height), None) = (fields.next(), fields.next(), fields.next())
                && weavon_data::parse_u32(width).is_some()
                && weavon_data::parse_u32(height).is_some()
            {
                let (width, height) = (width.to_owned(), height.to_owned());
                attributes.push(("width".into(), width.into()));
                attributes.push(("height".into(), height.into()));
            }
        }
        _ => {}
    }
}

fn prefix_references(
    attributes: &mut [BorrowedAttr<'_>],
    prefix: &str,
    size: &mut usize,
    fetcher: &Fetcher<'_>,
) -> Result<()> {
    for (name, value) in attributes {
        let mut prefixed = String::new();
        let mut copied = 0;
        let mut insert = |position: usize| {
            *size = size.saturating_add(position - copied + prefix.len() + 1);
            fetcher.check_budget(*size)?;
            prefixed.reserve(value.len() - copied + prefix.len() + 1);
            prefixed.push_str(value.at(copied..position));
            prefixed.push_str(prefix);
            prefixed.push('_');
            copied = position;
            Result::Ok(())
        };
        if name == "id" {
            insert(0)?;
        } else if has_byte(value, b'#') {
            let fragment = matches!(name.as_ref(), "href" | "xlink:href") && value.starts_with('#');
            for (at, _) in value.match_indices('#') {
                let reference = if fragment {
                    at == 0
                } else {
                    value.at(..at).ends_with("url(")
                };
                if reference {
                    insert(at + 1)?;
                }
            }
        }
        if prefixed.is_empty() {
            continue;
        }
        let rest = value.at(copied..);
        *size = size.saturating_add(rest.len());
        fetcher.check_budget(*size)?;
        prefixed.push_str(rest);
        *value = prefixed.into();
    }
    Ok(())
}
