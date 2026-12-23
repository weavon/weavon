//! Reads the part of CSS that sets the colors and the size of text.
//!
//! The check must not report a text that a reader can see well. So a rule
//! that this module cannot decide, for example a rule for `p:first-child`,
//! makes each color that the rule sets unknown.

use std::borrow::Cow;
use std::collections::HashMap;

use weavon_archive::xml::XmlElement;
use weavon_core::Context;
use weavon_core::shared::{str_from, str_range};

use super::color::{Color, CssColor, number};
use super::has_word;
use crate::CrateResult;

const ROOT_ELEMENT: &str = "html";
const PIXELS_OF_ROOT: f64 = 16.0;

const STEPS_OF_ELEMENT: usize = 16;

/// The work that is left for one book.
pub(super) struct Steps(pub usize);

pub(super) struct OutOfSteps;

impl Steps {
    fn take(&mut self, count: usize) -> Result<(), OutOfSteps> {
        self.0 = self.0.checked_sub(count).ok_or(OutOfSteps)?;
        Ok(())
    }
}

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
    specificity: u32,
    sheet: usize,
    selector: usize,
}

const CLASS: u32 = 1 << 10;
const ID: u32 = 1 << 20;
const MAX_SPECIFICITY: u32 = 1 << 31;
const SPECIFICITY_OF_ATTRIBUTE: u32 = u32::MAX;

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
    Never,
}

enum Test {
    Name(String),
    Id(String),
    Class(String),
    Root,
}

struct Selector {
    parts_upward: Vec<Part>,
    specificity: u32,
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
    fn of_attribute(text: &str) -> Self {
        let mut declared = Self::default();
        let mut cursor = Cursor { text, at: 0 };
        let content = declared.read_block(&mut cursor);
        declared.is_unmeasurable |= content == Content::HasNestedRule || cursor.at < text.len();
        declared
    }

    fn read_block(&mut self, cursor: &mut Cursor<'_>) -> Content {
        let mut content = Content::Declarations;
        loop {
            let (text, end) = cursor.until_top_level(b";{}");
            match end {
                Some(b'{') => {
                    content = Content::HasNestedRule;
                    cursor.skip_block();
                }
                _ => self.declare(&without_comments(text)),
            }
            if matches!(end, None | Some(b'}')) {
                return content;
            }
        }
    }

