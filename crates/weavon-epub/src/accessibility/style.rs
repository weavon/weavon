//! Reads the part of CSS that sets the colors and the size of text.
//!
//! The check must not report a text that a reader can see well. So a rule
//! that this module cannot decide, for example a rule for `p:first-child`,
//! makes each color that the rule sets unknown.

use std::collections::HashMap;

use weavon_archive::xml::XmlElement;
use weavon_core::shared::str_from;

use super::color::{Color, CssColor, is_undecided, number};
use super::css::{Cursor, replace_comments, split_name, words};
use super::has_word;
use super::work::{Stop, Work};

const ROOT_ELEMENT: &str = "html";
const XHTML: &str = "http://www.w3.org/1999/xhtml";
const PIXELS_OF_ROOT: f64 = 16.0;

const STEPS_OF_ELEMENT: usize = 16;
const STEPS_OF_DECLARATION: usize = 64;
const STEPS_OF_SELECTOR: usize = 256;
const STEPS_OF_BYTE_OF_SELECTOR: usize = 16;
const STEPS_OF_TEST: usize = 2;
const STEPS_OF_MATCH: usize = 16;

const MAX_LENGTH_OF_QUERIES: usize = 4096;

const NAMED_SIZES: [(&str, f64); 9] = [
    ("xx-small", 9.0),
    ("x-small", 10.0),
    ("small", 13.0),
    ("medium", PIXELS_OF_ROOT),
    ("large", 18.0),
    ("x-large", 24.0),
    ("xx-large", 32.0),
    ("xxx-large", 48.0),
    ("initial", PIXELS_OF_ROOT),
];

const WORDS_OF_BACKGROUND: &str = "none repeat repeat-x repeat-y no-repeat space round center top left \
    bottom right scroll fixed local cover contain auto border-box padding-box content-box initial unset";

const IMAGE_FUNCTIONS: &str = "url src image image-set -webkit-image-set cross-fade -webkit-cross-fade \
    element -moz-element paint";
const MATH_FUNCTIONS: &str = "calc min max clamp";

const INTERACTIVE_STATES: &str = "active focus focus-visible focus-within hover target visited";
const PSEUDO_ELEMENTS: &str = "after before first-letter first-line";

#[derive(Clone, Copy)]
pub(super) enum Ink {
    OfParent,
    Is(CssColor),
}

#[derive(Clone, Copy)]
pub(super) enum Size {
    OfParent(f64),
    OfRoot(f64),
    Pixels(f64),
    Unknown,
}

/// Each `bool` before a value is for `!important`.
#[derive(Clone, Copy, Default)]
pub(super) struct Declared {
    ink: Option<(bool, Ink)>,
    ground: Option<(bool, CssColor)>,
    has_image: Option<(bool, bool)>,
    size: Option<(bool, Size)>,
    is_bold: Option<(bool, bool)>,
    is_unmeasurable: bool,
}

/// The value with the greatest rank wins.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    important: bool,
    place: Place,
    specificity: Specificity,
    sheet: usize,
    selector: usize,
}

/// The place of a declaration, in the order of CSS Cascade 5 for values with
/// `!important`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Sheet,
    Layer,
    Attribute,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Specificity {
    ids: u32,
    classes: u32,
    names: u32,
}

impl Specificity {
    const NAME: Self = Self {
        names: 1,
        ..Self::NONE
    };
    const CLASS: Self = Self {
        classes: 1,
        ..Self::NONE
    };
    const ID: Self = Self {
        ids: 1,
        ..Self::NONE
    };
    const NONE: Self = Self {
        ids: 0,
        classes: 0,
        names: 0,
    };
    const MAX: Self = Self {
        ids: u32::MAX,
        ..Self::NONE
    };

    fn add(&mut self, other: Self) {
        self.ids = self.ids.saturating_add(other.ids);
        self.classes = self.classes.saturating_add(other.classes);
        self.names = self.names.saturating_add(other.names);
    }
}

