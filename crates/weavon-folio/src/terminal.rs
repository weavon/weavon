//! Terminal hygiene: environment guards, colour downgrade, synchronized diffs,
//! non-blocking OSC 11 background probing, SGR mouse parsing, and guaranteed teardown.

use std::fmt::Write as _;
use std::io::{self, Write};

use crate::canvas::ColorDepth;
use crate::folio::{FPS, SSH_FPS, Theme};

/// Sequence querying terminal background colour (OSC 11) followed by a DA1 sentinel (`CSI c`).
pub const OSC_11_PROBE: &str = "\x1b]11;?\x07\x1b[c";
/// Sequence enabling synchronized output (`CSI ? 2026 h`).
pub const SYNC_BEGIN: &str = "\x1b[?2026h";
/// Sequence ending synchronized output (`CSI ? 2026 l`).
pub const SYNC_END: &str = "\x1b[?2026l";
/// Sequence enabling SGR mouse tracking (`1000`, `1002`, `1003`, `1006`) and focus reporting (`1004`).
pub const MOUSE_ENABLE_SEQ: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[?1004h";
/// Sequence disabling focus and all mouse tracking modes in reverse order (`1004`, `1006`, `1003`, `1002`, `1000`).
pub const MOUSE_DISABLE_SEQ: &str = "\x1b[?1004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
/// Guaranteed teardown sequence restoring sync mode, mouse modes, SGR attributes, and cursor.
pub const TERMINAL_TEARDOWN_SEQ: &str =
    "\x1b[?2026l\x1b[?1004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[0m\x1b[?25h";
/// Guaranteed teardown sequence also exiting the alternate screen buffer (`CSI ? 1049 l`).
pub const ALT_SCREEN_TEARDOWN_SEQ: &str =
    "\x1b[?2026l\x1b[?1004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[0m\x1b[?25h\x1b[?1049l";

/// Command execution mode governing mouse-tracking eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SessionMode {
    /// One-shot command (`weavon build`, `weavon file.md -o file.pdf`); mouse stays off.
    #[default]
    Command,
    /// Interactive `weavon watch` session where mouse tracking may run.
    Watch,
}

/// User configuration switches controlling Folio and mouse tracking independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolioConfig {
    /// Enables or disables rendering Folio and Purl entirely.
    pub enabled: bool,
    /// Enables or disables mouse tracking independently of character rendering.
    pub mouse_enabled: bool,
    /// Active command mode (mouse is permitted only in [`SessionMode::Watch`]).
    pub mode: SessionMode,
}

impl Default for FolioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mouse_enabled: true,
            mode: SessionMode::Command,
        }
    }
}

/// Parsed terminal environment snapshot captured at the process boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalEnv {
    /// Standard input is attached to a TTY.
    pub stdin_is_tty: bool,
    /// Standard output is attached to a TTY.
    pub stdout_is_tty: bool,
    /// `NO_COLOR` is set to a non-empty value.
    pub no_color: bool,
    /// Value of `TERM`.
    pub term: Option<String>,
    /// Value of `COLORTERM`.
    pub colorterm: Option<String>,
    /// Running inside a CI environment.
    pub ci: bool,
    /// Running over an SSH connection.
    pub ssh: bool,
}

