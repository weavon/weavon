use super::*;

/// Glyph masks. A lookup runs on the glyphs that share a bit with it.
pub(crate) mod mask {
    pub const ALL: u32 = 1;
    pub const UNMIRRORED: u32 = 1 << 1;
    pub const WORD: u32 = 1 << 2;
    pub const ISOL: u32 = 1 << 3;
    pub const FINA: u32 = 1 << 4;
    pub const FIN2: u32 = 1 << 5;
    pub const FIN3: u32 = 1 << 6;
    pub const MEDI: u32 = 1 << 7;
    pub const MED2: u32 = 1 << 8;
    pub const INIT: u32 = 1 << 9;
    pub const RPHF: u32 = 1 << 10;
    pub const PREF: u32 = 1 << 11;
    pub const BLWF: u32 = 1 << 12;
    pub const ABVF: u32 = 1 << 13;
    pub const HALF: u32 = 1 << 14;
    pub const PSTF: u32 = 1 << 15;
    pub const LJMO: u32 = 1 << 16;
    pub const VJMO: u32 = 1 << 17;
    pub const TJMO: u32 = 1 << 18;
}

/// What a rule does at a zero width joiner or non-joiner that it does not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Joiners {
    /// Stop at both, except at a joiner in a context.
    Stop,
    /// Stop at both, except in a context.
    Context,
    /// Pass over a joiner, and over a non-joiner in a context.
    Pass,
}
/// A feature that is on by default, with the glyphs it can start on.
#[derive(Clone, Copy)]
pub(crate) struct Feature {
    tag: Tag,
    mask: u32,
    joiners: Joiners,
    /// Lookups stay inside one syllable.
    local: bool,
}
const fn on(tag: &Tag, mask: u32) -> Feature {
    Feature {
        tag: *tag,
        mask,
        joiners: Joiners::Pass,
        local: false,
    }
}
const fn all(tag: &Tag) -> Feature {
    on(tag, mask::ALL)
}
/// A joiner between two letters keeps the lookups of this feature off them.
const fn strict(tag: &Tag, mask: u32) -> Feature {
    Feature {
        joiners: Joiners::Context,
        ..on(tag, mask)
    }
}
const fn exact(tag: &Tag) -> Feature {
    strict(tag, mask::ALL)
}
const fn part(tag: &Tag, mask: u32) -> Feature {
    Feature {
        joiners: Joiners::Stop,
        local: true,
        ..on(tag, mask)
    }
}
const fn whole(tag: &Tag) -> Feature {
    Feature {
        local: true,
        ..all(tag)
    }
}
const MARKS: &[Feature] = &[
    all(b"abvm"),
    all(b"blwm"),
    exact(b"mark"),
    exact(b"mkmk"),
    all(b"curs"),
    all(b"dist"),
    all(b"kern"),
];
const VARIATION: &[Feature] = &[all(b"rvrn")];
const LEFT: &[Feature] = &[all(b"ltra"), all(b"ltrm")];
const RIGHT: &[Feature] = &[all(b"rtla"), on(b"rtlm", mask::UNMIRRORED)];
const COMPOSE: &[Feature] = &[all(b"ccmp"), all(b"locl")];
const SHARED: &[Feature] = &[all(b"rlig"), all(b"rclt"), all(b"clig")];
const COMMON: &[Feature] = &[all(b"liga"), all(b"calt")];
const HANGUL: &[Feature] = &[
    all(b"liga"),
    on(b"calt", mask::WORD),
    on(b"ljmo", mask::LJMO),
    on(b"vjmo", mask::VJMO),
    on(b"tjmo", mask::TJMO),
];
const ARABIC_COMPOSE: &[Feature] = &[exact(b"ccmp"), exact(b"locl")];
const ARABIC_LIGATURES: &[Feature] =
    &[exact(b"liga"), exact(b"clig"), all(b"rclt"), exact(b"mset")];
const PRESENTATION: &[Feature] = &[
    part(b"init", mask::INIT),
    part(b"pres", mask::ALL),
    part(b"abvs", mask::ALL),
    part(b"blws", mask::ALL),
    part(b"psts", mask::ALL),
    part(b"haln", mask::ALL),
    all(b"calt"),
];

/// Features that run together, in lookup order. Each stage sees the output of
/// the stage before it.
type Stage = &'static [&'static [Feature]];