    fn declare(&mut self, text: &str) {
        let Some((property, value)) = text.split_once(':') else {
            return;
        };
        let value = value.trim().to_ascii_lowercase();
        let (value, important) = match value.rsplit_once('!') {
            Some((value, word)) if word.trim() == "important" => (value.trim_end(), true),
            _ => (value.as_str(), false),
        };
        if value.is_empty() || value.contains('!') {
            return;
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
                if let Some(Background { color, has_image }) = Background::parse(value) {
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
            "display" => self.is_unmeasurable |= value == "none",
            "visibility" => self.is_unmeasurable |= value != "visible",
            "position" => self.is_unmeasurable |= is_one_of("absolute fixed"),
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
    fn parse(value: &str) -> Option<Self> {
        if value == "inherit" {
            return Some(Self {
                color: CssColor::Unknown,
                has_image: true,
            });
        }
        let mut color = None;
        let mut has_image = false;
        let mut cursor = Cursor { text: value, at: 0 };
        loop {
            let (word, end) = cursor.until_top_level(b" \t\r\n\x0c,/");
            let is_function = word.contains('(');
            let is_color = word.starts_with('#')
                || (is_function && (word.starts_with("rgb") || word.starts_with("hsl")))
                || (!is_function
                    && word.starts_with(|c: char| c.is_ascii_alphabetic())
                    && !has_word(WORDS_OF_BACKGROUND, word));
            if is_color {
                let other = color.replace(CssColor::parse(word)?);
                if other.is_some() {
                    return None;
                }
            }
            has_image |= is_function && !is_color;
            if end.is_none() {
                let color = color.or_else(|| CssColor::parse("transparent"))?;
                return Some(Self { color, has_image });
            }
        }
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
        "em" => Size::OfParent(count),
        "%" => Size::OfParent(count / 100.0),
        "rem" => Size::OfRoot(count),
        _ => Size::Unknown,
    })
}

impl Media {
    /// The check measures the light theme on a screen.
    pub(super) fn parse(queries: &str) -> Self {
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
    /// Returns `None` for a sheet with a nested rule or an `@import`, because
    /// the check reads neither of them.
    pub(super) fn parse(css: &str, media: Media, context: &Context) -> CrateResult<Option<Self>> {
        let mut sheet = Self {
            declared: Vec::new(),
            selectors: Vec::new(),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_name: HashMap::new(),
            others: Vec::new(),
        };
        let mut cursor = Cursor { text: css, at: 0 };
        let mut open_media = vec![media];
        let mut count = 0usize;
        while let Some(first) = cursor.next_rule_start() {
            count += 1;
            if count.is_multiple_of(256) {
                context.check_deadline()?;
            }
            let is_inner = open_media.len() > 1;
            let media = open_media.last().copied().unwrap_or(Media::Unknown);
            let (prelude, end) = cursor.until_top_level(match (first, is_inner) {
                (b'@', true) => b";{}",
                (b'@', false) => b";{",
                (_, true) => b"{}",
                (_, false) => b"{",
            });
            let prelude = without_comments(prelude);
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
                        "container" | "document" | "-moz-document" | "layer" | "scope"
                        | "starting-style" | "supports" => Media::Unknown,
                        _ => Media::Never,
                    };
                    match (inner, media) {
                        (Media::Never, _) => cursor.skip_block(),
                        (Media::Applies, _) => open_media.push(media),
                        (Media::Unknown, _) => open_media.push(Media::Unknown),
                    }
                }
                (Some(b'{'), None) => {
                    let mut declared = Declared::default();
                    if declared.read_block(&mut cursor) == Content::HasNestedRule {
                        return Ok(None);
                    }
                    if !declared.is_empty() {
                        sheet.add(&prelude, declared, media);
                    }
                }
                (_, Some((name, _))) if name.eq_ignore_ascii_case("import") => return Ok(None),
                _ => {}
            }
        }
        Ok(Some(sheet))
    }

