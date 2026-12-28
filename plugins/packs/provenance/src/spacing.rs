//! A fingerprint in the widths of the spaces between words.
//!
//! Each recipient gets a copy with small changes that come from a secret key.
//! In each pair of spaces, one becomes wider and the other one becomes
//! narrower by the same step, so the width of the line does not change.

use weavon_core::shared::{sha256, sha256_parts};

const BLOCK: usize = 64;

/// The key of one recipient, made from the secret key and the name of the
/// recipient.
#[derive(Clone)]
pub struct Fingerprint {
    key: [u8; 32],
}

fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0; BLOCK];
    let short;
    let key = if key.len() > BLOCK {
        short = sha256(key);
        &short[..]
    } else {
        key
    };
    for (byte, key) in block.iter_mut().zip(key) {
        *byte = *key;
    }
    let inner = sha256_parts(&[&block.map(|byte| byte ^ 0x36), message]);
    sha256_parts(&[&block.map(|byte| byte ^ 0x5C), &inner])
}

impl Fingerprint {
    /// Makes the fingerprint of the recipient `recipient`. Use a different
    /// key for each document.
    pub fn new(key: &[u8; 32], recipient: &str) -> Fingerprint {
        let message = [b"weavon spacing 1\0", recipient.as_bytes()].concat();
        Fingerprint {
            key: hmac(key, &message),
        }
    }

    /// For each pair of the line, tells whether the first space is the wider
    /// one.
    fn bits(&self, line: u32) -> impl Iterator<Item = bool> {
        (0u32..).flat_map(move |block| {
            let message = u64::from(line) << 32 | u64::from(block);
            let bytes = hmac(&self.key, &message.to_be_bytes());
            bytes
                .into_iter()
                .flat_map(|byte| (0..8).map(move |bit| byte >> bit & 1 == 1))
        })
    }

    /// The change of each of the `spaces` word spaces of the line `line`, as
    /// 1, -1, or 0 steps. The sum is zero. The last space of an odd number of
    /// spaces does not change.
    pub fn steps(&self, line: u32, spaces: usize) -> Vec<i8> {
        let pairs = self.bits(line).take(spaces / 2);
        let mut steps: Vec<i8> = pairs
            .flat_map(|is_first| if is_first { [1, -1] } else { [-1, 1] })
            .collect();
        steps.resize(spaces, 0);
        steps
    }

    fn compare(&self, first_line: u32, lines: &[Vec<Option<f64>>]) -> Score {
        let mut score = Score::default();
        for (line, spaces) in (first_line..).zip(lines) {
            for (pair, is_first) in spaces.as_chunks().0.iter().zip(self.bits(line)) {
                let [Some(first), Some(second)] = *pair else {
                    continue;
                };
                if first != second {
                    score.pairs += 1;
                    score.matches += u32::from((first > second) == is_first);
                }
            }
        }
        score
    }
}

#[derive(Default, Clone, Copy)]
struct Score {
    matches: u32,
    pairs: u32,
}

impl Score {
    /// An upper bound of the natural logarithm of the probability that a copy
    /// with no relation to the fingerprint has this number of matches or
    /// more.
    fn log_chernoff_bound(self) -> f64 {
        let pairs = f64::from(self.pairs);
        let share = f64::from(self.matches) / pairs;
        if self.pairs == 0 || share <= 0.5 {
            return 0.0;
        }
        let part = |share: f64| if share > 0.0 { share * share.ln() } else { 0.0 };
        -pairs * (std::f64::consts::LN_2 + part(share) + part(1.0 - share))
    }
}

/// The recipient of a copy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trace {
    /// The position of the recipient in the list of the caller.
    pub recipient: usize,
    /// The line of the document at which the copy starts, counted from 0.
    pub first_line: u32,
    /// The number of pairs that agree with the fingerprint.
    pub matches: u32,
    /// The number of pairs that the comparison used.
    pub pairs: u32,
    /// An upper bound of the probability of a wrong result.
    pub probability: f64,
}

/// Finds the recipient of a copy from the measured widths of its spaces, line
/// by line. A space that the caller could not measure is `None`. The copy can
/// be an excerpt of a document that has `document_lines` lines.
///
/// The result is `None` when no recipient has a probability of a wrong result
/// of `max_probability` or less.
pub fn trace(
    recipients: &[Fingerprint],
    lines: &[Vec<Option<f64>>],
    document_lines: u32,
    max_probability: f64,
) -> Option<Trace> {
    if lines.is_empty() {
        return None;
    }
    let last_start = document_lines.saturating_sub(u32::try_from(lines.len()).ok()?);
    let ln_comparisons = (recipients.len() as f64 * (f64::from(last_start) + 1.0)).ln();
    let all = recipients
        .iter()
        .enumerate()
        .flat_map(|(recipient, fingerprint)| {
            (0..=last_start).map(move |first_line| {
                let score = fingerprint.compare(first_line, lines);
                Trace {
                    recipient,
                    first_line,
                    matches: score.matches,
                    pairs: score.pairs,
                    probability: (score.log_chernoff_bound() + ln_comparisons).exp().min(1.0),
                }
            })
        });
    let best = all.min_by(|a, b| a.probability.total_cmp(&b.probability))?;
    (best.probability <= max_probability).then_some(best)
}
