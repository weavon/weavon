use super::*;
use crate::zip::excess_ratio;

fn any_limits(max_ratio: Option<u64>) -> ArchiveLimits {
    ArchiveLimits {
        max_input: kani::any(),
        max_entries: kani::any(),
        max_total: kani::any(),
        max_entry: kani::any(),
        max_ratio,
    }
}

/// One step from each state inside the limit. By induction, a list of accepted
/// reads of any length stays inside the limit.
#[kani::proof]
fn an_accepted_read_keeps_the_used_bytes_inside_the_total_limit() {
    let limits = any_limits(None);
    let used = kani::any_where(|used| *used <= limits.max_total);
    let mut budget = Budget { limits, used };
    let declared: u64 = kani::any();
    let accepted = budget.check_declared("", declared, kani::any()).is_ok();
    assert!(accepted == (declared <= budget.read_cap()));
    if accepted {
        budget.charge(declared);
        assert!(u128::from(budget.used()) == u128::from(used) + u128::from(declared));
        assert!(budget.used() <= limits.max_total && declared <= limits.max_entry);
    }
}

/// A read past the budget is possible, because a read probes one byte more
/// than its cap. The next checks must still refuse each byte.
#[kani::proof]
fn a_charge_never_lowers_the_used_bytes_and_never_opens_a_spent_budget() {
    let mut budget = Budget {
        limits: any_limits(None),
        used: kani::any(),
    };
    let (before, bytes): (u64, u64) = (budget.used(), kani::any());
    budget.charge(bytes);
    let sum = u128::from(before) + u128::from(bytes);
    assert!(u128::from(budget.used()) == sum.min(u128::from(u64::MAX)));
    assert!(budget.used() >= before);
    if budget.used() >= budget.limits.max_total {
        assert!(budget.read_cap() == 0);
        let declared: u64 = kani::any_where(|declared| *declared > 0);
        assert!(budget.check_declared("", declared, 0).is_err());
    }
}

#[kani::proof]
fn a_checked_read_is_inside_the_entry_and_the_total_limit() {
    let budget = Budget {
        limits: any_limits(None),
        used: kani::any(),
    };
    let actual: u64 = kani::any();
    let inside = actual <= budget.limits.max_entry && budget.used <= budget.limits.max_total;
    assert!(budget.check_actual("", actual, kani::any()).is_ok() == inside);
}

/// The solver does not finish on a division of two 64-bit values. So the ratio
/// limit is fixed and the sizes have fewer bits. From 105 compressed bytes, the
/// cap is above the size that the ratio check starts at.
#[kani::proof]
fn the_ratio_limit_refuses_exactly_the_sizes_above_the_ratio_cap() {
    let max_ratio = Some(10_000);
    let size = u64::from(kani::any::<u32>());
    let compressed = u64::from(kani::any::<u8>());
    let refused = excess_ratio(max_ratio, size, compressed).is_some();
    let cap = Budget::new(any_limits(max_ratio)).ratio_cap(compressed);
    assert!(refused == (size > cap));
}

#[kani::proof]
fn no_ratio_limit_refuses_no_size() {
    let (size, compressed): (u64, u64) = (kani::any(), kani::any());
    assert!(excess_ratio(None, size, compressed).is_none());
    assert!(Budget::new(any_limits(None)).ratio_cap(compressed) == u64::MAX);
}
