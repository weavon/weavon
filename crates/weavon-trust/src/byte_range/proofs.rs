use super::{ByteRangeError, ContentsSpan, ValidByteRange, spec};

fn any_contents() -> ContentsSpan {
    let contents = ContentsSpan {
        start: kani::any(),
        end: kani::any(),
    };
    kani::assume(contents.start < contents.end);
    contents
}

fn assert_signs_all_but_contents(
    numbers: [i64; 4],
    file_len: u64,
    contents: ContentsSpan,
    range: ValidByteRange,
) {
    let end = range.signed_end();
    assert!(end <= file_len, "the signed bytes end in the file");
    assert!(
        contents.end < end,
        "signed bytes follow the /Contents value"
    );
    let [head, tail] = range.ranges();
    assert_eq!(
        (head.end, tail.start),
        (contents.start, contents.end),
        "the two signed parts do not overlap, and the gap is the /Contents value"
    );
    let at: u64 = kani::any();
    let in_contents = contents.start <= at && at < contents.end;
    assert_eq!(
        spec::signs(numbers, at),
        at < end && !in_contents,
        "the signature leaves out the /Contents value and nothing else"
    );
}

#[kani::proof]
fn an_accepted_range_signs_each_byte_other_than_contents() {
    let (numbers, file_len, contents) = (kani::any(), kani::any(), any_contents());
    if let Ok(range) = ValidByteRange::new(numbers, file_len, contents) {
        kani::cover!(true, "the check accepts a range");
        assert_signs_all_but_contents(numbers, file_len, contents, range);
    }
}

#[kani::proof]
fn the_check_accepts_exactly_the_valid_ranges() {
    let (numbers, file_len, contents) = (kani::any(), kani::any(), any_contents());
    let accepted = ValidByteRange::new(numbers, file_len, contents).is_ok();
    let span = contents.start..contents.end;
    assert_eq!(accepted, spec::is_valid(numbers, file_len, &span));
}

#[kani::proof]
fn the_numbers_survive_a_round_trip() {
    let (numbers, file_len, contents): ([i64; 4], u64, _) =
        (kani::any(), kani::any(), any_contents());
    if let Ok(range) = ValidByteRange::new(numbers, file_len, contents) {
        assert_eq!(range.numbers().map(|number| number as i64), numbers);
        let [head, tail] = range.ranges();
        assert_eq!(head.end - head.start + (tail.end - tail.start), {
            let [_, first_len, _, second_len] = range.numbers();
            first_len + second_len
        });
    }
}

fn any_two_parts(file_len: u64) -> [i64; 4] {
    let numbers: [i64; 4] = kani::any();
    let [first, first_len, second, second_len] = numbers;
    kani::assume(first == 0 && first_len > 0 && second >= 0 && second_len > 0);
    kani::assume(first_len as u64 <= file_len);
    kani::assume(second as u64 + second_len as u64 <= file_len);
    numbers
}

#[kani::proof]
fn a_gap_other_than_contents_is_an_error() {
    let (file_len, contents) = (kani::any(), any_contents());
    let numbers = any_two_parts(file_len);
    let gap = (numbers[1] as u64, numbers[2] as u64);
    kani::assume(gap.0 < gap.1 && gap != (contents.start, contents.end));
    kani::cover!(gap.0 < contents.start, "the gap starts before the value");
    kani::cover!(gap.1 > contents.end, "the gap ends after the value");
    assert_eq!(
        ValidByteRange::new(numbers, file_len, contents),
        Err(ByteRangeError::GapIsNotContents)
    );
}

#[kani::proof]
fn parts_with_no_gap_are_an_error() {
    let (file_len, contents) = (kani::any(), any_contents());
    let numbers = any_two_parts(file_len);
    let [_, first_len, second, _] = numbers;
    kani::assume(second <= first_len);
    kani::cover!(second < first_len, "the parts overlap");
    kani::cover!(second == first_len, "the parts touch");
    assert_eq!(
        ValidByteRange::new(numbers, file_len, contents),
        Err(ByteRangeError::NoGap)
    );
}

#[kani::proof]
#[kani::should_panic]
fn planted_fault_gap_is_not_compared_with_contents() {
    let (numbers, file_len, contents): ([i64; 4], u64, _) =
        (kani::any(), kani::any(), any_contents());
    kani::assume(numbers[1] >= 0 && numbers[1] < numbers[2]);
    let gap = ContentsSpan {
        start: numbers[1] as u64,
        end: numbers[2] as u64,
    };
    if let Ok(range) = ValidByteRange::new(numbers, file_len, gap) {
        assert_signs_all_but_contents(numbers, file_len, contents, range);
    }
}

#[kani::proof]
#[kani::should_panic]
fn planted_fault_end_bound_off_by_one() {
    let (numbers, file_len, contents): ([i64; 4], u64, _) =
        (kani::any(), kani::any(), any_contents());
    kani::assume(file_len < u64::MAX);
    if let Ok(range) = ValidByteRange::new(numbers, file_len + 1, contents) {
        assert_signs_all_but_contents(numbers, file_len, contents, range);
    }
}

#[kani::proof]
#[kani::unwind(20)]
fn a_contents_span_is_one_hexadecimal_string() {
    let text: [u8; 18] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= text.len());
    let (start, text): (u64, &[u8]) = (kani::any(), &text[..len]);
    let is_string = match text {
        [b'<', digits @ .., b'>'] => {
            digits.len() % 2 == 0 && digits.iter().all(u8::is_ascii_hexdigit)
        }
        _ => false,
    };
    let end = start.checked_add(len as u64);
    let span = ContentsSpan::of_hex_string(start, text);
    kani::cover!(span.is_some() && len == 18, "a string of 16 digits");
    assert_eq!(
        span.map(|span| (span.start(), span.end())),
        end.filter(|_| is_string).map(|end| (start, end))
    );
}

#[kani::proof]
fn a_negative_number_is_an_error() {
    let (numbers, file_len, contents): ([i64; 4], u64, _) =
        (kani::any(), kani::any(), any_contents());
    kani::assume(numbers.iter().any(|&number| number < 0));
    assert_eq!(
        ValidByteRange::new(numbers, file_len, contents),
        Err(ByteRangeError::Negative)
    );
}
