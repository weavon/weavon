use weavon_again::*;

#[test]
fn signed_limits_and_fine_scales() {
    for amount in [i128::MIN, i128::MAX, 9_007_199_254_740_993] {
        let raw = amount.to_string();
        let n = Number::parse(&raw, Unit::Dimensionless, 0).unwrap();
        assert_eq!(n.value().amount(), amount);
        assert_eq!(n.format(n.value()).unwrap(), raw);
    }
    assert_eq!(
        Decimal::new(1, -30)
            .unwrap()
            .round(30, Rounding::HalfEven)
            .unwrap()
            .amount(),
        0
    );
    assert_eq!(
        Decimal::new(i128::MAX, 0)
            .unwrap()
            .round(-1, Rounding::HalfEven),
        Err(Error::Overflow)
    );
    assert_eq!(Decimal::new(1, 31), Err(Error::Overflow));
}
#[test]
fn signed_rounding_interval_endpoints() {
    for (text, low, high) in [("1.2", true, false), ("-1.2", false, true)] {
        let n = Number::parse(text, Unit::Dimensionless, 0).unwrap();
        let mid = n.value().amount() * 10;
        assert_eq!(n.contains(Decimal::new(mid - 5, -2).unwrap()), low);
        assert_eq!(n.contains(Decimal::new(mid + 5, -2).unwrap()), high);
        let even = n.clone().with_value(n.value(), Rounding::HalfEven).unwrap();
        assert!(even.contains(Decimal::new(mid - 5, -2).unwrap()));
        assert!(even.contains(Decimal::new(mid + 5, -2).unwrap()));
        assert!(!even.contains(Decimal::new(mid + 6, -2).unwrap()));
    }
}
#[test]
fn format_money_rates_and_scale() {
    for (raw, scale, amount, exp, result) in [
        ("$1,200.50", 0, -1234565, -3, "-$1,234.57"),
        ("($1,200.50)", 0, -123459, -2, "($1,234.59)"),
        ("+$1,200.50", 0, 1200, 0, "+$1,200.00"),
        ("$-1,200.50", 0, -12, 0, "$-12.00"),
        ("$2.0 million", 0, 1250000, 0, "$1.3 million"),
        ("$2.0", 3, 1250, 0, "$1.3"),
        ("$2.0", 6, -1250000, 0, "-$1.3"),
        ("$1 200.00", 0, 2500, 0, "$2 500.00"),
    ] {
        let n = Number::parse(raw, Unit::currency(" usd ").unwrap(), scale).unwrap();
        assert_eq!(
            n.format(Decimal::new(amount, exp).unwrap()).unwrap(),
            result
        );
    }
    let n = Number::parse("+1.2%", Unit::Percent, 0).unwrap();
    assert_eq!(n.format(Decimal::new(-125, -2).unwrap()).unwrap(), "-1.3%");
    assert_eq!(n.format(Decimal::new(-1, -2).unwrap()).unwrap(), "0.0%");
}
#[test]
fn malformed_inputs_fail_closed() {
    for raw in [
        "",
        "1.2.3",
        "1.",
        "1,23",
        "1,2,003",
        "1 000,100",
        "--4",
        "(−4)",
        "9e12",
        "1%",
        "NaN",
        "$1",
        "(2",
        "(3))",
        "0.0000000000000000000000000000001",
    ] {
        assert!(Number::parse(raw, Unit::Dimensionless, 0).is_err(), "{raw}");
    }
    assert!(Number::parse("$1 million", Unit::currency("EUR").unwrap(), 6).is_err());
    assert!(Number::parse("1 million", Unit::Dimensionless, 3).is_err());
    assert!(Number::parse("3 percentage points", Unit::Percent, 0).is_err());
    assert!(
        Number::parse("5", Unit::Dimensionless, 0)
            .unwrap()
            .with_value(Decimal::new(7, 0).unwrap(), Rounding::HalfEven)
            .is_err()
    );
}

#[test]
fn d1_zero_never_forces_alignment() {
    let zero = Decimal::new(0, -30).unwrap();
    let value = Decimal::new(100_000_000_000, 0).unwrap();
    assert_eq!(value.difference(zero), Ok(value));
    assert_eq!(zero.difference(value), Decimal::new(-100_000_000_000, 0));
    assert_eq!(
        zero.difference(Decimal::new(i128::MIN, 0).unwrap()),
        Err(Error::Overflow)
    );
    let tiny = Decimal::new(1000, -30).unwrap();
    assert_eq!(
        value.difference(tiny),
        Decimal::new(10i128.pow(38) - 1, -27)
    );
}

#[test]
fn m7_rates_never_take_a_magnitude_scale() {
    let mut accepted = vec![];
    for (unit, raw) in [
        (Unit::Percent, "5%"),
        (Unit::BasisPoints, "5 bps"),
        (Unit::PercentagePoints, "5 pp"),
    ] {
        for (text, scale) in [
            (raw, 6),
            ("5", -1),
            ("5 thousand", 0),
            ("5 million", 0),
            ("5 billion", 0),
            ("5k", 0),
        ] {
            if Number::parse(text, unit.clone(), scale) != Err(Error::Number) {
                accepted.push((unit.clone(), text, scale));
            }
        }
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn m7_currency_outside_accounting_parentheses() {
    let usd = Unit::currency("USD").unwrap();
    let amount = Number::parse("$(1,234.50)", usd.clone(), 0).unwrap();
    assert_eq!(amount.value(), Decimal::new(-123450, -2).unwrap());
    assert_eq!(amount.format(amount.value()).unwrap(), "$(1,234.50)");
    assert_eq!(
        amount.format(Decimal::new(123450, -2).unwrap()).unwrap(),
        "$1,234.50"
    );
    for raw in ["$(-10)", "$($10)", "($10", "$(10))", "$1(0)", "-$(10)"] {
        assert!(Number::parse(raw, usd.clone(), 0).is_err(), "{raw}");
    }
}

#[test]
fn n1_positive_output_removes_only_outer_spaces() {
    for (raw, unit, want) in [
        ("- 100", Unit::Dimensionless, "200"),
        ("( $100 )", Unit::currency("USD").unwrap(), "$200"),
        ("( USD 100 )", Unit::currency("USD").unwrap(), "USD 200"),
    ] {
        let n = Number::parse(raw, unit.clone(), 0).unwrap();
        let next = Decimal::new(200, 0).unwrap();
        let text = n.format(next).unwrap();
        assert_eq!(text, want);
        assert_eq!(Number::parse(&text, unit, 0).unwrap().value(), next);
        assert_eq!(n.format(n.value()).unwrap(), raw);
    }
}

#[test]
fn n2_explicit_signs_preclude_accounting() {
    for raw in ["-0", "−0", "+0", "- 0"] {
        assert_eq!(
            Number::parse(raw, Unit::Dimensionless, 0)
                .unwrap()
                .accounting(),
            Err(Error::Number),
            "{raw}"
        );
    }
}

#[test]
fn n2_grouped_numbers_cannot_start_with_zeroes() {
    for raw in ["00,100", "01,000", "000 100"] {
        assert_eq!(
            Number::parse(raw, Unit::Dimensionless, 0),
            Err(Error::Number),
            "{raw}"
        );
    }
}
