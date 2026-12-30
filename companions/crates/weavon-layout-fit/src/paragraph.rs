use super::*;
use core::ops::Range;
use shape::Measure;
use text::{Chunk, Story};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruby {
    pub base: String,
    pub reading: String,
    pub x: Sp,
    pub baseline: Sp,
    pub runs: Vec<RunPlacement>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub logical: String,
    pub runs: Vec<RunPlacement>,
    pub ruby: Vec<Ruby>,
    pub width: Sp,
    pub height: Sp,
    pub baseline: Sp,
    pub protrusion: Sp,
    pub hyphenated: bool,
    pub end: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    pub lines: Vec<Line>,
    pub demerits: u128,
    pub looseness: i32,
    pub penalty: u128,
}
fn check_ink(runs: &[RunPlacement], advance: Sp, baseline: Sp, height: Sp) -> Result<()> {
    for r in runs {
        for b in r.ink.iter().flatten() {
            let x = add(r.x, b.x)?;
            let y = add(baseline, b.y)?;
            if x.0 < 0 || add(x, b.width)? > advance || y.0 < 0 || add(y, b.height)? > height {
                return Err(Error::ClippedInk);
            }
        }
    }
    Ok(())
}

pub(crate) struct Measures<'a> {
    pub input: Option<&'a ValidatedFit>,
    pub width: Sp,
    pub margin: Sp,
    pub windows: Vec<breaks::Window>,
}

struct Fragment<'a> {
    span: Range<usize>,
    lang: Language,
    rtl: Option<bool>,
    ruby: Option<&'a str>,
}

fn fragments<'a>(
    text: &str,
    chunks: &[Chunk<'a>],
    origin: usize,
    direction: TextDirection,
    f: &mut Fuel,
) -> Result<Vec<Fragment<'a>>> {
    require(!chunks.is_empty(), "empty line")?;
    if let [c] = chunks
        && c.language.direction() == direction
    {
        return Ok(vec![Fragment {
            span: 0..text.len(),
            lang: c.language,
            rtl: None,
            ruby: c.ruby,
        }]);
    }
    let mut visual = Vec::new();
    for run in visual_runs(text, direction, f)? {
        let first = visual.len();
        let begin = origin + run.start;
        let finish = origin + run.end;
        f.step(1 + chunks.len().ilog2() as usize)?;
        let index = chunks.partition_point(|c| c.span.end <= begin);
        for c in chunks[index..].iter().take_while(|c| c.span.start < finish) {
            f.step(1)?;
            f.reserve(48)?;
            let start = begin.max(c.span.start) - origin;
            let end = finish.min(c.span.end) - origin;
            visual.push(Fragment {
                span: start..end,
                lang: c.language,
                rtl: Some(run.direction() == TextDirection::Rtl),
                ruby: c.ruby,
            });
        }
        if run.direction() == TextDirection::Rtl {
            visual[first..].reverse();
        }
    }
    Ok(visual)
}

