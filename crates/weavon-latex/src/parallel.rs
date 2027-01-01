//! Writes the blocks of a large document on more than one thread.

use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use weavon_ast::Block;
use weavon_core::parallel::with_helpers;
use weavon_core::{Diagnostic, LogMessage};

use crate::standalone::Usage;
use crate::{BlockSlice, LatexWriter, ends_in_text};

const THREAD_BLOCKS: usize = 128;
const MOST_THREADS: usize = 8;
/// More slices than threads, so that no thread waits long for the last slice.
const SLICES_PER_THREAD: usize = 3;
/// A thread refuses deeper blocks. The caller then writes the document alone.
const THREAD_DEPTH: usize = 128;
const STACK: usize = if cfg!(debug_assertions) {
    8 << 20
} else {
    1 << 20
};

struct Slice {
    text: String,
    usage: Usage,
    warnings: Vec<LogMessage>,
    diagnostics: Vec<Diagnostic>,
}

impl LatexWriter<'_> {
    /// Writes `blocks` to `self.out` and returns `true`, or changes nothing
    /// and returns `false` when one writer must write them in order.
    #[inline(never)]
    pub(crate) fn write_parallel(
        &mut self,
        width: Option<usize>,
        limit: usize,
        blocks: &[&Block],
    ) -> bool {
        let threads = (blocks.len() / THREAD_BLOCKS).min(MOST_THREADS);
        if cfg!(target_arch = "wasm32")
            || threads < 2
            || self.beamer
            || self.registry.is_some()
            || self.media.as_ref().is_some_and(|media| !media.is_empty())
            || blocks.iter().any(|block| holds_next_blocks(block))
        {
            return false;
        }
        let parts = split(blocks, blocks.len().div_ceil(threads * SLICES_PER_THREAD));
        let limit = limit / parts.len();
        let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        let slices: Mutex<Vec<Option<Slice>>> =
            Mutex::new(std::iter::repeat_with(|| None).take(parts.len()).collect());
        let (options, csquotes, lang) = (self.options, self.csquotes, &self.citation_lang);
        let (chapter_class, native) = (self.chapter_class, self.native);
        let depth = self.max_depth.min(THREAD_DEPTH);
        let write_slice = |part: &[&Block]| -> Option<Slice> {
            let mut writer = LatexWriter::new(options, depth, false).ok()?;
            writer.csquotes = csquotes;
            writer.citation_lang.clone_from(lang);
            writer.chapter_class = chapter_class;
            writer.native = native;
            writer.language_sections = true;
            let text = writer
                .lay_out(width, limit, |writer| {
                    writer.out.reserve(part.len().saturating_mul(192));
                    writer.write_blocks_after(&mut false, BlockSlice::Refs(part))
                })
                .ok()??;
            // The numbers of these notes depend on the blocks before.
            (writer.next_note_id == 0).then_some(Slice {
                text,
                usage: writer.usage,
                warnings: std::mem::take(&mut writer.warnings),
                diagnostics: std::mem::take(&mut writer.diagnostics),
            })
        };
        let work = || {
            while !stop.load(Relaxed) {
                let index = next.fetch_add(1, Relaxed);
                let Some(part) = parts.get(index) else {
                    return;
                };
                let slice = write_slice(part);
                stop.fetch_or(slice.is_none(), Relaxed);
                slices.lock().unwrap_or_else(PoisonError::into_inner)[index] = slice;
            }
        };
        with_helpers(threads - 1, STACK, &work, &mut |started| {
            stop.fetch_or(started == 0, Relaxed);
            work();
        });
        let slices = slices.into_inner().unwrap_or_else(PoisonError::into_inner);
        if slices.iter().any(Option::is_none) {
            return false;
        }
        for (index, slice) in slices.into_iter().enumerate() {
            let Some(mut slice) = slice else { break };
            if index > 0 {
                self.out.blankline();
            }
            self.write_lines(&slice.text);
            self.usage.add(slice.usage);
            self.warnings.append(&mut slice.warnings);
            self.diagnostics.append(&mut slice.diagnostics);
        }
        true
    }
}

/// A heading with a language is the start of an environment around the blocks
/// after it.
pub(crate) fn holds_next_blocks(block: &Block) -> bool {
    matches!(block, Block::Header(b) if b.1.get("lang").or(b.1.get("dir")).is_some())
}

/// Splits `blocks` into parts of at least `size` blocks that end in text.
fn split<'a, 'b>(mut blocks: &'a [&'b Block], size: usize) -> Vec<&'a [&'b Block]> {
    let mut parts = Vec::new();
    while !blocks.is_empty() {
        let after = blocks
            .iter()
            .skip(size - 1)
            .position(|block| ends_in_text(block));
        let (part, rest) = blocks.split_at(after.map_or(blocks.len(), |more| size + more));
        parts.push(part);
        blocks = rest;
    }
    parts
}

#[cfg(test)]
mod tests {
    use weavon_ast::{Attr, Block, Inline, Pandoc, Text};
    use weavon_core::{Context, WriterOptions};

