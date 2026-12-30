use crate::gather::Put as _;
use std::io;
use std::panic::AssertUnwindSafe;

use flate2::{Compress, Compression, FlushCompress};

const OUTPUT_CHUNK: usize = 32 << 10;

/// The most input bytes of an entry that [`Deflater::recent`] keeps.
const SMALL: usize = 1 << 10;

const MAX_RECENT: usize = 16;

/// Deflates each entry as a new encoder does. Each stream starts from a reset
/// state, so its bytes do not depend on the entries before it.
pub(super) struct Deflater {
    /// A panic can leave a half-written state, and the next entry resets it.
    encoder: AssertUnwindSafe<Compress>,
    chunk: Vec<u8>,
    /// The input and the output of the last small entries. An office package
    /// has many equal small parts, such as the relationships of its slides.
    recent: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Deflater {
    pub(super) fn new() -> Self {
        Self {
            encoder: AssertUnwindSafe(Compress::new(Compression::default(), false)),
            chunk: Vec::with_capacity(OUTPUT_CHUNK),
            recent: Vec::new(),
        }
    }

    pub(super) fn append(
        &mut self,
        out: &mut Vec<u8>,
        bytes: &[u8],
        stop: &mut dyn FnMut() -> bool,
    ) -> io::Result<()> {
        if let Some((_, deflated)) = self.recent.iter().find(|(input, _)| input == bytes) {
            return push(out, deflated, stop);
        }
        let start = out.len();
        self.encode(out, bytes, stop)?;
        if bytes.len() <= SMALL
            && let Some(deflated) = out.get(start..)
        {
            if self.recent.len() == MAX_RECENT {
                self.recent.remove(0);
            }
            self.recent.put((bytes.to_vec(), deflated.to_vec()));
        }
        Ok(())
    }

    /// The encoder gets all of `bytes` before it gets the end of the stream,
    /// because another split of the input can change the deflated bytes.
    fn encode(
        &mut self,
        out: &mut Vec<u8>,
        bytes: &[u8],
        stop: &mut dyn FnMut() -> bool,
    ) -> io::Result<()> {
        self.encoder.reset();
        loop {
            let rest = usize::try_from(self.encoder.total_in())
                .ok()
                .and_then(|taken| bytes.get(taken..))
                .unwrap_or_default();
            let flush = if rest.is_empty() {
                FlushCompress::Finish
            } else {
                FlushCompress::None
            };
            self.chunk.clear();
            self.encoder.compress_vec(rest, &mut self.chunk, flush)?;
            if !self.chunk.is_empty() {
                push(out, &self.chunk, stop)?;
            } else if rest.is_empty() {
                return Ok(());
            }
        }
    }
}

fn push(out: &mut Vec<u8>, bytes: &[u8], stop: &mut dyn FnMut() -> bool) -> io::Result<()> {
    if stop() {
        return Err(io::Error::other("the caller stopped the entry"));
    }
    out.extend_from_slice(bytes);
    Ok(())
}