impl TerminalEnv {
    /// Parses terminal capabilities from an arbitrary key lookup (for pure tests and sandboxes).
    #[must_use]
    pub fn from_lookup<F>(stdin_is_tty: bool, stdout_is_tty: bool, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |k: &str| lookup(k).is_some_and(|v| !v.is_empty());
        let no_color = non_empty("NO_COLOR");
        let term = lookup("TERM");
        let colorterm = lookup("COLORTERM");
        let ci_truthy = |k: &str| {
            lookup(k).is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("false") && v != "0")
        };
        let ci = ci_truthy("CI")
            || non_empty("GITHUB_ACTIONS")
            || non_empty("GITLAB_CI")
            || non_empty("BUILDKITE")
            || non_empty("CIRCLECI")
            || non_empty("TRAVIS")
            || non_empty("JENKINS_URL")
            || non_empty("TF_BUILD");
        let ssh = non_empty("SSH_CONNECTION") || non_empty("SSH_CLIENT") || non_empty("SSH_TTY");
        Self {
            stdin_is_tty,
            stdout_is_tty,
            no_color,
            term,
            colorterm,
            ci,
            ssh,
        }
    }

    /// Returns `true` when Folio may emit ANSI art to this terminal.
    #[must_use]
    pub fn allows_art(&self, config: &FolioConfig) -> bool {
        config.enabled
            && self.stdout_is_tty
            && !self.no_color
            && self.term.as_deref() != Some("dumb")
            && !self.ci
    }

    /// Returns `true` when mouse tracking may be activated.
    #[must_use]
    pub fn allows_mouse(&self, config: &FolioConfig) -> bool {
        self.allows_art(config)
            && self.stdin_is_tty
            && config.mouse_enabled
            && config.mode == SessionMode::Watch
    }

    /// Selects the highest colour depth permitted by `COLORTERM` and `TERM`.
    #[must_use]
    pub fn color_depth(&self) -> ColorDepth {
        Self::command_depth(
            self.term.as_deref().unwrap_or_default(),
            self.colorterm.as_deref().unwrap_or_default(),
        )
    }

    /// Colour depth for an inline command whose host has already checked
    /// whether this stream permits colour and motion.
    pub fn command_depth(term: &str, colorterm: &str) -> ColorDepth {
        if matches!(colorterm, "truecolor" | "24bit") {
            return ColorDepth::TrueColor;
        }
        if term.as_bytes().windows(3).any(|part| part == b"256") {
            return ColorDepth::Color256;
        }
        ColorDepth::Color16
    }

    /// Frame rate cap: `30` fps over SSH, `60` fps locally.
    #[must_use]
    pub const fn target_fps(&self) -> u32 {
        if self.ssh { SSH_FPS } else { FPS }
    }
}

/// Manages mouse mode activation and automatically suspends mouse capture whenever
/// a warning or error diagnostic is visible so users can select text without Shift/Option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseController {
    permitted: bool,
    diagnostic_visible: bool,
    active: bool,
}

impl MouseController {
    /// Creates a mouse controller for the given environment and config.
    #[must_use]
    pub fn new(env: &TerminalEnv, config: &FolioConfig) -> Self {
        Self {
            permitted: env.allows_mouse(config),
            diagnostic_visible: false,
            active: false,
        }
    }

    /// Returns `true` when mouse tracking is currently enabled on the terminal.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Returns `true` when mouse tracking is permitted by environment, watch mode, and config.
    #[must_use]
    pub const fn is_permitted(&self) -> bool {
        self.permitted
    }

    /// Enables mouse tracking if permitted and no diagnostic is visible, returning bytes to write.
    #[must_use]
    pub fn sync(&mut self) -> &'static str {
        let want = self.permitted && !self.diagnostic_visible;
        if want == self.active {
            return "";
        }
        self.active = want;
        if want {
            MOUSE_ENABLE_SEQ
        } else {
            MOUSE_DISABLE_SEQ
        }
    }

    /// Updates whether a warning or error message is currently shown on screen.
    ///
    /// When `visible` becomes `true`, returns [`MOUSE_DISABLE_SEQ`] immediately so plain text
    /// selection works without holding Shift or Option.
    #[must_use]
    pub fn set_diagnostic_visible(&mut self, visible: bool) -> &'static str {
        self.diagnostic_visible = visible;
        self.sync()
    }

    /// Disables mouse tracking unconditionally if currently active.
    #[must_use]
    pub fn disable(&mut self) -> &'static str {
        if !self.active {
            return "";
        }
        self.active = false;
        MOUSE_DISABLE_SEQ
    }
}

/// Writes the guaranteed terminal teardown sequence and flushes `writer`.
pub fn write_teardown<W: Write>(writer: &mut W, alt_screen: bool) -> io::Result<()> {
    let seq = if alt_screen {
        ALT_SCREEN_TEARDOWN_SEQ
    } else {
        TERMINAL_TEARDOWN_SEQ
    };
    writer.write_all(seq.as_bytes())?;
    writer.flush()
}

/// RAII guard that guarantees disabling sync mode and mouse modes `1004`, `1006`, `1003`,
/// `1002`, and `1000` on normal exit, early return, or panic unwind.
#[derive(Debug)]
pub struct TerminalGuard<W: Write> {
    writer: W,
    reset: &'static str,
    torn_down: bool,
}

impl<W: Write> TerminalGuard<W> {
    /// Wraps `writer` so teardown is guaranteed when the guard is dropped or finalized.
    #[must_use]
    pub const fn new(writer: W, alt_screen: bool) -> Self {
        Self {
            writer,
            reset: if alt_screen {
                ALT_SCREEN_TEARDOWN_SEQ
            } else {
                TERMINAL_TEARDOWN_SEQ
            },
            torn_down: false,
        }
    }