    fn add(&mut self, prelude: &str, declared: Declared, media: Media) {
        let mut cursor = Cursor {
            text: prelude,
            at: 0,
        };
        let mut selectors = Vec::new();
        // A program ignores the rule when it does not know one selector, for
        // example a name of a vendor.
        let mut is_known = media == Media::Applies && !prelude.contains(":-");
        loop {
            let (text, end) = cursor.until_top_level(b",");
            let Some(parsed) = parse_selector(text) else {
                return;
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
            selector.declared = self.declared.len();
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
    }

    /// Adds the values of each rule that matches the last element of `path`.
    pub(super) fn apply(
        &self,
        sheet_index: usize,
        path: &[&XmlElement],
        matched: &mut Matched,
        steps: &mut Steps,
    ) -> Result<(), OutOfSteps> {
        let Some(element) = path.last() else {
            return Ok(());
        };
        let classes = element.attr_unqualified("class").unwrap_or_default();
        steps.take(STEPS_OF_ELEMENT + classes.len())?;
        let name = self.by_name.get(element.name.local.as_str());
        let id = element.attr_unqualified("id");
        let id = id.and_then(|id| self.by_id.get(id));
        let classes = classes
            .split_whitespace()
            .filter_map(|class| self.by_class.get(class));
        let lists = name.into_iter().chain(id).chain([&self.others]);
        for index in lists.chain(classes).flatten() {
            if let Some(selector) = self.selectors.get(*index)
                && selector.matches(path, steps)?
                && let Some(declared) = self.declared.get(selector.declared)
            {
                matched.add(*declared, selector.specificity, (sheet_index, *index));
            }
        }
        Ok(())
    }
}

impl Selector {
    fn matches(&self, path: &[&XmlElement], steps: &mut Steps) -> Result<bool, OutOfSteps> {
        let mut test = |part: &Part, element: &XmlElement| {
            let classes = element.attr_unqualified("class").unwrap_or_default();
            steps.take(1 + classes.len() * part.tests.len())?;
            Ok(part.tests.iter().all(|test| test.matches(element, classes)))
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
    fn matches(&self, element: &XmlElement, classes: &str) -> bool {
        match self {
            Self::Name(name) => element.name.local.as_str() == name,
            Self::Root => element.name.local.as_str() == ROOT_ELEMENT,
            Self::Id(id) => element.attr_unqualified("id") == Some(id),
            Self::Class(class) => has_word(classes, class),
        }
    }

    fn specificity(&self) -> u32 {
        match self {
            Self::Name(_) => 1,
            Self::Class(_) | Self::Root => CLASS,
            Self::Id(_) => ID,
        }
    }
}

struct Parsed {
    selector: Selector,
    tests_are_complete: bool,
    never_matches_text: bool,
}

fn parse_selector(text: &str) -> Option<Parsed> {
    let mut parts = vec![Part::default()];
    let mut specificity = 0u32;
    let mut tests_are_complete = true;
    let mut never_matches_text = false;
    let mut is_empty = true;
    let mut rest = text.trim();
    while let Some(first) = rest.chars().next() {
        let after = str_from(rest, first.len_utf8());
        let (name, after_name) = split_name(after);
        let is_name = !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit());
        let mut test = None;
        match first {
            '#' | '.' if !is_name => return None,
            '#' => (test, rest) = (Some(Test::Id(name.into())), after_name),
            '.' => (test, rest) = (Some(Test::Class(name.into())), after_name),
            '*' if is_empty => rest = after,
            '|' => {
                // The name before the bar is a namespace.
                if let Some(part) = parts.last_mut() {
                    part.tests.clear();
                }
                (tests_are_complete, rest) = (false, after);
            }
            '[' => {
                let mut cursor = Cursor { text: after, at: 0 };
                cursor.until_top_level(b"]");
                rest = str_from(after, cursor.at);
                specificity = specificity.saturating_add(CLASS);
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
                    specificity = specificity.saturating_add(CLASS);
                    tests_are_complete = false;
                }
                if let Some(arguments) = rest.strip_prefix('(') {
                    let mut cursor = Cursor {
                        text: arguments,
                        at: 0,
                    };
                    cursor.until_top_level(b")");
                    rest = str_from(arguments, cursor.at);
                    // An argument can bring a higher specificity.
                    specificity = specificity.saturating_add(MAX_SPECIFICITY);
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
                    return None;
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
                    return None;
                }
                (test, rest) = (Some(Test::Name(name.into())), end);
            }
        }
        is_empty = false;
        if let Some(test) = test {
            specificity = specificity.saturating_add(test.specificity());
            let has_escape = match &test {
                Test::Name(name) | Test::Id(name) | Test::Class(name) => name.contains('\\'),
                Test::Root => false,
            };
            if has_escape {
                tests_are_complete = false;
            } else if let Some(part) = parts.last_mut() {
                part.tests.push(test);
            }
        }
    }
    if is_empty {
        return None;
    }
    parts.reverse();
    let selector = Selector {
        parts_upward: parts,
        specificity,
        declared: 0,
    };
    Some(Parsed {
        selector,
        tests_are_complete,
        never_matches_text,
    })
}

fn rest_after_pseudo_element(after_colon: &str) -> Option<&str> {
    let (name, rest) = split_name(after_colon.strip_prefix(':').unwrap_or(after_colon));
    has_word(PSEUDO_ELEMENTS, &name.to_ascii_lowercase()).then_some(rest)
}

fn split_name(text: &str) -> (&str, &str) {
    let mut end = 0;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '-' && c != '_' {
            break;
        }
        end = at + c.len_utf8();
        if c == '\\' {
            end = text.len() - chars.as_str().len();
        }
    }
    (str_range(text, 0, end), str_from(text, end))
}

fn take<T>(best: &mut Option<(Rank, T)>, value: Option<(bool, T)>, rank: Rank) {
    if let Some((important, value)) = value {
        let rank = Rank { important, ..rank };
        if best.as_ref().is_none_or(|(other, _)| *other < rank) {
            *best = Some((rank, value));
        }
    }
}

impl Matched {
    fn add(&mut self, declared: Declared, specificity: u32, (sheet, selector): (usize, usize)) {
        let rank = Rank {
            important: false,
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

    pub(super) fn add_attribute(&mut self, style: &str) {
        self.add(
            Declared::of_attribute(style),
            SPECIFICITY_OF_ATTRIBUTE,
            (0, 0),
        );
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
            pixels,
            is_bold: self.is_bold.map_or(default.is_bold, |(_, is_bold)| is_bold),
            is_unmeasurable: default.is_unmeasurable || self.is_unmeasurable,
        }
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    /// Returns the text up to one of the ASCII characters `ends`, and moves
    /// after that character. A character in a string, a comment, parentheses
    /// or square brackets is not an end.
    fn until_top_level(&mut self, ends: &[u8]) -> (&'a str, Option<u8>) {
        let bytes = self.text.as_bytes();
        let start = self.at;
        let mut depth = 0usize;
        while let Some(byte) = bytes.get(self.at).copied() {
            if depth == 0 && ends.contains(&byte) {
                let text = str_range(self.text, start, self.at);
                self.at += 1;
                return (text, Some(byte));
            }
            match byte {
                b'\\' => self.at += 1,
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b'"' | b'\'' => self.skip_string(byte),
                b'/' if bytes.get(self.at + 1) == Some(&b'*') => {
                    self.skip_comment();
                    continue;
                }
                _ => {}
            }
            self.at += 1;
        }
        self.at = bytes.len();
        (str_from(self.text, start), None)
    }

    fn skip_string(&mut self, quote: u8) {
        let bytes = self.text.as_bytes();
        self.at += 1;
        while let Some(byte) = bytes.get(self.at).copied() {
            match byte {
                b'\\' => self.at += 1,
                // CSS ends a string without a closing quote at the line end.
                b'\n' | b'\r' | b'\x0c' => return,
                _ if byte == quote => return,
                _ => {}
            }
            self.at += 1;
        }
    }

    fn skip_comment(&mut self) {
        let end = str_from(self.text, self.at + 2).find("*/");
        self.at = end.map_or(self.text.len(), |end| self.at + end + 4);
    }

    fn next_rule_start(&mut self) -> Option<u8> {
        loop {
            let rest = str_from(self.text, self.at);
            let text = rest.trim_start();
            self.at += rest.len() - text.len();
            if text.starts_with("/*") {
                self.skip_comment();
            } else if let Some(mark) = ["<!--", "-->"].iter().find(|mark| text.starts_with(**mark))
            {
                self.at += mark.len();
            } else {
                return text.bytes().next();
            }
        }
    }

    fn skip_block(&mut self) {
        let mut depth = 1usize;
        while depth > 0 {
            match self.until_top_level(b"{}").1 {
                Some(b'{') => depth += 1,
                Some(_) => depth -= 1,
                None => return,
            }
        }
    }
}

fn without_comments(text: &str) -> Cow<'_, str> {
    let Some((before, mut rest)) = text.split_once("/*") else {
        return Cow::Borrowed(text);
    };
    let mut out = before.to_owned();
    while let Some((_, after)) = rest.split_once("*/") {
        out.push(' ');
        let (before, comment) = after.split_once("/*").unwrap_or((after, ""));
        out.push_str(before);
        rest = comment;
    }
    Cow::Owned(out)
}
