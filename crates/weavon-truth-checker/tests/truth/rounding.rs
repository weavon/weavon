//! Published numbers that are rounded one by one do not add up exactly.

use weavon_truth_checker::{Fixed, Interval, NumberGraph, Verdict};

use crate::support::{at, graph};

/// A repeatable source of digits.
struct Digits(u64);

impl Digits {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }
}

#[derive(Clone, Copy)]
enum Mode {
    HalfUp,
    HalfEven,
    Down,
    Up,
}

/// Rounds a number of hundredths to a whole number of ones.
fn round(hundredths: u64, mode: Mode) -> u64 {
    let (whole, rest) = (hundredths / 100, hundredths % 100);
    let goes_up = match mode {
        Mode::HalfUp => rest >= 50,
        Mode::HalfEven => rest > 50 || rest == 50 && whole % 2 == 1,
        Mode::Down | Mode::Up => rest != 0 && matches!(mode, Mode::Up),
    };
    whole + u64::from(goes_up)
}

fn printed(units: u64, decimals: usize) -> String {
    let digits = format!("{units:0>width$}", width = decimals + 1);
    let (whole, tail) = digits.split_at(digits.len() - decimals);
    if decimals == 0 {
        whole.to_owned()
    } else {
        format!("{whole}.{tail}")
    }
}

/// A table with one row per line of `columns`, and the given totals.
fn table(columns: &[Vec<u64>], totals: &[u64], decimals: usize) -> NumberGraph {
    let mut lines = "table | 1 | 1\nhead | Region".to_owned();
    for index in 0..columns.len() {
        lines += &format!(" | {} ($ millions)", 2001 + index);
    }
    for row in 0..columns[0].len() {
        lines += &format!(
            "\nrow | Region {}",
            char::from(b'A' + u8::try_from(row).unwrap())
        );
        for column in columns {
            lines += &format!(" | {}", printed(column[row], decimals));
        }
    }
    lines += "\nrow | Total";
    for total in totals {
        lines += &format!(" | {}", printed(*total, decimals));
    }
    graph(&lines)
}

#[test]
fn rounded_sums_give_no_finding() {
    let mut digits = Digits(7);
    let mut held = 0;
    for round_number in 0..400 {
        let addends = 2 + usize::try_from(digits.below(19)).unwrap();
        let mode = if round_number % 2 == 0 {
            Mode::HalfUp
        } else {
            Mode::HalfEven
        };
        let mut columns = Vec::new();
        let mut totals = Vec::new();
        for _ in 0..4 {
            let exact: Vec<u64> = (0..addends)
                .map(|_| 500_000 + digits.below(9_000_000))
                .collect();
            totals.push(round(exact.iter().sum(), mode));
            columns.push(exact.iter().map(|value| round(*value, mode)).collect());
        }
        let graph = table(&columns, &totals, round_number % 3);
        assert_eq!(graph.discrepancies().count(), 0, "table {round_number}");
        held += (1..=4)
            .filter(|column| graph.verdict(at(0, addends, *column)) == Some(&Verdict::Holds))
            .count();
    }
    assert_eq!(held, 1_600);
}

/// Each addend ends in one half and is rounded up, so the errors add up to the
/// largest possible value.
#[test]
fn the_worst_case_of_half_a_step_for_each_addend_gives_no_finding() {
    for addends in 2..=20_u64 {
        let exact: Vec<u64> = (0..addends).map(|row| 100_050 + 1_700 * row).collect();
        let rounded: Vec<u64> = exact
            .iter()
            .map(|value| round(*value, Mode::HalfUp))
            .collect();
        let total: u64 = exact.iter().sum();
        assert_eq!(rounded.iter().sum::<u64>() * 100 - total, addends * 50);
        for mode in [Mode::HalfUp, Mode::HalfEven, Mode::Down] {
            let total = round(total, mode);
            let graph = table(&vec![rounded.clone(); 3], &[total; 3], 0);
            assert_eq!(graph.discrepancies().count(), 0, "{addends} addends");
        }
    }
}

/// `k` addends and their total have `k + 1` rounding errors of half a step.
#[test]
fn the_interval_ends_after_half_a_step_for_each_printed_number() {
    let addends = vec![1_204, 2_417, 3_008, 1_111];
    let exact = 7_740;
    let good = [exact, exact, exact];
    for (total, holds) in [
        (exact + 2, true),
        (exact - 2, true),
        (exact + 3, false),
        (exact - 3, false),
    ] {
        let totals = [good[0], good[1], good[2], total];
        let graph = table(&vec![addends.clone(); 4], &totals, 0);
        let verdict = graph.verdict(at(0, 4, 4));
        assert_eq!(verdict == Some(&Verdict::Holds), holds, "{total}");
        assert_eq!(graph.discrepancies().count(), usize::from(!holds));
    }
}

#[test]
fn rounding_up_every_number_is_outside_the_interval_of_nearest_rounding() {
    let exact: Vec<u64> = (0..10).map(|row| 120_001 + 1_700 * row).collect();
    let up: Vec<u64> = exact.iter().map(|value| round(*value, Mode::Up)).collect();
    let nearest: Vec<u64> = exact
        .iter()
        .map(|value| round(*value, Mode::HalfUp))
        .collect();
    let total = round(exact.iter().sum(), Mode::HalfUp);
    let graph = table(
        &[nearest.clone(), nearest.clone(), nearest, up],
        &[total; 4],
        0,
    );
    assert_eq!(graph.verdict(at(0, 10, 1)), Some(&Verdict::Holds));
    assert!(matches!(
        graph.verdict(at(0, 10, 4)),
        Some(Verdict::Discrepancy(_))
    ));
}

#[test]
fn intervals_are_exact_in_decimal() {
    let tenth = Interval::of_printed(Fixed::new(1, -1), -1).unwrap();
    let mut sum = Interval::ZERO;
    for _ in 0..3 {
        sum = sum.checked_add(tenth).unwrap();
    }
    assert_eq!(sum.center, Fixed::new(3, -1));
    assert_eq!(sum.radius, Fixed::new(15, -2));
    let exact = |units| Interval {
        center: Fixed::new(units, -2),
        radius: Fixed::ZERO,
    };
    assert_eq!(sum.overlaps(exact(45)), Some(true));
    assert_eq!(sum.overlaps(exact(46)), Some(false));
}

#[test]
fn a_value_that_does_not_fit_gives_no_result() {
    let largest = Fixed::new(i128::MAX, 0);
    assert_eq!(largest.checked_add(Fixed::new(1, 0)), None);
    assert_eq!(largest.checked_sub(Fixed::new(1, -1)), None);
    assert_eq!(Fixed::new(i128::MIN, 0).checked_neg(), None);
    assert_eq!(largest.checked_add(Fixed::ZERO), Some(largest));
}
