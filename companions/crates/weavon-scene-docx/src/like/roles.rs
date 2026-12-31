//! Finds the style of each role of a reference document.
//!
//! Many documents format their text by hand: the styles say one thing and the
//! page shows another. So the direct formats that most of the text of a role has
//! become a part of its style.

use std::collections::{BTreeMap, BTreeSet};

use super::facts;
use super::format::is_plain;
use super::sheet::Lists;
use super::usage::ParagraphUse;
use crate::model::{
    Align, ListRef, Outline, ParaProps, Role, RunProps, Style, StyleId, StyleKind, StyleSheet,
    UnderlineKind, is_built_in, role_names,
};
use crate::units::{Color, HalfPoints, HeadingLevel};

/// The longest text that can be a heading with no heading style, in characters.
const MAX_HEADING: u64 = 120;

/// The roles that the sheet has a style for because of its name.
const NAMED: [Role; 14] = [
    Role::Title,
    Role::Subtitle,
    Role::Author,
    Role::Date,
    Role::Abstract,
    Role::Quote,
    Role::Code,
    Role::Caption,
    Role::ListItem,
    Role::TableText,
    Role::Note,
    Role::Comment,
    Role::Header,
    Role::Footer,
];

#[derive(Debug)]
pub(super) struct Roles<'a> {
    pub(super) sheet: StyleSheet,
    pub(super) lists: &'a Lists,
    /// The styles of the paragraphs of the document.
    pub(super) used: BTreeSet<StyleId>,
}

