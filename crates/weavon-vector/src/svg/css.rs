use super::dom::{Node, named};

named! {
    /// The style properties that the parser reads.
    enum Prop {
        BaselineShift = "baseline-shift",
        ClipPath = "clip-path",
        ClipRule = "clip-rule",
        Color = "color",
        ColorInterpolationFilters = "color-interpolation-filters",
        Display = "display",
        DominantBaseline = "dominant-baseline",
        Fill = "fill",
        FillOpacity = "fill-opacity",
        FillRule = "fill-rule",
        Filter = "filter",
        FloodColor = "flood-color",
        FloodOpacity = "flood-opacity",
        FontFamily = "font-family",
        FontSize = "font-size",
        FontStyle = "font-style",
        FontWeight = "font-weight",
        MarkerEnd = "marker-end",
        MarkerStart = "marker-start",
        Mask = "mask",
        MaskType = "mask-type",
        Offset = "offset",
        Opacity = "opacity",
        StopColor = "stop-color",
        StopOpacity = "stop-opacity",
        Stroke = "stroke",
        StrokeDasharray = "stroke-dasharray",
        StrokeDashoffset = "stroke-dashoffset",
        StrokeLinecap = "stroke-linecap",
        StrokeLinejoin = "stroke-linejoin",
        StrokeMiterlimit = "stroke-miterlimit",
        StrokeOpacity = "stroke-opacity",
        StrokeWidth = "stroke-width",
        TextAnchor = "text-anchor",
        VerticalAlign = "vertical-align",
        Visibility = "visibility",
        WhiteSpace = "white-space",
        XmlSpace = "xml:space",
    }
}

/// `XmlSpace` must stay the last property.
const PROPS: usize = Prop::XmlSpace as usize + 1;

/// The cascaded value of each [`Prop`] of one element.
pub(super) struct Props<'a>(Box<[Option<&'a str>; PROPS]>);

impl<'a> Props<'a> {
    pub(super) fn new() -> Self {
        Self(Box::new([None; PROPS]))
    }

    pub(super) fn get(&self, prop: Prop) -> Option<&'a str> {
        self.0[prop as usize]
    }

    pub(super) fn set(&mut self, prop: Prop, value: &'a str) {
        self.0[prop as usize] = Some(value);
    }

    pub(super) fn is_none(&self, prop: Prop) -> bool {
        self.get(prop)
            .is_some_and(|v| v.eq_ignore_ascii_case("none"))
    }

    /// Writes the value in lower case to `word`, or no text without a value.
    pub(super) fn keyword<'w>(&self, prop: Prop, word: &'w mut String) -> &'w str {
        word.clear();
        word.push_str(self.get(prop).unwrap_or_default());
        word.make_ascii_lowercase();
        word
    }
}

/// The CSS rules of a document, in the order in which they apply.
#[derive(Default)]
pub(super) struct Stylesheet<'a> {
    rules: Vec<Rule<'a>>,
    decls: Vec<(Prop, &'a str)>,
}

struct Rule<'a> {
    specificity: [u16; 3],
    parts: Vec<Compound<'a>>,
    decls: std::ops::Range<usize>,
}

/// One part of a selector. An empty name matches each element.
struct Compound<'a> {
    /// Whether this part needs the part before it to match its parent, and
    /// not only an ancestor.
    is_child: bool,
    tag: &'a str,
    class: &'a str,
    id: &'a str,
}

const MAX_RULES: usize = 16_384;

impl<'a> Stylesheet<'a> {
    /// Adds the rules of `css`, which has no comments. Returns the number of
    /// `@font-face` rules, which the parser ignores.
    pub(super) fn add(&mut self, css: &'a str) -> usize {
        let mut font_faces = 0;
        let mut rest = css;
        loop {
            rest = rest.trim_start();
            if rest.starts_with('@') {
                let name = rest.get(..10);
                if name.is_some_and(|s| s.eq_ignore_ascii_case("@font-face")) {
                    font_faces += 1;
                }
                rest = skip_css_at_rule(rest);
                continue;
            }
            let Some((selectors, after)) = rest.split_once('{') else {
                break;
            };
            let Some((body, tail)) = after.split_once('}') else {
                break;
            };
            rest = tail;
            let start = self.decls.len();
            let mut is_empty = true;
            for (name, value) in style_decls(body) {
                is_empty = false;
                self.decls
                    .extend(Prop::from_name(name).map(|prop| (prop, value)));
            }
            if is_empty {
                continue;
            }
            let decls = start..self.decls.len();
            for selector in selectors.split(',') {
                if self.rules.len() >= MAX_RULES {
                    break;
                }
                if let Some((specificity, parts)) = parse_selector(selector) {
                    self.rules.push(Rule {
                        specificity,
                        parts,
                        decls: decls.clone(),
                    });
                }
            }
        }
        font_faces
    }

