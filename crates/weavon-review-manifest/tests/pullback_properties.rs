//! Random reviews with a model of the writer.

mod common;

use common::*;
use weavon_review_manifest::*;

/// A small generator with a fixed seed, so that each run is the same.
struct Random {
    state: u64,
    /// `true` when the blocks of the document have markup.
    has_markup: bool,
}

impl Random {
    fn new(seed: u64) -> Self {
        Random {
            state: seed,
            has_markup: false,
        }
    }

    fn below(&mut self, limit: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 16) as usize % limit.max(1)
    }

    fn block(&mut self, id: u32) -> Result<ReadBackBlock, InvalidValue> {
        const WORDS: [&str; 16] = [
            "notice",
            "party",
            "goods",
            "within",
            "thirty",
            "days",
            "invoice",
            "shall",
            "deliver",
            "the",
            "court",
            "state",
            "price",
            "written",
            "\u{5408}\u{540C}",
            "caf\u{E9}",
        ];
        let kinds = [
            BlockKind::Para,
            BlockKind::Para,
            BlockKind::Para,
            BlockKind::CodeBlock,
            BlockKind::Heading,
            BlockKind::HorizontalRule,
        ];
        let kind = kinds[self.below(kinds.len())];
        let len = match kind {
            BlockKind::HorizontalRule => 0,
            _ if self.below(5) == 0 => 1,
            _ => 4 + self.below(12),
        };
        let words: Vec<&str> = (0..len).map(|_| WORDS[self.below(WORDS.len())]).collect();
        let mut block = ReadBackBlock::new(kind, words.join(" "));
        block.markup = self.has_markup.then(|| block.text.clone());
        if self.below(3) == 0 {
            Ok(block)
        } else {
            with_id(block, id)
        }
    }

    /// Edits, removes, moves and adds blocks.
    fn change(&mut self, blocks: &mut Vec<ReadBackBlock>, id: u32) -> Result<(), InvalidValue> {
        let at = self.below(blocks.len());
        match self.below(7) {
            0 | 1 if !blocks.is_empty() => {
                let block = &mut blocks[at];
                block.text.push_str(" amended");
                block.markup = block.markup.take().map(|markup| markup + " amended");
            }
            5 | 6 if self.has_markup && !blocks.is_empty() && !blocks[at].text.is_empty() => {
                let markup = blocks[at].markup.take().unwrap_or_default();
                let mut words: Vec<&str> = markup.split(' ').collect();
                let word = self.below(words.len());
                let bold = format!("**{}**", words[word].trim_matches('*'));
                words[word] = &bold;
                blocks[at].markup = Some(words.join(" "));
            }
            2 if !blocks.is_empty() => {
                blocks.remove(at);
            }
            3 if !blocks.is_empty() => {
                let block = blocks.remove(at);
                blocks.insert(self.below(blocks.len() + 1), block);
            }
            _ => {
                let block = self.block(id)?;
                blocks.insert(at, block);
            }
        }
        Ok(())
    }

    fn document(&mut self) -> Result<Vec<ReadBackBlock>, InvalidValue> {
        self.has_markup = self.below(2) == 0;
        let len = 1 + self.below(14);
        (0..len).map(|at| self.block(at as u32 + 1)).collect()
    }

    fn edited(
        &mut self,
        blocks: &[ReadBackBlock],
        first_id: u32,
    ) -> Result<Vec<ReadBackBlock>, InvalidValue> {
        let mut blocks = blocks.to_vec();
        for id in 0..self.below(6) as u32 {
            self.change(&mut blocks, first_id + id)?;
        }
        Ok(blocks)
    }
}

fn normalized(blocks: &[(BlockKind, String)]) -> Vec<(BlockKind, String)> {
    let text = |kind: BlockKind, text: &str| NormalizedText::new(kind, text).as_str().to_owned();
    blocks
        .iter()
        .map(|(kind, raw)| (*kind, text(*kind, raw)))
        .collect()
}

fn plain(text: &str) -> String {
    text.replace("**", "")
}

