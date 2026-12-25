use std::io::Write;

use super::{
    Error, Failure, Input, MAX_READ, Output, RESTRICTED_FUEL, is_sufficient, known_fuel,
    run_on_bytes,
};

fn input(len: usize) -> Input {
    Input::from_bytes((0..len).map(|i| i as u8).collect(), RESTRICTED_FUEL)
}

#[test]
fn one_read_gives_at_most_max_read_bytes_and_zero_at_the_end() {
    let input = input(MAX_READ * 2);
    let mut buf = vec![0; MAX_READ * 2];
    assert_eq!(input.read_at(0, &mut buf), Ok(MAX_READ));
    assert_eq!(input.read_at(MAX_READ as u64 * 2 - 3, &mut buf), Ok(3));
    assert_eq!(input.read_at(MAX_READ as u64 * 2, &mut buf), Ok(0));
    assert_eq!(input.read_at(u64::MAX, &mut buf), Ok(0));
}

#[test]
fn read_exact_at_joins_reads_and_refuses_a_range_past_the_end() {
    let input = input(MAX_READ * 3);
    let mut buf = vec![0; MAX_READ * 2 + 5];
    input.read_exact_at(7, &mut buf).unwrap();
    assert!(buf.iter().enumerate().all(|(i, &b)| b == (i + 7) as u8));
    let mut tail = [0; 8];
    assert_eq!(
        input.read_exact_at(MAX_READ as u64 * 3 - 4, &mut tail),
        Err(Error::UnexpectedEof)
    );
}

#[test]
fn read_slice_at_checks_the_cap_and_the_input_size_before_it_allocates() {
    let input = input(100);
    assert_eq!(input.read_slice_at(10, 5, 5).unwrap(), [10, 11, 12, 13, 14]);
    assert_eq!(
        input.read_slice_at(0, u64::MAX, 64),
        Err(Error::TooLarge {
            len: u64::MAX,
            cap: 64
        })
    );
    assert_eq!(input.read_slice_at(96, 5, 64), Err(Error::UnexpectedEof));
    assert_eq!(
        input.read_slice_at(u64::MAX, 2, 64),
        Err(Error::UnexpectedEof)
    );
}

#[test]
fn read_slice_at_refuses_a_range_that_is_larger_than_the_memory() {
    let len = u64::MAX;
    let input = Input {
        len,
        fuel: RESTRICTED_FUEL,
        bytes: Vec::new(),
    };
    let result = input.read_slice_at(0, len, len);
    assert_eq!(result, Err(Error::TooLarge { len, cap: len }));
}

fn echo_then(
    input: &Input,
    output: &mut Output,
    result: Result<(), Failure>,
) -> Result<(), Failure> {
    let bytes = input
        .read_slice_at(0, input.len(), 1 << 20)
        .map_err(|_| Failure::Input)?;
    for piece in bytes.chunks(1000) {
        output.write_all(piece).map_err(|_| Failure::Output)?;
    }
    result
}

#[test]
fn a_successful_entry_delivers_all_output_in_order() {
    let bytes: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let run = run_on_bytes(|i, o| echo_then(i, o, Ok(())), &bytes);
    assert_eq!(run.status, 0);
    assert_eq!(run.output, bytes);
}

#[test]
fn a_failed_entry_gives_its_status_and_drops_the_unsent_buffer() {
    let run = run_on_bytes(|i, o| echo_then(i, o, Err(Failure::Malformed)), b"short");
    assert_eq!((run.status, run.output.len()), (2, 0));
    let codes = [
        Failure::UnknownFormat,
        Failure::Malformed,
        Failure::Limit,
        Failure::Input,
        Failure::Output,
        Failure::Encrypted,
    ]
    .map(Failure::status);
    assert_eq!(codes, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_write_of_one_large_piece_passes_the_buffer_unchanged() {
    let large = vec![7u8; 100_000];
    let run = run_on_bytes(
        |_, output| {
            output.write_all(b"head").map_err(|_| Failure::Output)?;
            output
                .write_all(&vec![7u8; 100_000])
                .map_err(|_| Failure::Output)?;
            output.write_all(b"tail").map_err(|_| Failure::Output)
        },
        b"",
    );
    assert_eq!(run.status, 0);
    assert_eq!(&run.output[..4], b"head");
    assert_eq!(&run.output[4..100_004], large.as_slice());
    assert_eq!(&run.output[100_004..], b"tail");
}

#[test]
fn a_budget_scales_with_the_fuel_of_the_host_and_never_overflows() {
    let scale = |fuel, units| Input::from_bytes(Vec::new(), fuel).scale(units);
    assert_eq!(scale(RESTRICTED_FUEL, 18_000_000), 18_000_000);
    assert_eq!(scale(500_000_000, 18_000_000), 360_000_000);
    assert_eq!(scale(1_000_000, 18_000_000), 720_000);
    assert_eq!(scale(u64::MAX, 50_000_000), u64::MAX);
}

#[test]
fn a_step_leaves_a_part_of_the_used_fuel() {
    assert!(is_sufficient(1_000, 1_000, 1_000));
    assert!(!is_sufficient(1_000, 1_000, 1_001));
    assert!(is_sufficient(1_000, 500, 480));
    assert!(!is_sufficient(1_000, 500, 481));
    assert!(!is_sufficient(1_000, 500, u64::MAX));
}

#[test]
fn a_host_that_tells_no_fuel_gives_no_known_fuel() {
    assert_eq!([0, -1, i64::MIN].map(known_fuel), [None; 3]);
    assert_eq!(known_fuel(1), Some(1));
    assert_eq!(known_fuel(i64::MAX), Some(i64::MAX as u64));
}
