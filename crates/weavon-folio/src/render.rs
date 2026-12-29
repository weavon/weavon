//! Pixel-grid rasterizer turning Folio's spring pose and Purl's thread into block cells.

use crate::canvas::{Canvas, CanvasError, Cell, Colour, QUADS, Style};
use crate::faces::draw_small_face;
use crate::folio::{EyeKind, Folio, FrameMetrics, RAIL, ROWS, SpringId, Theme, WIDE, nearest};

const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

const BOWS: [&[&str]; 6] = [
    &["KK"],
    &["..KK", "KKKK", "..KK"],
    &["..KKK", "KKK.K", "..KKK"],
    &[".KKKK.", "KK..KK", ".KKKK."],
    &[".KKKKK", "KKKKKK", ".KKKKK"],
    &[".KKKKKK", "KKKKKKK", ".KKKKKK"],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Pixel {
    K = 0,
    E = 1,
    T = 2,
    F = 3,
    W = 4,
    Empty = 5,
}

impl Pixel {
    const PRIORITY: [Self; 6] = [Self::K, Self::E, Self::T, Self::F, Self::W, Self::Empty];

    const fn from_byte(b: u8) -> Self {
        match b {
            b'K' => Self::K,
            b'E' => Self::E,
            b'T' => Self::T,
            b'F' => Self::F,
            b'W' => Self::W,
            _ => Self::Empty,
        }
    }

    const fn colour(self) -> Option<Colour> {
        match self {
            Self::W => Some(Colour::Paper),
            Self::K => Some(Colour::Ink),
            Self::E => Some(Colour::Fold),
            Self::T | Self::F | Self::Empty => None,
        }
    }
}

struct Grid {
    width: usize,
    pixels: Vec<Pixel>,
}

impl Grid {
    fn new(cols: usize) -> Self {
        let width = cols * 2;
        Self {
            width,
            pixels: vec![Pixel::Empty; ROWS * 8 * width],
        }
    }

    fn fill_box(&mut self, x0: f64, x1: f64, y0: f64, y1: f64, pixel: Pixel, high: i32) {
        let ix0 = nearest(x0).max(0) as usize;
        let ix1 = (nearest(x1).max(0) as usize).min(self.width);
        if ix1 <= ix0 {
            return;
        }
        let iy0 = nearest(y0 * 4.0).max(0) as usize;
        let iy1 = nearest(y1 * 4.0).min(high * 4).clamp(0, (ROWS * 8) as i32) as usize;
        for y in iy0..iy1 {
            let row_start = y * self.width;
            self.pixels[row_start + ix0..row_start + ix1].fill(pixel);
        }
    }

    fn art(
        &mut self,
        x: i32,
        y: i32,
        rows: &[&str],
        override_pixel: Option<Pixel>,
        high: i32,
        mirror: bool,
    ) {
        for (j, row) in rows.iter().enumerate() {
            for (i, &b) in row.as_bytes().iter().enumerate() {
                if b != b'.' {
                    let px = if mirror { x - i as i32 } else { x + i as i32 };
                    let pix = override_pixel.unwrap_or_else(|| Pixel::from_byte(b));
                    let yf = f64::from(y + j as i32);
                    self.fill_box(f64::from(px), f64::from(px + 1), yf, yf + 1.0, pix, high);
                }
            }
        }
    }

    fn art_owned(
        &mut self,
        x: i32,
        y: i32,
        rows: &[String],
        override_pixel: Option<Pixel>,
        high: i32,
    ) {
        for (j, row) in rows.iter().enumerate() {
            for (i, &b) in row.as_bytes().iter().enumerate() {
                if b != b'.' {
                    let px = x + i as i32;
                    let pix = override_pixel.unwrap_or_else(|| Pixel::from_byte(b));
                    let yf = f64::from(y + j as i32);
                    self.fill_box(f64::from(px), f64::from(px + 1), yf, yf + 1.0, pix, high);
                }
            }
        }
    }

    fn cell_columns(&self, col: usize, row: usize) -> ([Pixel; 8], [Pixel; 8]) {
        let mut left = [Pixel::Empty; 8];
        let mut right = [Pixel::Empty; 8];
        let px_left = 2 * col;
        let px_right = px_left + 1;
        for sub in 0..8 {
            let base = (8 * row + sub) * self.width;
            left[sub] = self.pixels[base + px_left];
            right[sub] = self.pixels[base + px_right];
        }
        (left, right)
    }
}

fn dominant_quadrant(part: &[Pixel]) -> Pixel {
    let mut best = Pixel::Empty;
    let mut best_count = 0usize;
    for candidate in Pixel::PRIORITY {
        let count = part.iter().filter(|&&p| p == candidate).count();
        if count > best_count {
            best = candidate;
            best_count = count;
        }
    }
    best
}

fn cell_glyph(left: [Pixel; 8], right: [Pixel; 8]) -> (char, Pixel, Pixel, bool) {
    let four_raw = [
        dominant_quadrant(&left[0..4]),
        dominant_quadrant(&right[0..4]),
        dominant_quadrant(&left[4..8]),
        dominant_quadrant(&right[4..8]),
    ];
    let mut distinct_raw = [Pixel::Empty; 4];
    let mut raw_len = 0usize;
    for p in four_raw {
        if !distinct_raw[..raw_len].contains(&p) {
            distinct_raw[raw_len] = p;
            raw_len += 1;
        }
    }
    let needs_three = raw_len > 2;

    if left == right {
        let mut cuts = [0usize; 7];
        let mut cut_count = 0usize;
        for i in 1..8 {
            if left[i] != left[i - 1] {
                cuts[cut_count] = i;
                cut_count += 1;
            }
        }
        if cut_count == 0 {
            return if left[0] == Pixel::Empty {
                (' ', Pixel::Empty, Pixel::Empty, needs_three)
            } else {
                ('█', left[0], Pixel::Empty, needs_three)
            };
        }
        if cut_count == 1 {
            let upper = left[0];
            let lower = left[7];
            let cut = cuts[0];
            if lower != Pixel::Empty {
                return (BLOCKS[8 - cut], lower, upper, needs_three);
            }
            let ch = if cut < 3 {
                '▔'
            } else if cut < 6 {
                '▀'
            } else {
                '█'
            };
            return (ch, upper, Pixel::Empty, needs_three);
        }
    }

    let mut four = four_raw;
    let mut kinds = distinct_raw;
    let mut kinds_len = raw_len;
    kinds[..kinds_len].sort_by_key(|&k| {
        let count = four.iter().filter(|&&p| p == k).count();
        (std::cmp::Reverse(count), k as u8)
    });
    if kinds_len > 2 {
        let keep0 = kinds[0];
        let keep1 = kinds[1];
        for slot in &mut four {
            if *slot != keep0 && *slot != keep1 {
                *slot = keep0;
            }
        }
        kinds_len = 2;
    }
    if kinds_len == 1 && kinds[0] == Pixel::Empty {
        return (' ', Pixel::Empty, Pixel::Empty, needs_three);
    }
    let mut inks = [Pixel::Empty; 2];
    let mut inks_len = 0usize;
    for &k in &kinds[..kinds_len] {
        if k != Pixel::Empty {
            inks[inks_len] = k;
            inks_len += 1;
        }
    }
    inks[..inks_len].sort_by_key(|&k| k as u8);
    let primary = inks[0];
    let secondary = if inks_len > 1 { inks[1] } else { Pixel::Empty };
    let mut mask = 0usize;
    for (i, &p) in four.iter().enumerate() {
        if p == primary {
            mask |= 1 << i;
        }
    }
    (QUADS[mask], primary, secondary, needs_three)
}

fn draw_ear(grid: &mut Grid, side: usize, top: f64, left: i32, e: f64, air: f64) {
    let rail_px = (RAIL * 2) as i32;
    let mut column = |i: i32, y0: f64, y1: f64, pixel: Pixel| {
        let x = if side == 0 {
            left + 2 * i
        } else {
            left + WIDE - 2 - 2 * i
        };
        let end_air = if y1 < 1.0 { air } else { 0.0 };
        grid.fill_box(
            f64::from(x),
            f64::from(x + 2),
            top + y0 - air,
            top + y1 - end_air,
            pixel,
            rail_px,
        );
    };

    if e >= -1.0 {
        if e < 0.0 {
            column(0, 0.0, -e, Pixel::Empty);
        }
        column(0, -e, 2.0, Pixel::E);
        column(1, -1.0 - e, 2.0, Pixel::E);
        column(2, -1.0 - e, 1.0 + (-e).max(0.0), Pixel::E);
    } else {
        let d = (-1.0 - e).min(1.2);
        let base = (1.0 - d).max(0.0);
        column(0, 0.0, base, Pixel::Empty);
        column(-1, base, 6.0 * d, Pixel::E);
        column(0, base, 2.0 + 2.0 * d, Pixel::E);
        if d < 0.5 {
            column(1, 0.0, 2.0 - 4.0 * d, Pixel::E);
            column(2, 0.0, 2.0 - 4.0 * d, Pixel::E);
        }
    }
}

fn draw_face(f: &Folio, grid: &mut Grid, top: i32, left: i32, rail: i32) {
    let fx = nearest(f.at(SpringId::Fx).clamp(-1.0, 1.0));
    let fy = nearest(f.at(SpringId::Fy));
    let tilt_i = nearest(f.at(SpringId::Tilt));
    for side in 0..2 {
        let mut kind = f.eye[side];
        let lid = f.lid[side];
        let lift = (tilt_i * if side == 0 { -1 } else { 1 }).min(0);
        if lid == 3 || (lid > 0 && !kind.is_lit()) {
            kind = EyeKind::Shut;
        }
        let (mut row, base_rows) = kind.bitmap();
        let mut owned_rows: Vec<&str>;
        let rows: &[&str] = if kind.is_lit() && lid > 0 {
            row += i32::from(lid);
            owned_rows = Vec::with_capacity(base_rows.len());
            if let Some(&first) = base_rows.first() {
                owned_rows.push(first);
            }
            if let Some(tail) = base_rows.get(usize::from(lid) + 1..) {
                owned_rows.extend_from_slice(tail);
            }
            &owned_rows
        } else {
            base_rows
        };
        let y = top + row + fy + lift;
        let x = if side == 0 {
            left + 3 + fx
        } else {
            left + WIDE - 4 + fx
        };
        grid.art(x, y, rows, Some(Pixel::K), rail, side == 1);

        let first = left + if side == 0 { 3 } else { 11 } + fx;
        if kind.is_low_light() {
            let side_look = if kind == EyeKind::Sly {
                nearest(f.at(SpringId::Gx).clamp(-1.0, 1.0))
            } else {
                0
            };
            grid.art(
                first + 2 + side_look,
                y + 5 - row,
                &["WW"],
                Some(Pixel::W),
                rail,
                false,
            );
        }
        if kind.is_lit() && lid == 0 {
            let inward = f.at(SpringId::Cross) * if side == 0 { 1.0 } else { -1.0 };
            let gx = nearest((f.at(SpringId::Gx) + inward).clamp(-1.0, 1.0));
            let gy = nearest(f.at(SpringId::Gy).clamp(-1.0, 1.0));
            let light = top + 4 + fy + lift + if kind == EyeKind::Wide { gy } else { gy.max(0) };
            if kind == EyeKind::Star {
                grid.art(
                    first + 1,
                    top + 4 + fy + lift,
                    &["WW"],
                    Some(Pixel::W),
                    rail,
                    false,
                );
                grid.art(
                    first + 4,
                    top + 5 + fy + lift,
                    &["W"],
                    Some(Pixel::W),
                    rail,
                    false,
                );
            } else {
                grid.art(first + 2 + gx, light, &["WW"], Some(Pixel::W), rail, false);
            }
        }
    }
    let nose_x = left + WIDE / 2 - 2 + nearest(1.6 * f.at(SpringId::Fx) + f.at(SpringId::Nose));
    grid.art(nose_x, top + 7 + fy, &["KKKK"], Some(Pixel::K), rail, false);
    let mouth = f.at(SpringId::Mouth);
    if mouth > 0.2 {
        let my = f64::from(top + 9 + fy);
        grid.fill_box(
            f64::from(nose_x),
            f64::from(nose_x + 4),
            my,
            my + mouth.max(1.0),
            Pixel::K,
            rail,
        );
    }
}

fn draw_bow(grid: &mut Grid, middle: i32, rail: i32, size: f64) {
    let idx = nearest(4.0 * size).clamp(0, (BOWS.len() - 1) as i32) as usize;
    let rows = BOWS[idx];
    let y = if rows.len() == 3 { rail - 3 } else { rail - 2 };
    grid.art(middle, y, rows, Some(Pixel::K), (ROWS * 2) as i32, false);
    grid.art(middle - 1, y, rows, Some(Pixel::K), (ROWS * 2) as i32, true);
}

fn draw_paw(grid: &mut Grid, mut x: i32, y: i32, height: f64, wide: bool) {
    let max_h = (ROWS * 2) as i32;
    if height > -0.5 {
        x -= x.rem_euclid(2);
        grid.fill_box(
            f64::from(x),
            f64::from(x + 4),
            f64::from(y),
            f64::from(y + 1),
            Pixel::E,
            max_h,
        );
    } else {
        let span = if wide { 6 } else { 4 };
        grid.fill_box(
            f64::from(x),
            f64::from(x + span),
            f64::from(y - 1),
            f64::from(y + 1),
            Pixel::E,
            max_h,
        );
    }
}

pub(crate) fn draw(f: &Folio, theme: Theme) -> Result<(Canvas, FrameMetrics), CanvasError> {
    let mut grid = Grid::new(f.cols);
    let rail = (2 * RAIL) as i32;
    let left = 2 * f.x();
    let air = f.air() / 4.0;
    let h = f.at(SpringId::H);
    let top = f64::from(rail) - 2.0 * h;

    for item in &f.thread {
        let (x, rows) = item.pixels();
        let y = rail - rows.len() as i32 + item.drop_offset();
        grid.art_owned(x, y, &rows, Some(Pixel::T), (ROWS * 2) as i32);
    }
    if f.hides_thread() {
        grid.fill_box(
            f64::from(left),
            f64::from(left + WIDE),
            0.0,
            f64::from(rail + 1),
            Pixel::Empty,
            (ROWS * 2) as i32,
        );
    }
    if top < f64::from(rail) {
        grid.fill_box(
            f64::from(left),
            f64::from(left + WIDE),
            top - air,
            f64::from(rail),
            Pixel::W,
            (ROWS * 2) as i32,
        );
    }

    let pull = (0.045 * f.speed(SpringId::H)).clamp(-0.7, 0.7);
    let mut min_ear_top = f64::INFINITY;
    for (side, key) in [(0usize, SpringId::EarL), (1usize, SpringId::EarR)] {
        let lean = 0.5 * f.at(SpringId::Tilt) * if side == 0 { 1.0 } else { -1.0 };
        let e = f.at(key).clamp(-2.1, 1.9) + lean - pull;
        min_ear_top = min_ear_top.min(top - 1.0 - e.max(0.0) - air);
        draw_ear(&mut grid, side, top, left, e, air);
    }

    draw_face(f, &mut grid, nearest(top), left, rail);

    if f.at(SpringId::Bow) > 0.05 && h > 5.4 {
        draw_bow(&mut grid, left + WIDE / 2, rail, f.at(SpringId::Bow));
    }
    if let Some((start, end)) = f.bar {
        grid.fill_box(
            f64::from(2 * start),
            f64::from(2 * nearest(end)),
            f64::from(rail),
            f64::from(rail + 1),
            Pixel::T,
            (ROWS * 2) as i32,
        );
    }
    if h > 0.6 {
        let paws = [
            (f.at(SpringId::Lx), f.at(SpringId::Ly)),
            (f.at(SpringId::Rx), f.at(SpringId::Ry)),
        ];
        for (px, py) in paws {
            let wide = py < -2.0 && (0.0..f64::from(WIDE - 5)).contains(&px);
            draw_paw(&mut grid, left + nearest(px), rail + nearest(py), py, wide);
        }
    }

    let (canvas, three_colour_cells) = rasterize(f, &grid, theme)?;
    Ok((
        canvas,
        FrameMetrics {
            min_ear_top,
            three_colour_cells,
        },
    ))
}

fn rasterize(f: &Folio, grid: &Grid, theme: Theme) -> Result<(Canvas, usize), CanvasError> {
    let mut canvas = Canvas::new(f.cols, ROWS);
    let mut kinds = vec![([Pixel::Empty; 8], [Pixel::Empty; 8]); ROWS * f.cols];
    let mut three_colour_cells = 0usize;

    for r in 0..ROWS {
        let row_slice = &grid.pixels[8 * r * grid.width..8 * (r + 1) * grid.width];
        if row_slice.iter().all(|&p| p == Pixel::Empty) {
            continue;
        }
        for c in 0..f.cols {
            let (left, right) = grid.cell_columns(c, r);
            let (ch, ink, back, needs_three) = cell_glyph(left, right);
            if needs_three {
                three_colour_cells += 1;
            }
            kinds[r * f.cols + c] = (left, right);
            if ch != ' ' {
                let style = Style {
                    fg: ink.colour(),
                    bg: back.colour(),
                    bold: false,
                    faint: ink == Pixel::F,
                };
                canvas.put(c as isize, r as isize, ch, style)?;
            }
        }
    }

    if theme != Theme::Dark {
        draw_outline(f, &mut canvas, &kinds)?;
    }
    draw_thin_thread(f, &mut canvas)?;
    if let Some(sleepy) = f.sleepy {
        draw_snore(f, &mut canvas, sleepy)?;
    }
    if let Some(small) = f.small {
        draw_small_face(&mut canvas, 0, (RAIL + 2) as isize, small.face, small.time)?;
    }
    let clock_label = format!("{}s", f.clock.round_ties_even() as i64);
    for span in &f.words {
        let style = Style {
            fg: None,
            bg: None,
            bold: span.bold,
            faint: span.faint,
        };
        if span.text.contains("{s}") {
            let replaced = span.text.replace("{s}", &clock_label);
            canvas.text(span.x, span.y, &replaced, style)?;
        } else {
            canvas.text(span.x, span.y, &span.text, style)?;
        }
    }

    Ok((canvas, three_colour_cells))
}

fn draw_snore(f: &Folio, canvas: &mut Canvas, sleepy: f64) -> Result<(), CanvasError> {
    for i in 0..3 {
        let age = sleepy - 0.6 - 0.9 * f64::from(i);
        if age > 0.0 {
            let step = ((age % 2.7) / 0.55) as i32;
            if step < 4 {
                let style = Style {
                    fg: None,
                    bg: None,
                    bold: false,
                    faint: step == 3 || step == 0,
                };
                canvas.put(
                    (f.x() + 11 + (step % 2)) as isize,
                    (4 - step) as isize,
                    'z',
                    style,
                )?;
            }
        }
    }
    Ok(())
}

fn draw_outline(
    f: &Folio,
    canvas: &mut Canvas,
    kinds: &[([Pixel; 8], [Pixel; 8])],
) -> Result<(), CanvasError> {
    const FULL: [Pixel; 8] = [Pixel::W; 8];
    let page_start = f.x();
    let page_end = page_start + WIDE / 2;
    let top = (RAIL * 8) as i32 - nearest(8.0 * f.at(SpringId::H) + f.air());
    let first = top.div_euclid(8);
    let cut = top.rem_euclid(8);
    let start_row = first.max(0) as usize;

    for c in page_start..page_end {
        if c < 0 || c >= f.cols as i32 {
            return Err(CanvasError::OutOfBounds {
                ch: '▏',
                x: c as isize,
                y: start_row as isize,
                cols: f.cols,
                rows: ROWS,
            });
        }
        let uc = c as usize;
        for r in start_row..RAIL {
            let (left, right) = kinds[r * f.cols + uc];
            if r as i32 == first && cut != 0 {
                let only_paper_or_empty = left.iter().all(|&p| p == Pixel::Empty || p == Pixel::W);
                let has_paper = left.contains(&Pixel::W);
                if left == right && only_paper_or_empty && has_paper {
                    let ch = if cut < 2 {
                        '▔'
                    } else if cut < 6 {
                        '─'
                    } else {
                        '▁'
                    };
                    let style = Style {
                        fg: Some(Colour::Ink),
                        bg: None,
                        bold: false,
                        faint: false,
                    };
                    canvas.put(c as isize, r as isize, ch, style)?;
                }
                continue;
            }
            if left != FULL || right != FULL {
                continue;
            }
            let above = r == 0 || kinds[(r - 1) * f.cols + uc].0[7] == Pixel::Empty;
            let edge = if r as i32 == first && above {
                Some('▔')
            } else if c == page_start {
                Some('▏')
            } else if c == page_end - 1 {
                Some('▕')
            } else {
                None
            };
            if let Some(ch) = edge {
                let style = Style {
                    fg: Some(Colour::Ink),
                    bg: Some(Colour::Paper),
                    bold: false,
                    faint: false,
                };
                canvas.put(c as isize, r as isize, ch, style)?;
            }
        }
    }
    Ok(())
}

fn draw_thin_thread(f: &Folio, canvas: &mut Canvas) -> Result<(), CanvasError> {
    let hides = f.hides_thread();
    let fx = f.x();
    let page_end = fx + WIDE / 2;
    let style = Style {
        fg: None,
        bg: None,
        bold: false,
        faint: f.faint,
    };
    for c in 0..f.long.max(0) {
        let uc = c as usize;
        let behind = hides && (fx..page_end).contains(&c);
        let occupied = canvas.get(uc, RAIL) != Some(Cell::PLAIN);
        let lifted = !behind && f.thread.iter().any(|item| item.lifts(c));
        if occupied || lifted {
            continue;
        }
        canvas.put(c as isize, RAIL as isize, '▔', style)?;
    }
    Ok(())
}