    /// Orders the rules by specificity, then by their place in the document.
    pub(super) fn sort(&mut self) {
        use weavon_ast::sort::SortCold as _;
        self.rules.sort_cold_by_key(|rule| rule.specificity);
    }

    pub(super) fn apply(&self, node: &Node<'_>, ancestors: &[&Node<'_>], props: &mut Props<'a>) {
        for rule in &self.rules {
            if rule.matches(node, ancestors) {
                for &(prop, value) in self.decls.get(rule.decls.clone()).unwrap_or_default() {
                    props.set(prop, value);
                }
            }
        }
    }
}

impl Compound<'_> {
    fn matches(&self, node: &Node<'_>) -> bool {
        (self.tag.is_empty() || node.name.eq_ignore_ascii_case(self.tag))
            && (self.class.is_empty()
                || node.attr("class").is_some_and(|classes| {
                    classes
                        .split_ascii_whitespace()
                        .any(|name| name == self.class)
                }))
            && (self.id.is_empty() || node.attr("id") == Some(self.id))
    }
}

impl Rule<'_> {
    fn matches(&self, node: &Node<'_>, mut ancestors: &[&Node<'_>]) -> bool {
        let Some((last, parts)) = self.parts.split_last() else {
            return false;
        };
        if !last.matches(node) {
            return false;
        }
        let mut is_child = last.is_child;
        for part in parts.iter().rev() {
            loop {
                let Some((ancestor, above)) = ancestors.split_last() else {
                    return false;
                };
                ancestors = above;
                if part.matches(ancestor) {
                    break;
                }
                if is_child {
                    return false;
                }
            }
            is_child = part.is_child;
        }
        true
    }
}

pub(super) fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        if let Some((_, tail)) = after.split_once("*/") {
            rest = tail;
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn skip_css_at_rule(rest: &str) -> &str {
    let mut depth = 0usize;
    for (i, &b) in rest.as_bytes().iter().enumerate() {
        match b {
            b';' if depth == 0 => return rest.get(i + 1..).unwrap_or(""),
            b'{' => depth += 1,
            b'}' => {
                if depth <= 1 {
                    return rest.get(i + 1..).unwrap_or("");
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    ""
}

/// Returns the name and the value of each declaration that has both.
pub(super) fn style_decls(input: &str) -> impl Iterator<Item = (&str, &str)> {
    input.split(';').filter_map(|decl| {
        let (name, value) = decl.split_once(':')?;
        let (name, value) = (name.trim(), value.trim());
        let value = value.strip_suffix("!important").map_or(value, str::trim);
        (!name.is_empty() && !value.is_empty()).then_some((name, value))
    })
}

fn parse_compound(raw: &str, is_child: bool) -> Option<Compound<'_>> {
    let sel = raw.trim();
    let (tag, class, id) = if let Some(id) = sel.strip_prefix('#') {
        ("", "", id)
    } else if let Some(class) = sel.strip_prefix('.') {
        ("", class, "")
    } else if let Some((tag, class)) = sel.split_once('.') {
        if class.is_empty() || class.contains('.') {
            return None;
        }
        (tag, class, "")
    } else {
        (sel, "", "")
    };
    let is_empty = tag.is_empty() && class.is_empty() && id.is_empty();
    (!is_empty).then_some(Compound {
        is_child,
        tag,
        class,
        id,
    })
}

fn parse_selector(raw: &str) -> Option<([u16; 3], Vec<Compound<'_>>)> {
    let sel = raw.trim();
    if sel.contains(['+', '~', '[', ':']) {
        return None;
    }
    let mut specificity = [0_u16; 3];
    let mut parts = Vec::new();
    for (index, group) in sel.split('>').enumerate() {
        let mut is_child = index > 0;
        let mut words = group.split_ascii_whitespace().peekable();
        words.peek()?;
        for word in words {
            let part = parse_compound(word, is_child)?;
            is_child = false;
            for (count, name) in specificity.iter_mut().zip([part.id, part.class, part.tag]) {
                *count = count.saturating_add(u16::from(!name.is_empty()));
            }
            parts.push(part);
        }
    }
    Some((specificity, parts))
}