#[derive(Default)]
pub(super) struct Matched {
    ink: Option<(Rank, Ink)>,
    ground: Option<(Rank, CssColor)>,
    has_image: Option<(Rank, bool)>,
    size: Option<(Rank, Size)>,
    is_bold: Option<(Rank, bool)>,
    is_unmeasurable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Media {
    Applies,
    Unknown,
    /// The rules are in a `@layer`, which not each reader knows.
    InLayer,
    Never,
}

#[derive(Clone, Copy)]
pub(super) struct Node<'a> {
    name: &'a str,
    id: Option<&'a str>,
    classes: &'a str,
}

impl<'a> Node<'a> {
    pub(super) fn of(element: &'a XmlElement) -> Self {
        Self {
            name: element.name.local.as_str(),
            id: element.attr_unqualified("id"),
            classes: element.attr_unqualified("class").unwrap_or_default(),
        }
    }

    fn size(&self) -> usize {
        self.name.len() + self.id.map_or(0, str::len) + self.classes.len()
    }
}

enum Test {
    Name(String),
    Id(String),
    Class(String),
    Root,
}

struct Selector {
    parts_upward: Vec<Part>,
    place: Place,
    specificity: Specificity,
    declared: usize,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Combinator {
    Child,
    #[default]
    Descendant,
}

#[derive(Default)]
struct Part {
    tests: Vec<Test>,
    combinator_above: Combinator,
}

pub(super) struct Sheet {
    declared: Vec<Declared>,
    selectors: Vec<Selector>,
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_name: HashMap<String, Vec<usize>>,
    others: Vec<usize>,
}

/// A color is `None` when the theme of the reader sets it, or when the check
/// does not know it.
#[derive(Clone, Copy)]
pub(super) struct Style {
    pub ink: Option<Color>,
    pub ground: Option<Color>,
    pub pixels: Option<f64>,
    pub is_bold: bool,
    pub is_unmeasurable: bool,
}

impl Style {
    pub(super) const OF_READER: Self = Self {
        ink: None,
        ground: None,
        pixels: Some(PIXELS_OF_ROOT),
        is_bold: false,
        is_unmeasurable: false,
    };
}

#[derive(PartialEq)]
enum Content {
    Declarations,
    HasNestedRule,
}

impl Declared {
    fn of_attribute(text: &str, work: &mut Work<'_>) -> Result<Self, Stop> {
        let mut declared = Self::default();
        let mut cursor = Cursor::new(text);
        let content = declared.read_block(&mut cursor, work)?;
        declared.is_unmeasurable |= content == Content::HasNestedRule || cursor.at < text.len();
        Ok(declared)
    }

    fn read_block(
        &mut self,
        cursor: &mut Cursor<'_>,
        work: &mut Work<'_>,
    ) -> Result<Content, Stop> {
        let mut content = Content::Declarations;
        loop {
            let (text, end) = cursor.until_top_level(b";{}");
            work.take(STEPS_OF_DECLARATION + text.len())?;
            match end {
                Some(b'{') => {
                    content = Content::HasNestedRule;
                    cursor.skip_block();
                }
                _ => self.declare(&replace_comments(text, " "), work)?,
            }
            if matches!(end, None | Some(b'}')) {
                return Ok(content);
            }
        }
    }

