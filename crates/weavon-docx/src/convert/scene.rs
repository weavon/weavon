use weavon_core::shared::IntoText;
mod drawing;
mod list;
mod props;
mod settings;
use settings::{compatibility_mode, doc_settings, field_kind};
mod table;
mod table_style;

use weavon_scene::tree::{PandocCell, Slot, TreePath, table_rows};
use weavon_scene::{
    Attach, BreakKind, DocSettings, Drawing, DrawingContent, DrawingId, DrawingPlacement, Family,
    FieldKind, FontFace, HeaderSet, Length, LevelDef, LinkTarget, ListDef, ListId, ListInstance,
    ListLevel, ListMark, ListRef, NonEmpty, ParaId, ParaPiece, Paragraph, PtabAlign, PtabBase, Run,
    RunFormat, RunFormatId, RunKind, SceneBuilder, SceneDoc, SceneError, Section, SectionKind,
    StoryId, TableId, TextBoxFormat, TrackChanges as SourceChanges,
};

use self::drawing::{Frame, group_parts, picture, picture_rids};
use self::list::Lists;

use self::props::{
    HeaderKind, ParaProps, RunProps, SectionProps, StyleTable, ThemeFonts, on, tab_leader, twips,
};
use super::parts::{RelsIndex, find_txbx_content};
use super::tables::collect_table_children;
use super::*;
use crate::symbol::SymbolDecoder;

const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy)]
struct SourcePara {
    para: ParaId,
    runs: u32,
    /// The paragraph has a drawing, or text that is not only ASCII white space.
    /// Without `empty_paragraphs`, the reader gives no block to other paragraphs.
    has_content: bool,
}

struct SourceCell {
    pandoc: PandocCell,
    word: u32,
    paras: Vec<SourcePara>,
}

struct StoryTable {
    table: TableId,
    /// The index in [`weavon_scene::Table::cells`] of each `w:tc`.
    owners: Vec<Option<u32>>,
    /// The paragraphs of each cell.
    paras: Vec<Vec<SourcePara>>,
}

/// The source of a body item of the reader.
enum SourceItem {
    Para(SourcePara),
    Table {
        table: TableId,
        cells: Vec<SourceCell>,
    },
}

pub(super) struct SceneFill {
    b: SceneBuilder,
    styles: StyleTable,
    named_styles: std::collections::HashMap<String, weavon_scene::StyleId>,
    theme: ThemeFonts,
    lists: Lists,
    items: Vec<Option<SourceItem>>,
    keeps_inserted_runs: bool,
    keeps_deleted_runs: bool,
    previous_headers: HeaderSet,
    previous_footers: HeaderSet,
    pending_story_parts: Vec<(String, StoryId)>,
    part_stories: Vec<(String, StoryId)>,
    /// The properties below the paragraph style. They are the document
    /// defaults, with the properties of the table style in a table cell.
    base: (ParaProps, RunProps),
    images: Vec<(String, Text)>,
    in_body: bool,
    /// The file has the layout rules of Word 2010 or earlier, where the indent
    /// of a table is the place of its text and not of its edge.
    table_text_at_indent: bool,
    depth: usize,
    failed: bool,
}

/// The runs of a paragraph of `story`, and the open fields in them.
struct ParaRuns {
    story: StoryId,
    runs: Vec<Run>,
    fields: Vec<usize>,
    has_drawing: bool,
    in_link: bool,
}

impl SceneFill {
    /// Reads the styles and the settings of the main part. Only native
    /// mode fills the layout model, so the parts come from the
    /// relationships of the main part.
    pub(super) fn new(
        archive: &mut PartSource<'_>,
        rels_part: &str,
        doc_rels: &RelsIndex,
        limits: &XmlBudget,
        track_changes: TrackChanges,
        max_bytes: u64,
    ) -> Self {
        let mut part = |kind| {
            let path = main_child_part(rels_part, doc_rels, kind, true);
            load_optional_part(archive, path, limits).ok().flatten()
        };
        let styles = StyleTable::read(part("/styles").as_ref());
        let theme = ThemeFonts::read(part("/theme").as_ref());
        let lists = Lists::read(part("/numbering").as_ref());
        let settings = part("/settings");
        let base = (styles.para.clone(), styles.run.clone());
        let mut fill = Self {
            b: SceneBuilder::new(
                Family::Docx,
                doc_settings(settings.as_ref(), track_changes),
                max_bytes,
            ),
            styles,
            named_styles: Default::default(),
            theme,
            lists,
            items: Vec::new(),
            keeps_inserted_runs: track_changes != TrackChanges::RejectChanges,
            keeps_deleted_runs: track_changes != TrackChanges::AcceptChanges,
            previous_headers: HeaderSet::default(),
            previous_footers: HeaderSet::default(),
            pending_story_parts: Vec::new(),
            part_stories: Vec::new(),
            base,
            images: Vec::new(),
            in_body: true,
            table_text_at_indent: compatibility_mode(settings.as_ref()) < 15,
            depth: 0,
            failed: false,
        };
        let para = fill.styles.para.format();
        let run = fill.styles.run.clone();
        let defaults = fill.format(&run).and_then(|run| fill.b.defaults(para, run));
        fill.failed = defaults.is_err();
        fill
    }