    /// Guard a command frame. These frames use only SGR and relative cursor
    /// motion. Never change mouse, synchronization or screen modes here.
    pub const fn inline(writer: W) -> Self {
        Self {
            writer,
            reset: "\x1b[0m",
            torn_down: false,
        }
    }

    /// Mutable access to the underlying writer for emitting frames and mode switches.
    pub fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Explicitly runs teardown once (idempotent on repeated calls or subsequent drop).
    pub fn teardown(&mut self) -> io::Result<()> {
        if self.torn_down {
            return Ok(());
        }
        self.torn_down = true;
        self.writer.write_all(self.reset.as_bytes())?;
        self.writer.flush()
    }
}

/// Stateful diff renderer that emits only changed rows wrapped in synchronized output (`CSI ? 2026 h/l`).
#[derive(Debug, Clone)]
pub struct FrameDiff {
    shown: Vec<String>,
    top_row: usize,
}

impl Default for FrameDiff {
    fn default() -> Self {
        Self::new(1)
    }
}

impl FrameDiff {
    /// Creates a diff renderer starting at 1-indexed terminal row `top_row` (clamped to `>= 1`).
    #[must_use]
    pub const fn new(top_row: usize) -> Self {
        Self {
            shown: Vec::new(),
            top_row: if top_row == 0 { 1 } else { top_row },
        }
    }

    /// Clears cached rows so the next frame repaints completely (e.g. after terminal resize).
    pub fn invalidate(&mut self) {
        self.shown.clear();
    }

    /// Whether this frame occupies any terminal rows.
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// Replace an inline drawing beneath ordinary command output. Recompute
    /// the previous row count at the current width after a resize. An empty
    /// frame clears the drawing without moving into earlier scrollback.
    pub fn inline(
        &mut self,
        rows: Vec<String>,
        columns: usize,
        width: fn(&str) -> usize,
        out: &mut String,
    ) {
        let lines: usize = self
            .shown
            .iter()
            .map(|row| width(row).max(1).div_ceil(columns.max(1)))
            .sum();
        if lines > 0 {
            out.push('\r');
            if lines > 1 {
                let _ = write!(out, "\x1b[{}A", lines - 1);
            }
        }
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(row);
            out.push_str("\x1b[K");
        }
        if lines > 0 || !rows.is_empty() {
            out.push_str("\x1b[J");
        }
        self.shown = rows;
    }

    /// Computes a synchronized update containing only rows that changed since the last frame.
    ///
    /// Returns `None` when nothing changed or when the terminal is narrower than `canvas_cols`
    /// (preventing line wrapping from corrupting the picture).
    #[must_use]
    pub fn diff(
        &mut self,
        lines: &[String],
        term_cols: usize,
        term_rows: usize,
        canvas_cols: usize,
    ) -> Option<String> {
        if term_cols < canvas_cols || term_rows == 0 {
            self.shown.clear();
            return None;
        }
        let visible = term_rows.saturating_sub(self.top_row - 1);
        let max_rows = lines.len().min(visible);
        let mut body = String::new();
        for (idx, line) in lines.iter().take(max_rows).enumerate() {
            if self.shown.get(idx).map(String::as_str) != Some(line.as_str()) {
                let row = self.top_row + idx;
                let _ = write!(body, "\x1b[{row};1H{line}\x1b[K");
            }
        }
        for idx in max_rows..self.shown.len().min(visible) {
            let row = self.top_row + idx;
            let _ = write!(body, "\x1b[{row};1H\x1b[K");
        }
        self.shown = lines.iter().take(max_rows).cloned().collect();
        if body.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(SYNC_BEGIN.len() + body.len() + SYNC_END.len());
        out.push_str(SYNC_BEGIN);
        out.push_str(&body);
        out.push_str(SYNC_END);
        Some(out)
    }
}

/// Parsed SGR mouse action in canvas cell coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    /// Pointer moved to `(col, row)`.
    Move {
        /// Zero-based canvas column.
        col: i32,
        /// Zero-based canvas row.
        row: i32,
    },
    /// Button pressed at `(col, row)`.
    Down {
        /// Zero-based canvas column.
        col: i32,
        /// Zero-based canvas row.
        row: i32,
    },
    /// Button released at `(col, row)`.
    Up {
        /// Zero-based canvas column.
        col: i32,
        /// Zero-based canvas row.
        row: i32,
        /// `true` for right-button release.
        right: bool,
    },
    /// Motion with no button held (`button & 3 == 3`): hover movement, or release outside window if dragging.
    HoverOrRelease {
        /// Zero-based canvas column.
        col: i32,
        /// Zero-based canvas row.
        row: i32,
    },
    /// Mouse wheel scrolled vertically.
    Scroll {
        /// `true` for scroll up, `false` for scroll down.
        up: bool,
    },
}

