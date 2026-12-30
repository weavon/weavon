//! Makes a Word document of the pages of a file that has no styles.
//!
//! A reader of PDF gives each run its full format, because a PDF has nothing else.
//! [`decompile`] moves the formats that the text of a role shares into the style of
//! the role, so a person can change the look in one place.

use std::collections::BTreeMap;

use crate::model::{
    Block, BlockIx, Grid, List, ListDef, ParaProps, Paragraph, Role, RunProps, SceneDoc,
    SceneFitTable, Style, StyleId, StyleKind, StyleSheet, for_each_block, for_each_block_mut,
    for_each_inline_mut, for_each_inline_of,
};
use crate::units::HeadingLevel;

/// Fills a scene with the measured values of its source, and gathers the formats of
/// its text in the styles.
///
/// The text of each run, and the format that a reader sees, stay as they are.
pub fn decompile(mut scene: SceneDoc, fit: &SceneFitTable) -> SceneDoc {
    for section in &mut scene.sections {
        if let Some(page) = fit.page_size_twips {
            // A landscape section of a portrait document keeps its own margins.
            if section.props.page.is_landscape() != page.is_landscape() {
                section.props.page = page.turned();
                continue;
            }
            section.props.page = page;
        }
        if let Some(margins) = fit.margins_twips {
            section.props.margins = margins;
        }
    }
    let mut number = 0;
    for section in &mut scene.sections {
        for_each_block_mut(&mut section.blocks, &mut |block| {
            let index = BlockIx(number);
            number += 1;
            match block {
                Block::Paragraph(paragraph) => {
                    if let Some(level) = fit.heading_levels.get(&index) {
                        paragraph.role = Role::Heading(*level);
                        paragraph.style = None;
                    }
                }
                Block::Table(table) => {
                    if let Some(widths) = fit.column_widths_twips.get(&index) {
                        table.grid = Grid::Widths(widths.clone());
                    }
                }
            }
        });
    }
    name_fonts(&mut scene, &fit.font_map);
    fold(&mut scene);
    scene
}

/// Gives each font its name in the document.
fn name_fonts(scene: &mut SceneDoc, map: &BTreeMap<String, String>) {
    let name = |props: &mut RunProps| {
        for font in props.fonts_mut().into_iter().flatten() {
            let plain = without_prefix(font);
            let new = map.get(plain).map_or(plain, String::as_str);
            if new != font {
                *font = new.to_owned();
            }
        }
    };
    name(&mut scene.styles.defaults.run);
    for style in &mut scene.styles.styles {
        name(&mut style.run);
    }
    for level in scene.list_defs.iter_mut().flat_map(|def| &mut def.levels) {
        name(&mut level.run);
    }
    for story in scene.stories_mut() {
        for_each_block_mut(story, &mut |block| {
            if let Block::Paragraph(paragraph) = block {
                for_each_inline_mut(&mut paragraph.content, &mut |inline| {
                    inline
                        .runs_mut()
                        .iter_mut()
                        .for_each(|run| name(&mut run.props));
                });
            }
        });
    }
}

/// The name of a font without the prefix of a subset, for example `Calibri` for
/// `ABCDEF+Calibri`.
fn without_prefix(name: &str) -> &str {
    match name.split_once('+') {
        Some((prefix, rest))
            if prefix.len() == 6 && prefix.bytes().all(|byte| byte.is_ascii_uppercase()) =>
        {
            rest
        }
        _ => name,
    }
}

/// Set the measured fonts before other styles inherit the document defaults.
fn set_body_fonts(sheet: &mut StyleSheet, scene: &SceneDoc) {
    let mut body = Vec::new();
    for section in &scene.sections {
        for_each_block(&section.blocks, &mut |block| {
            if let Block::Paragraph(paragraph) = block
                && paragraph.role == Role::Body
                && paragraph.style.is_none()
            {
                for_each_inline_of(paragraph, &mut |inline| {
                    for run in inline.runs() {
                        let weight = run.text.chars().filter(|c| !c.is_whitespace()).count();
                        body.push((&run.props, weight as u64));
                    }
                });
            }
        });
    }
    for (at, font) in sheet.defaults.run.fonts_mut().into_iter().enumerate() {
        let votes = body
            .iter()
            .map(|(props, weight)| (props.each_font().get(at).and_then(|f| f.as_ref()), *weight));
        if let Some(name) = crate::model::majority(votes) {
            *font = Some(name);
        }
    }
}

