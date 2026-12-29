//! Terminal hygiene tests: bounds errors, colour downgrade, env guards, OSC 11, diffs, and teardown.

use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use weavon_folio::{
    ALT_SCREEN_TEARDOWN_SEQ, Canvas, CanvasError, ColorDepth, Colour, Director, Event, FPS, Folio,
    FolioConfig, FrameDiff, InputEvent, InputParser, MOUSE_DISABLE_SEQ, MOUSE_ENABLE_SEQ,
    MouseController, MouseEvent, MoveId, OSC_11_PROBE, SSH_FPS, SYNC_BEGIN, SYNC_END, SessionMode,
    SmallFace, Style, TERMINAL_TEARDOWN_SEQ, TerminalEnv, TerminalGuard, Theme,
    render_small_face_line, write_teardown,
};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn out_of_bounds_canvas_write_is_explicit_error() {
    let mut canvas = Canvas::new(10, 4);
    assert!(canvas.put(0, 0, '█', Style::PLAIN).is_ok());
    assert!(matches!(
        canvas.put(-1, 0, '█', Style::PLAIN),
        Err(CanvasError::OutOfBounds { x: -1, y: 0, .. })
    ));
    assert!(matches!(
        canvas.put(10, 0, '█', Style::PLAIN),
        Err(CanvasError::OutOfBounds { x: 10, y: 0, .. })
    ));
    assert!(matches!(
        canvas.put(0, 4, '█', Style::PLAIN),
        Err(CanvasError::OutOfBounds { x: 0, y: 4, .. })
    ));
    assert!(matches!(
        canvas.text(8, 0, "abc", Style::PLAIN),
        Err(CanvasError::OutOfBounds {
            ch: 'c',
            x: 10,
            y: 0,
            ..
        })
    ));
}

#[test]
fn palette_and_colour_depth_downgrade_are_exact() -> TestResult {
    assert_eq!(Colour::Paper.rgb(), (250, 250, 250));
    assert_eq!(Colour::Ink.rgb(), (8, 8, 8));
    assert_eq!(Colour::Fold.rgb(), (112, 112, 112));
    assert_eq!(Colour::Paper.index_256(), 231);
    assert_eq!(Colour::Ink.index_256(), 232);
    assert_eq!(Colour::Fold.index_256(), 242);
    assert_eq!(Colour::Paper.ansi_16_fg(), 97);
    assert_eq!(Colour::Ink.ansi_16_fg(), 30);
    assert_eq!(Colour::Fold.ansi_16_fg(), 90);

    let mut c = Canvas::new(3, 1);
    c.put(
        0,
        0,
        '█',
        Style {
            fg: Some(Colour::Paper),
            bg: Some(Colour::Ink),
            bold: false,
            faint: false,
        },
    )?;
    c.put(
        1,
        0,
        '▀',
        Style {
            fg: Some(Colour::Fold),
            bg: None,
            bold: true,
            faint: false,
        },
    )?;

    let line24 = &c.lines(ColorDepth::TrueColor)[0];
    assert!(line24.contains("38;2;250;250;250;48;2;8;8;8"));
    assert!(line24.contains("38;2;112;112;112"));

    let line256 = &c.lines(ColorDepth::Color256)[0];
    assert!(!line256.contains("8;2;"));
    assert!(line256.contains("38;5;231;48;5;232"));
    assert!(line256.contains("38;5;242"));

    let line16 = &c.lines(ColorDepth::Color16)[0];
    assert!(!line16.contains("8;2;"));
    assert!(!line16.contains("8;5;"));
    assert!(line16.contains("97;40"));
    assert!(line16.contains("90"));
    Ok(())
}

#[test]
fn dark_omits_outline_and_light_keeps_outline() -> TestResult {
    let f = Folio::default();
    let dark = f.frame(Theme::Dark)?.ansi();
    let light = f.frame(Theme::Light)?.ansi();
    assert!(!dark.contains('▏') && !dark.contains('▕'));
    assert!(light.contains('▏') && light.contains('▕'));
    Ok(())
}