    pub(super) fn body_child(
        &mut self,
        ns: &DocxNs,
        child: ElemRef<'_>,
        added: &[BodyItem],
        images: Vec<(String, Text)>,
        rels: &RelsIndex,
        rels_part: &str,
    ) {
        self.images = images;
        let start = self.items.len();
        if !self.failed {
            if ns.is_w(child, "sectPr") {
                self.end_section(ns, child, rels, rels_part);
            } else if ns.is_w(child, "p") {
                let para = self.body_para(ns, child, rels, rels_part);
                self.items.push(para.map(SourceItem::Para));
            } else if let [BodyItem::Table(_, _, sources)] = added
                && ns.is_w(child, "tbl")
            {
                let table = self.table(ns, child, sources, rels);
                self.items.push(table);
            } else if ns.is_w(child, "sdt") || ns.is_w(child, "customXml") {
                let mut found = Vec::new();
                self.nested_paras(ns, child, rels, rels_part, &mut found, 0);
                if found.len() == added.len() {
                    self.items
                        .extend(found.into_iter().map(|p| p.map(SourceItem::Para)));
                }
            }
        }
        self.items.resize_with(start + added.len(), || None);
    }

    /// Adds the table `tbl` to the body. `sources` has the `w:tc` of each
    /// Pandoc cell.
    fn table(
        &mut self,
        ns: &DocxNs,
        tbl: ElemRef<'_>,
        sources: &[(PandocCell, u32)],
        rels: &RelsIndex,
    ) -> Option<SourceItem> {
        let StoryTable {
            table,
            owners,
            mut paras,
        } = self.story_table(ns, tbl, self.b.body(), rels)?;
        let mut cells = Vec::new();
        for &(pandoc, tc) in sources {
            if let Some(word) = owners.get(tc as usize).copied().flatten()
                && let Some(cell_paras) = paras.get_mut(word as usize)
            {
                cells.push(SourceCell {
                    pandoc,
                    word,
                    paras: std::mem::take(cell_paras),
                });
            }
        }
        Some(SourceItem::Table { table, cells })
    }

    fn story_table(
        &mut self,
        ns: &DocxNs,
        tbl: ElemRef<'_>,
        story: StoryId,
        rels: &RelsIndex,
    ) -> Option<StoryTable> {
        let name = ns
            .w_child(tbl, "tblPr")
            .and_then(|pr| ns.w_child(pr, "tblStyle"))
            .and_then(|style| style.attr_w(ns.w_uri, "val"));
        let style = self.styles.table(name);
        let source = table::read(ns, tbl, &style, name, self.table_text_at_indent)?;
        let Ok((table, stories)) = self.b.table(story, source.table) else {
            self.failed = true;
            return None;
        };
        let outer = std::mem::take(&mut self.base);
        let mut paras = vec![Vec::new(); stories.len()];
        let mut owners = source.owners.iter();
        for tr in collect_table_children(tbl, ns, "tr") {
            for tc in collect_table_children(tr, ns, "tc") {
                let Some(owner) = owners.next() else {
                    break;
                };
                let Some(at) = owner.map(|at| at as usize) else {
                    continue;
                };
                if let (Some(&story), Some(found), Some(&regions)) =
                    (stories.get(at), paras.get_mut(at), source.regions.get(at))
                {
                    let mut base = (self.styles.para.clone(), self.styles.run.clone());
                    style.text(regions, &mut base.0, &mut base.1);
                    self.base = base;
                    self.story_items(ns, tc, story, rels, found);
                }
            }
        }
        self.base = outer;
        Some(StoryTable {
            table,
            owners: source.owners,
            paras,
        })
    }

