use super::*;
use core::ops::Range;
use unicode::{Indic, Placement, indic, placement};

/// What a character does in an Indic syllable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Role {
    #[default]
    Other,
    Consonant,
    Ra,
    Vowel,
    Placeholder,
    Symbol,
    Repha,
    /// A sign that stacks with the next consonant without a virama.
    Stacker,
    Virama,
    Nukta,
    Joiner,
    NonJoiner,
    Matra,
    /// Yakash, which stands before the vowel signs.
    Medial,
    Modifier,
    Accent,
}
use Role::*;

/// Positions inside a syllable, from left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Place {
    #[default]
    Reph,
    PreMatra,
    Half,
    Base,
    AfterMain,
    BeforeSub,
    Below,
    AfterSub,
    Post,
    AfterPost,
    End,
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RephForm {
    /// Ra and a virama before another letter.
    Implicit,
    /// Like `Implicit`, but Ra, a virama and a zero width joiner keep Ra as
    /// the base and put the next letter below it.
    Kannada,
    /// Ra, a virama and a zero width joiner.
    Explicit,
    /// A letter of its own.
    Letter,
}

/// The settings that differ between the Indic scripts.
struct Rules {
    form: RephForm,
    /// The reph goes after every sign up to this place.
    reph: Place,
    /// Consonants before the base also take below-base forms.
    subjoined: bool,
    /// With the first generation of tags, Ra before the base takes that form.
    rakar: bool,
    /// A vowel sign on the left goes next to the base, after any half form.
    inner: bool,
    /// The places of vowel signs above, below and to the right.
    matras: [Place; 3],
}
fn rules(script: Tag) -> Rules {
    use Place::*;
    let rules = Rules {
        form: RephForm::Implicit,
        reph: AfterPost,
        subjoined: true,
        rakar: false,
        inner: false,
        matras: [AfterSub; 3],
    };
    match &script {
        b"deva" => Rules {
            rakar: true,
            ..rules
        },
        b"beng" => Rules {
            reph: AfterSub,
            matras: [AfterSub, AfterSub, AfterPost],
            ..rules
        },
        b"guru" => Rules {
            matras: [AfterPost; 3],
            ..rules
        },
        b"gujr" => Rules {
            matras: [AfterSub, AfterPost, AfterPost],
            ..rules
        },
        b"orya" => Rules {
            reph: AfterMain,
            matras: [AfterMain, AfterSub, AfterPost],
            ..rules
        },
        b"taml" => Rules {
            inner: true,
            matras: [AfterSub, AfterPost, AfterPost],
            ..rules
        },
        b"telu" => Rules {
            form: RephForm::Explicit,
            subjoined: false,
            matras: [BeforeSub; 3],
            ..rules
        },
        b"knda" => Rules {
            form: RephForm::Kannada,
            subjoined: false,
            matras: [BeforeSub; 3],
            ..rules
        },
        b"mlym" => Rules {
            form: RephForm::Letter,
            reph: AfterMain,
            inner: true,
            matras: [AfterPost; 3],
            ..rules
        },
        _ => rules,
    }
}
/// The sign that joins the consonants of a script.
fn virama(script: Tag) -> Option<char> {
    Some(match &script {
        b"deva" => '\u{94d}',
        b"beng" => '\u{9cd}',
        b"guru" => '\u{a4d}',
        b"gujr" => '\u{acd}',
        b"orya" => '\u{b4d}',
        b"taml" => '\u{bcd}',
        b"telu" => '\u{c4d}',
        b"knda" => '\u{ccd}',
        b"mlym" => '\u{d4d}',
        _ => return None,
    })
}
impl Rules {
    fn matra(&self, c: char) -> Place {
        let [top, bottom, right] = self.matras;
        match (c, placement(c)) {
            ('\u{c43}' | '\u{c44}' | '\u{cc3}' | '\u{cc4}' | '\u{cd5}' | '\u{cd6}', _)
            | ('\u{d3b}' | '\u{d3c}', _) => Place::AfterSub,
            ('\u{a51}', _) => Place::Below,
            (_, Placement::Left) => Place::PreMatra,
            (_, Placement::Top | Placement::TopAndBottom) => top,
            (_, Placement::Bottom | Placement::BottomAndLeft) => bottom,
            _ => right,
        }
    }
}