impl Roles<'_> {
    /// Finds the style of each role of the text that is not in a table.
    pub(super) fn find(&mut self, paragraphs: &[ParagraphUse]) {
        let mut classes = BTreeMap::new();
        for style in &self.sheet.styles {
            classes.insert(style.id.clone(), self.class(style));
        }
        let mut groups: BTreeMap<Role, Vec<&ParagraphUse>> = BTreeMap::new();
        for paragraph in paragraphs.iter().filter(|paragraph| paragraph.weight > 0) {
            let class = classes.get(&paragraph.style).copied().flatten();
            let role = match (paragraph.props.outline, class) {
                (_, None) => continue,
                (Some(Outline::Heading(level)), _) => Role::Heading(level),
                (_, Some(Role::Body)) if paragraph.list.is_some() => Role::ListItem,
                (_, Some(role)) => role,
            };
            groups.entry(role).or_default().push(paragraph);
        }
        let body = groups.remove(&Role::Body).unwrap_or_default();
        let has_headings = groups.keys().any(|role| matches!(role, Role::Heading(_)));
        let (body, headings) = if has_headings {
            (body, Vec::new())
        } else {
            self.by_look(body)
        };
        let items = groups.get(&Role::ListItem).map_or(&[][..], Vec::as_slice);
        self.fold(Role::Body, &without_title_lines(body, items));
        if !self.sheet.roles.contains_key(&Role::Body) {
            let named = self.sheet.named(role_names(Role::Body));
            let style = named.or(self.sheet.default_style(&StyleKind::PARAGRAPH));
            if let Some(id) = style.map(|style| style.id.clone()) {
                self.sheet.roles.insert(Role::Body, id);
            }
        }
        for (role, uses) in headings {
            self.replace(role, &uses);
        }
        for (role, uses) in &groups {
            if !self.sheet.roles.contains_key(role) {
                self.fold(*role, uses);
            }
        }
        for role in HeadingLevel::all().map(Role::Heading).chain(NAMED) {
            if !self.sheet.roles.contains_key(&role)
                && let Some(style) = self.sheet.named(role_names(role))
            {
                let id = style.id.clone();
                self.sheet.roles.insert(role, id);
            }
        }
        self.free_list_role();
    }

    /// The role of the text of a style, or `None` for text that Word makes, for
    /// example a table of contents.
    fn class(&self, style: &Style) -> Option<Role> {
        let StyleKind::Paragraph { .. } = style.kind else {
            return None;
        };
        let is = |role: Role| {
            let mut names = role_names(role).iter();
            names.any(|name| style.name.eq_ignore_ascii_case(name))
        };
        if let Some(role) = NAMED.into_iter().find(|role| is(*role)) {
            return Some(role);
        }
        let name = style.name.to_ascii_lowercase();
        let made = ["toc ", "index ", "table of ", "bibliography"];
        if made.iter().any(|start| name.starts_with(start)) {
            return None;
        }
        if let Some(level) = HeadingLevel::all().find(|level| is(Role::Heading(*level))) {
            return Some(Role::Heading(level));
        }
        if let Some(Outline::Heading(level)) = self.sheet.resolve(Some(style)).0.outline {
            return Some(Role::Heading(level));
        }
        Some(match self.sheet.list_of(style) {
            Some(_) => Role::ListItem,
            None => Role::Body,
        })
    }

    /// Gives `role` the style that most of its text has, with the direct formats
    /// that most of that text has.
    pub(super) fn fold(&mut self, role: Role, uses: &[&ParagraphUse]) {
        let Some(id) = heaviest(uses) else {
            return;
        };
        let uses = uses
            .iter()
            .copied()
            .filter(|paragraph| paragraph.style == id);
        let uses: Vec<&ParagraphUse> = uses.collect();
        let (para, run) = common(role, &uses);
        let Some(style) = self.sheet.get(&id) else {
            return;
        };
        let (base_para, base_run) = self.sheet.resolve(Some(style));
        let (mut look_para, mut look_run) = (base_para.clone(), base_run.clone());
        look_para.over(&para);
        look_run.over(&run);
        let para = look_para.difference(&base_para, &ParaProps::built_in());
        let run = look_run.difference(&base_run, &RunProps::built_in());
        let list = self.numbers(role, &uses);
        if para.is_empty() && run.is_empty() && list.is_none() {
            self.sheet.roles.insert(role, id);
            return;
        }
        let mut others = self.sheet.roles.iter().filter(|(other, _)| **other != role);
        let is_shared = style.default || others.any(|(_, other)| *other == id);
        if is_shared {
            let mut style = self.new_style(role);
            style.based_on = Some(id);
            style.para = para;
            style.run = run;
            style.kind = StyleKind::Paragraph { list };
            self.add(role, style);
        } else if let Some(style) = self.sheet.get_mut(&id) {
            style.para.over(&para);
            style.run.over(&run);
            if list.is_some() {
                style.kind = StyleKind::Paragraph { list };
            }
            self.sheet.roles.insert(role, id);
        }
    }

    /// The list that more than half of the headings of a level are items of.
    fn numbers(&self, role: Role, uses: &[&ParagraphUse]) -> Option<ListRef> {
        let Role::Heading(_) = role else {
            return None;
        };
        let first = uses.iter().find_map(|paragraph| paragraph.list)?;
        let key = |item: ListRef| (self.lists.def(item.list), item.level);
        let same = uses.iter().filter_map(|paragraph| paragraph.list);
        let same = same.filter(|item| key(*item) == key(first)).count();
        (same > uses.len() / 2).then_some(first)
    }

    /// A new style for a role. It takes the place of the style with the usual name
    /// of the role when the document has that style and does not use it.
    fn new_style(&self, role: Role) -> Style {
        let usual = role_names(role).first().copied().unwrap_or("Text");
        let unused = self.sheet.named(&[usual]).filter(|style| {
            let mut others = self.sheet.styles.iter();
            !self.used.contains(&style.id)
                && !self.sheet.roles.values().any(|id| *id == style.id)
                && !others.any(|other| other.based_on.as_ref() == Some(&style.id))
        });
        match unused {
            Some(style) => Style {
                next: style.next.clone(),
                quick: true,
                custom: style.custom,
                ..Style::new(style.id.as_str(), &style.name, StyleKind::PARAGRAPH)
            },
            None => named_style(&self.sheet, usual),
        }
    }

    fn add(&mut self, role: Role, style: Style) {
        self.sheet.roles.insert(role, style.id.clone());
        match self.sheet.get_mut(&style.id) {
            Some(place) => *place = style,
            None => self.sheet.styles.push(style),
        }
    }

    /// Gives `role` a new style with the look of some paragraphs.
    fn replace(&mut self, role: Role, uses: &[&ParagraphUse]) {
        let Some(base) = heaviest(uses) else {
            return;
        };
        let (mut para, run) = common(role, uses);
        if let Role::Heading(level) = role {
            para.keep_next = Some(true);
            para.outline = Some(Outline::Heading(level));
        }
        let mut style = self.new_style(role);
        style.based_on = Some(base);
        style.para = para;
        style.run = run;
        self.add(role, style);
    }

    /// Finds the headings of a document that has no heading style in use: short
    /// text in one format that is larger or heavier than the body.
    fn by_look<'a>(
        &self,
        body: Vec<&'a ParagraphUse>,
    ) -> (Vec<&'a ParagraphUse>, Vec<(Role, Vec<&'a ParagraphUse>)>) {
        let Some(id) = heaviest(&body) else {
            return (body, Vec::new());
        };
        let of_style: Vec<_> = body
            .iter()
            .copied()
            .filter(|use_| use_.style == id)
            .collect();
        let (_, mut plain) = self.sheet.resolve(self.sheet.get(&id));
        plain.over(&common(Role::Body, &of_style).1);
        let plain = Weight::of(&plain);
        let mut rest = Vec::new();
        let mut groups: Vec<(Weight, bool, Vec<&ParagraphUse>)> = Vec::new();
        for paragraph in body {
            let look = self.heading_look(paragraph, &plain);
            match look {
                Some(look) => {
                    let is_first = rest.is_empty();
                    match groups.iter_mut().find(|(other, _, _)| *other == look) {
                        Some((_, _, uses)) => uses.push(paragraph),
                        None => groups.push((look, is_first, vec![paragraph])),
                    }
                }
                None => rest.push(paragraph),
            }
        }
        // One short line in the size of the text is a label, not a level.
        let (mut groups, labels): (Vec<_>, Vec<_>) = groups
            .into_iter()
            .partition(|(look, _, uses)| uses.len() > 1 || look.size > plain.size);
        rest.extend(labels.into_iter().flat_map(|(_, _, uses)| uses));
        if rest.is_empty() {
            // A document with no plain text has no headings.
            return (
                groups.into_iter().flat_map(|(_, _, uses)| uses).collect(),
                Vec::new(),
            );
        }
        groups.sort_by(|(one, _, _), (two, _, _)| two.cmp(one));
        let mut found = Vec::new();
        let mut groups = groups.into_iter().peekable();
        let is_title = |(_, is_first, uses): &(Weight, bool, Vec<_>)| *is_first && uses.len() == 1;
        if let Some((_, _, uses)) = groups.next_if(is_title) {
            found.push((Role::Title, uses));
        }
        let levels = HeadingLevel::all().map(Role::Heading);
        found.extend(levels.zip(groups.map(|(_, _, uses)| uses)));
        (rest, found)
    }

    /// The look of a paragraph, when it can be a heading.
    fn heading_look(&self, paragraph: &ParagraphUse, plain: &Weight) -> Option<Weight> {
        if paragraph.weight > MAX_HEADING || paragraph.is_sentence {
            return None;
        }
        let (_, base) = self.sheet.resolve(self.sheet.get(&paragraph.style));
        let mut looks = paragraph.runs.iter().map(|(props, _)| {
            let mut look = base.clone();
            look.over(props);
            Weight::of(&look)
        });
        let look = looks.next()?;
        (look.stands_out(plain) && looks.all(|other| other == look)).then_some(look)
    }

    /// Gives list items a style with no list of its own. The second paragraph of an
    /// item has the same style, and it must not get a mark.
    fn free_list_role(&mut self) {
        let Some(style) = self.sheet.role(Role::ListItem) else {
            return;
        };
        if self.sheet.list_of(style).is_none() {
            return;
        }
        let (para, run) = self.sheet.resolve(Some(style));
        let body = self.sheet.role(Role::Body);
        let (base_para, base_run) = self.sheet.resolve(body);
        let mut new = self.new_style(Role::ListItem);
        new.based_on = body.map(|style| style.id.clone());
        new.para =
            without_indent(para).difference(&without_indent(base_para), &ParaProps::built_in());
        new.para.outline = None;
        new.run = run.difference(&base_run, &RunProps::built_in());
        self.add(Role::ListItem, new);
    }
}