    fn nested_paras(
        &mut self,
        ns: &DocxNs,
        parent: ElemRef<'_>,
        rels: &RelsIndex,
        rels_part: &str,
        found: &mut Vec<Option<SourcePara>>,
        depth: usize,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        for child in parent.elements().filter(|c| ns.in_w(*c)) {
            weavon_ast::match_name! { child.local(),
                "p" => {
                    let para = self.body_para(ns, child, rels, rels_part);
                    found.push(para);
                },
                "tbl" => found.push(None),
                "sdt" | "sdtContent" | "customXml" => {
                    self.nested_paras(ns, child, rels, rels_part, found, depth + 1);
                },
                _ => {}
            }
        }
    }

    fn body_para(
        &mut self,
        ns: &DocxNs,
        p: ElemRef<'_>,
        rels: &RelsIndex,
        rels_part: &str,
    ) -> Option<SourcePara> {
        let body = self.b.body();
        let para = self.para(ns, p, body, rels);
        let sect = ns
            .w_child(p, "pPr")
            .and_then(|ppr| ns.w_child(ppr, "sectPr"));
        if let Some(sect) = sect {
            self.end_section(ns, sect, rels, rels_part);
        }
        para
    }

    fn end_section(&mut self, ns: &DocxNs, sect: ElemRef<'_>, rels: &RelsIndex, rels_part: &str) {
        let props = SectionProps::read(ns, sect);
        let mut section = props.section;
        section.headers = self.stories(&props.headers, true, rels, rels_part);
        section.footers = self.stories(&props.footers, false, rels, rels_part);
        self.previous_headers = section.headers;
        self.previous_footers = section.footers;
        let section = Section::new(SectionKind::Word {
            section: Box::new(section),
        });
        if self.b.end_section(section).is_err() {
            self.failed = true;
        }
    }

    /// A kind with no reference keeps the story of the section before
    /// (ECMA-376 17.10.5).
    fn stories(
        &mut self,
        refs: &[(HeaderKind, String)],
        header: bool,
        rels: &RelsIndex,
        rels_part: &str,
    ) -> HeaderSet {
        let mut set = if header {
            self.previous_headers
        } else {
            self.previous_footers
        };
        for (kind, rid) in refs {
            let Some(path) = rels
                .get(rid)
                .filter(|rel| !rel.external)
                .and_then(|rel| resolve_target(rels_part, rel.target))
            else {
                continue;
            };
            let story = match self
                .part_stories
                .iter()
                .find_map(|(k, v)| (*k == path).then_some(*v))
            {
                Some(story) => story,
                None => {
                    let story = if header {
                        self.b.header()
                    } else {
                        self.b.footer()
                    };
                    let Ok(story) = story else {
                        self.failed = true;
                        return set;
                    };
                    self.part_stories.push((path.clone(), story));
                    self.pending_story_parts.push((path, story));
                    story
                }
            };
            match kind {
                HeaderKind::Default => set.default = Some(story),
                HeaderKind::First => set.first = Some(story),
                HeaderKind::Even => set.even = Some(story),
            }
        }
        set
    }

    pub(super) fn fill_parts(&mut self, conv: &mut Converter<'_, '_>, limits: &XmlBudget) {
        self.in_body = false;
        for (path, story) in std::mem::take(&mut self.pending_story_parts) {
            if self.failed {
                return;
            }
            let part = load_optional_part(conv.archive, Some(path.clone()), limits);
            let Ok(Some(doc)) = part else {
                continue;
            };
            let ns = DocxNs::from_doc(&doc);
            let rels = load_part_rels(conv.archive, &path, limits).unwrap_or_default();
            let images = conv.part_images(&ns, doc.root(), &path, limits);
            self.images = images.unwrap_or_default();
            self.story_items(&ns, doc.root(), story, &rels, &mut Vec::new());
        }
    }

