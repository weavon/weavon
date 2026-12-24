use crate::Result;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use weavon_ast::slicing::SliceExt as _;

use weavon_archive::media::sha1_hex;
use weavon_core::shared::has_byte;
use weavon_tagsoup::{
    AttrRange, BorrowedAttr, BorrowedTokenKind as TokenKind, BorrowedTokens, tokenize_borrowed,
};

use crate::fetch::{Fetcher, Resource};
use crate::render::render;
use crate::{attribute, value};

type Attributes<'a> = Vec<BorrowedAttr<'a>>;

#[derive(Default)]
pub(crate) struct Inliner<'a> {
    images: Vec<Image<'a>>,
}

struct Image<'a> {
    position: usize,
    attributes: Attributes<'a>,
    resource: Rc<Resource>,
    has_close: bool,
}

/// The tokens that replace an image at a position of the document.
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

impl<'a> Inliner<'a> {
    pub(crate) fn push(
        &mut self,
        position: usize,
        attributes: Attributes<'a>,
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

    pub(crate) fn expand(&self, fetcher: &mut Fetcher<'_>) -> Result<Vec<Replacement<'_>>> {
        // The root attributes of each SVG by digest, or `None` when it has no complete root.
        let mut definitions: HashMap<Rc<str>, Option<Attributes<'_>>> = HashMap::new();
        let mut digests: HashMap<*const Resource, Rc<str>> = HashMap::new();
        let mut replacements = Vec::with_capacity(self.images.len());
        let mut rendered = String::new();
        // Keep the last copy of each SVG. Earlier copies refer to its ID.
        for image in self.images.iter().rev() {
            fetcher.check_deadline()?;
            let bytes = &image.resource.bytes;
            let digest = digests
                .entry(Rc::as_ptr(&image.resource))
                .or_insert_with(|| sha1_hex(bytes).into());
            let definition = definitions.get(digest);
            let (tokens, attrs) = if let Some(Some(root)) = definition {
                duplicate(&image.attributes, root)
            } else if definition.is_none()
                && let Some((svg_range, mut tokens, mut attrs)) = parse(bytes)
            {
                let svg_attributes = attrs.get(svg_range.as_range()).unwrap_or_default();
                let id = value(&image.attributes, "id")
                    .or_else(|| value(svg_attributes, "id"))
                    .cloned()
                    .unwrap_or_else(|| weavon_ast::join_text!("svg_", &digest[..20]).into());
                let mut root = merge(&image.attributes, svg_attributes);
                root.insert(0, ("id".into(), id.clone()));
                dimensions(&mut root);
                let mut prefixed = 0;
                for (step, token) in tokens.at(1..).iter().enumerate() {
                    if step.is_multiple_of(64) {
                        fetcher.check_deadline()?;
                    }
                    if let TokenKind::Open(_, range) = token {
                        let attributes = attrs.get_mut(range.as_range()).unwrap_or_default();
                        prefix_references(attributes, &id, &mut prefixed, fetcher)?;
                    }
                }
                definitions.insert(digest.clone(), Some(root.clone()));
                tokens[0] = open("svg", root, &mut attrs);
                (tokens, attrs)
            } else {
                definitions.entry(digest.clone()).or_default();
                let mut kept = image.attributes.clone();
                kept.retain(|(name, _)| name != "src");
                let mut attrs = Vec::new();
                let mut tokens = vec![open("img", kept, &mut attrs)];
                if image.has_close {
                    tokens.push(TokenKind::Close("img".into()));
                }
                (tokens, attrs)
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

/// Makes an open tag and adds its attributes to the table.
fn open<'a>(
    name: &'a str,
    attributes: Attributes<'a>,
    table: &mut Attributes<'a>,
) -> TokenKind<'a> {
    let range = AttrRange {
        start: table.len() as u32,
        len: attributes.len() as u32,
    };
    table.extend(attributes);
    TokenKind::Open(name.into(), range)
}

/// Returns the range of the root attributes, the tokens from the root to its
/// close tag, and the attribute table.
fn parse(bytes: &[u8]) -> Option<(AttrRange, Vec<TokenKind<'_>>, Attributes<'_>)> {
    let BorrowedTokens { tokens, attrs } = tokenize_borrowed(std::str::from_utf8(bytes).ok()?);
    let mut root = None;
    let mut depth = 0usize;
    let mut kept = Vec::new();
    for token in tokens {
        match &token.kind {
            TokenKind::Open(name, range) if name == "svg" => {
                root.get_or_insert(*range);
                depth += 1;
            }
            TokenKind::Close(name) if name == "svg" && depth > 0 => depth -= 1,
            _ => {}
        }
        if let Some(root) = root {
            kept.push(token.kind);
            if depth == 0 {
                return Some((root, kept, attrs));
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
    let link = vec![
        ("href".into(), href.into()),
        ("width".into(), "100%".into()),
        ("height".into(), "100%".into()),
    ];
    let mut attrs = Vec::new();
    let tokens = vec![
        open("svg", merge(attributes, root), &mut attrs),
        open("use", link, &mut attrs),
        TokenKind::Close("use".into()),
        TokenKind::Close("svg".into()),
    ];
    (tokens, attrs)
}

fn merge<'a>(image: &[BorrowedAttr<'a>], fallback: &[BorrowedAttr<'a>]) -> Attributes<'a> {
    let classes = value(fallback, "class").map(|classes| {
        attribute(image, "class").map_or_else(
            || classes.clone(),
            |image_classes| weavon_ast::join_text!(image_classes, " ", classes).into(),
        )
    });
    let mut merged = Attributes::new();
    if attribute(image, "role").is_none() {
        merged.push(("role".into(), "img".into()));
    }
    if attribute(image, "aria-label").is_none()
        && let Some(alt) = value(image, "alt").filter(|alt| !alt.is_empty())
    {
        merged.push(("aria-label".into(), alt.clone()));
    }
    merged.extend(
        image
            .iter()
            .filter(|(name, _)| !weavon_ast::is_name!(name.as_ref(), "src" | "id" | "class"))
            .cloned(),
    );
    let mut names: HashSet<Cow<'_, str>> = merged.iter().map(|(name, _)| name.clone()).collect();
    for (name, value) in fallback {
        if !weavon_ast::is_name!(
            name.as_ref(),
            "id" | "role" | "class" | "version" | "xmlns" | "xmlns:xlink"
        ) && names.insert(name.clone())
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
            if width.parse::<u32>().is_ok() && height.parse::<u32>().is_ok() =>
        {
            attributes.push((
                "viewBox".into(),
                weavon_ast::join_text!("0 0 ", width, " ", height).into(),
            ));
        }
        (None, None, Some(view_box)) => {
            let mut fields = view_box.split_whitespace().skip(2);
            if let (Some(width), Some(height), None) = (fields.next(), fields.next(), fields.next())
                && width.parse::<u32>().is_ok()
                && height.parse::<u32>().is_ok()
            {
                let (width, height) = (width.to_owned(), height.to_owned());
                attributes.push(("width".into(), width.into()));
                attributes.push(("height".into(), height.into()));
            }
        }
        _ => {}
    }
}

/// Adds the size of each new value to `size` and refuses a total above the limit
/// before it makes the value.
fn prefix_references(
    attributes: &mut [BorrowedAttr<'_>],
    prefix: &str,
    size: &mut usize,
    fetcher: &Fetcher<'_>,
) -> Result<()> {
    for (name, value) in attributes {
        let fragment = matches!(name.as_ref(), "href" | "xlink:href")
            .then(|| value.strip_prefix('#'))
            .flatten();
        let references = if name == "id" || fragment.is_some() {
            1
        } else if has_byte(value, b'#') {
            value.matches("url(#").count()
        } else {
            0
        };
        if references == 0 {
            continue;
        }
        *size = references
            .saturating_mul(prefix.len() + 1)
            .saturating_add(value.len())
            .saturating_add(*size);
        fetcher.check_budget(*size)?;
        *value = if name == "id" {
            weavon_ast::join_text!(prefix, "_", value)
        } else if let Some(fragment) = fragment {
            weavon_ast::join_text!("#", prefix, "_", fragment)
        } else {
            value.replace("url(#", &weavon_ast::join_text!("url(#", prefix, "_"))
        }
        .into();
    }
    Ok(())
}