const STANDARD_LEFT: &[Stage] = &[&[VARIATION], &[LEFT, COMPOSE, SHARED, COMMON, MARKS]];
const STANDARD_RIGHT: &[Stage] = &[&[VARIATION], &[RIGHT, COMPOSE, SHARED, COMMON, MARKS]];
const HANGUL_STAGES: &[Stage] = &[&[VARIATION], &[LEFT, COMPOSE, SHARED, HANGUL, MARKS]];
macro_rules! joined {
    ($direction:expr, $compose:expr, $form:ident, $($rest:expr),+) => {
        &[
            &[VARIATION],
            &[$direction],
            &[$compose],
            &[&[$form(b"isol", mask::ISOL)]],
            &[&[$form(b"fina", mask::FINA)]],
            &[&[$form(b"fin2", mask::FIN2)]],
            &[&[$form(b"fin3", mask::FIN3)]],
            &[&[$form(b"medi", mask::MEDI)]],
            &[&[$form(b"med2", mask::MED2)]],
            &[&[$form(b"init", mask::INIT)]],
            $($rest),+
        ]
    };
}
const ARABIC: &[Stage] = joined!(
    RIGHT,
    ARABIC_COMPOSE,
    strict,
    &[&[exact(b"rlig")]],
    &[&[exact(b"calt")]],
    &[ARABIC_LIGATURES, MARKS]
);
const SYRIAC: &[Stage] = joined!(
    RIGHT,
    ARABIC_COMPOSE,
    strict,
    &[&[exact(b"rlig"), exact(b"calt")]],
    &[ARABIC_LIGATURES, MARKS]
);
const JOINED_RIGHT: &[Stage] = joined!(RIGHT, COMPOSE, on, &[SHARED, COMMON, MARKS]);
const JOINED_LEFT: &[Stage] = joined!(LEFT, COMPOSE, on, &[SHARED, COMMON, MARKS]);
const INDIC: &[Stage] = &[
    &[VARIATION],
    &[LEFT],
    &[&[whole(b"locl"), whole(b"ccmp")]],
    &[&[part(b"nukt", mask::ALL)]],
    &[&[part(b"akhn", mask::ALL)]],
    &[&[part(b"rphf", mask::RPHF)]],
    &[&[part(b"rkrf", mask::ALL)]],
    &[&[part(b"pref", mask::PREF)]],
    &[&[part(b"blwf", mask::BLWF)]],
    &[&[part(b"abvf", mask::ABVF)]],
    &[&[part(b"half", mask::HALF)]],
    &[&[part(b"pstf", mask::PSTF)]],
    &[&[part(b"vatu", mask::ALL)]],
    &[&[part(b"cjct", mask::ALL)]],
    &[PRESENTATION, SHARED, MARKS],
];

/// The shaping rules that a script follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
    Standard,
    Hangul,
    Joined,
    Indic,
}
/// Stages of the Indic engine that the reordering passes run before or after.
pub(crate) mod indic_stage {
    pub const ARRANGE: usize = 3;
    pub const REPH: usize = 5;
    pub const PREF: usize = 7;
    pub const BLWF: usize = 8;
    pub const PSTF: usize = 11;
    pub const VATU: usize = 12;
    pub const FINISH: usize = 14;
}
fn stages(engine: Engine, script: Tag, rtl: bool) -> &'static [Stage] {
    match (engine, rtl) {
        (Engine::Standard, false) => STANDARD_LEFT,
        (Engine::Standard, true) => STANDARD_RIGHT,
        (Engine::Hangul, _) => HANGUL_STAGES,
        (Engine::Joined, true) if script == *b"arab" => ARABIC,
        (Engine::Joined, true) if script == *b"syrc" => SYRIAC,
        (Engine::Joined, true) => JOINED_RIGHT,
        (Engine::Joined, false) => JOINED_LEFT,
        (Engine::Indic, _) => INDIC,
    }
}

/// A lookup with everything that decides where it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Active {
    pub stage: usize,
    pub index: u16,
    pub mask: u32,
    /// The one-based alternate for GSUB type 3.
    pub alternate: u16,
    pub joiners: Joiners,
    pub local: bool,
}