    fn story_items(
        &mut self,
        ns: &DocxNs,
        parent: ElemRef<'_>,
        story: StoryId,
        rels: &RelsIndex,
        found: &mut Vec<SourcePara>,
    ) {
        if self.depth > MAX_DEPTH {
            return;
        }
        self.depth += 1;
        for child in parent.elements().filter(|c| ns.in_w(*c)) {
            weavon_ast::match_name! { child.local(),
                "p" => found.extend(self.para(ns, child, story, rels)),
                "tbl" => {
                    self.story_table(ns, child, story, rels);
                },
                "sdt" | "sdtContent" | "customXml" => {
                    self.story_items(ns, child, story, rels, found);
                },
                _ => {}
            }
        }
        self.depth -= 1;
    }

    fn para(
        &mut self,
        ns: &DocxNs,
        p: ElemRef<'_>,
        story: StoryId,
        rels: &RelsIndex,
    ) -> Option<SourcePara> {
        if self.failed {
            return None;
        }
        let ppr = ns.w_child(p, "pPr");
        let pstyle = ppr
            .and_then(|ppr| ns.w_child(ppr, "pStyle"))
            .and_then(|style| style.attr_w(ns.w_uri, "val"));
        let style = self.styles.para_style(pstyle).map(str::to_owned);
        let (style_para, style_run) = style
            .as_deref()
            .map(|id| self.styles.resolve(id))
            .unwrap_or_default();
        let direct = ppr.map(|ppr| ParaProps::read(ns, ppr)).unwrap_or_default();
        let (mut para_props, mut base) = self.base.clone();
        let mut level = ParaProps::default();
        let named = if let Some(name) = style {
            if let Some(id) = self.named_styles.get(&name) {
                Some(*id)
            } else {
                let run = self.run_format(&style_run)?;
                let para = self.b.para_format(style_para.format()).ok()?;
                let body = weavon_scene::StyleBody::Paragraph {
                    para,
                    run,
                    list: None,
                };
                let id = self
                    .b
                    .style(weavon_scene::NamedStyle::new(
                        name.as_str().into(),
                        name.as_str().into(),
                        body,
                    ))
                    .ok()?;
                self.named_styles.insert(name, id);
                Some(id)
            }
        } else {
            None
        };
        let list = style_para
            .list(&direct)
            .and_then(|(num, at)| self.next_list_mark(num, at, &mut level));
        let (first, second) = if direct.numbered() {
            (&style_para, &level)
        } else {
            (&level, &style_para)
        };
        para_props.over(first);
        para_props.over(second);
        para_props.over(&direct);
        base.over(&style_run);
        let mut mark = base.clone();
        let mut explicit_mark_size = false;
        if let Some(rpr) = ppr.and_then(|ppr| ns.w_child(ppr, "rPr")) {
            explicit_mark_size = ns.w_child(rpr, "sz").is_some();
            mark.over(&RunProps::read(ns, rpr));
        }
        let format = self.b.para_format(para_props.format());
        let mark = self.run_format(&mark);
        let (Ok(format), Some(mark)) = (format, mark) else {
            self.failed = true;
            return None;
        };
        let mut runs = ParaRuns {
            story,
            runs: Vec::new(),
            fields: Vec::new(),
            has_drawing: false,
            in_link: false,
        };
        self.inlines(ns, p, &base, &mut runs, rels, 0);
        let count = u32::try_from(runs.runs.len()).ok()?;
        let has_text = |run: &Run| matches!(&run.kind, RunKind::Text { text } if text.bytes().any(|b| !b.is_ascii_whitespace()));
        let has_content = runs.has_drawing || runs.runs.iter().any(has_text);
        let mut para = Paragraph::new(format, mark);
        para.style = named;
        para.explicit_mark_size = explicit_mark_size;
        para.runs = runs.runs;
        para.list = list;
        match self.b.para(story, para) {
            Ok(para) => Some(SourcePara {
                para,
                runs: count,
                has_content,
            }),
            Err(_) => {
                self.failed = true;
                None
            }
        }
    }

    /// Counts the next paragraph of the list `num` at `level`, gives `props`
    /// the properties of the level, and returns the label of the paragraph.
    #[inline(never)]
    fn next_list_mark(&mut self, num: u32, level: u8, props: &mut ParaProps) -> Option<ListMark> {
        let num = self.lists.num(num)?;
        let list = self.list_id(num)?;
        let at = ListLevel::new(level)?;
        let text = self
            .lists
            .next_label(num, usize::from(level), &self.theme)?;
        let def = self.lists.defs.get(self.lists.nums.get(num)?.def)?;
        props.over(&def.levels.get(usize::from(level))?.para);
        Some(ListMark::new(ListRef::new(list, at), text.into_text()))
    }