/// The format of the text of each paragraph style.
type Looks = BTreeMap<StyleId, (ParaProps, RunProps)>;

/// The formats that the text of a style has, with their numbers of characters.
struct Votes {
    role: Role,
    para: Vec<(ParaProps, u64)>,
    run: Vec<(RunProps, u64)>,
}

/// Moves the format that most text of a style has into the style, and leaves in
/// each paragraph and run only what is different.
fn fold(scene: &mut SceneDoc) {
    let mut old = std::mem::take(&mut scene.styles);
    set_body_fonts(&mut old, scene);
    let levels = Levels {
        lists: scene.lists.clone(),
        defs: scene.list_defs.clone(),
    };
    let before = looks(&old);
    let mut votes: BTreeMap<StyleId, Votes> = BTreeMap::new();
    for story in scene.stories() {
        for_each_block(story, &mut |block| {
            if let Block::Paragraph(paragraph) = block
                && let Some(id) = style_of(&old, paragraph)
                && let Some(look) = before.get(id)
            {
                let votes = votes.entry(id.clone()).or_insert_with(|| Votes {
                    role: paragraph.role,
                    para: Vec::new(),
                    run: Vec::new(),
                });
                levels.count(&old, paragraph, look, votes);
            }
        });
    }
    let new = gather(&old, &before, &votes);
    let after = looks(&new);
    for story in scene.stories_mut() {
        for_each_block_mut(story, &mut |block| {
            if let Block::Paragraph(paragraph) = block
                && let Some(id) = style_of(&old, paragraph)
                && let (Some(was), Some(is)) = (before.get(id), after.get(id))
            {
                let tabs = paragraph.props.tabs.take();
                let mut para = levels.over(&was.0, paragraph);
                para.over(&paragraph.props);
                let base = levels.over(&is.0, paragraph);
                paragraph.props = para.difference(&base, &ParaProps::built_in());
                paragraph.props.tabs = tabs;
                for_each_inline_mut(&mut paragraph.content, &mut |inline| {
                    for text in inline.runs_mut() {
                        let mut run = old.text_look(&was.1, text.style.as_ref());
                        run.over(&text.props);
                        let base = new.text_look(&is.1, text.style.as_ref());
                        text.props = run.difference(&base, &RunProps::built_in());
                    }
                });
            }
        });
    }
    scene.styles = new;
}

fn looks(sheet: &StyleSheet) -> Looks {
    let styles = sheet.styles.iter();
    let styles = styles.filter(|style| matches!(style.kind, StyleKind::Paragraph { .. }));
    styles
        .map(|style| (style.id.clone(), sheet.resolve(Some(style))))
        .collect()
}

fn style_of<'a>(sheet: &'a StyleSheet, paragraph: &Paragraph) -> Option<&'a StyleId> {
    let own = sheet.paragraph_style(paragraph.style.as_ref(), paragraph.role);
    let style = own.or_else(|| sheet.default_style(&StyleKind::PARAGRAPH));
    style.map(|style| &style.id)
}

struct Levels {
    lists: Vec<List>,
    defs: Vec<ListDef>,
}

impl Levels {
    /// The format of a style, with the format that a list gives its item.
    fn over(&self, look: &ParaProps, paragraph: &Paragraph) -> ParaProps {
        let level = paragraph.list.and_then(|item| {
            let list = self.lists.get(item.list.0 as usize)?;
            let def = self.defs.get(list.def as usize)?;
            def.levels.get(usize::from(item.level.get()))
        });
        let mut look = look.clone();
        if let Some(level) = level {
            look.over(&level.para);
        }
        look
    }