impl Measure<'_> {
    pub fn content_width(
        &mut self,
        para: &Paragraph,
        a: &Assignment<'_>,
        m: Micro<'_>,
        f: &mut Fuel,
    ) -> Result<(Sp, Sp)> {
        let story = Story::new(para, a, self.p, f)?;
        let end = story.cuts.len() - 1;
        let whole = self.line(&story, 0..end, m, f)?.width;
        if end == 1 {
            return Ok((whole, whole));
        }
        let mut min = Sp::ZERO;
        for i in 0..end {
            min = min.max(self.line(&story, i..i + 1, m, f)?.width);
        }
        Ok((min, whole.max(min)))
    }

    pub fn paragraph(
        &mut self,
        para: &Paragraph,
        a: &Assignment<'_>,
        m: Micro<'_>,
        measures: Measures<'_>,
        f: &mut Fuel,
    ) -> Result<Vec<Lines>> {
        if measures.width.0 <= 0 {
            return Err(Error::Unbreakable);
        }
        let story = Story::new(para, a, self.p, f)?;
        let end = story.cuts.len() - 1;
        if self.p.looseness == [0] {
            match self.line(&story, 0..end, m, f) {
                Ok(line)
                    if line.width <= measures.width
                        && measures.windows.iter().all(|w| line.width <= w.width) =>
                {
                    return Ok(vec![Lines {
                        lines: vec![line],
                        demerits: 100,
                        looseness: 0,
                        penalty: 0,
                    }]);
                }
                Err(Error::ClippedInk) if end > 1 => {}
                Err(e) => return Err(e),
                _ => {}
            }
        }
        breaks::search(self, &story, m, &measures, f)
    }

    pub(crate) fn line(
        &mut self,
        story: &Story<'_>,
        span: Range<usize>,
        m: Micro<'_>,
        f: &mut Fuel,
    ) -> Result<Line> {
        let bounds = story.span(span.start, span.end);
        let open = &story.cuts[span.start].isolates;
        let cut = &story.cuts[span.end];
        let hyphenated = cut.hyphen;
        let len = open.len() + bounds.len() + usize::from(hyphenated) + cut.isolates.len();
        f.reserve(len)?;
        f.step(len)?;
        let mut logical = String::with_capacity(len);
        logical.push_str(open);
        logical.push_str(&story.text[bounds.clone()]);
        if hyphenated {
            logical.push('-');
        }
        logical.extend(cut.isolates.chars().map(|_| '\u{2069}'));
        let a = story.chunks.partition_point(|c| c.span.end <= bounds.start);
        let b = story.chunks.partition_point(|c| c.span.start < bounds.end);
        let chunks = &story.chunks[a..b];
        let origin = bounds
            .start
            .checked_sub(open.len())
            .ok_or(Error::Mismatch)?;
        let visual = fragments(&logical, chunks, origin, story.direction, f)?;
        let (mut runs, mut advance, mut above, mut below) =
            (Vec::new(), Sp::ZERO, Sp::ZERO, Sp::ZERO);
        let mut ruby = Vec::new();
        let mut ruby_height = Sp::ZERO;
        let em = self.p.em;
        for part in visual {
            let segment = &logical[part.span];
            let shaped = self.shape_run(segment, part.lang, em, m, part.rtl, f)?;
            if !runs.is_empty() {
                advance = add(advance, m.track(em)?)?;
            }
            above = above.max(shaped.above);
            below = below.max(shaped.below);
            let mut x = advance;
            let mut w = shaped.width;
            if let Some(reading) = part.ruby {
                let annotation = self.shape(reading, part.lang, Sp((em.0 / 2).max(1)), m, f)?;
                let band = annotation.height()?;
                check_ink(&annotation.runs, annotation.width, annotation.above, band)?;
                ruby_height = ruby_height.max(band);
                w = w.max(annotation.width);
                ruby.push(Ruby {
                    base: segment.into(),
                    reading: reading.into(),
                    x: add(advance, Sp((w.0 - annotation.width.0) / 2))?,
                    baseline: annotation.above,
                    runs: annotation.runs,
                });
                x = add(advance, Sp((w.0 - shaped.width.0) / 2))?;
            }
            for mut run in shaped.runs {
                run.x = add(run.x, x)?;
                runs.push(run);
            }
            advance = add(advance, w)?;
        }
        require(!runs.is_empty(), "empty line metrics")?;
        let body = m.height(add(above, below)?)?;
        let height = add(body, ruby_height)?;
        let baseline = add(
            Sp(ratio(above.0, m.at.leading, m.domain.leading.denominator)?),
            ruby_height,
        )?;
        check_ink(&runs, advance, baseline, height)?;
        Ok(Line {
            logical,
            runs,
            ruby,
            width: advance,
            height,
            baseline,
            protrusion: Sp::ZERO,
            hyphenated,
            end: span.end,
        })
    }
}
