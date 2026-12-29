//! Render command gestures once. The interactive engine stays available to
//! library users without linking its move library into each CLI invocation.

include!("src/engine.rs");
include!("src/motion.rs");

use std::io;
use std::path::PathBuf;

fn glyph(cell: Cell) -> u8 {
    let mask = match cell.ch {
        '▁' | '▂' | '▃' | '▅' => 12,
        '▆' | '▇' => 15,
        '▔' => 3,
        c => QUADS.iter().position(|&q| q == c).unwrap_or(0) as u8,
    };
    let mask = if cell.style.fg == Some(Colour::Ink) && cell.style.bg == Some(Colour::Paper) {
        15 - mask
    } else {
        mask
    };
    let accent = cell.style.fg == Some(Colour::Fold) || cell.ch == '▔';
    mask | (u8::from(accent) << 4)
}

fn clip(motion: Motion, event: Event, data: &mut Vec<u8>) -> io::Result<()> {
    let mut artist = Director::new(Folio::new(COMPACT_COLS), 7, Life::default());
    artist.react(event);
    let mut previous = [0; WIDTH * HEIGHT];
    for frame in 0..=motion.last_tick() {
        let steps = if motion == Motion::Welcome { 10 } else { 6 };
        for _ in 0..steps {
            artist.step(false);
        }
        if motion == Motion::Welcome && frame == TICKS {
            artist.finish_immediately(Event::Start);
            artist.folio.look(0.6, 0.);
            for _ in 0..20 {
                artist.folio.step(1. / f64::from(FPS));
            }
        }
        artist.folio.words.clear();
        let canvas = artist.folio.frame(Theme::Dark).map_err(io::Error::other)?;
        let mut start = 0;
        for (i, old) in previous.iter_mut().enumerate() {
            let value = if frame == 0 && motion == Motion::Welcome {
                0
            } else {
                glyph(
                    canvas
                        .get(i % WIDTH + COMPACT_COLS - WIDTH, i / WIDTH)
                        .unwrap_or(Cell::PLAIN),
                )
            };
            if value != *old {
                // Each change holds five glyph bits and a gap of zero to six.
                // Longer gaps start with a count of seven-cell skips.
                let mut gap = i - start;
                while gap >= 7 {
                    let skips = (gap / 7).min(31);
                    data.push(skips as u8);
                    gap -= skips * 7;
                }
                data.push((((gap + 1) as u8) << 5) | value);
                *old = value;
                start = i + 1;
            }
        }
        data.push(0);
    }
    Ok(())
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=src");
    let path = PathBuf::from(std::env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?);
    let mut bytes = vec![0; 14];
    for (motion, event) in [
        (Motion::Welcome, Event::Start),
        (Motion::Convert, Event::Convert),
        (Motion::Build, Event::Build),
        (Motion::Wait, Event::Move(MoveId::LookAround)),
        (Motion::Change, Event::Change),
        (Motion::Success, Event::Done { seconds: 2.0 }),
        (Motion::Failure, Event::Error),
    ] {
        let offset = u16::try_from(bytes.len()).map_err(io::Error::other)?;
        let at = motion as usize * 2;
        bytes[at..at + 2].copy_from_slice(&offset.to_le_bytes());
        clip(motion, event, &mut bytes)?;
    }
    std::fs::write(path.join("command.bin"), bytes)
}