/// Returns `true` when an applied block that is not in `known` has each
/// formatted word of `block`.
fn has_formatting_of(
    block: &(BlockKind, String),
    applied: &[(BlockKind, String)],
    known: &[(BlockKind, String)],
) -> bool {
    let mut changed = applied.iter().filter(|found| !known.contains(found));
    let formatted = || block.1.split(' ').filter(|word| word.contains("**"));
    formatted().next().is_some()
        && changed.any(|(_, text)| formatted().all(|word| text.split(' ').any(|w| w == word)))
}

fn with_tier(review: &mut Review, sent: &[ReadBackBlock], tier: usize) {
    match tier {
        0 => {
            review.tier1 = vec![Tier1Base {
                origin: Tier1Origin::ExplicitSentCopy,
                digest: Sha256Digest::of(b"sent"),
                blocks: sent.to_vec(),
            }];
        }
        1 => review.rejected = Some(sent.to_vec()),
        _ => {}
    }
}

/// When the author changed nothing, the edits give the returned document.
fn the_edits_of_only_the_reviewer_give_the_returned_document(tier: usize) -> TestResult {
    let mut random = Random::new(0x9E37_79B9_7F4A_7C15);
    let (mut edits, mut moves) = (0, 0);
    for round in 0..6000 {
        let sent = random.document()?;
        let returned = random.edited(&sent, 100)?;
        if round % 3 != tier {
            continue;
        }
        let mut review = Review::of(&sent)?.returned(returned);
        with_tier(&mut review, &sent, tier);
        let result = review.run();
        let Some(found) = result.unattended_edits() else {
            if matches!(
                result.outcomes()[0].outcome,
                PullbackOutcome::Refused(Refusal::AmbiguousMatch)
            ) {
                let repeated = |blocks: &[ReadBackBlock]| {
                    let mut seen = std::collections::HashSet::new();
                    blocks
                        .iter()
                        .any(|block| !seen.insert((block.kind, &block.text)))
                };
                assert!(
                    repeated(&sent) || repeated(&review.returned),
                    "round {round}"
                );
            } else {
                assert!(
                    result.outcomes().iter().any(|block| matches!(
                        block.outcome,
                        PullbackOutcome::Ask {
                            cause: AskCause::UnverifiedInsertion,
                            ..
                        }
                    ) && block
                        .returned_index
                        .is_some_and(|at| review.returned[at].text.is_empty())),
                    "round {round}: {:?}",
                    summary(&result)
                );
            }
            continue;
        };
        edits += found.len();
        moves += found
            .iter()
            .filter(|e| matches!(e.op, EditOp::InsertBlock { .. }) && e.base_digest.is_some())
            .count();
        assert_eq!(
            normalized(&apply(&review.local, &result)),
            normalized(&texts(&review.returned)),
            "round {round}: {:?}",
            summary(&result)
        );
    }
    assert!(edits > 1600 && moves > 100, "{edits} edits, {moves} moves");
    Ok(())
}

