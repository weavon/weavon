use super::*;
use shape::Place;

impl<'a> Vm<'a, '_, '_> {
    /// Give a glyph a new ID. `class` applies when the font has no classes.
    fn replace(&mut self, i: usize, id: u16, class: Class) -> Result<()> {
        let class = self.run.font.class_or(id, class)?;
        let g = self.run.glyph_mut(i);
        g.id = id;
        g.state = State {
            class,
            veil: Veil::Visible,
            ..g.state
        };
        Ok(())
    }
    pub(super) fn substitute(
        &mut self,
        kind: u16,
        h: Hit<'a>,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let Hit { l, t, at, ix } = h;
        let Glyph { id, state, .. } = *self.run.glyph(at);
        let id = match (kind, t.u(0)?) {
            (1, 1) => id.wrapping_add(t.u(4)?),
            (1, 2) => {
                if ix >= t.n(4)? {
                    return Ok(None);
                }
                t.u(6 + ix * 2)?
            }
            (2, 1) => return self.expand(at, t.item(4, ix)?, f).map(Some),
            (3, 1) => {
                let set = t.item(4, ix)?;
                let index = self.active.alternate;
                if index > set.u(0)? {
                    return Ok(None);
                }
                set.u(2 * usize::from(index))?
            }
            (4, 1) => {
                let set = t.item(4, ix)?;
                let first = self.run.trail.len();
                for j in 0..set.n(0)? {
                    f.step(1)?;
                    let rule = set.item(0, j)?;
                    let next = self.ligature(l, at, rule, f)?;
                    self.run.trail.truncate(first);
                    if next.is_some() {
                        return Ok(next);
                    }
                }
                return Ok(None);
            }
            (8, 1) => {
                let mut p = 4;
                for back in [true, false] {
                    let mut step = Step {
                        at,
                        back,
                        phase: Phase::Context,
                    };
                    let n = t.n(p)?;
                    p += 2;
                    for _ in 0..n {
                        let coverage = t.sub(p)?;
                        let test = |g: &Glyph| Ok(coverage.coverage(g.id)?.is_some());
                        let Some(next) = self.seek(l, step, f, test)? else {
                            return Ok(None);
                        };
                        step.at = next;
                        p += 2
                    }
                }
                if ix >= t.n(p)? {
                    return Ok(None);
                }
                t.u(p + 2 + 2 * ix)?
            }
            _ => return Err(Error::Unsupported),
        };
        self.replace(at, id, state.class)?;
        Ok(Some(at + 1))
    }

    fn expand(&mut self, at: usize, parts: Table<'a>, f: &mut Fuel) -> Result<usize> {
        let count = parts.n(0)?;
        parts.cut(2, count * 2)?;
        f.step(count)?;
        let glyph = *self.run.glyph(at);
        let class = match glyph.state.class {
            Class::Ligature => Class::Base,
            class => class,
        };
        if count == 0 {
            if at == 0 {
                self.run.merge(0, 2, f)?
            }
            self.run.remove(at, at + 1, f)?;
            return Ok(at);
        }
        self.run.insert(at, glyph, count - 1, f)?;
        for k in 0..count {
            self.replace(at + k, parts.u(2 + 2 * k)?, class)?;
            let g = self.run.glyph_mut(at + k);
            if count > 1 {
                g.state.expanded = true;
                if class != Class::Mark {
                    g.ligature = 0;
                    g.components = 1
                }
                if g.ligature == 0 {
                    g.component = u16::try_from(k + 1).map_err(|_| Error::Limit)?
                }
            }
        }
        Ok(at + count)
    }

    /// Match the rest of a ligature rule. Marks join only when they sit on the
    /// same letter of the same ligature.
    fn ligature(
        &mut self,
        l: Lookup<'a>,
        at: usize,
        rule: Table<'a>,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let count = rule.n(2)?;
        let head = *self.run.glyph(at);
        if count == 1 {
            self.replace(at, rule.u(0)?, head.state.class)?;
            return Ok(Some(at + 1));
        }
        if count == 0 {
            return Err(Error::Invalid);
        }
        let first = self.run.trail.len();
        push(&mut self.run.trail, at, f)?;
        let mut last = at;
        for k in 1..count {
            let id = rule.u(2 + 2 * k)?;
            let test = |g: &Glyph| {
                let together = if head.state.held {
                    (g.ligature, g.component) == (head.ligature, head.component)
                } else {
                    !g.state.held || g.ligature == head.ligature
                };
                Ok(g.id == id && together)
            };
            let Some(next) = self.seek(l, Step::input(last), f, test)? else {
                return Ok(None);
            };
            last = next;
            push(&mut self.run.trail, last, f)?
        }
        self.ligate(first, rule.u(0)?, f).map(Some)
    }

    /// Join the glyphs on the trail. A mark that stays behind remembers the
    /// letter that it belongs to.
    fn ligate(&mut self, first: usize, id: u16, f: &mut Fuel) -> Result<usize> {
        let run = &mut *self.run;
        let used = &run.trail[first..];
        let (at, last) = (used[0], used[used.len() - 1]);
        let letters = |g: &Glyph| g.state.class != Class::Mark;
        let mut parts = used.iter().map(|&i| *run.glyph(i)).filter(letters);
        let head = *run.glyph(at);
        let (kept, joined) = match parts.next() {
            Some(letter) => (letter, !letters(&head) || parts.next().is_some()),
            None => (head, false),
        };
        let mut result = Glyph {
            ligature: kept.ligature,
            component: kept.component,
            components: kept.components,
            source: kept.source,
            ..head
        };
        let mut class = kept.state.class;
        if used
            .iter()
            .any(|&i| run.glyph(i).state.place == Place::Base)
        {
            result.state.place = Place::Base
        }
        if joined {
            run.ligatures = run.ligatures.checked_add(1).ok_or(Error::Limit)?;
            result.ligature = run.ligatures;
            result.component = 0;
            result.components = 0;
            class = Class::Ligature
        }
        let mut previous = Glyph {
            components: 0,
            ligature: 0,
            ..head
        };
        let mut write = at + 1;
        let mut used = first;
        for i in at..run.len() {
            f.step(1)?;
            let mut g = *run.glyph(i);
            if run.trail.get(used) == Some(&i) {
                used += 1;
                if joined && letters(&g) {
                    result.components = result
                        .components
                        .checked_add(g.components)
                        .ok_or(Error::Limit)?;
                    previous = g
                }
                continue;
            }
            if i > last && (!joined || letters(&g) && g.state.veil == Veil::Visible) {
                break;
            }
            if joined {
                let own = previous.ligature != 0 && previous.ligature == g.ligature;
                let before = result.components - previous.components;
                g.component = match g.component {
                    k if own && k > 0 => before + k.min(previous.components),
                    _ => result.components,
                };
                g.ligature = result.ligature;
                g.state.held |= i < last
            }
            *run.glyph_mut(i) = g
        }
        let end = last + 1;
        run.merge(at, end, f)?;
        result.start = run.glyph(at).start;
        used = first + 1;
        for i in at + 1..end {
            if run.trail.get(used) == Some(&i) {
                used += 1
            } else {
                *run.glyph_mut(write) = *run.glyph(i);
                write += 1
            }
        }
        run.remove(write, end, f)?;
        result.state.ligated = true;
        result.state.expanded = false;
        *run.glyph_mut(at) = result;
        self.replace(at, id, class)?;
        Ok(write)
    }
}