pub(crate) fn role(c: char) -> Role {
    match indic(c) {
        _ if matches!(c, 'र' | 'র' | 'ৰ' | 'ਰ' | 'ર' | 'ର' | 'ர' | 'ర' | 'ರ' | 'ര') => {
            Ra
        }
        _ if matches!(c, '\u{a8f2}'..='\u{a8f7}' | '\u{1ce9}'..='\u{1cec}' | '\u{1cee}'..='\u{1cf1}') => {
            Symbol
        }
        _ if matches!(c, 'ੲ' | 'ੳ') => Consonant,
        _ if matches!(c, '\u{1ce2}'..='\u{1ce8}' | '\u{1ced}') => Accent,
        _ if matches!(c, '\u{953}' | '\u{954}') => Modifier,
        _ if matches!(c, '\u{afb}' | '\u{b55}') => Nukta,
        _ if c == '\u{a51}' => Matra,
        Indic::Consonant | Indic::ConsonantDead => Consonant,
        Indic::VowelIndependent | Indic::Vowel => Vowel,
        Indic::ConsonantPlaceholder | Indic::Number => Placeholder,
        Indic::Bindu if unicode::category(c) == unicode::Category::Lo => Placeholder,
        Indic::Avagraha => Symbol,
        Indic::ConsonantPrecedingRepha => Repha,
        Indic::ConsonantWithStacker => Stacker,
        Indic::Virama => Virama,
        Indic::Nukta => Nukta,
        Indic::Joiner => Joiner,
        Indic::NonJoiner => NonJoiner,
        Indic::ConsonantMedial => Medial,
        Indic::VowelDependent | Indic::PureKiller => Matra,
        Indic::Bindu | Indic::Visarga | Indic::SyllableModifier | Indic::GeminationMark => Modifier,
        Indic::CantillationMark => Accent,
        _ => Other,
    }
}
fn letter(r: Role) -> bool {
    matches!(r, Consonant | Ra | Vowel | Placeholder)
}
/// A sign or letter that the search for the base stops at.
fn stem(r: Role) -> bool {
    letter(r) || matches!(r, Stacker | Medial)
}
fn joiner(r: Role) -> bool {
    matches!(r, Joiner | NonJoiner)
}

/// Report whether a sign and Gurmukhi II follow. That vowel sign can come after
/// a sign that otherwise ends the syllable.
fn late(v: &[Glyph]) -> bool {
    matches!(v, [sign, vowel, ..] if sign.state.role == Modifier && vowel.source == 'ੀ')
}