    fn declare(&mut self, text: &str, work: &mut Work<'_>) -> Result<(), Stop> {
        let Some((property, value)) = text.split_once(':') else {
            return Ok(());
        };
        if property.contains('\\') {
            self.is_unmeasurable = true;
        }
        let value = value.trim().to_ascii_lowercase();
        let mut cursor = Cursor::new(&value);
        let (value, end) = cursor.until_top_level(b"!");
        let important = end.is_some();
        let mark = str_from(cursor.text, cursor.at).trim();
        if important && mark != "important" {
            self.is_unmeasurable |= mark.contains('\\');
            return Ok(());
        }
        let value = value.trim_end();
        if value.is_empty() {
            return Ok(());
        }
        let is_one_of = |words: &str| has_word(words, value);
        match &*property.trim().to_ascii_lowercase() {
            "color" => {
                let ink = if is_one_of("inherit unset currentcolor") {
                    Some(Ink::OfParent)
                } else {
                    CssColor::parse(value).map(Ink::Is)
                };
                set(&mut self.ink, important, ink);
            }
            "background-color" => {
                let value = if is_one_of("initial unset") {
                    "transparent"
                } else {
                    value
                };
                set(&mut self.ground, important, CssColor::parse(value));
            }
            "background-image" => {
                let has_image = !is_one_of("none initial unset");
                set(&mut self.has_image, important, Some(has_image));
            }
            "background" => {
                if let Some(Background { color, has_image }) = Background::parse(value, work)? {
                    set(&mut self.ground, important, Some(color));
                    set(&mut self.has_image, important, Some(has_image));
                }
            }
            "font-size" => set(&mut self.size, important, size(value)),
            "font-weight" => {
                // The limit for bold text is lower, so an unknown weight is bold.
                let is_bold = match number(value) {
                    Some(weight) => weight >= 700.0,
                    None => !is_one_of("normal lighter initial"),
                };
                set(&mut self.is_bold, important, Some(is_bold));
            }
            "font" => {
                set(&mut self.size, important, Some(Size::Unknown));
                set(&mut self.is_bold, important, Some(true));
            }
            "opacity" => self.is_unmeasurable |= number(value) != Some(1.0),
            "display" => self.is_unmeasurable |= value == "none" || is_undecided(value),
            "visibility" => self.is_unmeasurable |= value != "visible",
            "position" => {
                self.is_unmeasurable |= is_one_of("absolute fixed") || is_undecided(value);
            }
            "all"
            | "backdrop-filter"
            | "background-blend-mode"
            | "background-clip"
            | "clip"
            | "clip-path"
            | "filter"
            | "mask"
            | "mix-blend-mode"
            | "text-shadow"
            | "-webkit-background-clip"
            | "-webkit-text-fill-color" => {
                self.is_unmeasurable |= !is_one_of("none normal auto border-box padding-box");
            }
            _ => {}
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        let Self {
            ink,
            ground,
            has_image,
            size,
            is_bold,
            is_unmeasurable,
        } = self;
        ink.is_none()
            && ground.is_none()
            && has_image.is_none()
            && size.is_none()
            && is_bold.is_none()
            && !is_unmeasurable
    }

    fn into_unknown(self) -> Self {
        Self {
            ink: self
                .ink
                .map(|(important, _)| (important, Ink::Is(CssColor::Unknown))),
            ground: self
                .ground
                .map(|(important, _)| (important, CssColor::Unknown)),
            has_image: self.has_image.map(|(important, _)| (important, true)),
            size: self.size.map(|(important, _)| (important, Size::Unknown)),
            is_bold: self.is_bold.map(|(important, _)| (important, true)),
            is_unmeasurable: self.is_unmeasurable,
        }
    }
}

fn set<T>(slot: &mut Option<(bool, T)>, important: bool, value: Option<T>) {
    let is_weaker = matches!(slot, Some((true, _))) && !important;
    if let Some(value) = value.filter(|_| !is_weaker) {
        *slot = Some((important, value));
    }
}

struct Background {
    color: CssColor,
    has_image: bool,
}

impl Background {
    fn parse(value: &str, work: &mut Work<'_>) -> Result<Option<Self>, Stop> {
        const UNKNOWN: Background = Background {
            color: CssColor::Unknown,
            has_image: true,
        };
        if value == "inherit" || is_undecided(value) {
            return Ok(Some(UNKNOWN));
        }
        let mut color = None;
        let mut has_image = false;
        for word in words(value) {
            work.step_without_limit()?;
            let is_color = match word.split_once('(') {
                Some((name, _)) => {
                    let is_image = name.ends_with("gradient") || has_word(IMAGE_FUNCTIONS, name);
                    has_image |= is_image;
                    !is_image && !has_word(MATH_FUNCTIONS, name)
                }
                None if word.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                    !has_word(WORDS_OF_BACKGROUND, word)
                }
                None => word.starts_with('#'),
            };
            if is_color {
                color = match (color, CssColor::parse(word)) {
                    (None, Some(only)) => Some(only),
                    (_, None) | (Some(CssColor::Is(_)), Some(CssColor::Is(_))) => return Ok(None),
                    _ => return Ok(Some(UNKNOWN)),
                };
            }
        }
        let color = color.or_else(|| CssColor::parse("transparent"));
        Ok(color.map(|color| Self { color, has_image }))
    }
}

fn size(value: &str) -> Option<Size> {
    if let Some((_, pixels)) = NAMED_SIZES.iter().find(|(name, _)| *name == value) {
        return Some(Size::Pixels(*pixels));
    }
    match value {
        "inherit" | "unset" => return Some(Size::OfParent(1.0)),
        "smaller" => return Some(Size::OfParent(1.0 / 1.2)),
        "larger" => return Some(Size::OfParent(1.2)),
        _ => {}
    }
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    let Some(count) = number(value.strip_suffix(unit)?) else {
        return Some(Size::Unknown);
    };
    if count < 0.0 || (unit.is_empty() && count > 0.0) {
        return None;
    }
    Some(match unit {
        "px" | "" => Size::Pixels(count),
        "pt" => Size::Pixels(count * 4.0 / 3.0),
        "pc" => Size::Pixels(count * PIXELS_OF_ROOT),
        "in" => Size::Pixels(count * 96.0),
        "cm" => Size::Pixels(count * 96.0 / 2.54),
        "mm" => Size::Pixels(count * 96.0 / 25.4),
        "em" | "%" | "rem" if count == 0.0 => Size::Pixels(0.0),
        "em" => Size::OfParent(count),
        "%" => Size::OfParent(count / 100.0),
        "rem" => Size::OfRoot(count),
        _ => Size::Unknown,
    })
}

impl Media {
    /// The check measures the light theme on a screen.
    pub(super) fn parse(queries: &str) -> Self {
        if queries.len() > MAX_LENGTH_OF_QUERIES {
            return Self::Unknown;
        }
        let mut result = Self::Never;
        for query in queries.split(',') {
            let query = query.trim().to_ascii_lowercase();
            let words = || query.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            let has = |word| words().any(|other| other == word);
            if matches!(&*query, "" | "all" | "screen" | "only screen") {
                return Self::Applies;
            }
            let is_never = ["print", "speech", "amzn-mobi", "amzn-kf8", "dark"]
                .into_iter()
                .any(has);
            if !is_never || has("not") || has("or") {
                result = Self::Unknown;
            }
        }
        result
    }
}

impl Sheet {
    pub(super) fn parse(
        css: &str,
        media: Media,
        work: &mut Work<'_>,
    ) -> Result<Option<Self>, Stop> {
        let mut sheet = Self {
            declared: Vec::new(),
            selectors: Vec::new(),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_name: HashMap::new(),
            others: Vec::new(),
        };
        let mut cursor = Cursor::new(css);
        let mut open_media = vec![media];
        let mut end_of_last = 0;
        while let Some(first) = cursor.next_rule_start() {
            work.take(cursor.at - end_of_last)?;
            end_of_last = cursor.at;
            let is_inner = open_media.len() > 1;
            let media = open_media.last().copied().unwrap_or(Media::Unknown);
            let (prelude, end) = cursor.until_top_level(match (first, is_inner) {
                (b'@', true) => b";{}",
                (b'@', false) => b";{",
                (_, true) => b"{}",
                (_, false) => b"{",
            });
            let separator = if first == b'@' { " " } else { "" };
            let prelude = replace_comments(prelude, separator);
            let rule = prelude.trim().strip_prefix('@').map(|rule| {
                let end = rule.find(|c: char| !c.is_ascii_alphanumeric() && c != '-');
                rule.split_at(end.unwrap_or(rule.len()))
            });
            match (end, rule) {
                (Some(b'}'), _) => {
                    open_media.pop();
                }
                (Some(b'{'), Some((name, condition))) => {
                    let inner = match &*name.to_ascii_lowercase() {
                        "media" => Media::parse(condition),
                        "container" | "document" | "-moz-document" | "starting-style"
                        | "supports" => Media::Unknown,
                        "layer" => Media::InLayer,
                        "scope" => return Ok(None),
                        _ => Media::Never,
                    };
                    match (inner, media) {
                        (Media::Never, _) => cursor.skip_block(),
                        (Media::Applies, _) | (_, Media::InLayer) => open_media.push(media),
                        (Media::Unknown | Media::InLayer, _) => open_media.push(inner),
                    }
                }
                (Some(b'{'), None) => {
                    let mut declared = Declared::default();
                    if declared.read_block(&mut cursor, work)? == Content::HasNestedRule {
                        return Ok(None);
                    }
                    if !declared.is_empty() {
                        sheet.add(&prelude, declared, media, work)?;
                    }
                }
                (_, Some((name, _))) if name.eq_ignore_ascii_case("import") => return Ok(None),
                (_, Some((name, value)))
                    if name.eq_ignore_ascii_case("namespace")
                        && sets_other_default_namespace(value) =>
                {
                    return Ok(None);
                }
                _ => {}
            }
        }
        Ok(Some(sheet))
    }

