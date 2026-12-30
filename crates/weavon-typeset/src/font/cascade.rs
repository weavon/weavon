//! CSS `font-family` lists as fallback chains (CSS Fonts 4, sections 5.2
//! and 5.3). Each list resolves one time to an ordered list of choices.
//! Each style of a list then gets one chain. The chain holds the face of
//! each choice for that style, then the ordinary fallback chain of the
//! style. Shaping takes the first face of the chain that has all visible
//! characters of a grapheme cluster, so measurement and drawing agree.

use super::*;
use crate::css::GenericFamily;

/// An interned `font-family` list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FamilyId(usize);

impl FamilyId {
    /// The list number as one word of a style key.
    pub(crate) fn key(self) -> u64 {
        self.0 as u64
    }
}

/// A loaded face, by its index in [`Fonts::faces`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct FaceId(usize);

/// One entry of a `font-family` list after the match with the loaded faces.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Choice {
    /// The loaded faces of a named family. A name that matches only the
    /// PostScript name of a face has that face alone.
    Named(Vec<FaceId>),
    Sans,
    Serif,
    Mono,
    Emoji,
}

/// The choices of one `font-family` list, in CSS order. A name that no
/// loaded face matches is not a choice.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct FamilyList(Box<[Choice]>);

/// The chains of one font with a `font-family` list.
#[derive(Clone)]
pub(super) struct StackPair {
    pub(super) normal: Chain,
    /// The chain for shared CJK punctuation, when the set has CJK faces.
    pub(super) cjk_first: Option<Chain>,
    /// The number of chain entries that the list selected. A CJK run
    /// reorders only the faces after them.
    pub(super) css_len: usize,
}

/// The most chain entries that the `font-family` lists of one document
/// can make.
const MAX_CHAIN_ENTRIES: usize = 1 << 18;

/// The most distinct `font-family` lists that the resolver remembers.
const MAX_REMEMBERED_LISTS: usize = 4096;

/// A code point that only an emoji face has.
const EMOJI_PROBE: char = '\u{1F600}';

impl Fonts {
    /// Resolves a `font-family` list to its interned choices, or to `None`
    /// when no name of the list matches a loaded face or a generic family.
    pub(crate) fn resolve_family(&mut self, names: &[FamilyName]) -> Option<FamilyId> {
        if let Some((_, id)) = self.family_ids.iter().find(|(k, _)| k.as_slice() == names) {
            return *id;
        }
        let mut choices = Vec::with_capacity(names.len());
        for name in names {
            if let Some(choice) = self.choice(name) {
                choices.push(choice);
            }
        }
        let id = (!choices.is_empty()).then(|| {
            let list = FamilyList(choices.into_boxed_slice());
            if let Some(pos) = self.family_lists.iter().position(|known| known == &list) {
                FamilyId(pos)
            } else {
                let id = FamilyId(self.family_lists.len());
                self.family_lists.push(list);
                id
            }
        });
        if self.family_ids.len() < MAX_REMEMBERED_LISTS {
            self.family_ids.push((names.to_vec(), id));
        }
        id
    }

    fn choice(&self, name: &FamilyName) -> Option<Choice> {
        match name {
            FamilyName::Generic(GenericFamily::Serif) => Some(Choice::Serif),
            FamilyName::Generic(GenericFamily::SansSerif) => Some(Choice::Sans),
            FamilyName::Generic(GenericFamily::Monospace) => Some(Choice::Mono),
            FamilyName::Generic(GenericFamily::Emoji) => Some(Choice::Emoji),
            FamilyName::Generic(GenericFamily::Math | GenericFamily::Other) => None,
            FamilyName::Literal(name) => {
                let key = normalize_font_key(name);
                let loaded = self
                    .families
                    .iter()
                    .find(|(known, _)| *known == key)
                    .map(|(_, indexes)| indexes.iter().copied().map(FaceId).collect());
                let core = || {
                    weavon_ast::match_name! { key.as_str(),
                        "arimo" | "arimoregular" => Some(vec![FaceId(0), FaceId(1)]),
                        "arimobold" => Some(vec![FaceId(1)]),
                        "cousine" | "cousineregular" => Some(vec![FaceId(2)]),
                        _ => None,
                    }
                };
                loaded.or_else(core).map(Choice::Named)
            }
        }
    }

    pub(crate) fn drawn_family(&self, name: Option<&FamilyName>) -> &str {
        if let Some(FamilyName::Literal(name)) = name
            && let Some(source) = self.sources.iter().find(|source| source.name == *name)
        {
            return &source.drawn;
        }
        let main = self.stacks[0]
            .1
            .first()
            .and_then(|face| self.faces.get(*face));
        main.and_then(|face| face.data.family_name())
            .unwrap_or("Arimo")
    }