/// Parsed user-facing terminal input event (terminal replies like OSC 11 and DA1 are absorbed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// SGR mouse event.
    Mouse(MouseEvent),
    /// Window focus gained (`true`) or lost (`false`).
    Focus(bool),
    /// Plain character keypress.
    Key(char),
}

/// Incremental non-blocking terminal input parser.
///
/// Starts with [`Theme::Light`] so Folio remains visible on both dark and light backgrounds
/// until an OSC 11 reply arrives, and absorbs late OSC 11 / DA1 replies so they never leak as
/// key presses.
#[derive(Debug, Clone)]
pub struct InputParser {
    buf: String,
    oversized: bool,
    last_feed: f64,
    theme: Theme,
    probe_complete: bool,
    row_offset: i32,
}

impl Default for InputParser {
    fn default() -> Self {
        Self::new(2)
    }
}

impl InputParser {
    /// Creates a parser whose mouse coordinates subtract `row_offset` from 1-based terminal rows
    /// (`2` when row 1 holds a command header and Folio starts on row 2, `1` when Folio starts on row 1).
    #[must_use]
    pub fn new(row_offset: i32) -> Self {
        Self {
            buf: String::new(),
            oversized: false,
            last_feed: 0.0,
            theme: Theme::Light,
            probe_complete: false,
            row_offset,
        }
    }

    /// Current terminal theme (`Theme::Light` until an OSC 11 reply overrides it).
    #[must_use]
    pub const fn theme(&self) -> Theme {
        self.theme
    }

    /// Returns `true` once the DA1 sentinel reply (`\x1b[?...c`) has been observed.
    #[must_use]
    pub const fn probe_complete(&self) -> bool {
        self.probe_complete
    }

    /// Feeds raw bytes received from the terminal at timestamp `now_secs` and returns parsed events.
    pub fn feed(&mut self, bytes: &[u8], now_secs: f64) -> Vec<InputEvent> {
        let mut events = Vec::new();
        if !bytes.is_empty() {
            self.last_feed = now_secs;
        }
        for chunk in bytes.utf8_chunks() {
            self.push(chunk.valid(), &mut events);
            if !chunk.invalid().is_empty() {
                self.push("\u{fffd}", &mut events);
            }
        }
        self.poll_timeout(now_secs);
        events
    }