    /// Adds the format of a paragraph and of its runs to the votes of its style.
    fn count(
        &self,
        sheet: &StyleSheet,
        paragraph: &Paragraph,
        (para, run): &(ParaProps, RunProps),
        votes: &mut Votes,
    ) {
        let mut sum = 0_u64;
        for_each_inline_of(paragraph, &mut |inline| {
            for text in inline.runs() {
                let characters = text.text.chars().filter(|c| !c.is_whitespace()).count();
                let weight = u64::try_from(characters).unwrap_or(u64::MAX);
                if weight > 0 {
                    let mut props = sheet.text_look(run, text.style.as_ref());
                    props.over(&text.props);
                    votes.run.push((props, weight));
                    sum = sum.saturating_add(weight);
                }
            }
        });
        if sum > 0 {
            let mut props = self.over(para, paragraph);
            props.over(&paragraph.props);
            if paragraph.list.is_some() {
                // The indent of an item belongs to its list.
                props.indent_start = None;
                props.indent_end = None;
                props.indent_first = None;
            }
            votes.para.push((props, sum));
        }
    }
}

/// The styles with the format of their text.
fn gather(old: &StyleSheet, before: &Looks, votes: &BTreeMap<StyleId, Votes>) -> StyleSheet {
    let mut looks = before.clone();
    for (id, votes) in votes {
        if let Some((para, run)) = looks.get_mut(id) {
            let mut own_para = ParaProps::majority(&votes.para);
            let mut own_run = RunProps::majority(&votes.run);
            let is_heading = matches!(
                votes.role,
                Role::Heading(_) | Role::Title | Role::Subtitle | Role::Caption
            );
            if !is_heading {
                let content = own_run.content();
                own_run = own_run.look();
                own_run.right_to_left = content.right_to_left;
                own_run.language = content.language;
                own_run.language_east_asia = content.language_east_asia;
                own_run.language_complex = content.language_complex;
                own_para.page_break_before = None;
            }
            para.over(&own_para);
            run.over(&own_run);
        }
    }

    let mut new = old.clone();
    let body = old.roles.get(&Role::Body);
    if let Some((_, text)) = body.and_then(|body| looks.get(body)) {
        let defaults = &mut new.defaults.run;
        defaults.over(&RunProps {
            size: text.size,
            size_complex: text.size_complex,
            language: text.language.clone(),
            language_east_asia: text.language_east_asia.clone(),
            language_complex: text.language_complex.clone(),
            ..RunProps::default()
        });
        for (font, own) in defaults.fonts_mut().into_iter().zip(text.each_font()) {
            if own.is_some() {
                font.clone_from(own);
            }
        }
    }
    forget_fonts(&mut new, old, votes);

    // A style comes after the style that it is based on.
    let mut order: Vec<(usize, StyleId)> = old
        .styles
        .iter()
        .filter(|style| looks.contains_key(&style.id))
        .map(|style| (old.chain(style).len(), style.id.clone()))
        .collect();
    order.sort();
    for (_, id) in order {
        let is_used = votes.contains_key(&id) || is_parent(old, votes, &id);
        let Some((para, run)) = looks.get(&id).filter(|_| is_used) else {
            continue;
        };
        let parent = new.get(&id).and_then(|style| new.parent(style));
        let (base_para, base_run) = match parent {
            Some(parent) => new.resolve(Some(parent)),
            None => (new.defaults.para.clone(), new.defaults.run.clone()),
        };
        let para = para.difference(&base_para, &ParaProps::built_in());
        let run = run.difference(&base_run, &RunProps::built_in());
        if let Some(style) = new.get_mut(&id) {
            style.para = para;
            style.run = run;
        }
    }
    new
}

/// Whether a style in use is based on the style `id`.
fn is_parent(sheet: &StyleSheet, votes: &BTreeMap<StyleId, Votes>, id: &StyleId) -> bool {
    let used = votes.keys().filter_map(|used| sheet.get(used));
    used.flat_map(|style| sheet.chain(style))
        .any(|style| style.id == *id)
}

/// Removes the fonts of the text and the headings from the styles that no text
/// uses, so that they take the font of the text.
fn forget_fonts(sheet: &mut StyleSheet, old: &StyleSheet, votes: &BTreeMap<StyleId, Votes>) {
    let looks = [Role::Body, Role::Title, Role::Heading(HeadingLevel::MIN)];
    let looks = looks.map(|role| old.look(role).1);
    let fonts: Vec<&str> = looks.iter().flat_map(RunProps::fonts).collect();
    let is_unused = |style: &&mut Style| !votes.contains_key(&style.id);
    for style in sheet.styles.iter_mut().filter(is_unused) {
        for font in style.run.fonts_mut() {
            if font.as_deref().is_some_and(|font| fonts.contains(&font)) {
                *font = None;
            }
        }
    }
}