    /// Returns `true` when the first choice of the list `id` is monospaced.
    /// A later `monospace` keeps the proportional spacing of an earlier name.
    pub(crate) fn family_mono(&self, id: FamilyId) -> bool {
        match self.family_list(id).first() {
            Some(Choice::Mono) => true,
            Some(Choice::Named(faces)) => faces
                .first()
                .and_then(|face| self.faces.get(face.0))
                .is_some_and(|face| face.mono),
            _ => false,
        }
    }

    /// Makes the chains of `font` when it has a `font-family` list. The
    /// chains of all lists of a document share a budget of entries.
    pub(crate) fn prepare_stack(&mut self, font: Font) -> Result<()> {
        let Some(id) = font.css else {
            return Ok(());
        };
        let key = font.with_cjk(0);
        if self.css_stacks.iter().any(|(k, _)| *k == key) {
            return Ok(());
        }
        let picks = self.picks(id, font);
        let normal = self.chain_after(&picks, &self.stacks[font.family()].1);
        let cjk_first = self
            .cjk_stacks
            .as_ref()
            .map(|stacks| self.chain_after(&picks, &stacks[font.family()].1));
        let entries = normal.1.len() + cjk_first.as_ref().map_or(0, |chain| chain.1.len());
        self.chain_entries = self.chain_entries.saturating_add(entries);
        if self.chain_entries > MAX_CHAIN_ENTRIES {
            return Err(pdf_err(cold_tables::text(cold_tables::FAMILY_LISTS_LIMIT)));
        }
        self.css_stacks.push((
            key,
            StackPair {
                normal,
                cjk_first,
                css_len: picks.len(),
            },
        ));
        Ok(())
    }

    /// The face of each choice of the list `id` for the style of `font`,
    /// in order and each face once.
    fn picks(&self, id: FamilyId, font: Font) -> Vec<usize> {
        let base = &self.stacks[font.family()].1;
        let mut picks: Vec<usize> = Vec::new();
        let first_in_base = |test: &dyn Fn(&Face) -> bool| {
            base.iter()
                .copied()
                .find(|&index| self.faces.get(index).is_some_and(test))
        };
        let of_class = |class: FontClass| {
            first_in_base(&|face| classify_face(&face.data) == class)
                .or_else(|| base.first().copied())
        };
        for choice in self.family_list(id) {
            let face = match choice {
                Choice::Named(faces) => self.best_style(faces, font),
                Choice::Mono => self.stacks[2].1.first().copied(),
                Choice::Sans => of_class(FontClass::Sans),
                Choice::Serif => of_class(FontClass::Serif),
                Choice::Emoji => {
                    first_in_base(&|face| face.data.face().glyph(EMOJI_PROBE).is_some())
                }
            };
            if let Some(face) = face
                && !picks.contains(&face)
            {
                picks.push(face);
            }
        }
        picks
    }

    /// The face of `faces` that matches the style of `font` best. The slope
    /// counts first, then the width, then the weight. A missing style takes
    /// the nearest face, which [`Fonts::variant`] then styles.
    fn best_style(&self, faces: &[FaceId], font: Font) -> Option<usize> {
        let want = FaceStyle {
            weight: if font.bold() { 700 } else { 400 },
            italic: font.italic(),
            ..FaceStyle::REGULAR
        };
        faces
            .iter()
            .filter_map(|face| {
                let entry = self.faces.get(face.0)?;
                let style = entry.data.face().style();
                Some((font_index::style_distance(style, want), face.0))
            })
            .min()
            .map(|(_, index)| index)
    }

    /// The chain of the faces `picks`, then the faces of `order` that are
    /// not in `picks`.
    fn chain_after(&self, picks: &[usize], order: &[usize]) -> Chain {
        let order: Vec<usize> = picks
            .iter()
            .copied()
            .chain(order.iter().copied().filter(|index| !picks.contains(index)))
            .collect();
        let mut stack = FontStack::new();
        for &index in &order {
            if let Some(face) = self.faces.get(index) {
                stack.push(Arc::clone(&face.data));
            }
        }
        (stack, order)
    }

    /// The choices of the list `id`.
    fn family_list(&self, id: FamilyId) -> &[Choice] {
        self.family_lists.get(id.0).map_or(&[], |list| &list.0)
    }