/// A style with a name that `sheet` does not have. The name is `usual` when it is
/// free.
pub(super) fn named_style(sheet: &StyleSheet, usual: &str) -> Style {
    let is_free = |name: &str| {
        let mut styles = sheet.styles.iter();
        !styles.any(|style| style.name.eq_ignore_ascii_case(name))
    };
    let mut name = usual.to_owned();
    let mut number = 0_u32;
    while !is_free(&name) {
        number = number.saturating_add(1);
        name = format!("{usual} (text {number})");
    }
    let id: String = usual
        .split(' ')
        .flat_map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|first| first.to_ascii_uppercase());
            first.into_iter().chain(letters)
        })
        .collect();
    let mut style = Style::new(sheet.free_id(&id).as_str(), &name, StyleKind::PARAGRAPH);
    style.custom = number > 0 || !is_built_in(usual);
    style.quick = true;
    style
}

/// The body without its centred lines, when the document is mostly a list. Such
/// lines are the title of the list, and they say nothing about body text.
fn without_title_lines<'a>(
    body: Vec<&'a ParagraphUse>,
    items: &[&ParagraphUse],
) -> Vec<&'a ParagraphUse> {
    let weight = |uses: &[&ParagraphUse]| uses.iter().map(|use_| use_.weight).sum::<u64>();
    let is_centered = |use_: &&ParagraphUse| use_.props.align == Some(Align::Center);
    let (lines, rest): (Vec<_>, Vec<_>) = body.iter().copied().partition(is_centered);
    if rest.is_empty() || weight(&lines) >= weight(items) {
        return body;
    }
    rest
}

