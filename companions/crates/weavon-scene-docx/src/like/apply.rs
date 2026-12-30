//! Gives the look of a reference document to a document.

use std::collections::BTreeMap;

use super::import::Import;
use super::tables::TABLE_HEADING;
use super::{StyleProfile, facts};
use crate::model::{
    Block, DocSettings, FontFace, Grid, HeaderSet, Inline, List, ListDef, ListIx, ListRef, Margins,
    Media, MediaIx, NumberFormat, Paragraph, Role, RowHeight, Run, SceneDoc, Section, SectionProps,
    StyleKind, StyleSheet, Table, font_face, for_each_block_mut, for_each_inline_mut,
};
use crate::units::{Emu, ListLevel, SignedTwips, Twips};

/// The EMU of a twip.
const EMU: u32 = 635;

impl StyleProfile {
    /// Gives the look of the reference to `scene`.
    ///
    /// The styles, the page, the tables and the lists take the look of the
    /// reference. The text keeps what its format says about the words: bold,
    /// italic, highlights, languages. The headers and footers of the reference
    /// replace those of the document. When the reference has none, the document
    /// keeps its own. The document also keeps its layout rules and the first
    /// numbers of its lists.
    ///
    /// A second call with the same profile changes nothing.
    pub fn apply(&self, scene: &mut SceneDoc) {
        let old = std::mem::take(&mut scene.styles);
        let has_headers = self.has_headers();
        if has_headers {
            for section in &mut scene.sections {
                section.props.headers = HeaderSet::default();
                section.props.footers = HeaderSet::default();
            }
        }
        for blocks in scene.stories_mut() {
            facts::state(&old, blocks, &old.defaults.run);
        }
        let mut import = Import::new(&old, &self.styles);
        import.complete(&self.lists, &self.list_defs);
        let lists = std::mem::take(&mut scene.lists);
        let list_defs = std::mem::take(&mut scene.list_defs);
        let media = std::mem::take(&mut scene.media);
        let mut look = Restyle {
            profile: self,
            old: &old,
            import,
            lists: Lists::new(&lists, &list_defs),
            media: &media,
            images: BTreeMap::new(),
            new_lists: (Vec::new(), Vec::new()),
            new_media: Vec::new(),
            item: None,
            widths: [Twips::MAX; 2],
        };

        let is_landscape = |section: &Section| section.props.page.is_landscape();
        let main = scene.sections.first().is_some_and(is_landscape);
        let mut first_widths = None;
        for section in &mut scene.sections {
            let before = section.props.text_width();
            let is_turned = is_landscape(section) != main;
            self.page(&mut section.props, is_turned);
            look.widths = [before, section.props.text_width()];
            first_widths.get_or_insert(look.widths);
            look.story(&mut section.blocks);
            for set in [&mut section.props.headers, &mut section.props.footers] {
                for blocks in set.each_mut().into_iter().flatten() {
                    look.story(blocks);
                }
            }
        }
        look.widths = first_widths.unwrap_or(look.widths);
        let notes = scene.notes.iter_mut().map(|note| &mut note.blocks);
        let comments = scene.comments.iter_mut().map(|comment| &mut comment.blocks);
        for blocks in notes.chain(comments) {
            look.story(blocks);
        }
        look.finish(scene);

        add_faces(&mut scene.fonts, &scene.styles);
        scene.theme.clone_from(&self.theme);
        let old = scene.settings.clone();
        scene.settings = DocSettings {
            layout_rules: old.layout_rules,
            ..self.settings.clone()
        };
        if has_headers {
            self.add_headers(scene);
        } else {
            scene.settings.even_and_odd_headers = old.even_and_odd_headers;
        }
    }

    /// Gives a section the page of the reference. A section that is turned against
    /// the first one stays turned.
    fn page(&self, props: &mut SectionProps, is_turned: bool) {
        let look = &self.section;
        let margins = look.margins;
        if is_turned {
            props.page = look.page.turned();
            props.margins = Margins {
                top: SignedTwips::new(margins.left.get().cast_signed()),
                right: Twips::new(margins.top.get().unsigned_abs()),
                bottom: SignedTwips::new(margins.right.get().cast_signed()),
                left: Twips::new(margins.bottom.get().unsigned_abs()),
                ..margins
            };
        } else {
            props.page = look.page;
            props.margins = margins;
        }
        props.columns.clone_from(&look.columns);
        props.vertical_align = look.vertical_align;
        props.grid = look.grid;
        props.page_numbers.format = look.page_numbers.format;
    }