    /// The prepared chains of a font with a `font-family` list.
    pub(super) fn css_stack(&self, font: Font) -> Option<&StackPair> {
        let key = font.with_cjk(0);
        self.css_stacks
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, stack)| stack)
    }

    pub(crate) fn fork_for_measuring(&self) -> Self {
        let mut plain = self.plain.clone();
        plain.iter_mut().for_each(plain::PlainFont::clear_usage);
        Self {
            faces: self.faces.iter().map(Face::without_usage).collect(),
            stacks: self.stacks.clone(),
            cjk_stacks: self.cjk_stacks.clone(),
            cjk_chains: self.cjk_chains.clone(),
            cjk_runs: self.cjk_runs,
            family_lists: self.family_lists.clone(),
            family_ids: self.family_ids.clone(),
            css_stacks: self.css_stacks.clone(),
            chain_entries: self.chain_entries,
            variants: Vec::new(),
            by_variant: Vec::new(),
            widths: Vec::new(),
            cached_widths: 0,
            plain,
            last_plain: self.last_plain,
            char_cache: HashMap::new(),
            missing: Vec::new(),
            complex: Vec::new(),
            extra_ids: 0,
            extras: self.extras.clone(),
            sources: self.sources.clone(),
            families: self.families.clone(),
            math: self.math,
            outlined: self.outlined,
        }
    }

    /// Forgets the glyph use, the font resources and the missing characters
    /// of a layout pass that the writer discards. The faces, the chains and
    /// the measurement caches stay.
    pub(crate) fn clear_pass_usage(&mut self) {
        for face in &mut self.faces {
            face.used = GlyphSet::new();
            face.pictures.clear();
        }
        for font in &mut self.plain {
            font.clear_usage();
        }
        self.variants.clear();
        self.by_variant.clear();
        self.extra_ids = 0;
        self.missing.clear();
        self.complex.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::TEST_CANVAS;

    fn literal(name: &str) -> FamilyName {
        FamilyName::Literal(name.into())
    }

    const SANS: FamilyName = FamilyName::Generic(GenericFamily::SansSerif);

    #[test]
    fn a_list_takes_its_first_choice_and_the_monospace_of_its_first_name() {
        let mut fonts = Fonts::core().unwrap();
        let mono_first = fonts.resolve_family(&[literal("Cousine"), SANS]).unwrap();
        let sans_first = fonts.resolve_family(&[SANS, literal("Cousine")]).unwrap();
        assert_ne!(mono_first, sans_first);
        assert!(fonts.family_mono(mono_first));
        assert!(!fonts.family_mono(sans_first));
        assert_eq!(
            fonts.resolve_family(&[literal("No Such Face"), literal("Cousine"), SANS]),
            Some(mono_first)
        );
        assert_eq!(fonts.resolve_family(&[literal("monospace")]), None);
        for (id, width) in [(mono_first, 0.6), (sans_first, 0.667)] {
            let font = Font::REGULAR.with_family(Some(id));
            fonts.prepare_stack(font).unwrap();
            assert!((fonts.measure("A", font) - width).abs() < 0.001, "{id:?}");
        }
    }

    #[test]
    fn a_discarded_pass_leaves_no_glyph_use() {
        let mut fonts = Fonts::core().unwrap();
        let mut out = DisplayList::new(TEST_CANVAS);
        let at = (0.0, 0.0);
        let dir = Direction::Ltr;
        fonts.show(
            &mut out,
            "A\u{E000}",
            Font::BOLD,
            10.0,
            [0.0; 3],
            at,
            dir,
            1.0,
        );
        assert!(!fonts.variants.is_empty() && !fonts.missing.is_empty());
        fonts.clear_pass_usage();
        assert!(fonts.variants.is_empty() && fonts.missing.is_empty());
        assert!(fonts.faces.iter().all(|face| face.used.is_empty()));
        let mut out = DisplayList::new(TEST_CANVAS);
        fonts.show(&mut out, "A", Font::REGULAR, 10.0, [0.0; 3], at, dir, 1.0);
        assert!(
            matches!(out.ops(), [DrawOp::Text(text)] if text.runs[0].font == FontId::Program(1)),
            "{out:?}"
        );
    }

    #[test]
    fn a_fork_records_the_glyphs_that_its_source_has() {
        let mut fonts = Fonts::core().unwrap();
        let draw = |fonts: &mut Fonts| {
            let object = fonts.plain_object("AV", Font::REGULAR, 10.0, [0.0; 3], (0.0, 0.0), 1.0);
            assert!(object.is_some());
            fonts
                .faces
                .iter()
                .map(|face| face.used.len())
                .sum::<usize>()
        };
        assert_eq!(draw(&mut fonts), 2);
        assert_eq!(draw(&mut fonts.fork_for_measuring()), 2);
    }
}
