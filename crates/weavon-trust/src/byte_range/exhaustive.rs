use std::ops::Range;

use super::{ByteRangeError, ContentsSpan, ValidByteRange, spec};

const LONGEST_FILE: u64 = 8;

type Check = fn([i64; 4], u64, ContentsSpan) -> Result<ValidByteRange, ByteRangeError>;

#[derive(Debug, PartialEq, Eq)]
struct Counterexample {
    file_len: u64,
    contents: Range<u64>,
    numbers: [i64; 4],
}

fn painted(numbers: [i64; 4], file_len: u64) -> Option<Vec<bool>> {
    let mut bytes = vec![false; file_len as usize];
    let mut last = None;
    for [offset, len] in [[numbers[0], numbers[1]], [numbers[2], numbers[3]]] {
        if offset < 0 || len <= 0 {
            return None;
        }
        for at in offset..offset + len {
            if last.is_some_and(|last| at <= last) {
                return None;
            }
            *bytes.get_mut(at as usize)? = true;
            last = Some(at);
        }
    }
    Some(bytes)
}

fn signs_all_but(contents: &Range<u64>, numbers: [i64; 4], file_len: u64) -> bool {
    let Some(bytes) = painted(numbers, file_len) else {
        return false;
    };
    let end = bytes.iter().rposition(|&signed| signed).unwrap() as u64 + 1;
    bytes[0]
        && contents.end < end
        && (0..end).all(|at| bytes[at as usize] != contents.contains(&at))
}

fn first_counterexample(check: Check) -> Option<Counterexample> {
    for file_len in 0..=LONGEST_FILE {
        let values = -1..=file_len as i64 + 1;
        for start in 0..=file_len {
            for end in start + 1..=file_len + 1 {
                let contents = ContentsSpan { start, end };
                for first in values.clone() {
                    for first_len in values.clone() {
                        for second in values.clone() {
                            for second_len in values.clone() {
                                let numbers = [first, first_len, second, second_len];
                                let expected = signs_all_but(&(start..end), numbers, file_len);
                                if check(numbers, file_len, contents).is_ok() != expected {
                                    return Some(Counterexample {
                                        file_len,
                                        contents: start..end,
                                        numbers,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

#[test]
fn the_check_accepts_exactly_the_ranges_that_sign_all_but_contents() {
    assert_eq!(first_counterexample(ValidByteRange::new), None);
}

#[test]
fn a_check_with_no_gap_rule_has_a_counterexample() {
    let faulty: Check = |numbers, file_len, contents| {
        let gap = u64::try_from(numbers[1])
            .ok()
            .zip(u64::try_from(numbers[2]).ok())
            .filter(|(start, end)| start < end)
            .map_or(contents, |(start, end)| ContentsSpan { start, end });
        ValidByteRange::new(numbers, file_len, gap)
    };
    let gap_at_byte_1_but_contents_at_byte_0 = Counterexample {
        file_len: 3,
        contents: 0..1,
        numbers: [0, 1, 2, 1],
    };
    assert_eq!(
        first_counterexample(faulty),
        Some(gap_at_byte_1_but_contents_at_byte_0)
    );
}

#[test]
fn a_check_with_an_end_bound_off_by_one_has_a_counterexample() {
    let faulty: Check =
        |numbers, file_len, contents| ValidByteRange::new(numbers, file_len + 1, contents);
    let last_byte_is_after_the_file = Counterexample {
        file_len: 2,
        contents: 1..2,
        numbers: [0, 1, 2, 1],
    };
    assert_eq!(
        first_counterexample(faulty),
        Some(last_byte_is_after_the_file)
    );
}

#[test]
fn the_definition_of_the_proofs_agrees_with_the_map_of_the_bytes() {
    let as_specified: Check = |numbers, file_len, contents| {
        spec::is_valid(numbers, file_len, &(contents.start..contents.end))
            .then_some(ValidByteRange {
                contents,
                signed_end: 0,
            })
            .ok_or(ByteRangeError::GapIsNotContents)
    };
    assert_eq!(first_counterexample(as_specified), None);
    let numbers = [0, 2, 5, 3];
    let map = painted(numbers, LONGEST_FILE).unwrap();
    for (at, &signed) in map.iter().enumerate() {
        assert_eq!(spec::signs(numbers, at as u64), signed, "byte {at}");
    }
}

#[test]
fn only_a_whole_hexadecimal_string_is_a_contents_value() {
    const ALPHABET: &[u8] = b"<>0fG (";
    let mut accepted = Vec::new();
    for len in 0..=5 {
        for code in 0..ALPHABET.len().pow(len) {
            let text: Vec<u8> = (0..len)
                .map(|place| ALPHABET[code / ALPHABET.len().pow(place) % ALPHABET.len()])
                .collect();
            if let Some(span) = ContentsSpan::of_hex_string(7, &text) {
                assert_eq!(span.end() - span.start(), u64::from(len));
                accepted.push(String::from_utf8(text).unwrap());
            }
        }
    }
    accepted.sort();
    assert_eq!(accepted, ["<00>", "<0f>", "<>", "<f0>", "<ff>"]);
}

#[test]
fn numbers_near_the_integer_limit_do_not_wrap() {
    let contents = ContentsSpan { start: 1, end: 3 };
    let numbers = [0, 1, i64::MAX, i64::MAX];
    assert_eq!(
        ValidByteRange::new(numbers, u64::MAX, contents),
        Err(ByteRangeError::GapIsNotContents)
    );
    assert_eq!(
        ValidByteRange::new([0, 1, 3, i64::MAX], 10, contents),
        Err(ByteRangeError::PastEnd)
    );
}

#[test]
fn each_fault_of_the_numbers_has_its_own_error() {
    let contents = ContentsSpan { start: 4, end: 6 };
    let error = |numbers| ValidByteRange::new(numbers, 10, contents).unwrap_err();
    assert_eq!(error([0, -4, 6, 4]), ByteRangeError::Negative);
    assert_eq!(error([1, 3, 6, 4]), ByteRangeError::NotFromStart);
    assert_eq!(error([0, 0, 6, 4]), ByteRangeError::EmptyRange);
    assert_eq!(error([0, 4, 6, 0]), ByteRangeError::EmptyRange);
    assert_eq!(error([0, 4, 4, 6]), ByteRangeError::NoGap);
    assert_eq!(error([0, 6, 4, 6]), ByteRangeError::NoGap);
    assert_eq!(error([0, 4, 6, 5]), ByteRangeError::PastEnd);
    assert_eq!(error([0, 4, 7, 3]), ByteRangeError::GapIsNotContents);
    assert_eq!(error([0, 3, 6, 4]), ByteRangeError::GapIsNotContents);
    let range = ValidByteRange::new([0, 4, 6, 3], 10, contents).unwrap();
    assert_eq!(range.numbers(), [0, 4, 6, 3]);
    assert_eq!(range.ranges(), [0..4, 6..9]);
    assert_eq!(range.signed_end(), 9);
}