/// The lookups of one layout table for a script and language, in the order
/// that they run.
#[derive(Clone)]
pub(crate) struct Order<'a> {
    pub list: Table<'a>,
    pub lookups: Vec<Active>,
}
#[derive(Clone)]
pub(crate) struct Plan<'a> {
    pub engine: Engine,
    /// The font uses the first generation of Indic tags, with the virama after
    /// each joined consonant.
    pub old: bool,
    pub stages: usize,
    pub gsub: Option<Order<'a>>,
    pub gpos: Option<Order<'a>>,
    /// The font positions pairs only through its `kern` table.
    pub kern: bool,
}

/// Script tags to try in order, from the newest rules to the oldest.
fn candidates(script: Tag) -> [Tag; 2] {
    match &script {
        b"deva" => [*b"dev2", script],
        b"beng" => [*b"bng2", script],
        b"gujr" => [*b"gjr2", script],
        b"guru" => [*b"gur2", script],
        b"knda" => [*b"knd2", script],
        b"mlym" => [*b"mlm2", script],
        b"orya" => [*b"ory2", script],
        b"taml" => [*b"tml2", script],
        b"telu" => [*b"tel2", script],
        b"mymr" => [*b"mym2", script],
        b"hira" => [*b"kana", script],
        b"laoo" => [*b"lao ", script],
        b"yiii" => [*b"yi  ", script],
        b"nkoo" => [*b"nko ", script],
        b"vaii" => [*b"vai ", script],
        _ => [script; 2],
    }
}
/// The chosen script table, with its tag when it is specific to the script.
type Choice<'a> = (Option<Tag>, Table<'a>);
fn choose<'a>(table: Table<'a>, script: Tag) -> Result<Option<Choice<'a>>> {
    let Some(scripts) = table.opt(4)? else {
        return Ok(None);
    };
    for tag in candidates(script) {
        if let Some(t) = scripts.named(tag)? {
            return Ok(Some((Some(tag), t)));
        }
    }
    for tag in [*b"DFLT", *b"dflt", *b"latn"] {
        if let Some(t) = scripts.named(tag)? {
            return Ok(Some(((tag == script).then_some(tag), t)));
        }
    }
    Ok(None)
}
fn language<'a>(script: Table<'a>, key: Option<Tag>, f: &mut Fuel) -> Result<Option<Table<'a>>> {
    if let Some(key) = key {
        for i in 0..script.n(2)? {
            f.step(1)?;
            if script.tag(4 + 6 * i)? == key {
                return script.sub(8 + 6 * i).map(Some);
            }
        }
    }
    script.opt(0)
}