/// The style that has the most text.
fn heaviest(uses: &[&ParagraphUse]) -> Option<StyleId> {
    let mut weights: BTreeMap<&StyleId, u64> = BTreeMap::new();
    for paragraph in uses {
        *weights.entry(&paragraph.style).or_default() += paragraph.weight;
    }
    let heaviest = weights.into_iter().max_by_key(|(_, weight)| *weight);
    heaviest.map(|(id, _)| id.clone())
}

fn without_indent(para: ParaProps) -> ParaProps {
    ParaProps {
        indent_start: None,
        indent_end: None,
        indent_first: None,
        ..para
    }
}

/// The direct formats that more than half of the text states.
pub(super) fn common(role: Role, uses: &[&ParagraphUse]) -> (ParaProps, RunProps) {
    let para: Vec<_> = uses
        .iter()
        .map(|paragraph| (paragraph.props.clone(), paragraph.weight))
        .collect();
    let run: Vec<_> = uses
        .iter()
        .flat_map(|paragraph| paragraph.runs.clone())
        .collect();
    let mut para = ParaProps::majority(&para);
    let mut run = RunProps::majority(&run);
    facts::clear(&mut para, &mut run);
    match role {
        // Bold is a part of the look of a heading. In a paragraph it says
        // something about the words.
        Role::Heading(_) | Role::Title | Role::Subtitle | Role::Caption => {
            run.hidden = None;
            run.highlight = None;
            run.baseline = None;
        }
        // The indent of an item belongs to its list.
        Role::ListItem => {
            para = without_indent(para.look());
            run = run.look();
        }
        _ => {
            para = para.look();
            run = run.look();
        }
    }
    (para, run)
}

/// How much a line stands out. The order of the fields is the order of the levels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Weight {
    size: HalfPoints,
    bold: bool,
    caps: bool,
    underline: bool,
    colored: bool,
    italic: bool,
    color: Option<Color>,
}

impl Weight {
    fn of(look: &RunProps) -> Self {
        let on = |value| value == Some(true);
        let underline = look.underline.map(|line| line.kind);
        Self {
            size: look.size.unwrap_or(HalfPoints::new(20)),
            bold: on(look.bold),
            caps: on(look.caps) || on(look.small_caps),
            underline: underline.is_some_and(|kind| kind != UnderlineKind::None),
            colored: !is_plain(look.color),
            italic: on(look.italic),
            color: look.color.filter(|_| !is_plain(look.color)),
        }
    }

    /// Whether a line is larger than the text, or has the same size and is heavier.
    /// Colour alone does not make a heading.
    fn stands_out(&self, plain: &Self) -> bool {
        let key = |look: &Self| (look.size, look.bold, look.caps, look.underline);
        key(self) > key(plain)
    }
}
