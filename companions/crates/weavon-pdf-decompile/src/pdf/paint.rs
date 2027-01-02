//! Decide what a page shows. Hidden text moves to `Page::unpainted`.

use super::*;

/// A color in 8-bit RGB. `None` stands for a color that the reader cannot name.
pub(super) type Ink = Option<[u8; 3]>;
const PAPER: Ink = Some([255; 3]);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Space {
    Gray,
    Rgb,
    Cmyk,
    /// Amounts of named inks. Zero of every ink leaves the paper.
    Tint {
        black: bool,
    },
    Other,
}
impl Space {
    pub fn read(objects: &Objects<'_>, resources: &Value, name: &str) -> Result<Self> {
        if let Some(space) = Self::device(name) {
            return Ok(space);
        }
        let listed = match objects.get(resources, "ColorSpace")? {
            Some(spaces) => objects.get(spaces, name)?,
            None => None,
        };
        let Some(value) = listed else {
            return Ok(Self::Other);
        };
        let Value::Array(parts) = value else {
            return Ok(value
                .name()
                .ok()
                .and_then(Self::device)
                .unwrap_or(Self::Other));
        };
        let part = |i: usize| parts.get(i).map(|v| objects.resolve(v)).transpose();
        Ok(match part(0)?.map(Value::name).transpose()? {
            Some("ICCBased") => match part(1)?.and_then(|v| v.get("N")).map(Value::int) {
                Some(Ok(1)) => Self::Gray,
                Some(Ok(3)) => Self::Rgb,
                Some(Ok(4)) => Self::Cmyk,
                _ => Self::Other,
            },
            Some("Separation") => Self::Tint {
                black: part(1)?.map(Value::name).transpose()? == Some("Black"),
            },
            Some("DeviceN") => Self::Tint { black: false },
            Some(name) => Self::device(name).unwrap_or(Self::Other),
            None => Self::Other,
        })
    }
    fn device(name: &str) -> Option<Self> {
        Some(match name {
            "DeviceGray" | "CalGray" => Self::Gray,
            "DeviceRGB" | "CalRGB" => Self::Rgb,
            "DeviceCMYK" => Self::Cmyk,
            _ => return None,
        })
    }
    pub fn initial(self) -> Ink {
        match self {
            Self::Tint { black: false } | Self::Other => None,
            _ => Some([0; 3]),
        }
    }
    pub fn ink(self, args: &[Value]) -> Ink {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let parts = args
            .iter()
            .map(Value::num)
            .collect::<Result<Vec<_>>>()
            .ok()?;
        match (self, parts.as_slice()) {
            (Self::Gray, &[g]) => Some([byte(g); 3]),
            (Self::Rgb, &[r, g, b]) => Some([byte(r), byte(g), byte(b)]),
            (Self::Cmyk, &[c, m, y, k]) => {
                Some([c, m, y].map(|v| byte((1.0 - v.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0)))))
            }
            (Self::Tint { black: true }, &[k]) => Some([byte(1.0 - k); 3]),
            (Self::Tint { .. }, all) if all.iter().all(|&v| v == 0.0) => PAPER,
            _ => None,
        }
    }
}

/// The earlier variant hides more.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Alpha {
    Clear,
    Partial,
    Opaque,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Brush {
    pub space: Space,
    pub ink: Ink,
    pub alpha: Alpha,
}
impl Brush {
    pub const BLACK: Self = Self {
        space: Space::Gray,
        ink: Some([0; 3]),
        alpha: Alpha::Opaque,
    };
    pub fn set(&mut self, space: Space, args: &[Value]) {
        self.space = space;
        self.ink = space.ink(args);
    }
    fn exact(self) -> Ink {
        self.ink.filter(|_| self.alpha == Alpha::Opaque)
    }
}