    use super::{LatexWriter, split};
    use crate::sink::LatexSink;
    use crate::{BlockSlice, body_blocks, live_blocks};

    fn words(text: &str) -> Vec<Inline> {
        let mut words = Vec::new();
        for word in text.split_whitespace() {
            words.extend([Inline::Str(Text::from(word)), Inline::Space]);
        }
        words.pop();
        words
    }

    fn code(class: &str) -> Block {
        let attr = Attr::new("", vec![class.into()], Vec::new());
        Block::CodeBlock(Box::new((attr, "def f(x):\n    return x + 1\n".into())))
    }

    fn mixed(count: usize) -> Vec<Block> {
        let note = Inline::Note(vec![Block::Para(words("a note")), code("python")]);
        (0..count)
            .map(|index| match index % 7 {
                0 => Block::Header(Box::new((
                    2,
                    Attr::default(),
                    words(&format!("part {index}")),
                ))),
                1 => Block::Para(words(&"some longer text that wraps ".repeat(1 + index % 5))),
                2 => code("python"),
                3 => Block::BulletList(vec![vec![Block::Plain(words("one"))], vec![code("c")]]),
                4 => Block::BlockQuote(vec![Block::Para(vec![note.clone()])]),
                5 => Block::Div(Box::new((Attr::default(), vec![code("rust")]))),
                _ => Block::Para(vec![Inline::Strikeout(words("old text"))]),
            })
            .collect()
    }

    /// The text of `blocks` from the threads, or `None` when they refuse.
    fn on_threads(options: &WriterOptions, blocks: &[Block]) -> Option<(String, String)> {
        let blocks: Vec<&Block> = blocks.iter().collect();
        let mut writer = LatexWriter::new(options, 100, false).unwrap();
        writer.out = LatexSink::new(Some(72), usize::MAX);
        writer.language_sections = true;
        let wrote = writer.write_parallel(Some(72), usize::MAX, &blocks);
        let usage = format!("{:?}", writer.usage);
        wrote.then(|| (writer.out.finish().unwrap(), usage))
    }

    fn on_one_thread(options: &WriterOptions, blocks: &[Block]) -> (String, String) {
        let mut writer = LatexWriter::new(options, 100, false).unwrap();
        writer.out = LatexSink::new(Some(72), usize::MAX);
        writer.language_sections = true;
        writer
            .write_blocks_after(&mut false, BlockSlice::Direct(blocks))
            .unwrap();
        let usage = format!("{:?}", writer.usage);
        (writer.out.finish().unwrap(), usage)
    }

    #[test]
    fn threads_write_the_text_and_the_features_of_one_thread() {
        let options = WriterOptions::default();
        for count in [256, 257, 700, 2_101] {
            let mut blocks = mixed(count);
            blocks.push(Block::Para(words("the end")));
            let expected = on_one_thread(&options, &blocks);
            assert!(expected.1.contains("strikeout: true"), "{}", expected.1);
            assert_eq!(
                on_threads(&options, &blocks),
                Some(expected),
                "{count} blocks"
            );
        }
    }

    #[test]
    fn one_thread_writes_what_threads_cannot_split() {
        let options = WriterOptions::default();
        let refused = |change: fn(&mut Vec<Block>)| {
            let mut blocks = mixed(700);
            blocks.push(Block::Para(words("the end")));
            change(&mut blocks);
            on_threads(&options, &blocks).is_none()
        };
        assert!(!refused(|_| ()));
        assert!(refused(|blocks| blocks.truncate(255)), "a small document");
        assert!(
            refused(|blocks| {
                let attr = Attr::new("", Vec::new(), vec![("lang".into(), "de".into())]);
                blocks[350] = Block::Header(Box::new((1, attr, words("Teil"))));
            }),
            "a heading whose language holds the blocks after it"
        );
        assert!(
            refused(|blocks| {
                for block in blocks.iter_mut().skip(300).take(100) {
                    *block = Block::Para(Vec::new());
                }
            }),
            "a slice without text"
        );
    }

    #[test]
    fn a_slice_ends_in_text() {
        let blocks = mixed(700);
        let blocks = body_blocks(&blocks, weavon_core::CiteMethod::Citeproc);
        let blocks = &blocks[..live_blocks(&blocks, false)];
        let parts = split(blocks, 3);
        assert_eq!(parts.concat().len(), blocks.len());
        assert!(
            parts
                .iter()
                .all(|part| part.last().is_some_and(|block| crate::ends_in_text(block)))
        );
    }

    #[test]
    fn a_large_fragment_keeps_the_blocks_after_the_last_text() {
        let mut blocks = mixed(700);
        blocks.extend([Block::Para(words("the end")), code("python"), code("c")]);
        let options = WriterOptions::default();
        let (expected, _) = on_one_thread(&options, &blocks);
        let doc = Pandoc {
            meta: Default::default(),
            blocks,
        };
        let text = crate::write_latex(&doc, &options, &mut Context::pure()).unwrap();
        assert_eq!(text, expected);
    }
}