    /// The scene list of the list `num`. The first call adds its definition.
    #[inline(never)]
    fn list_id(&mut self, num: usize) -> Option<ListId> {
        let entry = self.lists.nums.get(num)?;
        if let Some(id) = entry.list {
            return id;
        }
        let (def, starts) = (entry.def, entry.starts);
        let levels = std::mem::take(&mut self.lists.defs.get_mut(def)?.levels);
        let mut defs = Vec::with_capacity(levels.len());
        for level in &levels {
            let para = self.b.para_format(level.para.format());
            let (Ok(para), Some(run)) = (para, self.run_format(&level.run)) else {
                break;
            };
            let mut def = LevelDef::new(level.pattern.as_str().into_text(), run, para);
            (def.start, def.number_format) = (level.start, level.format.clone());
            def.suffix = level.suffix;
            defs.push(def);
        }
        if let Some(def) = self.lists.defs.get_mut(def) {
            def.levels = levels;
        }
        let id = defs.try_into().ok().and_then(|levels| {
            let def = self.b.list_def(ListDef::new(levels)).ok()?;
            let mut list = ListInstance::new(def);
            list.start_overrides = starts;
            self.b.list(list).ok()
        });
        self.failed |= id.is_none();
        if let Some(entry) = self.lists.nums.get_mut(num) {
            entry.list = Some(id);
        }
        id
    }

    fn format(&mut self, props: &RunProps) -> std::result::Result<RunFormat, SceneError> {
        let mut format = props.format();
        let [ascii, h_ansi, east_asia, cs] = props.fonts(&self.theme);
        for (name, slot) in [
            (ascii, &mut format.fonts.ascii),
            (h_ansi, &mut format.fonts.h_ansi),
            (east_asia, &mut format.fonts.east_asia),
            (cs, &mut format.fonts.cs),
        ] {
            if let Some(name) = name {
                *slot = Some(self.b.font(FontFace::new(name.into_text()))?);
            }
        }
        Ok(format)
    }

    fn run_format(&mut self, props: &RunProps) -> Option<RunFormatId> {
        let id = self
            .format(props)
            .and_then(|format| self.b.run_format(format));
        self.failed |= id.is_err();
        id.ok()
    }

    fn inlines(
        &mut self,
        ns: &DocxNs,
        parent: ElemRef<'_>,
        base: &RunProps,
        out: &mut ParaRuns,
        rels: &RelsIndex,
        depth: usize,
    ) {
        if depth > MAX_DEPTH || self.failed {
            return;
        }
        for child in shown_children(ns, parent) {
            match child.local() {
                "r" => self.run(ns, child, base, out, rels),
                "br" | "cr" => {
                    let Some(format) = self.run_format(base) else {
                        return;
                    };
                    out.runs.push(Run::new(break_run(ns, child), format));
                }
                "hyperlink" => {
                    let target = (!out.in_link)
                        .then(|| hyperlink_target(ns, child, rels))
                        .flatten();
                    if let Some(target) = target {
                        let Some(format) = self.run_format(base) else {
                            return;
                        };
                        out.runs
                            .push(Run::new(RunKind::HyperlinkStart { target }, format));
                        out.in_link = true;
                        self.inlines(ns, child, base, out, rels, depth + 1);
                        out.in_link = false;
                        out.runs.push(Run::new(RunKind::HyperlinkEnd, format));
                    } else {
                        self.inlines(ns, child, base, out, rels, depth + 1);
                    }
                }
                "smartTag" | "customXml" | "sdt" | "sdtContent" | "dir" | "bdo" => {
                    self.inlines(ns, child, base, out, rels, depth + 1);
                }
                "ins" | "moveTo" if self.keeps_inserted_runs => {
                    self.inlines(ns, child, base, out, rels, depth + 1);
                }
                "del" | "moveFrom" if self.keeps_deleted_runs => {
                    self.inlines(ns, child, base, out, rels, depth + 1);
                }
                "fldSimple" => {
                    let Some(format) = self.run_format(base) else {
                        return;
                    };
                    let instruction = child.attr_w(ns.w_uri, "instr").unwrap_or_default();
                    let kind = field_kind(instruction);
                    let begin = RunKind::FieldBegin {
                        instruction: instruction.into_text(),
                        kind,
                    };
                    out.runs.push(Run::new(begin, format));
                    out.runs.push(Run::new(RunKind::FieldSeparate, format));
                    self.inlines(ns, child, base, out, rels, depth + 1);
                    out.runs.push(Run::new(RunKind::FieldEnd, format));
                }
                _ => {}
            }
        }
    }

