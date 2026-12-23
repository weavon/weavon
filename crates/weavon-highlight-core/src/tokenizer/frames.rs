use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use weavon_ast::slicing::SliceExt as _;

use crate::regex::{self, AddressMap};
use crate::syntax::{Context, Re};

/// The ranges of one match in the input. Rule attempts share the captures.
#[derive(Clone, Default)]
pub(super) enum Captures<'l> {
    #[default]
    Empty,
    Single {
        line: &'l str,
        group: u8,
        start: usize,
        end: usize,
    },
    Many(Rc<CaptureSet<'l>>),
}

pub(super) struct CaptureSet<'l> {
    pub(super) line: &'l str,
    /// The groups in ascending order.
    pub(super) groups: Vec<(usize, Range<usize>)>,
}

impl Captures<'_> {
    #[inline]
    pub(super) fn get(&self, n: usize) -> Option<&str> {
        match self {
            Self::Empty => None,
            Self::Single {
                line,
                group,
                start,
                end,
            } => (usize::from(*group) == n).then(|| line.get(*start..*end).unwrap_or("")),
            Self::Many(set) => {
                let (_, range) = set.groups.iter().find(|(group, _)| *group == n)?;
                Some(set.line.get(range.clone()).unwrap_or(""))
            }
        }
    }

    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[inline(always)]
    pub(super) fn clear(&mut self) {
        *self = Self::Empty;
    }
}

type DynamicCache = AddressMap<*const Re, Option<Rc<Dynamic>>>;

pub(super) struct Frame<'s, 'l> {
    pub(super) context: &'s Context,
    pub(super) captures: Captures<'l>,
    /// The dynamic patterns of the context with these captures, by the
    /// address of the rule pattern. Lazily allocated only when a dynamic
    /// regex actually runs in this frame.
    pub(super) dynamic: Option<Box<DynamicCache>>,
    /// Cached stop mask for this frame (`None` = uncomputed, `Some(mask)` = cached).
    pub(super) stop_mask: Option<Option<u128>>,
}

impl<'s, 'l> Frame<'s, 'l> {
    #[inline(always)]
    pub(super) fn new(context: &'s Context) -> Self {
        Frame {
            context,
            captures: Captures::default(),
            dynamic: None,
            stop_mask: None,
        }
    }
}

/// Small inline-backed context frame stack so shallow code blocks (depth <= 4)
/// perform zero heap allocations for the frame stack.
pub(super) struct FrameStack<'s, 'l> {
    inline: [Option<Frame<'s, 'l>>; 4],
    inline_len: usize,
    overflow: Vec<Frame<'s, 'l>>,
}

impl<'s, 'l> FrameStack<'s, 'l> {
    #[inline(always)]
    pub(super) fn with_root(root: Frame<'s, 'l>) -> Self {
        Self {
            inline: [Some(root), None, None, None],
            inline_len: 1,
            overflow: Vec::new(),
        }
    }

    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.inline_len + self.overflow.len()
    }

    #[inline(always)]
    pub(super) fn last(&self) -> Option<&Frame<'s, 'l>> {
        if let Some(frame) = self.overflow.last() {
            Some(frame)
        } else if self.inline_len > 0 {
            self.inline.at(self.inline_len - 1).as_ref()
        } else {
            None
        }
    }

    #[inline(always)]
    pub(super) fn last_mut(&mut self) -> Option<&mut Frame<'s, 'l>> {
        if let Some(frame) = self.overflow.last_mut() {
            Some(frame)
        } else if self.inline_len > 0 {
            self.inline[self.inline_len - 1].as_mut()
        } else {
            None
        }
    }

    #[inline(always)]
    pub(super) fn push(&mut self, frame: Frame<'s, 'l>) {
        if self.inline_len < self.inline.len() && self.overflow.is_empty() {
            self.inline[self.inline_len] = Some(frame);
            self.inline_len += 1;
        } else {
            self.overflow.push(frame);
        }
    }

    #[inline(always)]
    pub(super) fn pop(&mut self) -> Option<Frame<'s, 'l>> {
        if let Some(frame) = self.overflow.pop() {
            Some(frame)
        } else if self.inline_len > 0 {
            self.inline_len -= 1;
            self.inline[self.inline_len].take()
        } else {
            None
        }
    }

    #[inline(always)]
    pub(super) fn context_at(&self, idx: usize) -> Option<&'s Context> {
        if idx < self.inline_len {
            self.inline.at(idx).as_ref().map(|f| f.context)
        } else {
            self.overflow.get(idx - self.inline_len).map(|f| f.context)
        }
    }
}

pub(super) struct Dynamic {
    pub(super) re: regex::Regex,
    pub(super) groups: HashMap<usize, regex::Regex>,
    pub(super) program: regex::ProgramCell,
}
