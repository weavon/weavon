//! The inline renderer owns neither the terminal nor its input stream.

use weavon_folio::command::{Motion, Palette, height};
use weavon_folio::{ColorDepth, FrameDiff, TerminalGuard};

fn palette() -> Palette {
    Palette::new(ColorDepth::Color16, "", "")
}

#[test]
fn the_last_welcome_frame_fits_the_smallest_drawing() {
    let rows = Motion::Welcome.rows(1.6, 12, palette());
    assert_eq!(rows, Motion::Welcome.rows(60., 12, palette()));
    let plain = rows
        .iter()
        .map(|row| row.replace("\x1b[35m", "").replace("\x1b[39m", ""))
        .collect::<Vec<_>>();
    assert_eq!(
        plain,
        [
            " ▄██▄▄▄▄██▄ ",
            " ██▄████▄██ ",
            " ██▛▀▜█▛▀▜█ ",
            " ███▝▘██▝▘█ ",
            " ██▙▄▞▀▚▄▟█ ",
            " ██████████ ",
            "▀▀▀▀▀▀▀▀▀▀▀▀",
        ]
    );
}

#[test]
fn work_repeats_and_reactions_settle_at_every_size() {
    for width in [12, 16, 20, 24] {
        for motion in [Motion::Convert, Motion::Build, Motion::Wait] {
            let start = motion.rows(0., width, palette());
            assert_eq!(start.len(), height(width));
            assert_eq!(start, motion.rows(1.6, width, palette()));
            assert!((1..16).any(|i| motion.rows(i as f32 / 10., width, palette()) != start));
        }
        for motion in [Motion::Change, Motion::Success, Motion::Failure] {
            let last = motion.rows(1.6, width, palette());
            assert_eq!(last, motion.rows(10., width, palette()));
            assert!(last.iter().all(|row| !row.contains("\x1b[?")));
        }
    }
}

#[test]
fn a_resize_and_interrupted_draw_clear_only_the_frame_and_ink() {
    let mut frame = FrameDiff::new(1);
    let mut output = String::new();
    frame.inline(vec!["abcd".into(), "efgh".into()], 6, str::len, &mut output);
    output.clear();
    frame.inline(Vec::new(), 2, str::len, &mut output);
    assert_eq!(output, "\r\x1b[3A\x1b[J");
    let mut bytes = Vec::new();
    {
        let mut guard = TerminalGuard::inline(&mut bytes);
        guard.writer_mut().extend_from_slice(output.as_bytes());
    }
    assert_eq!(bytes, b"\r\x1b[3A\x1b[J\x1b[0m");
}