    fn run(
        &mut self,
        ns: &DocxNs,
        r: ElemRef<'_>,
        base: &RunProps,
        out: &mut ParaRuns,
        rels: &RelsIndex,
    ) {
        let mut props = base.clone();
        if let Some(rpr) = ns.w_child(r, "rPr") {
            let char_style = ns
                .w_child(rpr, "rStyle")
                .and_then(|style| style.attr_w(ns.w_uri, "val"));
            if let Some(id) = char_style {
                props.over(&self.styles.resolve(id).1);
            }
            props.over(&RunProps::read(ns, rpr));
        }
        let Some(format) = self.run_format(&props) else {
            return;
        };
        let symbols = SymbolDecoder::native(props.latin_font(&self.theme));
        for child in shown_children(ns, r) {
            let text = |text: &str| RunKind::Text {
                text: text.into_text(),
            };
            let kind = match child.local() {
                "delText" if !self.keeps_deleted_runs => continue,
                "t" | "delText" => {
                    let shown = child.text_cow();
                    for (at, part) in symbols.text(&shown).split('\t').enumerate() {
                        if at > 0 {
                            out.runs.push(Run::new(RunKind::Tab, format));
                        }
                        out.runs.push(Run::new(text(part), format));
                    }
                    continue;
                }
                "sym" => {
                    let symbol = child.attr_w(ns.w_uri, "char").and_then(|hex| {
                        SymbolDecoder::native(child.attr_w(ns.w_uri, "font")).sym(hex)
                    });
                    match symbol {
                        Some(symbol) => text(symbol.encode_utf8(&mut [0; 4])),
                        None => continue,
                    }
                }
                "noBreakHyphen" => text("\u{2011}"),
                "softHyphen" => text("\u{AD}"),
                "tab" => RunKind::Tab,
                "ptab" => positional_tab(ns, child),
                "drawing" | "pict" | "object" => {
                    self.drawings(ns, child, format, out, rels);
                    continue;
                }
                "br" | "cr" => break_run(ns, child),
                "fldChar" => match child.attr_w(ns.w_uri, "fldCharType") {
                    Some("begin") => {
                        out.fields.push(out.runs.len());
                        RunKind::FieldBegin {
                            instruction: "".into_text(),
                            kind: FieldKind::Other,
                        }
                    }
                    Some("separate") => RunKind::FieldSeparate,
                    Some("end") => {
                        out.fields.pop();
                        RunKind::FieldEnd
                    }
                    _ => continue,
                },
                "instrText" => {
                    if let Some(at) = out.fields.last().copied()
                        && let Some(Run {
                            kind: RunKind::FieldBegin { instruction, kind },
                            ..
                        }) = out.runs.get_mut(at)
                    {
                        let mut joined = instruction.to_string();
                        joined.push_str(&child.text_cow());
                        *kind = field_kind(&joined);
                        *instruction = joined.into_text();
                    }
                    continue;
                }
                _ => continue,
            };
            out.runs.push(Run::new(kind, format));
        }
    }

    fn drawings(
        &mut self,
        ns: &DocxNs,
        el: ElemRef<'_>,
        format: RunFormatId,
        out: &mut ParaRuns,
        rels: &RelsIndex,
    ) {
        out.has_drawing = true;
        let mut frames = Vec::new();
        if ns.is_w(el, "drawing") {
            for c in el.elements() {
                if let Some(frame) = Frame::of_drawing(ns, c) {
                    frames.push((c, frame));
                }
            }
        } else {
            frames.push((el, Frame::of_vml(ns, el)));
        }
        for (container, frame) in frames {
            let parts = if self.in_body {
                Vec::new()
            } else {
                group_parts(ns, container)
            };
            if parts.is_empty() {
                self.shape(ns, container, frame, format, out, rels);
                continue;
            }
            let Some((group, _)) = self.drawing(frame, DrawingContent::Group, format, out) else {
                return;
            };
            for part in parts {
                let offset = part.offset;
                let frame = Frame {
                    placement: DrawingPlacement::InGroup { group, offset },
                    extent: part.extent,
                };
                self.shape(ns, part.shape, frame, format, out, rels);
            }
        }
    }