    /// Adds the headers and the footers to the first section. The other sections
    /// take them from it.
    fn add_headers(&self, scene: &mut SceneDoc) {
        if scene.sections.is_empty() {
            let mut section = Section::default();
            self.page(&mut section.props, false);
            scene.sections.push(section);
        }
        let Some((first, others)) = scene.sections.split_first_mut() else {
            return;
        };
        for section in others {
            section.props.title_page = false;
        }
        let props = &mut first.props;
        props.title_page = self.section.title_page;
        props.headers.clone_from(&self.section.headers);
        props.footers.clone_from(&self.section.footers);
        let offset = u32::try_from(scene.media.len()).unwrap_or(u32::MAX);
        for set in [&mut props.headers, &mut props.footers] {
            for blocks in set.each_mut().into_iter().flatten() {
                for_each_block_mut(blocks, &mut |block| {
                    let Block::Paragraph(paragraph) = block else {
                        return;
                    };
                    paragraph.style = scene
                        .styles
                        .paragraph_style(paragraph.style.as_ref(), paragraph.role)
                        .filter(|style| !style.default)
                        .map(|style| style.id.clone());
                    for_each_inline_mut(&mut paragraph.content, &mut |inline| {
                        if let Inline::Picture(picture) = inline {
                            picture.media.0 = picture.media.0.saturating_add(offset);
                        }
                    });
                });
            }
        }
        scene.media.extend(self.media.iter().cloned());
    }

    /// Gives a list the marks and the indents of the reference.
    fn list(&self, def: &ListDef) -> ListDef {
        let mut def = def.clone();
        for (at, level) in ListLevel::all().zip(&mut def.levels) {
            let is_bullet = level.format == NumberFormat::Bullet;
            let like = if is_bullet {
                &self.bullets
            } else {
                &self.numbers
            };
            let like = like
                .as_ref()
                .and_then(|like| like.levels.get(usize::from(at.get())))
                .filter(|like| (like.format == NumberFormat::Bullet) == is_bullet);
            let Some(like) = like else {
                continue;
            };
            level.para.clone_from(&like.para);
            level.run.clone_from(&like.run);
            level.suffix = like.suffix;
            // A person who wrote `(a)` can refer to it. `1.` is what each program
            // writes for a list with no format of its own.
            let own = format!("%{}", at.get() + 1);
            let is_usual =
                level.format == NumberFormat::Decimal && level.text.strip_suffix('.') == Some(&own);
            // The number of an outer list is not in this list.
            let is_alone = like.text.matches('%').count() == 1 && like.text.contains(&own);
            if is_bullet || (is_usual && is_alone) {
                level.text.clone_from(&like.text);
                level.format = like.format;
            }
        }
        def
    }
}

/// Adds the alternatives of the fonts of Office that the styles use.
fn add_faces(faces: &mut Vec<FontFace>, sheet: &StyleSheet) {
    let styles = sheet.styles.iter().flat_map(|style| style.run.fonts());
    for name in sheet.defaults.run.fonts().chain(styles) {
        let face = font_face(name);
        if face.alternative.is_some() && faces.iter().all(|face| face.name != name) {
            faces.push(face);
        }
    }
}

/// Some lists, with the new index of each one that the document still uses.
struct Lists<'a> {
    lists: &'a [List],
    defs: &'a [ListDef],
    known: BTreeMap<ListIx, ListIx>,
    known_defs: BTreeMap<u32, u32>,
}

impl<'a> Lists<'a> {
    const fn new(lists: &'a [List], defs: &'a [ListDef]) -> Self {
        Self {
            lists,
            defs,
            known: BTreeMap::new(),
            known_defs: BTreeMap::new(),
        }
    }

