//! Roman numerals.

/// Returns the Roman numeral of a number below 4,000. Zero gives an empty text,
/// and a number with no numeral gives `None`.
pub fn roman_numeral(number: i64, upper: bool) -> Option<String> {
    const UNITS: [u16; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
    const NUMERALS: &str = "m cm d cd c xc l xl x ix v iv i";
    let mut rest = u16::try_from(number).ok().filter(|&rest| rest < 4000)?;
    let mut out = String::new();
    for (unit, numeral) in UNITS.into_iter().zip(NUMERALS.split(' ')) {
        while rest >= unit {
            out.push_str(numeral);
            rest -= unit;
        }
    }
    if upper {
        out.make_ascii_uppercase();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::roman_numeral;

    #[test]
    fn numbers_below_4000_have_a_numeral() {
        for (number, numeral) in [
            (0, Some("")),
            (4, Some("iv")),
            (1994, Some("mcmxciv")),
            (3999, Some("mmmcmxcix")),
            (4000, None),
            (-1, None),
            (i64::MAX, None),
        ] {
            assert_eq!(roman_numeral(number, false).as_deref(), numeral);
            let upper = numeral.map(str::to_ascii_uppercase);
            assert_eq!(roman_numeral(number, true), upper);
        }
    }
}