/// Find the end of the syllable at the front of `v`. When its signs have no
/// letter to carry them, also find the place where a dotted circle belongs.
fn syllable(v: &[Glyph]) -> (usize, Option<usize>) {
    let role = |i: usize| v.get(i).map_or(Other, |g| g.state.role);
    let skip = |i: usize| i + usize::from(joiner(role(i)));
    let all = |i: usize| {
        i + v
            .iter()
            .skip(i)
            .take_while(|g| joiner(g.state.role))
            .count()
    };
    let sign = |i: usize| role(i) == Matra || v.get(i..).is_some_and(late);
    let pair = |i: usize, r: Role| {
        i + usize::from(role(i) == r) + usize::from(role(i) == r && role(i + 1) == r)
    };
    let tail = |i: usize| {
        let p = skip(i);
        p + usize::from(role(i) == Joiner && role(p) == Nukta)
    };
    let stack = usize::from(role(0) == Stacker && matches!(role(1), Consonant | Ra));
    let first = stack
        + match (role(stack), role(stack + 1)) {
            (Repha, _) => 1,
            (Ra, Virama) if role(stack + 2) == Vowel => 2,
            (Ra, Virama) if stack == 0 && role(skip(2)) == Virama => 2,
            (Ra, Virama) if stack == 0 && (role(2) == Medial || sign(all(2))) => 2,
            _ => 0,
        };
    let carrier = letter(role(first)) || role(first) == Symbol;
    let digit = role(0) == Modifier && !unicode::mark(v[0].source);
    let alone = digit || matches!(role(0), Other | Stacker | Joiner | NonJoiner);
    if first == 0 && !carrier && alone {
        return (1, None);
    }
    let mut p = first + usize::from(carrier);
    if role(first) == Symbol {
        p += usize::from(role(p) == Nukta)
    } else {
        let mut closed = false;
        loop {
            if p > 0 && matches!(role(p - 1), Consonant | Ra) {
                p += usize::from(role(p) == Joiner)
            }
            p = pair(p, Nukta);
            let q = skip(p);
            if role(q) != Virama {
                break;
            }
            let mut next = q + 1;
            if q == p && role(next) == Joiner {
                next += 1 + usize::from(role(next + 1) == Nukta)
            }
            if matches!(role(next), Consonant | Ra) {
                p = next + 1;
                continue;
            }
            p = tail(q + 1);
            closed = true;
            break;
        }
        if !closed && role(p) == Medial {
            p += 1;
            closed = role(skip(p)) == Virama;
            if closed {
                p = tail(skip(p) + 1)
            }
        }
        loop {
            let q = all(p);
            if closed || !sign(q) {
                break;
            }
            p = q + 1 + usize::from(role(q) == Modifier);
            p += usize::from(role(p) == Nukta);
            p += usize::from(role(p) == Virama)
        }
    }
    if matches!(role(skip(p)), Modifier | Accent) {
        p = pair(skip(p), Modifier);
        p += usize::from(role(p) == NonJoiner)
    }
    while role(p) == Accent {
        p += 1
    }
    let circle = if first == 2 { 0 } else { first };
    (p.max(1), (!carrier).then_some(circle))
}

/// Number the syllables. A sign without a letter gets a dotted circle when the
/// font has one.
pub(super) fn parse(run: &mut Run<'_, '_>, f: &mut Fuel) -> Result<()> {
    let circle = run.font.glyph('\u{25cc}')?;
    let mut start = 0;
    let mut count = 0;
    while start < run.glyphs.len() {
        count += 1;
        let (length, orphan) = syllable(&run.glyphs[start..]);
        let mut end = start + length;
        f.step(length)?;
        if let Some(at) = orphan.filter(|_| circle != 0) {
            let at = start + at;
            let next = run.glyphs[at.min(end - 1)];
            let mut g = Glyph {
                id: circle,
                source: '\u{25cc}',
                ..next
            };
            g.state.role = Placeholder;
            g.state.veil = Veil::Visible;
            g.state.class = run.font.class_or(circle, Class::Base)?;
            grow(&mut run.glyphs, 1, f)?;
            f.step(run.glyphs.len() - at)?;
            run.glyphs.insert(at, g);
            end += 1
        }
        for g in &mut run.glyphs[start..end] {
            g.state.syllable = count
        }
        start = end
    }
    Ok(())
}

const BELOW: u8 = 1;
const POST: u8 = 2;
const PREBASE: u8 = 4;

/// The two reordering passes of the Indic scripts.
pub(super) struct Reorder<'p, 'a> {
    plan: &'p Plan<'a>,
    rules: Rules,
    virama: Option<char>,
    /// The joining forms that the font has for each consonant glyph.
    forms: Vec<(u16, u8)>,
}
impl<'p, 'a> Reorder<'p, 'a> {
    pub fn new(plan: &'p Plan<'a>, script: Tag) -> Self {
        Self {
            plan,
            rules: rules(script),
            virama: virama(script),
            forms: Vec::new(),
        }
    }

    /// Do the work that comes before a stage.
    pub fn pause(&mut self, run: &mut Run<'a, '_>, stage: usize, f: &mut Fuel) -> Result<()> {
        match stage {
            indic_stage::ARRANGE => self.arrange(run, f)?,
            indic_stage::FINISH => self.finish(run, f)?,
            _ => {}
        }
        Ok(())
    }