    /// Adds a list and its definition to `out` when they are not there.
    fn keep(
        &mut self,
        item: ListRef,
        (lists, defs): &mut (Vec<List>, Vec<ListDef>),
        change: impl FnOnce(&ListDef) -> ListDef,
    ) -> Option<ListRef> {
        if let Some(list) = self.known.get(&item.list) {
            return Some(ListRef {
                list: *list,
                ..item
            });
        }
        let old = self.lists.get(item.list.0 as usize)?;
        let def = match self.known_defs.get(&old.def) {
            Some(def) => *def,
            None => {
                let def = u32::try_from(defs.len()).ok()?;
                defs.push(change(self.defs.get(old.def as usize)?));
                self.known_defs.insert(old.def, def);
                def
            }
        };
        let list = ListIx(u32::try_from(lists.len()).ok()?);
        lists.push(List {
            def,
            starts: old.starts.clone(),
        });
        self.known.insert(item.list, list);
        Some(ListRef { list, ..item })
    }

    fn indent(&self, item: ListRef) -> Option<SignedTwips> {
        let list = self.lists.get(item.list.0 as usize)?;
        indent(self.defs.get(list.def as usize)?, item.level)
    }
}

fn indent(def: &ListDef, level: ListLevel) -> Option<SignedTwips> {
    def.levels.get(usize::from(level.get()))?.para.indent_start
}

/// Gives the text of a document its new look.
struct Restyle<'a> {
    profile: &'a StyleProfile,
    old: &'a StyleSheet,
    import: Import<'a>,
    lists: Lists<'a>,
    media: &'a [Media],
    /// The new index of each image that the document still uses.
    images: BTreeMap<MediaIx, MediaIx>,
    new_lists: (Vec<List>, Vec<ListDef>),
    new_media: Vec<Media>,
    /// The indent of the last list item, before and after.
    item: Option<[SignedTwips; 2]>,
    /// The width of the text, before and after.
    widths: [Twips; 2],
}