/// No edit removes or replaces a block that the author changed, and each
/// change of the reviewer is an edit, a question, in a note or already in the
/// source.
fn a_change_of_the_author_is_never_overwritten(tier: usize) -> TestResult {
    let mut random = Random::new(0xD1B5_4A32_D192_ED03);
    let (mut questions, mut unattended) = (0, 0);
    for round in 0..6000 {
        let sent = random.document()?;
        let local = random.edited(&sent, 100)?;
        let returned = random.edited(&sent, 200)?;
        if round % 3 != tier {
            continue;
        }
        let mut review = Review::of(&sent)?.local(local).returned(returned);
        with_tier(&mut review, &sent, tier);
        let result = review.run();
        if matches!(result.outcomes()[0].outcome, PullbackOutcome::Refused(_)) {
            continue;
        }
        let sent_texts = normalized(&texts(&sent));
        let is_sent = |block: &(BlockKind, String)| sent_texts.contains(block);
        let count = |blocks: &[(BlockKind, String)], block| {
            blocks.iter().filter(|found| *found == block).count()
        };

        let local_texts = normalized(&texts(&review.local));
        let applied = normalized(&apply(&review.local, &result));
        let sent_words: Vec<String> = sent.iter().map(|block| plain(&block.text)).collect();
        let is_only_formatted = |block: &(BlockKind, String)| sent_words.contains(&plain(&block.1));
        for block in local_texts.iter().filter(|block| !is_sent(block)) {
            assert!(
                count(&applied, block) >= count(&local_texts, block)
                    || (is_only_formatted(block)
                        && has_formatting_of(block, &applied, &local_texts)),
                "round {round} lost {block:?}: {:?}",
                summary(&result)
            );
        }

        let returned_texts = normalized(&texts(&review.returned));
        let is_in_note = |at: usize| {
            let block_id = result
                .outcomes()
                .iter()
                .find(|block| block.returned_index == Some(at))
                .and_then(|block| block.block_id.as_ref());
            result.notes.iter().any(|note| match note {
                PullbackNote::FormattingNotCompared { block_ids } => {
                    block_id.is_some_and(|id| block_ids.contains(id))
                }
                _ => false,
            })
        };
        let asked: Vec<usize> = result
            .outcomes()
            .iter()
            .filter(|block| matches!(block.outcome, PullbackOutcome::Ask { .. }))
            .filter_map(|block| block.returned_index)
            .collect();
        for (at, block) in returned_texts
            .iter()
            .enumerate()
            .filter(|(_, block)| !is_sent(block))
        {
            assert!(
                applied.contains(block)
                    || asked.contains(&at)
                    || is_in_note(at)
                    || (is_only_formatted(block)
                        && has_formatting_of(block, &applied, &sent_texts)),
                "round {round} lost the edit {block:?}: {:?}",
                summary(&result)
            );
        }
        match result.unattended_edits() {
            Some(_) => unattended += 1,
            None => questions += 1,
        }
    }
    assert!(
        questions > 300 && unattended > 300,
        "{questions}, {unattended}"
    );
    Ok(())
}

/// The rounds of each tier are separate tests, so that they can run at the same time.
macro_rules! for_each_tier {
    ($($property:ident as $name:ident;)*) => {$(
        mod $name {
            use super::*;

            #[test]
            fn tier_1() -> TestResult {
                let result=$property(0);
                assert!(result.is_ok(),"{result:?}");
                result
            }

            #[test]
            fn tier_2() -> TestResult {
                let result=$property(1);
                assert!(result.is_ok(),"{result:?}");
                result
            }

            #[test]
            fn tier_3() -> TestResult {
                let result=$property(2);
                assert!(result.is_ok(),"{result:?}");
                result
            }
        }
    )*};
}

for_each_tier! {
    the_edits_of_only_the_reviewer_give_the_returned_document as reviewer_only;
    a_change_of_the_author_is_never_overwritten as both_sides;
}

/// The result does not depend on the run.
#[test]
fn the_result_is_deterministic() -> TestResult {
    let mut random = Random::new(42);
    for _ in 0..200 {
        let sent = random.document()?;
        let local = random.edited(&sent, 100)?;
        let returned = random.edited(&sent, 200)?;
        let review = Review::of(&sent)?.local(local).returned(returned);
        assert_eq!(review.run(), review.run());
    }
    Ok(())
}

/// A long document with a full rewrite ends, and gives the returned document.
#[test]
fn a_rewrite_of_a_long_document_ends() -> TestResult {
    let long = |word: &str| -> Vec<ReadBackBlock> {
        (0..3000)
            .map(|at| para(&format!("{word} paragraph {at} of the document")))
            .collect()
    };
    let mut sent = long("first");
    let mut returned = long("second");
    for blocks in [&mut sent, &mut returned] {
        blocks.insert(0, para("The same title"));
        blocks.extend((0..3000).map(|_| para("Reserved.")));
    }
    returned.truncate(5000);
    let mut review = Review::of(&sent)?.returned(returned);
    let result = review.run();
    assert_eq!(refusal(&result)?, &Refusal::AmbiguousMatch);
    review.returned.extend((0..1001).map(|_| para("Reserved.")));
    let result = review.run();
    assert!(result.unattended_edits().is_some());
    assert_eq!(apply(&review.local, &result), texts(&review.returned));
    Ok(())
}