impl<'a> Plan<'a> {
    pub fn new(
        font: &Font<'a>,
        script: Tag,
        rtl: bool,
        opts: &Options<'_>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let sub = font.gsub.map(|t| choose(t, script)).transpose()?.flatten();
        let pos = font.gpos.map(|t| choose(t, script)).transpose()?.flatten();
        let engine = shape::engine(script);
        let stages = stages(engine, script, rtl);
        let mut plan = Self {
            engine,
            old: engine == Engine::Indic && sub.is_some_and(|(tag, _)| tag == Some(script)),
            stages: stages.len(),
            gsub: None,
            gpos: None,
            kern: engine != Engine::Indic && shape::pairs(script) && setting(opts, *b"kern") != 0,
        };
        if let (Some(table), Some((_, script))) = (font.gsub, sub) {
            plan.gsub = order(table, script, stages, opts, f)?.map(|o| o.0)
        }
        if let (Some(table), Some((_, script))) = (font.gpos, pos)
            && let Some((order, kern)) = order(table, script, &[&[MARKS]], opts, f)?
        {
            plan.gpos = Some(order);
            plan.kern &= !kern
        }
        Ok(plan)
    }
    /// The planned GSUB lookups of one stage.
    pub fn feature(&self, stage: usize) -> &[Active] {
        let all = self.gsub.as_ref().map_or(&[][..], |o| &o.lookups);
        let start = all.partition_point(|a| a.stage < stage);
        &all[start..all.partition_point(|a| a.stage <= stage)]
    }
}
/// Find the feature replacements of a variable font that hold at its default
/// coordinates, which are all zero.
fn alternates<'a>(table: Table<'a>, f: &mut Fuel) -> Result<Option<Table<'a>>> {
    if table.u(2)? == 0 {
        return Ok(None);
    }
    let Some(t) = table.far(10)? else {
        return Ok(None);
    };
    'records: for i in 0..t.w(4)? {
        f.step(1)?;
        let row = 8 + 8 * i;
        if let Some(set) = t.far(row)? {
            for j in 0..set.n(0)? {
                f.step(1)?;
                let condition = set.wide(2 + 4 * j)?;
                if condition.u(0)? != 1 || condition.i(4)? > 0 || condition.i(6)? < 0 {
                    continue 'records;
                }
            }
        }
        return t.far(row + 4);
    }
    Ok(None)
}
fn alternate<'a>(t: Table<'a>, feature: u16) -> Result<Option<Table<'a>>> {
    let count = t.n(4)?;
    let i = t.search(6, count, 6, feature.into())?;
    let row = 6 + 6 * i;
    if i == count || t.u(row)? != feature {
        return Ok(None);
    }
    t.far(row + 2)
}
fn setting(opts: &Options<'_>, tag: Tag) -> u16 {
    opts.features
        .iter()
        .rev()
        .find(|a| a.0 == tag)
        .map_or(1, |a| a.1)
}
/// Collect the lookups of the enabled features, sort each stage by lookup
/// index and join duplicates. Also report whether the language has `kern`. In
/// Arabic and Syriac, a font with `rclt` runs `calt` along with the ligatures.
fn order<'a>(
    table: Table<'a>,
    script: Table<'a>,
    stages: &[Stage],
    opts: &Options<'_>,
    f: &mut Fuel,
) -> Result<Option<(Order<'a>, bool)>> {
    let (Some(lang), Some(features), Some(list)) = (
        language(script, opts.language, f)?,
        table.opt(6)?,
        table.opt(8)?,
    ) else {
        return Ok(None);
    };
    let alternates = alternates(table, f)?;
    let mut lookups = Vec::new();
    let mut kern = false;
    let mut variant = false;
    let required = lang.u(2)?;
    let count = lang.n(4)?;
    for i in 0..=count {
        f.step(1 + stages.len() + opts.features.len())?;
        let index = if i == count {
            required
        } else {
            lang.u(6 + 2 * i)?
        };
        if index == 0xffff || i < count && index == required {
            continue;
        }
        if index >= features.u(0)? {
            return Err(Error::Invalid);
        }
        let row = 2 + 6 * usize::from(index);
        let tag = features.tag(row)?;
        kern |= tag == *b"kern";
        variant |= tag == *b"rclt";
        let known = stages.iter().enumerate().find_map(|(stage, sets)| {
            let feature = sets.iter().flat_map(|s| s.iter()).find(|x| x.tag == tag)?;
            Some((stage, *feature))
        });
        let asked = opts.features.iter().any(|a| a.0 == tag);
        let value = setting(opts, tag);
        let (stage, feature) = match known {
            Some((stage, _)) if i == count => (stage, all(&tag)),
            None if i == count => (0, all(&tag)),
            _ if value == 0 => continue,
            Some(known) => known,
            None if asked => (stages.len() - 1, all(&tag)),
            None => continue,
        };
        let t = match alternates {
            Some(t) => alternate(t, index)?,
            None => None,
        };
        let t = match t {
            Some(t) => t,
            None => features.sub(row + 4)?,
        };
        let n = t.n(2)?;
        f.step(n)?;
        grow(&mut lookups, n, f)?;
        for j in 0..n {
            lookups.push(Active {
                stage,
                index: t.u(4 + 2 * j)?,
                mask: feature.mask,
                alternate: value.max(1),
                joiners: feature.joiners,
                local: feature.local,
            })
        }
    }
    if variant && let [.., alternates, _] = stages {
        let mut merged = alternates.iter().flat_map(|s| s.iter());
        if merged.any(|x| x.tag == *b"calt") {
            for a in &mut lookups {
                a.stage += usize::from(a.stage + 2 == stages.len())
            }
        }
    }
    let rounds = lookups.len().checked_ilog2().unwrap_or(0) as usize + 1;
    f.step(lookups.len().saturating_mul(rounds))?;
    lookups.sort_unstable_by_key(|a| (a.stage, a.index));
    lookups.dedup_by(|b, a| {
        let same = (a.stage, a.index) == (b.stage, b.index);
        if same {
            a.mask |= b.mask;
            a.alternate = a.alternate.max(b.alternate);
            a.joiners = a.joiners.min(b.joiners);
            a.local &= b.local
        }
        same
    });
    Ok(Some((Order { list, lookups }, kern)))
}
