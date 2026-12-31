//! The art and the progress drawing of the native program on a pseudo
//! terminal. A small screen model replays the bytes that the terminal gets,
//! so each test reads the screen that a person sees.
#![cfg(all(unix, feature = "folio"))]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test, and the screen model stops at a sequence it does not know"
)]

use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const EXAMPLE: &str = "weavon notes.md -o notes.html";
const HELP: &str = "weavon help convert";
/// The glyphs of the mark. A screen with none of them shows no art.
const QUADRANTS: &str = "▘▝▀▖▌▞▛▗▚▐▜▄▙▟█";

struct Work {
    dir: PathBuf,
}

impl Work {
    fn new(name: &str) -> Work {
        let dir = std::env::temp_dir().join(format!("weavon-art-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        Work { dir }
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Writes a JSON filter that waits `seconds` and gives the document
    /// back, so that a conversion takes long enough to draw.
    fn slow_filter(&self, seconds: f32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = self.write(
            "slow.sh",
            &tool_path::sh_script(&format!("sleep {seconds}\nexec cat\n")),
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn marker(&self) -> PathBuf {
        self.dir.join("state/weavon/welcomed")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A run of `weavon` with its three streams on one pseudo terminal.
struct Terminal {
    child: Child,
    master: OwnedFd,
    output: Arc<Mutex<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
}

impl Terminal {
    fn start(
        work: &Work,
        (columns, rows): (u16, u16),
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Terminal {
        let size = nix::pty::Winsize {
            ws_row: rows,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = nix::pty::openpty(&size, None).unwrap();
        let mut command = Command::new(WEAVON);
        command
            .args(args)
            .current_dir(&work.dir)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("TERM", "xterm-256color")
            .env("LANG", "en_US.UTF-8")
            .env("HOME", &work.dir)
            .env("XDG_STATE_HOME", work.dir.join("state"));
        for (name, value) in env {
            command.env(name, value);
        }
        command
            .stdin(Stdio::from(pty.slave.try_clone().unwrap()))
            .stdout(Stdio::from(pty.slave.try_clone().unwrap()))
            .stderr(Stdio::from(pty.slave));
        let child = command.spawn().unwrap();
        drop(command);
        let output = Arc::new(Mutex::new(Vec::new()));
        let mut master = std::fs::File::from(pty.master.try_clone().unwrap());
        let sink = Arc::clone(&output);
        let reader = std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(read @ 1..) = master.read(&mut buffer) {
                sink.lock().unwrap().extend_from_slice(&buffer[..read]);
            }
        });
        Terminal {
            child,
            master: pty.master,
            output,
            reader: Some(reader),
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, text: &str) {
        let start = Instant::now();
        while !self.text().contains(text) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "no {text:?} in {:?}",
                self.text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn resize(&self, (columns, rows): (u16, u16)) {
        let size = rustix::termios::Winsize {
            ws_row: rows,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        rustix::termios::tcsetwinsize(&self.master, size).unwrap();
    }

    fn type_text(&self, text: &str) {
        use std::io::Write;
        let mut master = std::fs::File::from(self.master.try_clone().unwrap());
        master.write_all(text.as_bytes()).unwrap();
    }

    fn interrupt(&self) {
        let pid = nix::unistd::Pid::from_raw(i32::try_from(self.child.id()).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGINT).unwrap();
    }

    fn finish(mut self) -> (ExitStatus, String) {
        let status = self.child.wait().unwrap();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        (status, self.text())
    }
}

fn run(work: &Work, size: (u16, u16), args: &[&str], env: &[(&str, &str)]) -> (ExitStatus, String) {
    Terminal::start(work, size, args, env).finish()
}

/// The screen of a terminal that wraps a row at its last column, as the
/// screen model of most terminals does.
struct Screen {
    columns: usize,
    rows: Vec<Vec<char>>,
    row: usize,
    column: usize,
    /// The rows that scrolled off the top.
    history: Vec<String>,
    /// A character landed past the last column.
    wrapped: bool,
}

impl Screen {
    fn new(columns: usize, rows: usize) -> Screen {
        Screen {
            columns,
            rows: vec![Vec::new(); rows],
            row: 0,
            column: 0,
            history: Vec::new(),
            wrapped: false,
        }
    }

    fn line_feed(&mut self) {
        if self.row + 1 == self.rows.len() {
            let top = self.rows.remove(0);
            self.history.push(top.into_iter().collect());
            self.rows.push(Vec::new());
        } else {
            self.row += 1;
        }
    }

    fn put(&mut self, c: char) {
        if self.column == self.columns {
            self.wrapped = true;
            self.column = 0;
            self.line_feed();
        }
        let line = &mut self.rows[self.row];
        line.resize(line.len().max(self.column + 1), ' ');
        line[self.column] = c;
        self.column += 1;
    }

    fn feed(&mut self, text: &str) {
        let mut synchronized = false;
        let mut progress = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' => self.column = 0,
                '\n' => self.line_feed(),
                '\u{7}' => {}
                '\u{1b}' => {
                    let kind = chars.next();
                    if kind == Some(']') {
                        let command: String = chars.by_ref().take_while(|&c| c != '\x07').collect();
                        let fields: Vec<_> = command.split(';').collect();
                        match fields.as_slice() {
                            ["9", "4", "1", value]
                                if value.parse::<u8>().is_ok_and(|v| v <= 100) =>
                            {
                                progress = true
                            }
                            ["9", "4", "3", "0"] => progress = true,
                            ["9", "4", "0", "0"] if progress => progress = false,
                            _ => panic!("unexpected OSC {command:?}"),
                        }
                        continue;
                    }
                    assert_eq!(kind, Some('['), "unexpected escape: {text:?}");
                    if chars.peek() == Some(&'?') {
                        let mode = chars.by_ref().take(6).collect::<String>();
                        match mode.as_str() {
                            "?2026h" if !synchronized => synchronized = true,
                            "?2026l" if synchronized => synchronized = false,
                            _ => panic!("unexpected mode {mode:?}"),
                        }
                        continue;
                    }
                    let mut parameter = String::new();
                    let end = loop {
                        let c = chars.next().unwrap();
                        if c.is_ascii_digit() || c == ';' {
                            parameter.push(c);
                        } else {
                            break c;
                        }
                    };
                    let count = parameter.parse::<usize>().unwrap_or(1);
                    match end {
                        'A' => self.row = self.row.saturating_sub(count),
                        'K' => self.rows[self.row].truncate(self.column),
                        'J' => {
                            self.rows[self.row].truncate(self.column);
                            for row in &mut self.rows[self.row + 1..] {
                                row.clear();
                            }
                        }
                        'm' => {}
                        other => panic!("unexpected sequence {other:?} in {text:?}"),
                    }
                }
                c => self.put(c),
            }
        }
        assert!(!synchronized, "a synchronized frame stayed open");
        assert!(!progress, "terminal progress was not cleared");
    }

    fn lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect()
    }

    fn count(&self, text: &str) -> usize {
        self.lines()
            .iter()
            .filter(|line| line.contains(text))
            .count()
    }

    fn has_art(&self) -> bool {
        self.lines()
            .iter()
            .any(|line| line.chars().any(|c| QUADRANTS.contains(c)))
    }
}

fn screen(text: &str, (columns, rows): (u16, u16)) -> Screen {
    let mut screen = Screen::new(usize::from(columns), usize::from(rows));
    screen.feed(text);
    screen
}

/// The help of `weavon` with no arguments, as a terminal gets it.
fn native_help() -> String {
    let output = Command::new(WEAVON).arg("help").output().unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .replace('\n', "\r\n")
}

/// Returns the screen after a run of `weavon` with no arguments. The run
/// must print the help first, unchanged. The screen then records each wrap
/// of the greeting, not of the help.
fn welcome_screen(text: &str, (columns, rows): (u16, u16)) -> (Screen, String) {
    let help = native_help();
    assert!(
        text.starts_with(&help),
        "the help comes first and does not change: {text:?}"
    );
    let mut screen = Screen::new(usize::from(columns), usize::from(rows));
    screen.feed(&help);
    screen.wrapped = false;
    let greeting = text[help.len()..].to_owned();
    screen.feed(&greeting);
    (screen, greeting)
}

/// A document of `paragraphs` paragraphs, which a debug build converts
/// for longer than the quiet time of the drawing.
fn long_text(paragraphs: usize) -> String {
    (0..paragraphs)
        .map(|i| format!("Paragraph {i} with *some* text.\n\n"))
        .collect()
}

const MOVE_UP: &[char] = &['A'];
const ERASE: &[char] = &['K', 'J'];

fn has_sequence(text: &str, ends: &[char]) -> bool {
    text.split("\u{1b}[").skip(1).any(|part| {
        part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';')
            .starts_with(ends)
    })
}

/// Returns `text` without its text colour codes, and the characters other
/// than the ink of the mark that `text` shows in a colour. Each background
/// colour adds `[background]` to these characters.
fn uncoloured(text: &str) -> (String, String) {
    let (mut kept, mut coloured) = (String::new(), String::new());
    let mut colour = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let Some(sequence) = rest.strip_prefix("\u{1b}[") else {
            if colour && !c.is_whitespace() && !QUADRANTS.contains(c) {
                coloured.push(c);
            }
            kept.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let end = sequence
            .find(|c: char| !c.is_ascii_digit() && c != ';')
            .unwrap();
        let mut changes = false;
        if sequence[end..].starts_with('m') {
            let mut params = sequence[..end]
                .split(';')
                .map(|p| p.parse::<u16>().unwrap_or(0));
            while let Some(param) = params.next() {
                match param {
                    0 => colour = false,
                    30..=37 | 39 | 90..=97 => {
                        changes = true;
                        colour = param != 39;
                    }
                    38 => {
                        changes = true;
                        colour = true;
                        let values = if params.next() == Some(5) { 1 } else { 3 };
                        params.nth(values - 1);
                    }
                    40..=49 | 100..=107 => coloured.push_str("[background]"),
                    _ => {}
                }
            }
        }
        if !changes {
            kept.push_str(&rest[..end + 3]);
        }
        rest = &sequence[end + 1..];
    }
    (kept, coloured)
}

/// Asserts that `greeting` is one still draw. No frame replaces another, so
/// the example comes once.
fn assert_one_still_draw(greeting: &str) {
    assert!(!has_sequence(greeting, MOVE_UP), "{greeting:?}");
    assert!(!has_sequence(greeting, ERASE), "{greeting:?}");
    assert_eq!(greeting.matches(EXAMPLE).count(), 1, "{greeting:?}");
}

#[test]
fn the_first_welcome_comes_after_the_help_and_stays_on_the_last_screen() {
    let work = Work::new("welcome");
    let size = (80, 24);
    let (status, text) = run(&work, size, &[], &[]);
    assert!(status.success());
    let (screen, greeting) = welcome_screen(&text, size);
    assert!(has_sequence(&greeting, MOVE_UP), "the first greeting moves");
    assert!(has_sequence(&greeting, ERASE), "each frame erases the last");
    assert!(!screen.wrapped);
    assert_eq!(
        screen.count(&format!("weavon {}", env!("CARGO_PKG_VERSION"))),
        1
    );
    assert_eq!(screen.count(EXAMPLE), 1, "{:#?}", screen.lines());
    assert_eq!(screen.count(HELP), 1);
    assert!(screen.has_art());
    assert!(work.marker().is_file());
    let mut all = screen.history.clone();
    all.extend(screen.lines());
    let last_help_line = "Pandoc scripts  weavon setup pandoc";
    assert!(
        all.iter().any(|line| line == last_help_line),
        "the greeting erases no help"
    );
}

#[test]
fn a_later_welcome_is_short_and_does_not_move_the_cursor() {
    let work = Work::new("later");
    std::fs::create_dir_all(work.marker().parent().unwrap()).unwrap();
    std::fs::write(work.marker(), "kept").unwrap();
    let size = (80, 24);
    let (status, text) = run(&work, size, &[], &[]);
    assert!(status.success());
    let (screen, greeting) = welcome_screen(&text, size);
    assert_one_still_draw(&greeting);
    assert_eq!(screen.count(EXAMPLE), 1);
    assert!(screen.has_art());
    assert_eq!(std::fs::read_to_string(work.marker()).unwrap(), "kept");
}

#[test]
fn the_page_takes_iris_on_a_dark_terminal_and_apricot_on_a_light_one() {
    for (env, colours) in [
        (
            &[("COLORTERM", "truecolor"), ("COLORFGBG", "15;0")][..],
            &["\u{1b}[38;2;220;211;255m", "\u{1b}[38;2;182;155;255m"][..],
        ),
        (
            &[("COLORFGBG", "0;15")][..],
            &["\u{1b}[38;5;94m", "\u{1b}[38;5;130m"][..],
        ),
        (
            &[("COLORTERM", "truecolor"), ("WEAVON_THEME", "apricot")][..],
            &["\u{1b}[38;2;129;58;36m", "\u{1b}[38;2;185;67;27m"][..],
        ),
        (
            &[
                ("COLORTERM", "truecolor"),
                ("COLORFGBG", "0;15"),
                ("WEAVON_THEME", "iris"),
            ][..],
            &["\u{1b}[38;2;82;67;129m", "\u{1b}[38;2;112;68;187m"][..],
        ),
        (
            &[("COLORFGBG", "15;0"), ("WEAVON_THEME", "apricot")][..],
            &["\u{1b}[38;5;223m", "\u{1b}[38;5;209m"][..],
        ),
        (&[("COLORTERM", "truecolor")][..], &["\u{1b}[35m"][..]),
        (
            &[("COLORTERM", "truecolor"), ("WEAVON_THEME", "night")][..],
            &["\u{1b}[35m"][..],
        ),
    ] {
        let work = Work::new("theme");
        std::fs::create_dir_all(work.marker().parent().unwrap()).unwrap();
        std::fs::write(work.marker(), "").unwrap();
        let (status, text) = run(&work, (80, 24), &[], env);
        assert!(status.success());
        let (screen, greeting) = welcome_screen(&text, (80, 24));
        for colour in colours {
            assert!(
                greeting.contains(colour),
                "{env:?} {colour:?}: {greeting:?}"
            );
        }
        assert_eq!(
            greeting.contains("\u{1b}[38;"),
            colours.iter().any(|colour| colour.contains("38;")),
            "{env:?}: {greeting:?}"
        );
        assert!(screen.has_art());
        assert_eq!(screen.count(EXAMPLE), 1);
    }
    let work = Work::new("theme-progress");
    work.write("in.md", "# Hello\n");
    let filter = work.slow_filter(1.0);
    let args = [
        "in.md",
        "-o",
        "out.html",
        "--filter",
        filter.to_str().unwrap(),
    ];
    let dark = [("COLORTERM", "truecolor"), ("COLORFGBG", "15;0")];
    let quiet = [&args[..], &["--quiet"]].concat();
    let (status, text) = run(&work, (80, 24), &quiet, &dark);
    assert!(status.success());
    assert_eq!(text, "");
    let (_, text) = run(&work, (80, 24), &[], &[dark[0], dark[1], ("NO_COLOR", "1")]);
    assert_eq!(text, native_help());
}

#[test]
fn the_theme_colours_only_the_mark_and_keeps_the_text_as_before() {
    assert_eq!(
        uncoloured("\u{1b}[38;5;94m▛x\u{1b}[39m▛y\u{1b}[1m\u{1b}[35mz\u{1b}[0mw\u{1b}[44m"),
        (
            "▛x▛y\u{1b}[1mz\u{1b}[0mw\u{1b}[44m".to_owned(),
            "xz[background]".to_owned()
        )
    );
    let work = Work::new("theme-text");
    work.write("in.md", "# Hello\n");
    std::fs::create_dir_all(work.marker().parent().unwrap()).unwrap();
    std::fs::write(work.marker(), "").unwrap();
    let (_, text) = run(&work, (80, 24), &[], &[]);
    let (plain, _) = uncoloured(&welcome_screen(&text, (80, 24)).1);
    let apricot_on_dark = [
        ("COLORTERM", "truecolor"),
        ("COLORFGBG", "15;0"),
        ("WEAVON_THEME", "apricot"),
    ];
    for env in [
        &[("COLORTERM", "truecolor"), ("COLORFGBG", "15;0")][..],
        &[("COLORFGBG", "0;15")][..],
        &[("COLORTERM", "truecolor"), ("WEAVON_THEME", "apricot")][..],
        &[("COLORFGBG", "0;15"), ("WEAVON_THEME", "iris")][..],
        &apricot_on_dark[..],
    ] {
        let (status, text) = run(&work, (80, 24), &[], env);
        assert!(status.success());
        let (_, greeting) = welcome_screen(&text, (80, 24));
        assert!(greeting.contains("\u{1b}[38;"), "{env:?}: {greeting:?}");
        assert_eq!(uncoloured(&greeting), (plain.clone(), String::new()));
    }
    let terminal = Terminal::start(
        &work,
        (80, 24),
        &["watch", "in.md", "-o", "out.html"],
        &apricot_on_dark,
    );
    terminal.wait_for("Watching");
    std::thread::sleep(Duration::from_millis(300));
    terminal.interrupt();
    let (_, text) = terminal.finish();
    assert!(text.contains("\u{1b}[38;2;255;210;175m"), "{text:?}");
    assert_eq!(uncoloured(&text).1, "", "{text:?}");
}

#[test]
fn the_welcome_writes_no_state_in_the_current_folder_and_follows_no_link() {
    let work = Work::new("relative");
    let (status, _) = run(
        &work,
        (80, 24),
        &[],
        &[("HOME", "."), ("XDG_STATE_HOME", "")],
    );
    assert!(status.success());
    assert!(!work.dir.join(".local").exists());
    std::fs::create_dir_all(work.marker().parent().unwrap()).unwrap();
    let target = work.dir.join("target-of-link");
    std::os::unix::fs::symlink(&target, work.marker()).unwrap();
    let (status, _) = run(&work, (80, 24), &[], &[]);
    assert!(status.success());
    assert!(!target.exists());
}

#[test]
fn a_tiny_terminal_gets_a_quiet_text_greeting_at_once() {
    let work = Work::new("tiny");
    let size = (34, 8);
    let (status, text) = run(&work, size, &[], &[]);
    assert!(status.success());
    let (screen, greeting) = welcome_screen(&text, size);
    assert_one_still_draw(&greeting);
    assert!(!screen.wrapped);
    assert!(!screen.has_art());
    assert_eq!(screen.count(EXAMPLE), 1);
    assert!(!work.marker().exists(), "the full greeting did not play");
}

#[test]
fn a_narrow_terminal_keeps_the_page_and_the_help_command_when_they_fit() {
    for (size, help) in [
        ((100, 40), HELP),
        ((60, 16), HELP),
        ((40, 24), HELP),
        ((32, 12), HELP),
        ((32, 10), "weavon help"),
    ] {
        let work = Work::new(&format!("narrow-{}-{}", size.0, size.1));
        let (status, text) = run(&work, size, &[], &[]);
        assert!(status.success());
        let (screen, _) = welcome_screen(&text, size);
        assert!(!screen.wrapped, "{size:?}: {:#?}", screen.lines());
        assert!(screen.has_art(), "{size:?}: {:#?}", screen.lines());
        let title = format!("weavon {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(screen.count(&title), 1, "{size:?}");
        let actions = screen
            .lines()
            .iter()
            .filter(|line| line.ends_with(help))
            .count();
        assert_eq!(actions, 1, "{size:?}: {:#?}", screen.lines());
    }
}

#[test]
fn a_terminal_too_small_for_any_text_gets_no_greeting() {
    let work = Work::new("no-room");
    let (status, text) = run(&work, (10, 3), &[], &[]);
    assert!(status.success());
    let (_, greeting) = welcome_screen(&text, (10, 3));
    assert_eq!(greeting, "");
    assert!(!work.marker().exists());
}

#[test]
fn a_first_greeting_that_a_small_window_cuts_short_plays_again() {
    let work = Work::new("shrink");
    let terminal = Terminal::start(&work, (80, 24), &[], &[]);
    terminal.wait_for("\u{1b}[");
    std::thread::sleep(Duration::from_millis(400));
    terminal.resize((10, 3));
    let (status, _) = terminal.finish();
    assert!(status.success());
    assert!(!work.marker().exists(), "the page left the screen");
    let (status, text) = run(&work, (80, 24), &[], &[]);
    assert!(status.success());
    let (screen, greeting) = welcome_screen(&text, (80, 24));
    assert!(has_sequence(&greeting, MOVE_UP), "the first greeting plays");
    assert!(screen.has_art());
    assert!(work.marker().is_file());
}

#[test]
fn a_resize_during_the_welcome_leaves_one_clean_greeting() {
    let work = Work::new("resize");
    // At 50 columns the text fits beside the smallest page. After the
    // resize the largest page fits, and the next frame shows it.
    let terminal = Terminal::start(&work, (50, 30), &[], &[]);
    terminal.wait_for("\u{1b}[");
    std::thread::sleep(Duration::from_millis(400));
    terminal.resize((100, 30));
    let (status, text) = terminal.finish();
    assert!(status.success());
    let (screen, greeting) = welcome_screen(&text, (100, 30));
    assert!(greeting.contains("\u{1b}[") && !screen.wrapped);
    let title = format!("weavon {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(screen.count(&title), 1, "{:#?}", screen.lines());
    assert_eq!(screen.count(EXAMPLE), 1, "{:#?}", screen.lines());
    assert_eq!(screen.count(HELP), 1);
}

#[test]
fn help_pipes_and_plain_terminals_get_no_greeting() {
    let work = Work::new("plain");
    let (_, text) = run(&work, (80, 24), &["--help"], &[]);
    assert!(!text.contains('\u{1b}') && !screen(&text, (80, 24)).has_art());
    for env in [
        ("NO_COLOR", "1"),
        ("TERM", "dumb"),
        ("WEAVON_MOTION", "off"),
        ("CI", "true"),
    ] {
        let (_, text) = run(&work, (80, 24), &[], &[env]);
        assert_eq!(text, native_help(), "{env:?}");
    }
    assert!(!work.marker().exists());
    let output = Command::new(WEAVON)
        .current_dir(&work.dir)
        .env("TERM", "xterm-256color")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.stderr.is_empty());
}

#[test]
fn no_color_and_a_dumb_terminal_give_diagnostics_with_no_escape_byte() {
    let work = Work::new("no-color");
    work.write(
        "doc.md",
        "# Title\n\n#### Skipped levels\n\n![](missing.png)\n\n[link]()\n",
    );
    let (_, colored) = run(&work, (80, 24), &["lint", "doc.md"], &[]);
    assert!(
        colored.contains('\u{1b}'),
        "a terminal gets colour: {colored:?}"
    );
    for env in [("NO_COLOR", "1"), ("TERM", "dumb")] {
        let (_, text) = run(&work, (80, 24), &["lint", "doc.md"], &[env]);
        assert!(!text.is_empty());
        assert!(!text.contains('\u{1b}'), "{env:?}: {text:?}");
    }
}

#[test]
fn a_slow_conversion_names_its_stage_and_leaves_one_summary_line() {
    let work = Work::new("convert");
    work.write("in.md", "# Hello\n");
    let filter = work.slow_filter(1.5);
    let filter = filter.to_str().unwrap();
    for extra in [&[][..], &["--max-memory", "2048"][..]] {
        let mut args = vec!["in.md", "-o", "out.html", "--filter", filter];
        args.extend_from_slice(extra);
        let (status, text) = run(&work, (80, 24), &args, &[]);
        assert!(status.success(), "{text}");
        assert!(text.contains("Running slow.sh"), "{extra:?}: {text:?}");
        assert!(!text.contains("weavon-stage"));
        assert!(text.contains("\x1b[?2026h"));
        assert!(text.contains("\x1b]9;4;3;0\x07"));
        assert!(text.contains("\x1b]9;4;0;0\x07"));
        let screen = screen(&text, (80, 24));
        assert!(!screen.has_art());
        assert_eq!(screen.count("Wrote out.html"), 1, "{:#?}", screen.lines());
        assert_eq!(screen.count("Running"), 0);
    }
}

#[test]
fn a_fast_conversion_and_the_compat_mode_draw_nothing() {
    let work = Work::new("fast");
    work.write("in.md", "# Hello\n");
    let (status, text) = run(&work, (80, 24), &["in.md", "-o", "out.html"], &[]);
    assert!(status.success());
    assert_eq!(text, "");
    let filter = work.slow_filter(1.0);
    let args = [
        "--compat=pandoc",
        "in.md",
        "-o",
        "out.html",
        "--filter",
        filter.to_str().unwrap(),
    ];
    let (status, text) = run(&work, (80, 24), &args, &[]);
    assert!(status.success());
    assert_eq!(text, "");
    let (status, text) = run(&work, (80, 24), &["--compat=pandoc", "in.md"], &[]);
    assert!(status.success());
    let piped = Command::new(WEAVON)
        .args(["--compat=pandoc", "in.md"])
        .current_dir(&work.dir)
        .output()
        .unwrap();
    assert_eq!(
        text,
        String::from_utf8(piped.stdout)
            .unwrap()
            .replace('\n', "\r\n")
    );
}

#[test]
fn the_drawing_names_the_input_of_the_defaults_and_not_an_ignored_argument() {
    let work = Work::new("defaults");
    work.write("actual.md", &long_text(60_000));
    work.write("ignored.md", "# Ignored\n");
    work.write(
        "defaults.yaml",
        "input-files: [actual.md]\nignore-args: true\n",
    );
    let args = [
        "--defaults",
        "defaults.yaml",
        "ignored.md",
        "-t",
        "json",
        "-o",
        "defaults.json",
    ];
    let (status, text) = run(&work, (80, 24), &args, &[]);
    assert!(status.success(), "{text}");
    assert!(!text.contains("ignored.md"), "{text:?}");
    if text.contains("Reading") {
        assert!(text.contains("Reading actual.md"), "{text:?}");
    }
    let json = std::fs::read_to_string(work.dir.join("defaults.json")).unwrap();
    assert!(json.contains("59999") && !json.contains("Ignored"));
}

#[test]
fn a_conversion_that_reads_the_terminal_draws_nothing_while_a_person_types() {
    let work = Work::new("typed");
    work.write("defaults.yaml", "input-files: [\"-\"]\n");
    for args in [
        &["-f", "markdown", "-", "-o", "typed.html"][..],
        &["--defaults", "defaults.yaml", "-o", "typed.html"][..],
    ] {
        let terminal = Terminal::start(&work, (80, 24), args, &[]);
        std::thread::sleep(Duration::from_millis(900));
        terminal.type_text("Hello *typed*\n\u{4}");
        let (status, text) = terminal.finish();
        assert!(status.success(), "{args:?}: {text}");
        assert!(!has_sequence(&text, MOVE_UP), "{args:?}: {text:?}");
        assert!(!has_sequence(&text, ERASE), "{args:?}: {text:?}");
        let html = std::fs::read_to_string(work.dir.join("typed.html")).unwrap();
        assert!(html.contains("<em>typed</em>"), "{args:?}: {html}");
    }
}

#[test]
fn a_slow_lua_script_prints_on_a_terminal_with_no_drawing() {
    let work = Work::new("lua");
    work.write("in.md", "# Hello\n");
    work.write(
        "marker.lua",
        "function Pandoc(doc)\n  os.execute('sleep 1.2')\n  print('LUA MARKER')\n  os.execute('sleep 0.4')\n  return doc\nend\n",
    );
    let args = ["in.md", "-o", "out.html", "--lua-filter", "marker.lua"];
    let (status, text) = run(&work, (80, 24), &args, &[]);
    assert!(status.success(), "{text}");
    assert!(!has_sequence(&text, MOVE_UP), "{text:?}");
    assert!(!has_sequence(&text, ERASE), "{text:?}");
    assert_eq!(screen(&text, (80, 24)).count("LUA MARKER"), 1, "{text:?}");
}

#[test]
fn an_interrupt_drains_a_parallel_build_before_publication() {
    let work = Work::new("interrupt-build");
    std::fs::create_dir_all(work.dir.join("docs")).unwrap();
    std::fs::create_dir_all(work.dir.join("out")).unwrap();
    for name in ["a", "b", "c"] {
        work.write(&format!("docs/{name}.md"), "# New\n");
        work.write(&format!("out/{name}.html"), "previous");
    }
    let filter = work.slow_filter(6.0);
    let args = [
        "build",
        "docs",
        "--output-dir",
        "out",
        "-j",
        "2",
        "--force",
        "--filter",
        filter.to_str().unwrap(),
    ];
    let terminal = Terminal::start(&work, (80, 24), &args, &[]);
    terminal.wait_for("Building 3 files");
    terminal.interrupt();
    let (status, text) = terminal.finish();
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(2)
    );
    screen(&text, (80, 24));
    for name in ["a", "b", "c"] {
        assert_eq!(
            std::fs::read_to_string(work.dir.join(format!("out/{name}.html"))).unwrap(),
            "previous"
        );
    }
    assert!(
        !std::fs::read_dir(work.dir.join("out"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"))
    );
}

#[test]
fn a_failed_destination_still_ends_the_progress_drawing() {
    let work = Work::new("full");
    if !std::path::Path::new("/dev/full").exists() {
        return;
    }
    work.write("in.md", "Hello");
    let filter = work.slow_filter(0.7);
    let (status, text) = run(
        &work,
        (80, 24),
        &[
            "in.md",
            "-t",
            "html",
            "-o",
            "/dev/full",
            "--filter",
            filter.to_str().unwrap(),
        ],
        &[],
    );
    assert!(!status.success());
    screen(&text, (80, 24));
    assert!(text.contains("\x1b]9;4;0;0\x07"));
}

#[test]
fn an_interrupt_stops_the_filter_and_preserves_the_destination() {
    let work = Work::new("interrupt-filter");
    work.write("in.md", "# Hello\n");
    let output = work.write("out.html", "previous");
    let filter = work.slow_filter(6.0);
    for extra in [&[][..], &["--max-memory", "256"][..]] {
        let mut args = vec![
            "in.md",
            "-o",
            "out.html",
            "--filter",
            filter.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        let terminal = Terminal::start(&work, (80, 24), &args, &[]);
        terminal.wait_for("Running slow.sh");
        let start = Instant::now();
        terminal.interrupt();
        let (status, text) = terminal.finish();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(2)
        );
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(start.elapsed() < Duration::from_secs(3), "{text}");
        }
        screen(&text, (80, 24));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "previous");
    }
}

#[test]
fn an_interrupt_ends_watch_as_before_and_leaves_the_terminal_usable() {
    let work = Work::new("interrupt");
    work.write("in.md", "# Hello\n");
    let terminal = Terminal::start(&work, (80, 24), &["watch", "in.md", "-o", "out.html"], &[]);
    terminal.wait_for("Watching");
    std::thread::sleep(Duration::from_millis(300));
    terminal.interrupt();
    let (status, text) = terminal.finish();
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(2)
    );
    let screen = screen(&text, (80, 24));
    assert_eq!(screen.count("Built out.html"), 1, "{:#?}", screen.lines());
    assert!(text.contains("\x1b[?2026h"));
    assert!(text.contains("\x1b]9;4;0;0\x07"));
}

#[test]
fn watch_stops_drawing_when_weavon_yaml_turns_to_json_diagnostics() {
    let work = Work::new("watch-json");
    work.write("in.md", "# Hello\n");
    work.write("weavon.yaml", "diagnostics: human\n");
    let terminal = Terminal::start(&work, (80, 24), &["watch", "in.md", "-o", "out.html"], &[]);
    terminal.wait_for("Watching");
    work.write("weavon.yaml", "diagnostics: json\n");
    terminal.wait_for("Rebuilt out.html");
    std::thread::sleep(Duration::from_millis(400));
    terminal.interrupt();
    let (_, text) = terminal.finish();
    let after = &text[text.find("Rebuilt out.html").unwrap()..];
    assert!(!after.contains("Watching"), "{after:?}");
}

#[test]
fn a_book_with_json_diagnostics_draws_nothing() {
    let work = Work::new("book-json");
    work.write("ch.md", &long_text(20_000));
    work.write(
        "weavon.yaml",
        "title: My book\nchapters:\n  - ch.md\ntargets:\n  - format: html\n    output-file: book.html\n",
    );
    let args = [
        "build",
        "--config",
        "weavon.yaml",
        "--target",
        "all",
        "--output-dir",
        "out",
        "--no-cache",
    ];
    let (status, text) = run(&work, (80, 24), &args, &[]);
    assert!(status.success(), "{text}");
    assert!(text.contains("Built 1/1 targets (0 failed)"), "{text:?}");
    let html = std::fs::read(work.dir.join("out/book.html")).unwrap();
    let json = [&args[..], &["--diagnostics", "json"]].concat();
    let (status, text) = run(&work, (80, 24), &json, &[]);
    assert!(status.success(), "{text}");
    assert!(text.contains(r#""succeeded":1"#), "{text:?}");
    assert_eq!(std::fs::read(work.dir.join("out/book.html")).unwrap(), html);
    assert!(!text.contains("Building"), "{text:?}");
    assert!(!has_sequence(&text, ERASE), "{text:?}");
}

#[test]
fn a_build_counts_its_files_and_keeps_its_summary() {
    let work = Work::new("build");
    std::fs::create_dir_all(work.dir.join("docs")).unwrap();
    for name in ["a", "b"] {
        work.write(&format!("docs/{name}.md"), "# Hello\n");
    }
    let filter = work.slow_filter(0.6);
    let args = [
        "build",
        "docs",
        "--output-dir",
        "out",
        "-j",
        "1",
        "--filter",
        filter.to_str().unwrap(),
    ];
    let (status, text) = run(&work, (80, 24), &args, &[]);
    assert!(status.success(), "{text}");
    assert!(text.contains("Building 2 files"), "{text:?}");
    let screen = screen(&text, (80, 24));
    assert_eq!(
        screen.count("Converted 2/2 files (0 failed)"),
        1,
        "{:#?}",
        screen.lines()
    );
    assert_eq!(screen.count("Building"), 0);
}

#[test]
fn has_sequence_finds_moves_and_erases_but_not_styles() {
    assert!(has_sequence("\r\u{1b}[12Ax", MOVE_UP));
    assert!(has_sequence("\u{1b}[A", MOVE_UP));
    assert!(has_sequence("row\u{1b}[K", ERASE));
    assert!(has_sequence("\u{1b}[J", ERASE));
    let styled = "\u{1b}[1mweavon\u{1b}[22m \u{1b}[1;2mx\u{1b}[0m\n";
    assert!(!has_sequence(styled, MOVE_UP));
    assert!(!has_sequence(styled, ERASE));
}

#[path = "terminal_art/document.rs"]
mod document;

#[test]
fn only_an_interactive_rename_prints_a_notice() {
    let work = Work::new("alias");
    let (status, text) = run(&work, (90, 32), &["chunk", "--help"], &[]);
    assert!(status.success(), "{text}");
    assert!(
        text.contains("Use weavon extract chunks for weavon chunk."),
        "{text}"
    );
    for (args, env) in [
        (&["chunk", "--help"][..], &[("CI", "true")][..]),
        (&["chunk", "--help", "--json"], &[]),
        (&["chunk", "--help", "--non-interactive"], &[]),
        (&["fmt", "--help"], &[]),
        (&["init", "--help"], &[]),
        (&["find", "--help"], &[]),
        (&["completions", "--help"], &[]),
        (&["trust", "--help"], &[]),
    ] {
        let (status, text) = run(&work, (90, 32), args, env);
        assert!(
            status.success() && !text.contains(" for weavon "),
            "{args:?} {text}"
        );
    }
}