    fn add(
        &mut self,
        prelude: &str,
        declared: Declared,
        media: Media,
        work: &mut Work<'_>,
    ) -> Result<(), Stop> {
        let mut cursor = Cursor::new(prelude);
        let mut selectors = Vec::new();
        let place = if media == Media::InLayer {
            Place::Layer
        } else {
            Place::Sheet
        };
        // A program ignores the rule when it does not know one selector, for
        // example a name of a vendor.
        let mut is_known = media == Media::Applies && !prelude.contains(":-");
        loop {
            let (text, end) = cursor.until_top_level(b",");
            work.take(STEPS_OF_SELECTOR + STEPS_OF_BYTE_OF_SELECTOR * text.len())?;
            let Some(parsed) = parse_selector(text, work)? else {
                return Ok(());
            };
            is_known &= parsed.tests_are_complete;
            if !parsed.never_matches_text {
                selectors.push(parsed.selector);
            }
            if end.is_none() {
                break;
            }
        }
        for mut selector in selectors {
            (selector.declared, selector.place) = (self.declared.len(), place);
            let index = self.selectors.len();
            let tests = selector
                .parts_upward
                .first()
                .map_or(&[][..], |part| &part.tests);
            let key = tests.iter().max_by_key(|test| test.specificity());
            let list = match key {
                Some(Test::Id(id)) => self.by_id.entry(id.clone()).or_default(),
                Some(Test::Class(class)) => self.by_class.entry(class.clone()).or_default(),
                Some(Test::Name(name)) => self.by_name.entry(name.clone()).or_default(),
                Some(Test::Root) => self.by_name.entry(ROOT_ELEMENT.into()).or_default(),
                None => &mut self.others,
            };
            list.push(index);
            self.selectors.push(selector);
        }
        self.declared.push(if is_known {
            declared
        } else {
            declared.into_unknown()
        });
        Ok(())
    }