/// An area that received color. `solid` areas are opaque and exactly this box.
struct Mark {
    runs_before: usize,
    area: Rect,
    ink: Ink,
    solid: bool,
}
struct Painted {
    atom: usize,
    ink: Ink,
}
pub(super) struct Canvas {
    pub page: Page,
    marks: Vec<Mark>,
    runs: Vec<Painted>,
}

enum Contrast {
    Hidden,
    Doubtful,
    Clear,
}
fn contrast(a: Ink, b: Ink) -> Contrast {
    let (Some(a), Some(b)) = (a, b) else {
        return Contrast::Doubtful;
    };
    match (0..3).map(|i| a[i].abs_diff(b[i])).max() {
        Some(0..=8) | None => Contrast::Hidden,
        Some(9..=40) => Contrast::Doubtful,
        _ => Contrast::Clear,
    }
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            page: Page {
                width,
                height,
                atoms: Vec::new(),
                unpainted: Vec::new(),
            },
            marks: Vec::new(),
            runs: Vec::new(),
        }
    }
    pub fn text(&mut self, atom: Atom, ink: Ink) {
        self.runs.push(Painted {
            atom: self.page.atoms.len(),
            ink,
        });
        self.page.atoms.push(atom);
    }
    pub fn mark(&mut self, area: Option<Rect>, brush: Brush, solid: bool) {
        if let Some(area) = area
            && area.w.min(area.h) >= 3000
            && brush.alpha != Alpha::Clear
        {
            self.marks.push(Mark {
                runs_before: self.runs.len(),
                area,
                ink: brush.exact(),
                solid: solid && brush.alpha == Alpha::Opaque,
            });
        }
    }
    /// Compare each run with the paint below and above it.
    pub fn finish(mut self, f: &mut Fuel) -> Result<Page> {
        let mut hidden = BTreeSet::new();
        for (i, painted) in self.runs.iter().enumerate() {
            f.step(self.marks.len() * 2 + 8)?;
            let above = self.marks.partition_point(|m| m.runs_before <= i);
            let atom = &mut self.page.atoms[painted.atom];
            let Paint::Text(run) = &mut atom.paint else {
                continue;
            };
            let core = if run.rotated {
                atom.bounds
            } else {
                let inset = (run.size / 10).min(atom.bounds.w / 4);
                Rect {
                    x: atom.bounds.x + inset,
                    y: run.baseline - run.size * 3 / 5,
                    w: (atom.bounds.w - 2 * inset).max(1),
                    h: (run.size * 3 / 5).max(1),
                }
            };
            let touching = |m: &&Mark| {
                m.area
                    .intersect(core)
                    .is_some_and(|r| r.w >= core.w / 20 && r.h >= core.h / 6)
            };
            let covers = |m: &Mark| m.solid && m.area.intersect(core) == Some(core);
            let mut covered = false;
            for m in self.marks[above..].iter().filter(touching) {
                covered |= covers(m);
                run.unproven = true;
            }
            let mut same = false;
            let mut clear = false;
            let mut see = |ink| match contrast(painted.ink, ink) {
                Contrast::Hidden => same = true,
                Contrast::Doubtful => run.unproven = true,
                Contrast::Clear => clear = true,
            };
            let mut open = true;
            for m in self.marks[..above].iter().rev().filter(touching) {
                see(m.ink);
                if covers(m) {
                    open = false;
                    break;
                }
            }
            if open {
                see(PAPER);
            }
            if covered || same && !clear && !run.unproven {
                hidden.insert(painted.atom);
            }
            run.unproven |= same;
        }
        if hidden.is_empty() {
            return Ok(self.page);
        }
        let mut place = Vec::with_capacity(self.page.atoms.len());
        let mut kept = Vec::with_capacity(self.page.atoms.len());
        for (i, mut atom) in self.page.atoms.into_iter().enumerate() {
            place.push(kept.len());
            atom.clip = atom.clip.map(|j| place[j]);
            if hidden.contains(&i) {
                self.page.unpainted.push(atom)
            } else {
                kept.push(atom)
            }
        }
        self.page.atoms = kept;
        Ok(self.page)
    }
}