impl Restyle<'_> {
    fn story(&mut self, blocks: &mut [Block]) {
        self.item = None;
        for_each_block_mut(blocks, &mut |block| match block {
            Block::Paragraph(paragraph) => self.paragraph(paragraph),
            Block::Table(table) => self.table(table),
        });
        // The cells have their new styles now.
        for_each_block_mut(blocks, &mut |block| {
            if let Block::Table(table) = block {
                self.header_rows(table);
            }
        });
    }

    fn paragraph(&mut self, paragraph: &mut Paragraph) {
        let old = std::mem::take(&mut paragraph.props);
        let mut props = old.content();
        paragraph.style = paragraph.style.take().and_then(|id| {
            let name = self.old.get(&id).map(|style| style.name.as_str());
            // This style is for the tables of the look before this one.
            let is_heading = name == Some(TABLE_HEADING);
            self.import.style(&id).filter(|_| !is_heading)
        });

        let sheet = &self.import.sheet;
        let is_numbered = |style| sheet.list_of(style).is_some();
        if matches!(paragraph.role, Role::Heading(_))
            && sheet.role(paragraph.role).is_some_and(is_numbered)
        {
            paragraph.list = None;
        }
        if let Some(item) = paragraph.list {
            let profile = self.profile;
            let before = self.lists.indent(item);
            let new = self
                .lists
                .keep(item, &mut self.new_lists, |def| profile.list(def));
            paragraph.list = new;
            let (lists, defs) = &self.new_lists;
            let after = new.and_then(|item| {
                let list = lists.get(item.list.0 as usize)?;
                indent(defs.get(list.def as usize)?, item.level)
            });
            self.item = before.zip(after).map(|(before, after)| [before, after]);
        } else {
            // A paragraph with the indent of the item above belongs to the item.
            let moved = self
                .item
                .filter(|[before, _]| old.indent_start == Some(*before));
            self.item = moved;
            props.indent_start = match moved {
                Some([_, after]) => Some(after),
                None if paragraph.role == Role::ListItem => old.indent_start,
                None => None,
            };
        }

        let mut has_tab = false;
        let is_code = paragraph.role == Role::Code;
        for_each_inline_mut(&mut paragraph.content, &mut |inline| {
            for run in inline.runs_mut() {
                has_tab |= run.text.contains('\t');
                self.run(run, is_code);
            }
            if let Inline::Picture(picture) = inline {
                picture.media = self.image(picture.media);
                let limit = self.widths[1].get().saturating_mul(EMU);
                let width = picture.width.get();
                if width > limit {
                    let height = u64::from(picture.height.get()) * u64::from(limit);
                    let height = height / u64::from(width);
                    picture.width = Emu::new(limit);
                    picture.height = Emu::new(u32::try_from(height).unwrap_or(u32::MAX));
                }
            }
        });
        // A tab in the text needs the stops that it goes to.
        props.tabs = old.tabs.filter(|_| has_tab);
        paragraph.props = props;
    }

    fn run(&mut self, run: &mut Run, is_code: bool) {
        let old = std::mem::take(&mut run.props);
        let mut props = old.content();
        for (new, font) in props.fonts_mut().into_iter().zip(old.each_font()) {
            *new = font.clone().filter(|font| is_content_font(font));
        }
        if is_code {
            // The colours of code show its syntax.
            props.color = old.color;
            props.shading = old.shading;
        }
        run.props = props;
        run.style = run.style.take().and_then(|id| self.import.style(&id));
    }

    /// The new index of an image.
    fn image(&mut self, old: MediaIx) -> MediaIx {
        if let Some(new) = self.images.get(&old) {
            return *new;
        }
        let Some(media) = self.media.get(old.0 as usize) else {
            return MediaIx(u32::MAX);
        };
        let new = MediaIx(u32::try_from(self.new_media.len()).unwrap_or(u32::MAX));
        self.new_media.push(media.clone());
        self.images.insert(old, new);
        new
    }

    fn table(&mut self, table: &mut Table) {
        table.style = None;
        table.props = crate::model::TableProps::default();
        let [before, after] = self.widths;
        if let Grid::Widths(widths) = &mut table.grid
            && before != after
        {
            for width in widths {
                let scaled = u64::from(width.get()) * u64::from(after.get());
                let scaled = scaled / u64::from(before.get().max(1));
                *width = Twips::new(u32::try_from(scaled).unwrap_or(u32::MAX));
            }
        }
        for row in &mut table.rows {
            // A line of the new font can be higher than the row.
            if let RowHeight::Exact(height) = row.height {
                row.height = RowHeight::AtLeast(height);
            }
            for cell in &mut row.cells {
                cell.props = crate::model::CellProps::default();
            }
        }
    }

    fn header_rows(&self, table: &mut Table) {
        let Some(style) = &self.profile.table_heading else {
            return;
        };
        let rows = table.rows.iter_mut().filter(|row| row.header);
        for block in rows
            .flat_map(|row| &mut row.cells)
            .flat_map(|cell| &mut cell.blocks)
        {
            if let Block::Paragraph(paragraph) = block
                && matches!(paragraph.role, Role::Body | Role::TableText)
                && paragraph.style.is_none()
            {
                paragraph.style = Some(style.clone());
            }
        }
    }

    /// Gives the document its new styles, lists and images.
    fn finish(self, scene: &mut SceneDoc) {
        let Import {
            mut sheet, copied, ..
        } = self.import;
        let mut own = self.lists;
        let mut new = Lists::new(&self.profile.lists, &self.profile.list_defs);
        let mut lists = self.new_lists;
        for style in &mut sheet.styles {
            if let StyleKind::Paragraph { list } = &mut style.kind
                && let Some(item) = *list
            {
                *list = if copied.contains(&style.id) {
                    own.keep(item, &mut lists, |def| self.profile.list(def))
                } else {
                    new.keep(item, &mut lists, ListDef::clone)
                };
            }
        }
        scene.styles = sheet;
        (scene.lists, scene.list_defs) = lists;
        scene.media = self.new_media;
    }
}

/// Whether the characters of a font mean something else in a different font, or
/// the font marks code.
pub(super) fn is_content_font(name: &str) -> bool {
    const SYMBOLS: [&str; 5] = ["symbol", "wingdings", "webdings", "mt extra", "dingbats"];
    const CODE: [&str; 7] = [
        "mono",
        "courier",
        "consolas",
        "code",
        "cousine",
        "menlo",
        "typewriter",
    ];
    let name = name.to_ascii_lowercase();
    SYMBOLS.iter().chain(&CODE).any(|part| name.contains(part))
}
