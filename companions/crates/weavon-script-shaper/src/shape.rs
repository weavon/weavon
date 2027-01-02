use super::*;

use unicode::{bracket, extensions, mark, script};
mod indic;
mod joining;
mod normalize;
pub(crate) use indic::{Place, Role};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRun {
    pub start: usize,
    pub end: usize,
    pub script: Tag,
    pub level: u8,
    pub visual: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Shaped {
    pub glyphs: Vec<Glyph>,
    pub bidi: BidiMap,
    /// The first visual glyph of each scalar's cluster, or no glyph for controls.
    pub clusters: Vec<Option<usize>>,
    /// Scripts in the text that need syllable rules this crate does not have.
    /// Their glyphs stay in typing order.
    pub unsupported: Vec<Tag>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RubySpacing {
    pub width: i32,
    pub base_offset: i32,
    pub ruby_offset: i32,
}
pub fn ruby_spacing(base: i32, ruby: i32) -> Result<RubySpacing> {
    if base < 0 || ruby < 0 {
        return Err(Error::Invalid);
    }
    let width = base.max(ruby);
    Ok(RubySpacing {
        width,
        base_offset: (width - base) / 2,
        ruby_offset: (width - ruby) / 2,
    })
}
fn weak(tag: Tag) -> bool {
    matches!(&tag, b"zyyy" | b"zinh" | b"zzzz")
}
/// A character that belongs to the character before it.
fn extends(c: char) -> bool {
    mark(c) || matches!(c, '\u{200c}' | '\u{200d}')
}
/// Stands for the script of a mark, which is the script of its base.
const HELD: Tag = *b"held";
fn separator(c: char) -> bool {
    matches!(unicode::bidi(c), unicode::Bidi::B | unicode::Bidi::S)
}
/// Return logical script runs with UTF-8 byte bounds, level and first visual index.
pub fn itemize(text: &str, rtl: Option<bool>, f: &mut Fuel) -> Result<Vec<ScriptRun>> {
    runs(text, &bidi_map(text, rtl, f)?, f)
}

fn runs(text: &str, map: &BidiMap, f: &mut Fuel) -> Result<Vec<ScriptRun>> {
    f.step(text.len())?;
    let n = map.levels.len();
    let mut scripts = buffer(n, f)?;
    let mut brackets: Vec<(i32, Tag)> = Vec::new();
    let mut prev = *b"zyyy";
    let mut start = true;
    for c in text.chars() {
        let held = extends(c) && !start;
        start = separator(c);
        if held {
            scripts.push(HELD);
            continue;
        }
        let mut s = script(c);
        let pair = bracket(c);
        if pair < 0 {
            f.step(brackets.len())?;
            if let Some(j) = brackets.iter().rposition(|a| a.0 == c as i32) {
                s = brackets[j].1;
                brackets.truncate(j)
            }
        }
        let ex = extensions(c);
        if weak(s) && !weak(prev) && (ex.is_empty() || ex.contains(&prev)) {
            s = prev
        }
        if pair > 0 {
            push(&mut brackets, (pair, s), f)?
        }
        if !weak(s) {
            for a in brackets.iter_mut().rev() {
                if !weak(a.1) {
                    break;
                }
                a.1 = s
            }
            prev = s
        }
        scripts.push(s);
    }
    let mut next = *b"DFLT";
    let mut of_mark = *b"zyyy";
    for (s, c) in scripts.iter_mut().rev().zip(text.chars().rev()) {
        let own = script(c);
        if *s == HELD {
            if !weak(own) {
                of_mark = own
            }
            continue;
        }
        let of_mark = core::mem::replace(&mut of_mark, *b"zyyy");
        if weak(own) && !weak(of_mark) {
            *s = of_mark
        } else if weak(*s) {
            let ex = extensions(c);
            let stacks = unicode::indic(c) == unicode::Indic::ConsonantWithStacker;
            *s = if ex.is_empty() || ex.contains(&next) || stacks {
                next
            } else {
                ex[0]
            }
        }
        next = *s
    }
    for i in 1..n {
        if scripts[i] == HELD {
            scripts[i] = scripts[i - 1]
        }
    }
    let mut result: Vec<ScriptRun> = Vec::new();
    let mut level = map.base;
    for (i, (start, c)) in text.char_indices().enumerate() {
        if map.logical_to_visual[i].is_some() {
            level = map.levels[i]
        }
        if separator(c) {
            continue;
        }
        let visual = map.logical_to_visual[i].unwrap_or(usize::MAX);
        let s = scripts[i];
        let end = start + c.len_utf8();
        if let Some(prev) = result
            .last_mut()
            .filter(|r| r.level == level && r.script == s && r.end == start)
        {
            prev.end = end;
            prev.visual = prev.visual.min(visual)
        } else {
            push(
                &mut result,
                ScriptRun {
                    start,
                    end,
                    script: s,
                    level,
                    visual,
                },
                f,
            )?
        }
    }
    Ok(result)
}

/// The rules that a script follows.
pub(crate) fn engine(script: Tag) -> Engine {
    match &script {
        b"hang" => Engine::Hangul,
        b"deva" | b"beng" | b"guru" | b"gujr" | b"orya" | b"taml" | b"telu" | b"knda" | b"mlym" => {
            Engine::Indic
        }
        b"adlm" | b"arab" | b"chrs" | b"mand" | b"mani" | b"mong" | b"nkoo" | b"ougr" | b"phag"
        | b"phlp" | b"rohg" | b"sogd" | b"syrc" => Engine::Joined,
        _ => Engine::Standard,
    }
}
/// Scripts whose marks keep their spacing or whose pairs only GPOS adjusts.
fn syllabic(script: Tag) -> bool {
    matches!(&script, b"khmr" | b"mymr" | b"tibt" | b"thai" | b"laoo")
}
pub(crate) fn pairs(script: Tag) -> bool {
    engine(script) != Engine::Indic && !syllabic(script)
}
/// Report whether a character is a sign that takes a place in a syllable. Thai
/// and Lao signs stay in typing order.
fn sign(c: char) -> bool {
    use unicode::{Indic, Placement};
    let placed = unicode::placement(c) != Placement::Na;
    if !placed && unicode::indic(c) != Indic::InvisibleStacker {
        return false;
    }
    let script = script(c);
    !weak(script) && !matches!(&script, b"thai" | b"laoo")
}

/// Sort `v` by a key without changing the order of equal glyphs. `order` ends
/// up with the key and the former index of each glyph.
fn rank<K: Ord>(
    v: &[Glyph],
    key: impl Fn(&Glyph) -> K,
    order: &mut Vec<(K, usize)>,
    f: &mut Fuel,
) -> Result<()> {
    order.clear();
    grow(order, v.len(), f)?;
    order.extend(v.iter().enumerate().map(|(i, g)| (key(g), i)));
    let rounds = v.len().checked_ilog2().unwrap_or(0) as usize + 1;
    f.step(v.len().saturating_mul(rounds))?;
    order.sort_unstable();
    Ok(())
}
/// Move each glyph to its rank.
fn permute<K>(v: &mut [Glyph], order: &mut [(K, usize)]) {
    for first in 0..order.len() {
        let mut at = first;
        while order[at].1 != first {
            let next = core::mem::replace(&mut order[at].1, at);
            v.swap(at, next);
            at = next
        }
        order[at].1 = at
    }
}

impl<'a> Font<'a> {
    /// Shape a face at its default variation coordinates. Paragraph separators
    /// and formatting controls have no glyph. The caller supplies fallback faces.
    pub fn shape(&self, text: &str, options: &Options<'_>, f: &mut Fuel) -> Result<Shaped> {
        let bidi = bidi_map(text, options.direction, f)?;
        let mut items = runs(text, &bidi, f)?;
        f.step(
            items
                .len()
                .saturating_mul(items.len().checked_ilog2().unwrap_or(0) as usize + 1),
        )?;
        items.sort_unstable_by_key(|r| (r.visual, r.start));
        let mut glyphs = buffer(bidi.levels.len(), f)?;
        let mut plans: Vec<(Tag, bool, Plan<'a>)> = Vec::new();
        let mut unsupported = Vec::new();
        let mut run = Run {
            font: self,
            glyphs: Vec::new(),
            gap: 0..0,
            ligatures: 0,
            rtl: false,
            ppem: options.ppem,
            trail: Vec::new(),
            starts: Vec::new(),
        };
        for item in items {
            let rtl = item.level % 2 != 0;
            let known = plans.iter().position(|p| (p.0, p.1) == (item.script, rtl));
            let index = match known {
                Some(i) => i,
                None => {
                    let plan = Plan::new(self, item.script, rtl, options, f)?;
                    push(&mut plans, (item.script, rtl, plan), f)?;
                    plans.len() - 1
                }
            };
            let plan = &plans[index].2;
            let part = &text[item.start..item.end];
            if plan.engine == Engine::Standard
                && !unsupported.contains(&item.script)
                && part.chars().any(sign)
            {
                push(&mut unsupported, item.script, f)?
            }
            run.rtl = rtl;
            run.glyphs.clear();
            run.shape(part, &item, plan, options, f)?;
            grow(&mut glyphs, run.glyphs.len(), f)?;
            glyphs.extend_from_slice(&run.glyphs)
        }
        let clusters = clusters(text, &glyphs, bidi.levels.len(), f)?;
        Ok(Shaped {
            glyphs,
            bidi,
            clusters,
            unsupported,
        })
    }
}
impl<'a> Run<'a, '_> {
    /// Shape one script run into visual order.
    fn shape(
        &mut self,
        text: &str,
        item: &ScriptRun,
        plan: &Plan<'a>,
        options: &Options<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        grow(&mut self.glyphs, text.chars().count(), f)?;
        normalize::Mapper {
            run: self,
            engine: plan.engine,
            level: item.level,
            syllable: None,
        }
        .map(text, item.start, f)?;
        self.substitute(item.script, plan, f)?;
        self.position(item.script, plan, options, f)?;
        self.glyphs.retain(|g| g.state.veil == Veil::Visible);
        let first = self.glyphs.first().map(|g| g.start);
        for g in &mut self.glyphs {
            if Some(g.start) != first {
                break;
            }
            g.start = item.start
        }
        let mut end = item.end;
        for i in (0..self.glyphs.len()).rev() {
            if let Some(next) = self.glyphs.get(i + 1)
                && next.start > self.glyphs[i].start
            {
                end = next.start
            }
            self.glyphs[i].end = end
        }
        if self.rtl {
            self.glyphs.reverse()
        }
        Ok(())
    }

    fn substitute(&mut self, script: Tag, plan: &Plan<'a>, f: &mut Fuel) -> Result<()> {
        if plan.engine == Engine::Joined {
            joining::forms(&mut self.glyphs)
        }
        let mut reorder = None;
        if plan.engine == Engine::Indic {
            indic::parse(self, f)?;
            reorder = Some(indic::Reorder::new(plan, script))
        }
        for stage in 0..plan.stages {
            if let Some(reorder) = &mut reorder {
                reorder.pause(self, stage, f)?
            }
            if let Some(order) = &plan.gsub {
                for active in plan.feature(stage) {
                    self.apply(order.list, false, *active, f)?
                }
            }
        }
        Ok(())
    }

    fn position(
        &mut self,
        script: Tag,
        plan: &Plan<'a>,
        options: &Options<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(self.glyphs.len())?;
        for g in &mut self.glyphs {
            g.advance = self.font.horizontal(g.id)?.0;
            if let Some(width) = self.font.space(g.source, g.advance)? {
                g.advance = width
            }
            if options.compress_cjk && unicode::east(g.source) {
                let spare = g.advance / 2;
                match unicode::line(g.source) {
                    unicode::Line::Op => {
                        g.x -= spare;
                        g.advance -= spare
                    }
                    unicode::Line::Cl | unicode::Line::Is => g.advance -= spare,
                    _ => {}
                }
            }
        }
        if let Some(order) = &plan.gpos {
            for active in &order.lookups {
                self.apply(order.list, true, *active, f)?
            }
        }
        if plan.kern {
            self.kern(f)?
        }
        if !matches!(plan.engine, Engine::Indic | Engine::Hangul) && script != *b"khmr" {
            let placed = self.font.gpos.is_some();
            let mut letter = false;
            for g in &mut self.glyphs {
                let combining = unicode::category(g.source) == unicode::Category::Mn;
                let mark = g.state.class == Class::Mark
                    || combining && letter && !placed && !syllabic(script);
                letter |= !combining;
                if mark {
                    if !placed && !self.rtl {
                        g.x = g.x.checked_sub(g.advance).ok_or(Error::Limit)?
                    }
                    g.advance = 0
                }
            }
        }
        self.resolve(f)
    }
}

/// Find the first visual glyph for each character. Default ignorable
/// characters have none.
fn clusters(
    text: &str,
    glyphs: &[Glyph],
    count: usize,
    f: &mut Fuel,
) -> Result<Vec<Option<usize>>> {
    let mut clusters = buffer(count, f)?;
    clusters.resize(count, None);
    let mut starts = buffer(count, f)?;
    starts.extend(text.char_indices().map(|t| t.0));
    let mut previous = None;
    for (i, g) in glyphs.iter().enumerate() {
        if previous == Some((g.start, g.end)) {
            continue;
        }
        previous = Some((g.start, g.end));
        f.step(1 + starts.len().checked_ilog2().unwrap_or(0) as usize)?;
        let first = starts.partition_point(|&b| b < g.start);
        for k in first..starts.len() {
            if starts[k] >= g.end {
                break;
            }
            f.step(1)?;
            clusters[k].get_or_insert(i);
        }
    }
    for (slot, c) in clusters.iter_mut().zip(text.chars()) {
        if unicode::ignorable(c) {
            *slot = None
        }
    }
    Ok(clusters)
}