    /// Adds the first picture and the first text box in `shape`.
    fn shape(
        &mut self,
        ns: &DocxNs,
        shape: ElemRef<'_>,
        frame: Frame,
        format: RunFormatId,
        out: &mut ParaRuns,
        rels: &RelsIndex,
    ) {
        let mut rids = picture_rids(ns, shape).into_iter().flatten();
        if let Some(src) = rids
            .find_map(|rid| {
                self.images
                    .iter()
                    .find_map(|(k, v)| (k == rid).then_some(v))
            })
            .cloned()
        {
            self.drawing(frame.clone(), picture(ns, shape, src), format, out);
        }
        if self.in_body {
            return;
        }
        if let Some(text) = find_txbx_content(shape, ns) {
            let content = DrawingContent::TextBox {
                format: TextBoxFormat::default(),
            };
            if let Some((_, Some(story))) = self.drawing(frame, content, format, out) {
                self.story_items(ns, text, story, rels, &mut Vec::new());
            }
        }
    }

    fn drawing(
        &mut self,
        frame: Frame,
        content: DrawingContent,
        format: RunFormatId,
        out: &mut ParaRuns,
    ) -> Option<(DrawingId, Option<StoryId>)> {
        let drawing = Drawing::new(frame.placement, frame.extent, content);
        let Ok((drawing, story)) = self.b.drawing(out.story, drawing) else {
            self.failed = true;
            return None;
        };
        out.runs
            .push(Run::new(RunKind::Drawing { drawing }, format));
        Some((drawing, story))
    }

    pub(super) fn finish(
        mut self,
        doc: &Pandoc,
        origins: &[Option<Range<usize>>],
    ) -> Option<SceneDoc> {
        let items = std::mem::take(&mut self.items);
        for (index, (block, origin)) in doc.blocks.iter().zip(origins).enumerate() {
            let (Some(range), Ok(index)) = (origin, u32::try_from(index)) else {
                continue;
            };
            let items = items.get(range.clone()).unwrap_or_default();
            for item in items.iter().flatten() {
                if let (SourceItem::Table { table, cells }, Block::Table(tree)) = (item, block) {
                    self.attach_table(TreePath::top(index), *table, cells, tree);
                }
            }
            let paras: Vec<SourcePara> = items
                .iter()
                .filter_map(|item| match item {
                    Some(SourceItem::Para(para)) => Some(*para),
                    _ => None,
                })
                .collect();
            if paras.is_empty() {
                continue;
            }
            if matches!(block, Block::HorizontalRule) {
                self.attach(TreePath::top(index), &paras);
                continue;
            }
            let mut leaves = Vec::new();
            leaf_paths(block, TreePath::top(index), &mut leaves, 0);
            self.attach_leaves(leaves, &paras);
        }
        if self.failed {
            return None;
        }
        Some(self.b.finish(doc).scene)
    }

    fn attach_table(&mut self, path: TreePath, table: TableId, cells: &[SourceCell], tree: &Table) {
        if self
            .b
            .attach(path.clone(), Attach::Table { table })
            .is_err()
        {
            self.failed = true;
            return;
        }
        for cell in cells {
            let PandocCell { row, col, .. } = cell.pandoc;
            self.failed |= self
                .b
                .attach_cell(path.clone(), cell.pandoc, cell.word)
                .is_err();
            let content = table_rows(tree)
                .nth(row as usize)
                .and_then(|tree_row| tree_row.cells.get(col as usize));
            let Some(content) = content else {
                continue;
            };
            let slot = Slot::Cell { row, col };
            let mut leaves = Vec::new();
            for (index, block) in (0..).zip(&content.content) {
                leaf_paths(block, path.clone().child(slot, index), &mut leaves, 0);
            }
            self.attach_leaves(leaves, &cell.paras);
        }
    }

    /// One leaf can come from many paragraphs. When there are many leaves and the
    /// counts are not equal, no leaf gets a source.
    fn attach_leaves(&mut self, leaves: Vec<TreePath>, paras: &[SourcePara]) {
        let with_content: Vec<_> = paras.iter().filter(|p| p.has_content).copied().collect();
        let equal = [paras, &with_content]
            .into_iter()
            .find(|paras| paras.len() == leaves.len());
        if let Some(paras) = equal {
            for (path, para) in leaves.into_iter().zip(paras) {
                self.attach(path, &[*para]);
            }
        } else if let [path] = leaves.as_slice() {
            self.attach(path.clone(), paras);
        }
    }

