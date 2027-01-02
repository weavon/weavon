use super::*;

/// Small inline buffer for pipe-table columns/cells so tables with `<= 16`
/// columns never heap-allocate temporary column vectors.
pub enum SmallBuf<T: Copy> {
    Inline { buf: [T; 16], len: usize },
    Heap(Vec<T>),
}

impl<T: Copy> SmallBuf<T> {
    pub fn new(zero: T) -> Self {
        SmallBuf::Inline {
            buf: [zero; 16],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        match self {
            SmallBuf::Inline { len, .. } => *len = 0,
            SmallBuf::Heap(v) => v.clear(),
        }
    }

    #[inline(always)]
    pub fn push(&mut self, value: T) {
        if let SmallBuf::Inline { buf, len } = self
            && *len < buf.len()
        {
            buf[*len] = value;
            *len += 1;
            return;
        }
        self.push_cold(value);
    }

    #[cold]
    #[inline(never)]
    fn push_cold(&mut self, value: T) {
        match self {
            SmallBuf::Inline { buf, len } => {
                let mut v = Vec::with_capacity(32);
                v.extend_from_slice(buf.at(..*len));
                v.push(value);
                *self = SmallBuf::Heap(v);
            }
            SmallBuf::Heap(v) => v.push(value),
        }
    }

    pub fn remove_first(&mut self) {
        match self {
            SmallBuf::Inline { buf, len } if *len > 0 => {
                buf.copy_within(1..*len, 0);
                *len -= 1;
            }
            SmallBuf::Inline { .. } => {}
            SmallBuf::Heap(v) if !v.is_empty() => {
                v.remove(0);
            }
            SmallBuf::Heap(_) => {}
        }
    }

    pub fn pop(&mut self) {
        match self {
            SmallBuf::Inline { len, .. } if *len > 0 => *len -= 1,
            SmallBuf::Inline { .. } => {}
            SmallBuf::Heap(v) => {
                v.pop();
            }
        }
    }

    pub fn as_slice(&self) -> &[T] {
        match self {
            SmallBuf::Inline { buf, len } => buf.at(..*len),
            SmallBuf::Heap(v) => v.as_slice(),
        }
    }
}

const PIPE_PLAIN_STOP: [u8; 256] = {
    let mut t = [0u8; 256];
    t[b'|' as usize] = 1;
    t[b'\\' as usize] = 2;
    t[b'`' as usize] = 2;
    t[b'<' as usize] = 3;
    t[b'$' as usize] = 4;
    t
};

/// Single-pass fast splitter for short (`<= 256` bytes) pipe rows free of
/// escapes, code spans, `$` (when `tex_math_dollars` is enabled), and `<`
/// (when `raw_html` is enabled).
/// Returns `Some(true)` if pipes were found, `Some(false)` if no pipe was
/// present, or `None` if a special byte requires the full `split_pipes` path.
#[cfg_attr(weavon_dist, optimize(speed))]
pub fn split_pipes_plain(
    line: &str,
    raw_html: bool,
    tex_math_dollars: bool,
    out: &mut SmallBuf<(usize, usize)>,
) -> Option<bool> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    if len > 256 {
        return None;
    }
    out.clear();
    let mut i = 0usize;
    while i < len && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    let mut pipes = 0usize;
    let mut cell_start = 0usize;
    if i < len && bytes[i] == b'|' {
        pipes = 1;
        i += 1;
        cell_start = i;
    }
    while i < len {
        while i + 4 <= len
            && (PIPE_PLAIN_STOP[usize::from(bytes[i])]
                | PIPE_PLAIN_STOP[usize::from(bytes[i + 1])]
                | PIPE_PLAIN_STOP[usize::from(bytes[i + 2])]
                | PIPE_PLAIN_STOP[usize::from(bytes[i + 3])])
                == 0
        {
            i += 4;
        }
        while i < len && PIPE_PLAIN_STOP[usize::from(bytes[i])] == 0 {
            i += 1;
        }
        if i >= len {
            break;
        }
        match PIPE_PLAIN_STOP[usize::from(bytes[i])] {
            1 => {
                pipes += 1;
                out.push((cell_start, i));
                cell_start = i + 1;
            }
            2 => return None,
            3 if raw_html => return None,
            4 if tex_math_dollars => return None,
            _ => {}
        }
        i += 1;
    }
    crate::step(len);
    if pipes == 0 {
        return Some(false);
    }
    if bytes
        .get(cell_start..)
        .unwrap_or(&[])
        .iter()
        .any(|&b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
    {
        out.push((cell_start, len));
    }
    Some(true)
}
