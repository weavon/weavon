use super::*;

/// The horizontal subtables of a `kern` table, from either header version.
struct Subtables<'a> {
    table: Table<'a>,
    at: usize,
    left: usize,
    wide: bool,
}
impl<'a> Subtables<'a> {
    fn new(table: Table<'a>) -> Result<Self> {
        let wide = table.u(0)? != 0;
        let (left, at) = if wide {
            (table.w(4)?, 8)
        } else {
            (table.n(2)?, 4)
        };
        Ok(Self {
            table,
            at,
            left,
            wide,
        })
    }
    /// Return the pairs of the next usable subtable.
    fn next(&mut self, f: &mut Fuel) -> Result<Option<Table<'a>>> {
        while self.left > 0 {
            f.step(1)?;
            self.left -= 1;
            let t = self.table.at(self.at)?;
            let (size, head, usable) = if self.wide {
                (t.w(0)?, 8, t.u(4)? == 0)
            } else {
                (t.n(2)?, 6, matches!(t.u(4)?, 1 | 9))
            };
            self.at += size.max(head);
            if usable {
                return t.at(head).map(Some);
            }
        }
        Ok(None)
    }
}
fn value(t: Table<'_>, left: u16, right: u16) -> Result<i32> {
    let key = usize::from(left) << 16 | usize::from(right);
    let (mut a, mut b) = (0, t.n(0)?);
    while a < b {
        let m = (a + b) / 2;
        let p = 8 + 6 * m;
        match t.w(p)?.cmp(&key) {
            core::cmp::Ordering::Less => a = m + 1,
            core::cmp::Ordering::Greater => b = m,
            core::cmp::Ordering::Equal => return t.i(p + 4),
        }
    }
    Ok(0)
}

impl Run<'_, '_> {
    /// Adjust each pair of letters from the `kern` table. Both glyphs take a
    /// half of the value, so that a mark on either of them keeps its place.
    pub fn kern(&mut self, f: &mut Fuel) -> Result<()> {
        let Some(table) = self.font.kern else {
            return Ok(());
        };
        let mut subtables = Subtables::new(table)?;
        while let Some(t) = subtables.next(f)? {
            let mut before: Option<usize> = None;
            for i in 0..self.glyphs.len() {
                f.step(1)?;
                let g = self.glyphs[i];
                if g.state.class == Class::Mark || g.state.veil != Veil::Visible {
                    continue;
                }
                if let Some(j) = before {
                    let (left, right) = if self.rtl { (i, j) } else { (j, i) };
                    let kern = value(t, self.glyphs[left].id, self.glyphs[right].id)?;
                    let half = kern >> 1;
                    for (at, part) in [(left, half), (right, kern - half)] {
                        let g = &mut self.glyphs[at];
                        g.advance = g.advance.checked_add(part).ok_or(Error::Limit)?
                    }
                    let g = &mut self.glyphs[right];
                    g.x = g.x.checked_add(kern - half).ok_or(Error::Limit)?
                }
                before = Some(i)
            }
        }
        Ok(())
    }
}