    fn push(&mut self, mut text: &str, events: &mut Vec<InputEvent>) {
        const MAX_ESCAPE: usize = 1024;
        while !text.is_empty() {
            let mut end = text.len().min(MAX_ESCAPE - self.buf.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if end == 0 {
                let escape = self.buf.ends_with('\x1b');
                self.buf.truncate(2);
                if escape {
                    self.buf.push('\x1b');
                }
                self.oversized = true;
                continue;
            }
            self.buf.push_str(&text[..end]);
            text = &text[end..];
            while !self.buf.is_empty() {
                match self.consume_one() {
                    ParseStep::Event(ev) => events.push(ev),
                    ParseStep::Consumed => {}
                    ParseStep::Incomplete => break,
                }
                self.oversized = false;
            }
        }
    }

    /// Flushes a lone buffered Escape sequence after the escape timeout.
    pub fn poll_timeout(&mut self, now_secs: f64) {
        if !self.buf.is_empty() && now_secs - self.last_feed > 0.5 {
            self.buf.clear();
            self.oversized = false;
        }
    }

    fn discard(&mut self, mut end: usize) {
        while end < self.buf.len() && !self.buf.is_char_boundary(end) {
            end += 1;
        }
        self.buf.drain(..end);
    }

    fn consume_one(&mut self) -> ParseStep {
        let bytes = self.buf.as_bytes();
        let Some(&first) = bytes.first() else {
            return ParseStep::Incomplete;
        };
        if first != 0x1b {
            if let Some(ch) = self.buf.chars().next() {
                self.discard(ch.len_utf8());
                return ParseStep::Event(InputEvent::Key(ch));
            }
            return ParseStep::Incomplete;
        }
        if bytes.len() == 1 {
            return ParseStep::Incomplete;
        }
        match bytes[1] {
            b'[' => self.consume_csi(),
            b']' => self.consume_osc(),
            b'O' => {
                if bytes.len() < 3 {
                    ParseStep::Incomplete
                } else {
                    self.discard(3);
                    ParseStep::Consumed
                }
            }
            _ => {
                self.discard(2);
                ParseStep::Consumed
            }
        }
    }

    fn consume_csi(&mut self) -> ParseStep {
        let bytes = self.buf.as_bytes();
        let mut idx = 2usize;
        while idx < bytes.len() {
            let b = bytes[idx];
            if (0x40..=0x7e).contains(&b) {
                let seq = self.buf[2..=idx].to_owned();
                self.discard(idx + 1);
                return self.handle_csi(&seq);
            }
            if !(b.is_ascii_digit() || matches!(b, b';' | b'?' | b'<')) {
                self.discard(idx + 1);
                return ParseStep::Consumed;
            }
            idx += 1;
        }
        ParseStep::Incomplete
    }

    fn handle_csi(&mut self, seq: &str) -> ParseStep {
        if self.oversized {
            return ParseStep::Consumed;
        }
        if seq == "I" {
            return ParseStep::Event(InputEvent::Focus(true));
        }
        if seq == "O" {
            return ParseStep::Event(InputEvent::Focus(false));
        }
        if seq.starts_with('?') && seq.ends_with('c') {
            self.probe_complete = true;
            return ParseStep::Consumed;
        }
        if let Some(rest) = seq.strip_prefix('<')
            && let Some(way) = rest.bytes().last()
            && matches!(way, b'M' | b'm')
            && let Some(ev) = self.parse_sgr_mouse(&rest[..rest.len() - 1], way == b'M')
        {
            return ParseStep::Event(InputEvent::Mouse(ev));
        }
        ParseStep::Consumed
    }

    fn parse_sgr_mouse(&self, params: &str, pressed: bool) -> Option<MouseEvent> {
        let mut parts = params.split(';');
        let button: u32 = parts.next()?.parse().ok()?;
        let x: i32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let col = x - 1;
        let row = y - self.row_offset;
        if button & 64 != 0 {
            if button & 3 < 2 {
                return Some(MouseEvent::Scroll {
                    up: (button & 1) == 0,
                });
            }
            return None;
        }
        if button & 32 != 0 && (button & 3) == 3 {
            return Some(MouseEvent::HoverOrRelease { col, row });
        }
        if button & 32 != 0 {
            return Some(MouseEvent::Move { col, row });
        }
        if pressed {
            Some(MouseEvent::Down { col, row })
        } else {
            Some(MouseEvent::Up {
                col,
                row,
                right: (button & 3) == 2,
            })
        }
    }

    fn consume_osc(&mut self) -> ParseStep {
        let bytes = self.buf.as_bytes();
        let mut idx = 2usize;
        while idx < bytes.len() {
            if bytes[idx] == 0x07 {
                let body = self.buf[2..idx].to_owned();
                self.discard(idx + 1);
                self.handle_osc(&body);
                return ParseStep::Consumed;
            }
            if bytes[idx] == 0x1b {
                if idx + 1 >= bytes.len() {
                    return ParseStep::Incomplete;
                }
                if bytes[idx + 1] == b'\\' {
                    let body = self.buf[2..idx].to_owned();
                    self.discard(idx + 2);
                    self.handle_osc(&body);
                    return ParseStep::Consumed;
                }
                self.discard(idx);
                return ParseStep::Consumed;
            }
            idx += 1;
        }
        ParseStep::Incomplete
    }

    fn handle_osc(&mut self, body: &str) {
        if self.oversized {
            return;
        }
        let Some(rgb) = body.strip_prefix("11;rgb:") else {
            return;
        };
        let mut parts = rgb.split('/');
        let (Some(rs), Some(gs), Some(bs)) = (parts.next(), parts.next(), parts.next()) else {
            return;
        };
        if let (Some(r), Some(g), Some(b)) = (hex_byte(rs), hex_byte(gs), hex_byte(bs)) {
            let luma = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            self.theme = if luma > 128.0 {
                Theme::Light
            } else {
                Theme::Dark
            };
        }
    }
}

fn hex_byte(channel: &str) -> Option<u8> {
    let prefix = channel.get(..2)?;
    u8::from_str_radix(prefix, 16).ok()
}

enum ParseStep {
    Event(InputEvent),
    Consumed,
    Incomplete,
}

impl<W: Write> Drop for TerminalGuard<W> {
    fn drop(&mut self) {
        let _ = self.teardown();
    }
}