#[test]
fn env_guards_and_ssh_fps_throttle() {
    let env_with = |pairs: &[(&str, &str)], in_tty: bool, out_tty: bool| {
        TerminalEnv::from_lookup(in_tty, out_tty, |k| {
            pairs
                .iter()
                .find(|&&(pk, _)| pk == k)
                .map(|&(_, v)| v.to_owned())
        })
    };
    let watch_cfg = FolioConfig {
        enabled: true,
        mouse_enabled: true,
        mode: SessionMode::Watch,
    };

    let ok = env_with(
        &[("COLORTERM", "truecolor"), ("TERM", "xterm-256color")],
        true,
        true,
    );
    assert!(ok.allows_art(&watch_cfg));
    assert!(ok.allows_mouse(&watch_cfg));
    assert_eq!(ok.color_depth(), ColorDepth::TrueColor);
    assert_eq!(ok.target_fps(), FPS);

    assert!(!env_with(&[("TERM", "xterm-256color")], false, false).allows_art(&watch_cfg));
    assert!(
        !env_with(&[("NO_COLOR", "1"), ("TERM", "xterm-256color")], true, true)
            .allows_art(&watch_cfg)
    );
    assert!(!env_with(&[("TERM", "dumb")], true, true).allows_art(&watch_cfg));
    assert!(
        !env_with(&[("CI", "true"), ("TERM", "xterm-256color")], true, true).allows_art(&watch_cfg)
    );
    assert!(!env_with(&[("GITHUB_ACTIONS", "true")], true, true).allows_art(&watch_cfg));

    let ssh = env_with(
        &[("SSH_CONNECTION", "1 2 3 4"), ("TERM", "xterm-256color")],
        true,
        true,
    );
    assert_eq!(ssh.target_fps(), SSH_FPS);
    assert_eq!(ssh.color_depth(), ColorDepth::Color256);

    let basic = env_with(&[("TERM", "xterm")], true, true);
    assert_eq!(basic.color_depth(), ColorDepth::Color16);

    let no_art = FolioConfig {
        enabled: false,
        mouse_enabled: true,
        mode: SessionMode::Watch,
    };
    assert!(!ok.allows_art(&no_art));
    assert!(!ok.allows_mouse(&no_art));

    let no_mouse = FolioConfig {
        enabled: true,
        mouse_enabled: false,
        mode: SessionMode::Watch,
    };
    assert!(ok.allows_art(&no_mouse));
    assert!(!ok.allows_mouse(&no_mouse));

    let cmd_mode = FolioConfig {
        enabled: true,
        mouse_enabled: true,
        mode: SessionMode::Command,
    };
    assert!(ok.allows_art(&cmd_mode));
    assert!(!ok.allows_mouse(&cmd_mode));
}

#[test]
fn synchronized_diff_updates_emit_only_changed_rows() -> TestResult {
    let mut diff = FrameDiff::new(1);
    let a = vec!["row0".to_owned(), "row1".to_owned(), "row2".to_owned()];
    let first = diff
        .diff(&a, 46, 20, 46)
        .ok_or("first frame must emit diff")?;
    assert!(first.starts_with(SYNC_BEGIN));
    assert!(first.ends_with(SYNC_END));
    assert!(first.contains("\x1b[1;1Hrow0\x1b[K"));
    assert!(first.contains("\x1b[2;1Hrow1\x1b[K"));
    assert!(first.contains("\x1b[3;1Hrow2\x1b[K"));

    assert_eq!(diff.diff(&a, 46, 20, 46), None);

    let b = vec!["row0".to_owned(), "CHANGED".to_owned(), "row2".to_owned()];
    let second = diff
        .diff(&b, 46, 20, 46)
        .ok_or("changed row must emit diff")?;
    assert!(second.starts_with(SYNC_BEGIN) && second.ends_with(SYNC_END));
    assert!(!second.contains("row0"));
    assert!(second.contains("\x1b[2;1HCHANGED\x1b[K"));
    assert!(!second.contains("row2"));

    assert_eq!(diff.diff(&b, 20, 20, 46), None);
    Ok(())
}

#[test]
fn shrinking_a_frame_erases_only_the_previous_visible_rows() {
    let mut diff = FrameDiff::new(2);
    let rows = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
    assert!(diff.diff(&rows, 80, 4, 20).is_some());
    assert_eq!(
        diff.diff(&rows[..1], 80, 3, 20),
        Some(format!("{SYNC_BEGIN}\x1b[3;1H\x1b[K{SYNC_END}"))
    );
    assert_eq!(
        diff.diff(&[], 80, 3, 20),
        Some(format!("{SYNC_BEGIN}\x1b[2;1H\x1b[K{SYNC_END}"))
    );
    assert_eq!(diff.diff(&[], 80, 3, 20), None);
    assert!(FrameDiff::default().diff(&rows, 80, 3, 20).is_some());
}

#[test]
fn malformed_escapes_consume_the_whole_character() {
    for escape in [
        &b"\x1b\xc3\xa9"[..],
        b"\x1b\xff",
        b"\x1bO\xc3\xa9",
        b"\x1b[\xc3\xa9",
        b"\x1b[1;\xc3\xa9",
    ] {
        let mut parser = InputParser::default();
        assert_eq!(
            parser.feed(&[escape, b"q"].concat(), 0.0),
            [InputEvent::Key('q')]
        );
    }
}

#[test]
fn oversized_replies_are_discarded_through_the_terminator() {
    for (prefix, end) in [
        ("\x1b[?", "c"),
        ("\x1b]11;rgb:", "/00/00\x07"),
        ("\x1b]11;rgb:", "/00/00\x1b\\"),
    ] {
        let mut parser = InputParser::default();
        assert!(parser.feed(prefix.as_bytes(), 0.0).is_empty());
        for _ in 0..16 {
            assert!(parser.feed(&[b'0'; 4096], 0.1).is_empty());
        }
        assert_eq!(
            parser.feed(format!("{end}q").as_bytes(), 0.2),
            [InputEvent::Key('q')]
        );
        assert!(!parser.probe_complete());
        assert_eq!(parser.theme(), Theme::Light);
    }
}