    fn attach(&mut self, path: TreePath, paras: &[SourcePara]) {
        let pieces = paras
            .iter()
            .map(|source| ParaPiece::new(source.para, 0..source.runs))
            .collect();
        if let Some(pieces) = NonEmpty::new(pieces)
            && self.b.attach(path, Attach::Paras { pieces }).is_err()
        {
            self.failed = true;
        }
    }
}

fn leaf_paths(block: &Block, path: TreePath, out: &mut Vec<TreePath>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let children = |blocks: &[Block], slot: Slot, out: &mut Vec<TreePath>| {
        for (index, child) in blocks.iter().enumerate() {
            if let Ok(index) = u32::try_from(index) {
                leaf_paths(child, path.clone().child(slot, index), out, depth + 1);
            }
        }
    };
    let items: &[Vec<Block>] = match block {
        Block::Para(_)
        | Block::Plain(_)
        | Block::Header(_)
        | Block::CodeBlock(_)
        | Block::LineBlock(_)
        | Block::RawBlock(_) => return out.push(path.clone()),
        Block::BlockQuote(blocks) => return children(blocks, Slot::Blocks, out),
        Block::Div(div) => return children(&div.1, Slot::Blocks, out),
        Block::BulletList(items) => items,
        Block::OrderedList(list) => &list.1,
        _ => return,
    };
    for (item, blocks) in items.iter().enumerate() {
        if let Ok(item) = u32::try_from(item) {
            children(blocks, Slot::Item { item }, out);
        }
    }
}

/// The WordprocessingML children of `parent`. An `mc:AlternateContent` gives
/// the children of its first `mc:Choice` that has such an element. If there is
/// none, it gives the children of its `mc:Fallback`.
#[inline(never)]
fn shown_children<'a>(ns: &DocxNs, parent: ElemRef<'a>) -> Vec<ElemRef<'a>> {
    let mut out = Vec::new();
    for child in parent.elements() {
        if ns.is_mc(child, "AlternateContent") {
            let branch = |name| {
                child
                    .elements()
                    .find(|&c| ns.is_mc(c, name) && c.elements().any(|inner| ns.in_w(inner)))
            };
            if let Some(shown) = branch("Choice").or_else(|| branch("Fallback")) {
                for inner in shown.elements() {
                    if ns.in_w(inner) {
                        out.push(inner);
                    }
                }
                continue;
            }
        }
        if ns.in_w(child) {
            out.push(child);
        }
    }
    out
}

fn positional_tab(ns: &DocxNs, ptab: ElemRef<'_>) -> RunKind {
    let w = |name: &str| ptab.attr_w(ns.w_uri, name);
    RunKind::PositionalTab {
        align: match w("alignment") {
            Some("center") => PtabAlign::Center,
            Some("right") => PtabAlign::Right,
            _ => PtabAlign::Left,
        },
        relative_to: match w("relativeTo") {
            Some("indent") => PtabBase::Indent,
            _ => PtabBase::Margin,
        },
        leader: tab_leader(w("leader")),
    }
}

fn hyperlink_target(ns: &DocxNs, el: ElemRef<'_>, rels: &RelsIndex) -> Option<LinkTarget> {
    let rid = el
        .attr_ns_id(ns.r_uri, "id")
        .or_else(|| el.attr_local("id"));
    let anchor = el.attr_w(ns.w_uri, "anchor").filter(|a| !a.is_empty());
    if let Some(target) = rid
        .and_then(|id| rels.get(id))
        .map(|rel| rel.target)
        .filter(|target| !target.is_empty())
    {
        let url = match anchor {
            Some(anchor) => format!("{target}#{anchor}").into_text(),
            None => target.into_text(),
        };
        return Some(LinkTarget::External { url });
    }
    anchor.map(|name| LinkTarget::Bookmark {
        name: name.into_text(),
    })
}

fn break_run(ns: &DocxNs, el: ElemRef<'_>) -> RunKind {
    RunKind::Break {
        kind: match el.attr_w(ns.w_uri, "type") {
            Some("page") => BreakKind::Page,
            Some("column") => BreakKind::Column,
            _ => BreakKind::Line,
        },
    }
}

#[cfg(test)]
mod tests;