    /// Adds the values of each rule that matches the last element of `path`.
    pub(super) fn apply(
        &self,
        sheet_index: usize,
        path: &[Node<'_>],
        matched: &mut Matched,
        work: &mut Work<'_>,
    ) -> Result<(), Stop> {
        let Some(element) = path.last() else {
            return Ok(());
        };
        work.take(STEPS_OF_ELEMENT + element.size())?;
        let name = self.by_name.get(element.name);
        let id = element.id.and_then(|id| self.by_id.get(id));
        let classes = element
            .classes
            .split_whitespace()
            .filter_map(|class| self.by_class.get(class));
        let lists = name.into_iter().chain(id).chain([&self.others]);
        for index in lists.chain(classes).flatten() {
            if let Some(selector) = self.selectors.get(*index)
                && selector.matches(path, work)?
                && let Some(declared) = self.declared.get(selector.declared)
            {
                work.take(STEPS_OF_MATCH)?;
                matched.add(
                    *declared,
                    selector.place,
                    selector.specificity,
                    (sheet_index, *index),
                );
            }
        }
        Ok(())
    }
}

impl Selector {
    fn matches(&self, path: &[Node<'_>], work: &mut Work<'_>) -> Result<bool, Stop> {
        let mut test = |part: &Part, element: &Node<'_>| {
            let steps_of_test = STEPS_OF_TEST + element.classes.len() + element.size() / 16;
            work.take(STEPS_OF_TEST + steps_of_test * part.tests.len())?;
            Ok::<_, Stop>(part.tests.iter().all(|test| test.matches(element)))
        };
        let (Some((element, ancestors)), Some((first, parts))) =
            (path.split_last(), self.parts_upward.split_first())
        else {
            return Ok(false);
        };
        if !test(first, element)? {
            return Ok(false);
        }
        let mut combinator = first.combinator_above;
        let mut rest = parts.iter();
        let mut ancestors = ancestors.iter().rev();
        // Each earlier descendant part has its nearest match, so only the last
        // one can try a higher ancestor.
        let mut retry = None;
        while let Some(part) = rest.clone().next() {
            if combinator == Combinator::Descendant {
                retry = Some((rest.clone(), ancestors.clone()));
            }
            let Some(element) = ancestors.next() else {
                return Ok(false);
            };
            if test(part, element)? {
                combinator = part.combinator_above;
                rest.next();
            } else {
                let Some((parts, mut higher)) = retry.take() else {
                    return Ok(false);
                };
                higher.next();
                (rest, ancestors) = (parts, higher);
                combinator = Combinator::Descendant;
            }
        }
        Ok(true)
    }
}

impl Test {
    fn matches(&self, element: &Node<'_>) -> bool {
        match self {
            Self::Name(name) => element.name == name,
            Self::Root => element.name == ROOT_ELEMENT,
            Self::Id(id) => element.id == Some(id),
            Self::Class(class) => has_word(element.classes, class),
        }
    }