#[test]
fn osc11_probe_starts_light_and_absorbs_split_late_replies() {
    assert_eq!(OSC_11_PROBE, "\x1b]11;?\x07\x1b[c");
    let mut parser = InputParser::new(2);
    assert_eq!(parser.theme(), Theme::Light);
    assert!(!parser.probe_complete());

    let ev1 = parser.feed(b"\x1b]11;rgb:0c0c/0c0c", 0.1);
    assert!(ev1.is_empty());
    assert_eq!(parser.theme(), Theme::Light);

    let ev2 = parser.feed(b"/0c0c\x1b\\\x1b[?62c", 0.6);
    assert!(
        ev2.is_empty(),
        "late OSC 11 / DA1 reply leaked as events: {ev2:?}"
    );
    assert_eq!(parser.theme(), Theme::Dark);
    assert!(parser.probe_complete());

    let ev3 = parser.feed(b"\x1b]11;rgb:fafa/fafa/fafa\x07", 0.7);
    assert!(ev3.is_empty());
    assert_eq!(parser.theme(), Theme::Light);

    let ev4 = parser.feed(b"\x1b[<0;36;", 1.0);
    assert!(ev4.is_empty());
    let ev5 = parser.feed(b"9M\x1b[<0;36;9m\x1b[<35;10;5M\x1b[O\x1b[Iq", 1.03);
    assert_eq!(
        ev5,
        vec![
            InputEvent::Mouse(MouseEvent::Down { col: 35, row: 7 }),
            InputEvent::Mouse(MouseEvent::Up {
                col: 35,
                row: 7,
                right: false
            }),
            InputEvent::Mouse(MouseEvent::HoverOrRelease { col: 9, row: 3 }),
            InputEvent::Focus(false),
            InputEvent::Focus(true),
            InputEvent::Key('q'),
        ]
    );
}

#[test]
fn mouse_controller_suspends_on_diagnostics_and_guard_guarantees_teardown() -> TestResult {
    let env = TerminalEnv::from_lookup(true, true, |key| match key {
        "COLORTERM" => Some("truecolor".to_owned()),
        "TERM" => Some("xterm-256color".to_owned()),
        _ => None,
    });
    let watch = FolioConfig {
        enabled: true,
        mouse_enabled: true,
        mode: SessionMode::Watch,
    };
    let mut ctrl = MouseController::new(&env, &watch);
    assert!(ctrl.is_permitted());
    assert!(!ctrl.is_active());
    assert_eq!(ctrl.sync(), MOUSE_ENABLE_SEQ);
    assert!(ctrl.is_active());

    let off_bytes = ctrl.set_diagnostic_visible(true);
    assert_eq!(off_bytes, MOUSE_DISABLE_SEQ);
    assert!(!ctrl.is_active());
    for mode in ["1004", "1006", "1003", "1002", "1000"] {
        assert!(off_bytes.contains(&format!("\x1b[?{mode}l")));
    }

    assert_eq!(ctrl.set_diagnostic_visible(false), MOUSE_ENABLE_SEQ);
    assert!(ctrl.is_active());

    let cmd = FolioConfig {
        enabled: true,
        mouse_enabled: true,
        mode: SessionMode::Command,
    };
    let mut cmd_ctrl = MouseController::new(&env, &cmd);
    assert!(!cmd_ctrl.is_permitted());
    assert_eq!(cmd_ctrl.sync(), "");

    let mut buf = Vec::new();
    {
        let mut guard = TerminalGuard::new(&mut buf, false);
        guard.teardown()?;
        guard.teardown()?;
    }
    assert_eq!(buf, TERMINAL_TEARDOWN_SEQ.as_bytes());

    let mut panic_buf = Vec::new();
    let res = catch_unwind(AssertUnwindSafe(|| {
        let _guard = TerminalGuard::new(&mut panic_buf, true);
        resume_unwind(Box::new("simulated crash"));
    }));
    assert!(res.is_err());
    assert_eq!(panic_buf, ALT_SCREEN_TEARDOWN_SEQ.as_bytes());

    let mut manual = Vec::new();
    write_teardown(&mut manual, false)?;
    assert_eq!(manual, TERMINAL_TEARDOWN_SEQ.as_bytes());
    Ok(())
}

#[test]
fn short_job_one_line_faces_and_non_blocking_finish() {
    for face in SmallFace::ALL {
        let line = render_small_face_line(face, 0.01, ColorDepth::TrueColor);
        assert!(line.contains("\x1b[0m"));
        assert!(!line.is_empty());
    }
    let mut d = Director::default();
    let finished = d.finish_immediately(Event::Done { seconds: 4.0 });
    assert_eq!(finished, MoveId::Success);
    assert!(!d.has_move());
    assert!(d.folio.frame(Theme::Dark).is_ok());
}