    /// Report whether a feature turns a group of glyphs into a joined form.
    fn joins(
        &self,
        run: &Run<'a, '_>,
        stage: usize,
        group: &[Glyph],
        f: &mut Fuel,
    ) -> Result<bool> {
        let Some(order) = &self.plan.gsub else {
            return Ok(false);
        };
        let mut trial = Run {
            glyphs: Vec::new(),
            gap: 0..0,
            trail: Vec::new(),
            starts: Vec::new(),
            ..*run
        };
        for active in self.plan.feature(stage) {
            f.step(1)?;
            trial.glyphs.clear();
            for &(mut g) in group {
                g.state.mask = u32::MAX;
                g.state.syllable = 0;
                push(&mut trial.glyphs, g, f)?
            }
            if trial.consumes(order.list, *active, f)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn forms(&mut self, run: &Run<'a, '_>, at: usize, f: &mut Fuel) -> Result<u8> {
        let g = run.glyphs[at];
        if !matches!(g.state.role, Consonant | Ra | Medial) {
            return Ok(0);
        }
        let slot = match self.forms.binary_search_by_key(&g.id, |x| x.0) {
            Ok(i) => return Ok(self.forms[i].1),
            Err(i) => i,
        };
        let Some(source) = self.virama else {
            return Ok(0);
        };
        let mut virama = Glyph {
            id: run.font.glyph(source)?,
            source,
            ..g
        };
        virama.state.role = Virama;
        virama.state.class = run.font.class_or(virama.id, Class::Mark)?;
        let pair = if self.plan.old {
            [g, virama]
        } else {
            [virama, g]
        };
        let mut forms = 0;
        for (stage, bit) in [
            (indic_stage::PREF, PREBASE),
            (indic_stage::BLWF, BELOW),
            (indic_stage::PSTF, POST),
            (indic_stage::VATU, BELOW),
        ] {
            if forms & bit == 0 && self.joins(run, stage, &pair, f)? {
                forms |= bit
            }
        }
        f.step(self.forms.len() - slot + 1)?;
        grow(&mut self.forms, 1, f)?;
        self.forms.insert(slot, (g.id, forms));
        Ok(forms)
    }

    /// Give every glyph its place around the base letter and sort by place.
    fn arrange(&mut self, run: &mut Run<'a, '_>, f: &mut Fuel) -> Result<()> {
        let mut order = Vec::new();
        let mut limits = Vec::new();
        for (start, end) in syllables(&run.glyphs, f)? {
            let base = self.places(run, start, end, f)?;
            self.masks(run, start, base, end, f)?;
            let v = &mut run.glyphs[start..end];
            sort(v, &mut order, f)?;
            let moving = v.partition_point(|g| g.state.place <= Place::PreMatra);
            let reph = v.partition_point(|g| g.state.place < Place::PreMatra);
            let signs = &mut v[reph..moving];
            signs.reverse();
            for sign in signs.split_inclusive_mut(|g| g.state.role == Matra) {
                sign.reverse()
            }
            settle(&mut run.glyphs, start + moving..end, &mut limits, f)?
        }
        Ok(())
    }

    /// The number of glyphs at the start of the syllable that may form a reph.
    fn reph(&self, run: &Run<'a, '_>, start: usize, end: usize, f: &mut Fuel) -> Result<usize> {
        let v = &run.glyphs[start..end];
        let role = |i: usize| v.get(i).map_or(Other, |g| g.state.role);
        if role(0) == Repha {
            return Ok(1);
        }
        if role(0) != Ra || role(1) != Virama {
            return Ok(0);
        }
        let length = match self.rules.form {
            RephForm::Implicit | RephForm::Kannada if !joiner(role(2)) => 2,
            RephForm::Explicit if role(2) == Joiner => 3,
            _ => return Ok(0),
        };
        for group in [&v[..2], &v[..length]] {
            if self.joins(run, indic_stage::REPH, group, f)? {
                return Ok(length);
            }
        }
        Ok(0)
    }

    /// Give each glyph its place, and return the position of the base letter.
    /// When a joiner after a virama ends the search at once, a syllable that
    /// starts with a reph has Ra as its base.
    fn places(
        &mut self,
        run: &mut Run<'a, '_>,
        start: usize,
        end: usize,
        f: &mut Fuel,
    ) -> Result<usize> {
        let mut reph = start + self.reph(run, start, end, f)?;
        if self.rules.form == RephForm::Kannada
            && let [ra, virama, joiner, ..] = &mut run.glyphs[start..end]
            && (ra.state.role, virama.state.role) == (Ra, Virama)
            && joiner.state.role == Joiner
        {
            core::mem::swap(virama, joiner)
        }
        let mut base = if reph > start { start } else { end };
        let mut below = false;
        for i in (reph..end).rev() {
            f.step(1)?;
            let role = run.glyphs[i].state.role;
            if role == Joiner && i > reph && run.glyphs[i - 1].state.role == Virama {
                break;
            }
            if !stem(role) {
                continue;
            }
            base = i;
            let forms = self.forms(run, i, f)?;
            if forms & BELOW != 0 {
                below = true
            } else if forms == 0 || below {
                break;
            }
        }
        if base == start && reph < start + 3 {
            reph = start
        }
        let mut place = Place::Half;
        let mut inner = place;
        let mut group = base;
        for i in start..end {
            let role = run.glyphs[i].state.role;
            if i < reph {
                place = Place::Reph
            } else if role == Matra {
                if place != Place::PreMatra {
                    inner = place
                }
                place = self.rules.matra(run.glyphs[i].source);
                group = i + 1
            } else if matches!(role, Modifier | Accent) {
                if place != Place::End {
                    inner = place
                }
                place = if late(&run.glyphs[i..end]) {
                    self.rules.matra('ੀ')
                } else if run.glyphs[i].source == '\u{b01}' {
                    Place::BeforeSub
                } else {
                    Place::End
                };
                group = i + 1
            } else if role == Virama && place == Place::PreMatra {
                run.glyphs[i].state.place = inner;
                continue;
            } else if joiner(role) && place == Place::End {
                place = inner
            } else if i < base && stem(role) {
                place = Place::Half
            } else if i == base {
                place = Place::Base;
                group = i + 1
            } else if stem(role) {
                place = match self.forms(run, i, f)? {
                    0 if matches!(role, Vowel | Placeholder) => Place::Last,
                    0 if role == Medial => Place::AfterSub,
                    0 => Place::Base,
                    forms if forms & BELOW != 0 => Place::Below,
                    _ => Place::Post,
                };
                for g in &mut run.glyphs[group..i] {
                    g.state.place = place
                }
                group = i + 1
            }
            if i < base {
                place = place.min(Place::Half)
            }
            run.glyphs[i].state.place = place
        }
        Ok(base)
    }

    fn masks(
        &mut self,
        run: &mut Run<'a, '_>,
        start: usize,
        base: usize,
        end: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        let subjoined = self.rules.subjoined && !self.plan.old;
        let before = mask::HALF | if subjoined { mask::BLWF } else { 0 };
        let after = mask::BLWF | mask::ABVF | mask::PSTF;
        for (i, g) in (start..end).zip(&mut run.glyphs[start..end]) {
            g.state.mask |= match g.state.place {
                Place::Reph => mask::RPHF,
                _ if i < base => before,
                _ if i > base => after,
                _ => 0,
            }
        }
        let v = &mut run.glyphs[start..end];
        let mut apart = false;
        for g in v[..base - start].iter_mut().rev() {
            if g.state.role == NonJoiner {
                apart = true
            } else if apart {
                g.state.mask &= !mask::HALF;
                apart = !stem(g.state.role)
            }
        }
        if self.plan.old {
            run.merge(base, end, f)?;
            self.former(&mut run.glyphs[start..end], base - start)
        }
        for i in base.saturating_add(1)..end.saturating_sub(1) {
            let (letter, virama) = if self.plan.old {
                (i, i + 1)
            } else {
                (i + 1, i)
            };
            if run.glyphs[virama].state.role == Virama && self.forms(run, letter, f)? & PREBASE != 0
            {
                for g in &mut run.glyphs[i..i + 2] {
                    g.state.mask |= mask::PREF
                }
                break;
            }
        }
        Ok(())
    }

    /// Prepare a syllable for a font with the first generation of tags. Such a
    /// font expects the virama after each consonant that it joins to the base.
    fn former(&self, v: &mut [Glyph], base: usize) {
        if self.rules.rakar {
            for i in 1..base {
                if (v[i - 1].state.role, v[i].state.role) == (Ra, Virama)
                    && v.get(i + 1).is_some_and(|g| g.state.role != Joiner)
                {
                    v[i - 1].state.mask |= mask::BLWF;
                    v[i].state.mask |= mask::BLWF
                }
            }
        }
        let after = &v[base.min(v.len())..];
        let (Some(first), Some(last)) = (
            after.iter().position(|g| g.state.role == Virama),
            after.iter().rposition(|g| letter(g.state.role)),
        ) else {
            return;
        };
        let (first, last) = (base + first, base + last);
        let closed = v[last..].iter().any(|g| g.state.role == Virama);
        if first > last {
            return;
        }
        if !closed || self.rules.form != RephForm::Kannada {
            v[first].state.place = v[last].state.place;
            v[first..=last].rotate_left(1)
        }
    }

    /// Move the vowel signs, the reph and a pre-base consonant to their final
    /// places, now that the joined forms are known.
    fn finish(&self, run: &mut Run<'a, '_>, f: &mut Fuel) -> Result<()> {
        let mut limits = Vec::new();
        for (start, end) in syllables(&run.glyphs, f)? {
            f.step(end - start)?;
            let mut base = run.glyphs[start..end]
                .iter()
                .position(|g| g.state.place >= Place::Base)
                .map_or(end, |i| start + i);
            self.matra(run, start, base, end, f)?;
            base = self.reph_place(run, start, base, end, f)?;
            self.prebase(run, start, base, end, f)?;
            settle(&mut run.glyphs, start..end, &mut limits, f)?;
            let word = start == 0 || {
                let c = run.glyphs[start - 1].source;
                !matches!(
                    unicode::category(c),
                    unicode::Category::Lu
                        | unicode::Category::Ll
                        | unicode::Category::Lt
                        | unicode::Category::Lm
                        | unicode::Category::Lo
                        | unicode::Category::Mn
                        | unicode::Category::Mc
                        | unicode::Category::Me
                        | unicode::Category::Cf
                )
            };
            let first = &mut run.glyphs[start].state;
            if word && first.place == Place::PreMatra {
                first.mask |= mask::INIT
            }
        }
        Ok(())
    }

    /// The position after the last visible virama in `from..base`, unless a
    /// vowel sign follows. Without a base, the last glyph does not count.
    fn gap(&self, run: &Run<'a, '_>, from: usize, base: usize, end: usize) -> Option<usize> {
        let v = &run.glyphs;
        let last = base - usize::from(base == end);
        (from..last)
            .rev()
            .take_while(|&i| v[i].state.role != Matra)
            .find(|&i| {
                let next = i + 1 < base && v[i + 1].state.role == Joiner;
                visible(&v[i]) && !next
            })
            .map(|i| i + 1)
    }
    fn matra(
        &self,
        run: &mut Run<'a, '_>,
        start: usize,
        base: usize,
        end: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        let v = &run.glyphs[start..base];
        let Some(first) = v.iter().position(|g| g.state.place == Place::PreMatra) else {
            return Ok(());
        };
        let first = start + first;
        let count = run.glyphs[first..base]
            .iter()
            .take_while(|g| g.state.place == Place::PreMatra)
            .count();
        let target = if self.rules.inner {
            Some(base - usize::from(base == end))
        } else {
            self.gap(run, first + count, base, end)
        };
        match target {
            Some(target) => shift(run, first, count, target, f),
            None => Ok(()),
        }
    }
    fn reph_place(
        &self,
        run: &mut Run<'a, '_>,
        start: usize,
        base: usize,
        end: usize,
        f: &mut Fuel,
    ) -> Result<usize> {
        let Glyph { state, .. } = run.glyphs[start];
        let formed = state.role == Repha || state.ligated && !state.expanded;
        if state.place != Place::Reph || !formed {
            return Ok(base);
        }
        let halant = (start + 1..base).find(|&i| visible(&run.glyphs[i]));
        let target = match halant {
            Some(i) => i + 1 + usize::from(i + 1 < base && joiner(run.glyphs[i + 1].state.role)),
            None => {
                let mut target = base;
                while target < end && run.glyphs[target].state.place <= self.rules.reph {
                    target += 1
                }
                let sign = |g: &Glyph| g.state.role == Matra;
                if self.rules.reph == Place::AfterPost
                    && target > base + 1
                    && visible(&run.glyphs[target - 1])
                    && run.glyphs[base + 1..target - 1].iter().any(sign)
                {
                    target -= 1
                }
                target
            }
        };
        shift(run, start, 1, target, f)?;
        Ok(if target > base { base - 1 } else { base })
    }
    fn prebase(
        &self,
        run: &mut Run<'a, '_>,
        start: usize,
        base: usize,
        end: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(end - start)?;
        let v = &run.glyphs;
        let Some(at) = (base + 1..end).find(|&i| v[i].state.mask & mask::PREF != 0) else {
            return Ok(());
        };
        if !v[at].state.ligated || v[at].state.expanded {
            return Ok(());
        }
        let target = if self.rules.inner {
            base
        } else {
            (start..base)
                .rev()
                .find(|&i| v[i].state.place == Place::PreMatra || visible(&v[i]))
                .map_or(base, |i| i + 1)
        };
        run.glyphs[target..=at].rotate_right(1);
        Ok(())
    }
}

/// A virama that no lookup joined with a letter.
fn visible(g: &Glyph) -> bool {
    g.state.role == Virama && !g.state.ligated
}
fn syllables(v: &[Glyph], f: &mut Fuel) -> Result<Vec<(usize, usize)>> {
    f.step(v.len())?;
    let groups = || v.chunk_by(|a, b| a.state.syllable == b.state.syllable);
    let mut out = buffer(groups().count(), f)?;
    let mut start = 0;
    for group in groups() {
        out.push((start, start + group.len()));
        start += group.len()
    }
    Ok(out)
}
/// Move `count` glyphs at `from` so that they end just before `target`.
fn shift(
    run: &mut Run<'_, '_>,
    from: usize,
    count: usize,
    target: usize,
    f: &mut Fuel,
) -> Result<()> {
    if target <= from + count {
        return Ok(());
    }
    f.step(target - from)?;
    run.glyphs[from..target].rotate_left(count);
    Ok(())
}
/// Sort a syllable by place.
fn sort(v: &mut [Glyph], order: &mut Vec<(Place, usize)>, f: &mut Fuel) -> Result<()> {
    let place = |g: &Glyph| g.state.place;
    if !v.is_sorted_by_key(place) {
        rank(v, place, order, f)?;
        permute(v, order)
    }
    Ok(())
}
/// Join the clusters that traded places, so that clusters stay in text order.
fn settle(
    glyphs: &mut [Glyph],
    range: Range<usize>,
    limits: &mut Vec<usize>,
    f: &mut Fuel,
) -> Result<()> {
    let (v, after) = glyphs[range.start..].split_at_mut(range.len());
    if v.is_sorted_by_key(|g| g.start) {
        return Ok(());
    }
    f.step(v.len())?;
    limits.clear();
    grow(limits, v.len(), f)?;
    let mut least = usize::MAX;
    limits.extend(v.iter().rev().map(|g| {
        least = least.min(g.start);
        least
    }));
    limits.reverse();
    let mut from = 0;
    let mut most = 0;
    for i in 0..v.len() {
        most = most.max(v[i].start);
        if limits.get(i + 1).is_none_or(|&next| next > most) {
            for g in &mut v[from..=i] {
                g.start = limits[from]
            }
            from = i + 1;
        }
    }
    if let Some(last) = v.last() {
        for g in after.iter_mut().take_while(|g| g.start == most) {
            g.start = last.start
        }
    }
    Ok(())
}
