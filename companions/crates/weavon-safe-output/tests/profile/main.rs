#[path = "../support/mod.rs"]
mod support;

mod font;
mod image;
mod office;
mod pdf;

use support::{fixtures, fuel};
use weavon_safe_output::{
    AcceptResult::{Accepted, Rejected},
    GrammarId, accept,
};

fn refusal(g: GrammarId, file: &[u8]) -> Option<usize> {
    let mut budget = fuel();
    let result = accept(g, file, &mut budget).unwrap();
    assert_eq!(budget.depth(), 0);
    match result {
        Accepted { consumed_bytes, .. } => {
            assert_eq!(consumed_bytes, file.len() as u64);
            None
        }
        Rejected {
            consumed_bytes,
            rejection_offset,
            ..
        } => {
            assert_eq!(consumed_bytes, rejection_offset);
            assert!(rejection_offset <= file.len() as u64);
            Some(rejection_offset as usize)
        }
    }
}

fn accepts(g: GrammarId, file: &[u8]) -> bool {
    refusal(g, file).is_none()
}

fn find(bytes: &[u8], part: &[u8]) -> usize {
    let at = bytes.windows(part.len()).position(|w| w == part);
    at.unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(part)))
}

fn swap(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = find(bytes, from);
    [&bytes[..at], to, &bytes[at + from.len()..]].concat()
}

#[test]
fn a_suffix_ends_the_accepted_language() {
    for (g, mut file) in fixtures() {
        assert!(accepts(g, &file), "{g:?}");
        file.push(0);
        assert!(!accepts(g, &file), "{g:?}");
    }
}
