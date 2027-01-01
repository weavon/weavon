//! Writes the JSON text of a document while other threads encode its next blocks.

use std::io::{BufWriter, Result, Write};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use weavon::ast::json::{TAIL, encode_blocks, encode_head, to_json_writer};
use weavon::ast::{Block, Pandoc};
use weavon::parallel::with_helpers;

/// The fewest bytes of a write, except for the last one. A reader that closes
/// its pipe then sees the same first write for each number of threads.
const PIECE: usize = 64 << 10;
/// The number of blocks that a thread encodes at a time.
const STEP: usize = 128;
/// The number of steps that can be ready or in work before the next write.
const AHEAD: usize = 8;
const MOST_HELPERS: usize = 4;
/// The encoder uses no recursion.
const STACK: usize = 256 << 10;

#[derive(Default)]
struct Queue {
    next: usize,
    written: usize,
    ready: [Option<Vec<u8>>; AHEAD],
    spare: Vec<Vec<u8>>,
    stop: bool,
}

struct Steps<'a> {
    chunks: Vec<&'a [Block]>,
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Steps<'_> {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'q>(&self, queue: MutexGuard<'q, Queue>) -> MutexGuard<'q, Queue> {
        self.changed
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn encode(&self) {
        let mut queue = self.lock();
        loop {
            let at = queue.next;
            let Some(blocks) = self.chunks.get(at).filter(|_| !queue.stop) else {
                return;
            };
            if at >= queue.written + AHEAD {
                queue = self.wait(queue);
                continue;
            }
            queue.next += 1;
            let mut text = queue.spare.pop().unwrap_or_default();
            drop(queue);
            text.clear();
            if at > 0 {
                text.push(b',');
            }
            encode_blocks(blocks, &mut text);
            queue = self.lock();
            queue.ready[at % AHEAD] = Some(text);
            self.changed.notify_all();
        }
    }

    fn take(&self, at: usize) -> Vec<u8> {
        let mut queue = self.lock();
        loop {
            if let Some(text) = queue.ready[at % AHEAD].take() {
                return text;
            }
            queue = self.wait(queue);
        }
    }

    fn write(&self, mut pending: Vec<u8>, trailer: &[u8], output: &mut dyn Write) -> Result<()> {
        for at in 0..self.chunks.len() {
            let text = self.take(at);
            if pending.is_empty() && text.len() >= PIECE {
                output.write_all(&text)?;
            } else {
                pending.extend_from_slice(&text);
                if pending.len() >= PIECE {
                    output.write_all(&pending)?;
                    pending.clear();
                }
            }
            let mut queue = self.lock();
            queue.written += 1;
            queue.spare.push(text);
            self.changed.notify_all();
        }
        pending.extend_from_slice(TAIL);
        pending.extend_from_slice(trailer);
        output.write_all(&pending)
    }
}

/// Writes the JSON text of `doc` and then `trailer`. With `alone`, no other
/// thread starts and only one piece of the text is in memory.
pub(super) fn stream_json(
    doc: &Pandoc,
    trailer: &[u8],
    alone: bool,
    output: &mut dyn Write,
) -> Result<()> {
    let helpers = if alone {
        0
    } else {
        (doc.blocks.len() / (2 * STEP)).min(MOST_HELPERS)
    };
    let steps = Steps {
        chunks: doc.blocks.chunks(STEP).collect(),
        queue: Mutex::default(),
        changed: Condvar::new(),
    };
    let mut written = Ok(());
    with_helpers(helpers, STACK, &|| steps.encode(), &mut |started| {
        written = if started == 0 {
            let mut output = BufWriter::with_capacity(PIECE, &mut *output);
            to_json_writer(doc, &mut output)
                .and_then(|()| output.write_all(trailer))
                .and_then(|()| output.flush())
        } else {
            let mut head = Vec::new();
            encode_head(doc, &mut head);
            let written = steps.write(head, trailer, output);
            steps.lock().stop = true;
            steps.changed.notify_all();
            written
        };
    });
    written.and_then(|()| output.flush())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use weavon::ast::json::to_json;
    use weavon::ast::{Inline, MetaValue};

    fn document(blocks: usize) -> Pandoc {
        let mut doc = Pandoc::default();
        doc.meta
            .insert("title", MetaValue::MetaString("a\"b".into()));
        doc.blocks = (0..blocks)
            .map(|at| {
                let word = Inline::Str(format!("word{at}").into());
                Block::Para(vec![word; at % 97])
            })
            .collect();
        doc
    }

    #[derive(Default)]
    struct Pieces(Vec<Vec<u8>>, Option<usize>);

    impl Write for Pieces {
        fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            if self.1 == Some(self.0.len()) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_text_is_that_of_one_thread_for_each_number_of_blocks() {
        for blocks in [0, 1, STEP, 2 * STEP - 1, 2 * STEP, 2 * STEP + 1, 5_000] {
            let doc = document(blocks);
            for alone in [true, false] {
                let mut out = Pieces::default();
                stream_json(&doc, b"\r\n", alone, &mut out).unwrap();
                let text = String::from_utf8(out.0.concat()).unwrap();
                assert!(
                    text == to_json(&doc) + "\r\n",
                    "{blocks} blocks, alone {alone}"
                );
            }
        }
    }

    #[test]
    fn a_failed_write_ends_the_helpers_and_gives_its_error() {
        let doc = document(20_000);
        for at in [0, 1, 7] {
            let mut out = Pieces(Vec::new(), Some(at));
            let error = stream_json(&doc, b"\n", false, &mut out).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
            assert_eq!(out.0.len(), at);
        }
    }

    #[test]
    fn only_the_last_write_is_short() {
        let mut out = Pieces::default();
        stream_json(&document(5_000), b"\n", false, &mut out).unwrap();
        let (_, first) = out.0.split_last().unwrap();
        assert!(first.len() > 3);
        assert!(first.iter().all(|piece| piece.len() >= 60 << 10));
    }
}