    fn specificity(&self) -> Specificity {
        match self {
            Self::Name(_) => Specificity::NAME,
            Self::Class(_) | Self::Root => Specificity::CLASS,
            Self::Id(_) => Specificity::ID,
        }
    }
}

struct Parsed {
    selector: Selector,
    tests_are_complete: bool,
    never_matches_text: bool,
}

fn sets_other_default_namespace(text: &str) -> bool {
    let text = text.trim_start();
    let has_prefix =
        !text.starts_with(['"', '\'']) && !text.to_ascii_lowercase().starts_with("url(");
    !has_prefix
        && text
            .split(['"', '\'', '(', ')'])
            .all(|part| part.trim() != XHTML)
}

fn split_namespace_prefix(text: &str) -> Option<(&str, &str)> {
    let (prefix, rest) = if let Some(rest) = text.strip_prefix('*') {
        ("*", rest)
    } else {
        split_name(text)
    };
    let name = rest.strip_prefix('|')?;
    let is_name = name.starts_with('*') || !split_name(name).0.is_empty();
    is_name.then_some((prefix, name))
}

fn parse_selector(text: &str, work: &mut Work<'_>) -> Result<Option<Parsed>, Stop> {
    let mut parts = vec![Part::default()];
    let mut specificity = Specificity::NONE;
    let mut tests_are_complete = true;
    let mut never_matches_text = false;
    let mut is_empty = true;
    let mut rest = text.trim();
    loop {
        work.step_without_limit()?;
        if is_empty && let Some((prefix, name)) = split_namespace_prefix(rest) {
            // The prefix can be for another namespace than that of the element.
            tests_are_complete &= prefix == "*";
            rest = name;
        }
        let Some(first) = rest.chars().next() else {
            break;
        };
        let after = str_from(rest, first.len_utf8());
        let (name, after_name) = split_name(after);
        let is_name = !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit());
        let mut test = None;
        match first {
            '#' | '.' if !is_name => return Ok(None),
            '#' => (test, rest) = (Some(Test::Id(name.into())), after_name),
            '.' => (test, rest) = (Some(Test::Class(name.into())), after_name),
            '*' if is_empty => rest = after,
            '[' => {
                let mut cursor = Cursor::new(after);
                cursor.until_top_level(b"]");
                rest = str_from(after, cursor.at);
                specificity.add(Specificity::CLASS);
                tests_are_complete = false;
            }
            ':' => {
                let name = name.to_ascii_lowercase();
                rest = after_name;
                if name == "root" {
                    test = Some(Test::Root);
                } else if has_word(INTERACTIVE_STATES, &name) {
                    never_matches_text = true;
                } else if let Some(part) = rest_after_pseudo_element(after) {
                    never_matches_text = true;
                    tests_are_complete &= part.is_empty();
                    rest = "";
                } else {
                    specificity.add(Specificity::CLASS);
                    tests_are_complete = false;
                }
                if let Some(arguments) = rest.strip_prefix('(') {
                    let mut cursor = Cursor::new(arguments);
                    cursor.until_top_level(b")");
                    rest = str_from(arguments, cursor.at);
                    // An argument can bring a higher specificity.
                    specificity = Specificity::MAX;
                    tests_are_complete = false;
                }
            }
            '>' | '+' | '~' | ' ' | '\t' | '\r' | '\n' | '\x0c' => {
                let end = rest.trim_start();
                let combinator = end.chars().next().filter(|c| matches!(c, '>' | '+' | '~'));
                rest = combinator
                    .and_then(|combinator| end.strip_prefix(combinator))
                    .unwrap_or(end)
                    .trim_start();
                if is_empty || rest.is_empty() {
                    return Ok(None);
                }
                if matches!(combinator, Some('+' | '~')) {
                    // The parts before `+` or `~` are for a sibling, and the
                    // path holds only ancestors.
                    parts.clear();
                    tests_are_complete = false;
                }
                parts.push(Part {
                    tests: Vec::new(),
                    combinator_above: match combinator {
                        Some('>') => Combinator::Child,
                        _ => Combinator::Descendant,
                    },
                });
                is_empty = true;
                continue;
            }
            _ => {
                let (name, end) = split_name(rest);
                if !is_empty || name.is_empty() || first.is_ascii_digit() {
                    return Ok(None);
                }
                (test, rest) = (Some(Test::Name(name.into())), end);
            }
        }
        is_empty = false;
        if let Some(test) = test {
            specificity.add(test.specificity());
            let has_escape = match &test {
                Test::Name(name) | Test::Id(name) | Test::Class(name) => name.contains('\\'),
                Test::Root => false,
            };
            if has_escape {
                tests_are_complete = false;
            } else if let Some(part) = parts.last_mut() {
                if part.tests.is_empty() {
                    part.tests = vec![test];
                } else {
                    part.tests.push(test);
                }
            }
        }
    }
    if is_empty {
        return Ok(None);
    }
    parts.reverse();
    let selector = Selector {
        parts_upward: parts,
        place: Place::Sheet,
        specificity,
        declared: 0,
    };
    Ok(Some(Parsed {
        selector,
        tests_are_complete,
        never_matches_text,
    }))
}

fn rest_after_pseudo_element(after_colon: &str) -> Option<&str> {
    let (name, rest) = split_name(after_colon.strip_prefix(':').unwrap_or(after_colon));
    has_word(PSEUDO_ELEMENTS, &name.to_ascii_lowercase()).then_some(rest)
}

fn take<T>(best: &mut Option<(Rank, T)>, value: Option<(bool, T)>, rank: Rank) {
    if let Some((important, value)) = value {
        let place = match rank.place {
            Place::Layer if !important => Place::Sheet,
            place => place,
        };
        let rank = Rank {
            important,
            place,
            ..rank
        };
        if best.as_ref().is_none_or(|(other, _)| *other < rank) {
            *best = Some((rank, value));
        }
    }
}

impl Matched {
    fn add(
        &mut self,
        declared: Declared,
        place: Place,
        specificity: Specificity,
        (sheet, selector): (usize, usize),
    ) {
        let rank = Rank {
            important: false,
            place,
            specificity,
            sheet,
            selector,
        };
        take(&mut self.ink, declared.ink, rank);
        take(&mut self.ground, declared.ground, rank);
        take(&mut self.has_image, declared.has_image, rank);
        take(&mut self.size, declared.size, rank);
        take(&mut self.is_bold, declared.is_bold, rank);
        self.is_unmeasurable |= declared.is_unmeasurable;
    }

