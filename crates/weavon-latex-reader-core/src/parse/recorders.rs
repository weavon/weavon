use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::is_haskell_alpha;

/// The text of the tokens read since each open recording started. The
/// recordings share one log, so a token is copied once however many are open.
#[derive(Debug, Default)]
pub struct Recorders {
    log: Text,
    examined: usize,
    /// The start in `log` and the prefix of each open recording.
    open: Vec<(usize, Text)>,
}

/// True when `text` ends with a control word such as `\alpha`. As Pandoc
/// joins tokens, a space comes between such a word and a letter after it.
fn ends_with_control_word(text: &str) -> bool {
    if !text.ends_with(is_haskell_alpha) {
        return false;
    }
    let before = text.trim_end_matches(|ch: char| is_haskell_alpha(ch) || ch == '@');
    (before.len() - before.trim_end_matches('\\').len()) % 2 == 1
}

/// The state of [`Recorders`] that [`Recorders::truncate`] goes back to.
#[derive(Clone, Copy, Debug)]
pub struct RecordMark {
    open: usize,
    len: usize,
    examined: usize,
}

impl Recorders {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Adds `text` to every open recording.
    #[inline]
    pub fn push_str(&mut self, text: &str) {
        if !self.open.is_empty() {
            self.log.push_str(text);
        }
    }

    /// Adds the text of one token to every open recording. As Pandoc joins
    /// tokens, a space comes between a control word and a letter after it.
    /// A recording that holds no token yet ends with its prefix, so it gets
    /// the space from its prefix and not from the log.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn push_token(&mut self, text: &str) {
        if self.open.is_empty() {
            return;
        }
        if text.starts_with(is_haskell_alpha) {
            let len = self.log.len();
            let spaced = ends_with_control_word(self.log.at(self.examined..));
            if spaced {
                self.log.push(' ');
            } else if self.log.ends_with(is_haskell_alpha) {
                self.examined = len;
            }
            let empty = self.open.iter_mut().rev();
            for (start, prefix) in empty.take_while(|(start, _)| *start == len) {
                match (spaced, ends_with_control_word(prefix)) {
                    (true, false) => *start += 1,
                    (false, true) => prefix.push(' '),
                    _ => {}
                }
            }
        }
        self.log.push_str(text);
    }

    pub fn mark(&self) -> RecordMark {
        RecordMark {
            open: self.open.len(),
            len: self.log.len(),
            examined: self.examined,
        }
    }

    /// Drops the recordings and the text added since `mark`.
    pub fn truncate(&mut self, mark: RecordMark) {
        self.open.truncate(mark.open);
        self.log.truncate(mark.len);
        self.examined = mark.examined;
    }

    /// Drops the newest open recording without building its text.
    pub fn discard(&mut self) {
        self.open.pop();
        self.close_log();
    }

    fn close_log(&mut self) {
        if self.open.is_empty() {
            self.log.clear();
            self.examined = 0;
        }
    }

    pub(super) fn start(&mut self, prefix: &str) {
        self.open
            .push((self.log.len(), weavon_core::shared::text_from(prefix)));
    }

    pub(super) fn stop(&mut self) -> Text {
        let Some((start, mut text)) = self.open.pop() else {
            return Text::default();
        };
        text.push_str(self.log.get(start..).unwrap_or_default());
        self.close_log();
        text
    }
}
