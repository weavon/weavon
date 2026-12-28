//! The contract of [`Splices`] against a reference model that looks at one
//! input byte at a time and does no offset arithmetic.

#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]

use std::ops::Range;

use weavon_archive::xml::{Splice, SpliceError, Splices};

const INPUT: &[u8] = b"abcd";

#[derive(Clone)]
struct Run {
    pushes: Vec<Result<(), SpliceError>>,
    output: Vec<u8>,
}

fn run(input: &[u8], edits: &[Splice]) -> Run {
    let mut splices = Splices::new(input.len());
    let pushes = edits
        .iter()
        .map(|edit| {
            let before = splices.clone();
            let result = splices.push(edit.clone());
            assert_eq!(splices == before, result.is_err(), "{edits:?}");
            result
        })
        .collect();
    Run {
        pushes,
        output: splices.apply(input).unwrap(),
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    let inside = |at: usize, range: &Range<usize>| range.clone().skip(1).any(|idx| idx == at);
    a.clone().any(|idx| b.contains(&idx))
        || (a.is_empty() && inside(a.start, b))
        || (b.is_empty() && inside(b.start, a))
}

fn model_output(input: &[u8], edits: &[&Splice]) -> Vec<u8> {
    let mut out = Vec::new();
    for at in 0..=input.len() {
        let starting = edits.iter().copied().filter(|edit| edit.range.start == at);
        let (insertions, replacements): (Vec<&Splice>, Vec<&Splice>) =
            starting.partition(|edit| edit.range.is_empty());
        for edit in insertions.into_iter().chain(replacements) {
            out.extend_from_slice(&edit.bytes);
        }
        if !edits.iter().any(|edit| edit.range.contains(&at)) {
            out.extend(input.get(at));
        }
    }
    out
}

fn agrees_with_the_model(input: &[u8], edits: &[Splice], run: &Run) -> bool {
    let mut added: Vec<&Splice> = Vec::new();
    for (edit, result) in edits.iter().zip(&run.pushes) {
        let out_of_bounds = edit.range.start > edit.range.end || edit.range.end > input.len();
        let mut overlapping = added
            .iter()
            .map(|existing| &existing.range)
            .filter(|existing| !out_of_bounds && overlaps(existing, &edit.range))
            .peekable();
        let agrees = match result {
            Ok(()) => !out_of_bounds && overlapping.peek().is_none(),
            Err(SpliceError::OutOfBounds { range, len }) => {
                out_of_bounds && *range == edit.range && *len == input.len()
            }
            Err(SpliceError::Overlap { range, existing }) => {
                *range == edit.range && overlapping.any(|overlapping| overlapping == existing)
            }
            Err(_) => false,
        };
        if !agrees {
            return false;
        }
        if result.is_ok() {
            added.push(edit);
        }
    }
    run.pushes.len() == edits.len() && run.output == model_output(input, &added)
}

fn each_sequence(edits: &[Splice], len: usize, visit: &mut impl FnMut(&[Splice])) {
    fn extend(
        edits: &[Splice],
        len: usize,
        sequence: &mut Vec<Splice>,
        visit: &mut impl FnMut(&[Splice]),
    ) {
        if sequence.len() == len {
            return visit(sequence);
        }
        for edit in edits {
            let mut edit = edit.clone();
            if !edit.bytes.is_empty() {
                edit.bytes = sequence.len().to_string().into_bytes();
            }
            sequence.push(edit);
            extend(edits, len, sequence, visit);
            sequence.pop();
        }
    }
    extend(edits, len, &mut Vec::new(), visit);
}

fn edits(points: &[usize], new_bytes: &[&[u8]]) -> Vec<Splice> {
    let mut edits = Vec::new();
    for &start in points {
        for &end in points {
            edits.extend(new_bytes.iter().map(|bytes| Splice {
                range: start..end,
                bytes: bytes.to_vec(),
            }));
        }
    }
    edits
}

fn in_bounds(new_bytes: &[&[u8]]) -> Vec<Splice> {
    let mut edits = edits(&[0, 1, 2, 3, 4], new_bytes);
    edits.retain(|edit| edit.range.start <= edit.range.end);
    edits
}

fn check(input: &[u8], edits: &[Splice], len: usize) {
    each_sequence(edits, len, &mut |edits| {
        let run = run(input, edits);
        assert!(
            agrees_with_the_model(input, edits, &run),
            "{edits:?}: {:?}, {:?}",
            run.pushes,
            run.output
        );
    });
}

#[test]
fn each_short_sequence_of_edits_gives_the_result_of_the_model() {
    for len in 0..=3 {
        check(INPUT, &in_bounds(&[b"", b"new"]), len);
    }
    check(INPUT, &in_bounds(&[b"new"]), 4);
}

#[test]
fn each_range_of_extreme_positions_gives_the_result_of_the_model() {
    let points = [0, 2, 4, 5, usize::MAX - 1, usize::MAX];
    for len in 1..=2 {
        check(INPUT, &edits(&points, &[b"", b"new"]), len);
    }
}

#[test]
fn edits_of_an_empty_input_give_the_result_of_the_model() {
    for len in 0..=3 {
        check(b"", &edits(&[0, 1, usize::MAX], &[b"", b"new"]), len);
    }
}

#[test]
fn an_input_with_a_different_length_is_an_error() {
    for edit in in_bounds(&[b"", b"new"]) {
        let mut splices = Splices::new(INPUT.len());
        splices.push(edit).unwrap();
        for input in [&b""[..], b"abc", b"abcde"] {
            assert_eq!(
                splices.clone().apply(input),
                Err(SpliceError::InputLength {
                    expected: INPUT.len(),
                    actual: input.len()
                })
            );
        }
    }
}

#[test]
fn positions_count_bytes_and_can_split_a_character() {
    let input = "a\u{ef}\u{8a9e}";
    let points: Vec<usize> = (0..=input.len()).collect();
    let (mut valid, mut split) = (0, 0);
    for edit in edits(&points, &["\u{e9}".as_bytes()]) {
        let Range { start, end } = edit.range;
        if start > end {
            continue;
        }
        let edits = [edit];
        let run = run(input.as_bytes(), &edits);
        assert!(agrees_with_the_model(input.as_bytes(), &edits, &run));
        let on_boundaries = input.is_char_boundary(start) && input.is_char_boundary(end);
        assert_eq!(
            std::str::from_utf8(&run.output).is_ok(),
            on_boundaries,
            "{start}..{end}"
        );
        *(if on_boundaries {
            &mut valid
        } else {
            &mut split
        }) += 1;
    }
    assert!(valid > 0 && split > 0);
}

#[test]
fn the_model_finds_each_planted_fault() {
    let differences = |plant: &dyn Fn(&[Splice]) -> Run| {
        let mut count = 0;
        each_sequence(&in_bounds(&[b"", b"new"]), 2, &mut |edits| {
            count += usize::from(!agrees_with_the_model(INPUT, edits, &plant(edits)));
        });
        count
    };
    let with_output = |edits: &[Splice], change: fn(&mut Vec<u8>)| {
        let mut run = run(INPUT, edits);
        change(&mut run.output);
        run
    };
    let with_error = |edits: &[Splice], change: fn(&mut SpliceError)| {
        let mut run = run(INPUT, edits);
        run.pushes
            .iter_mut()
            .filter_map(|result| result.as_mut().err())
            .for_each(change);
        run
    };
    assert_eq!(differences(&|edits| run(INPUT, edits)), 0);

    assert_ne!(
        differences(&|edits| {
            let mut reversed = edits.to_vec();
            reversed.reverse();
            run(INPUT, &reversed)
        }),
        0
    );
    assert_ne!(
        differences(&|edits| {
            let mut short = edits.to_vec();
            for edit in &mut short {
                edit.range.end = edit.range.end.max(edit.range.start + 1) - 1;
            }
            run(INPUT, &short)
        }),
        0
    );
    assert_ne!(
        differences(&|edits| with_output(edits, |output| output
            .truncate(output.len().saturating_sub(1)))),
        0
    );
    assert_ne!(
        differences(&|edits| Run {
            pushes: vec![Ok(()); edits.len()],
            ..run(INPUT, edits)
        }),
        0
    );
    assert_ne!(
        differences(&|edits| with_error(edits, |error| {
            if let SpliceError::Overlap { range, existing } = error {
                std::mem::swap(range, existing);
            }
        })),
        0
    );
    assert_ne!(
        differences(&|edits| {
            let mut kept = run(INPUT, edits);
            if kept.pushes.iter().any(Result::is_err) {
                kept.output = run(INPUT, &edits[1..]).output;
            }
            kept
        }),
        0
    );
}