    pub(super) fn add_attribute(&mut self, style: &str, work: &mut Work<'_>) -> Result<(), Stop> {
        self.add(
            Declared::of_attribute(style, work)?,
            Place::Attribute,
            Specificity::NONE,
            (0, 0),
        );
        Ok(())
    }

    pub(super) fn style(self, parent: Style, default: Style, root_pixels: Option<f64>) -> Style {
        let ink = match self.ink {
            None => default.ink,
            Some((_, Ink::OfParent)) => parent.ink,
            Some((_, Ink::Is(CssColor::Is(color)))) => Some(color),
            Some((_, Ink::Is(CssColor::Unknown))) => None,
        };
        let ground = match self.ground {
            None => default.ground,
            Some((_, CssColor::Is(color))) if color.alpha >= 1.0 => Some(color),
            Some((_, CssColor::Is(color))) => parent.ground.map(|below| color.over_opaque(below)),
            Some((_, CssColor::Unknown)) => None,
        };
        let has_image = self.has_image.is_some_and(|(_, has_image)| has_image);
        let pixels = match self.size {
            None => default.pixels,
            Some((_, Size::OfParent(count))) => parent.pixels.map(|pixels| pixels * count),
            Some((_, Size::OfRoot(count))) => root_pixels.map(|pixels| pixels * count),
            Some((_, Size::Pixels(pixels))) => Some(pixels),
            Some((_, Size::Unknown)) => None,
        };
        Style {
            ink,
            ground: ground.filter(|_| !has_image),
            pixels: pixels.filter(|pixels| pixels.is_finite()),
            is_bold: self.is_bold.map_or(default.is_bold, |(_, is_bold)| is_bold),
            is_unmeasurable: default.is_unmeasurable || self.is_unmeasurable,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use weavon_core::Context;

    use super::*;

    #[test]
    fn one_long_selector_and_one_long_background_stop_at_the_deadline() {
        let mut context = Context::pure();
        context.set_deadline(Some(Instant::now()));
        let selector = parse_selector(&".a".repeat(5000), &mut Work::new(&context, 0));
        assert!(matches!(selector, Err(Stop::Error(_))));
        let background = Background::parse(&"none ".repeat(5000), &mut Work::new(&context, 0));
        assert!(matches!(background, Err(Stop::Error(_))));
    }
}
