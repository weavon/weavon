//! The document math: recorded bits, exact points and special values.

use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use weavon_base::math::*;

#[path = "math/golden.rs"]
mod golden;

#[test]
fn golden_bits() {
    golden::check();
}

#[test]
fn signed_zeros_and_quadrants() {
    for zero in [0.0f64, -0.0] {
        for v in [
            sin(zero),
            atan(zero),
            tan(zero),
            asin(zero),
            sqrt(zero),
            cbrt(zero),
            atan2(zero, 0.0),
        ] {
            assert_eq!(v.to_bits(), zero.to_bits());
        }
        assert_eq!(cos(zero), 1.0);
        assert_eq!(atan2(zero, -0.0), PI.copysign(zero));
        assert_eq!(atan2(zero, -1.0), PI.copysign(zero));
        assert_eq!(ln(zero), f64::NEG_INFINITY);
    }
    for y in [f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(atan2(y, 1.0), FRAC_PI_2.copysign(y));
        assert_eq!(atan2(y, f64::INFINITY), FRAC_PI_4.copysign(y));
        assert_eq!(atan2(y, f64::NEG_INFINITY), (3.0 * FRAC_PI_4).copysign(y));
    }
    for i in -32..32 {
        let expected = [(0., 1.), (1., 0.), (0., -1.), (-1., 0.)][(i & 3) as usize];
        assert_eq!(sin_cos_degrees(i as f64 * 90.), expected);
        assert_eq!(sin_cos_turns(i as f64 / 4.), expected);
    }
}

#[test]
fn nonfinite_values_and_powers() {
    let inf = f64::INFINITY;
    let nan = f64::from_bits(0xfff8000000001234);
    for v in [
        sin(inf),
        cos(-inf),
        tan(nan),
        atan(nan),
        atan2(nan, 0.),
        asin(2.),
        acos(-2.),
        sqrt(-1.),
        ln(-1.),
        log2(-inf),
        log10(nan),
        powf(-2., 0.5),
        powf(nan, 1.),
        hypot(nan, 1.),
        cbrt(nan),
    ] {
        assert_eq!(v.to_bits(), f64::NAN.to_bits());
    }
    assert_eq!(exp(-inf), 0.);
    assert_eq!(exp2(inf), inf);
    assert_eq!(ln(inf), inf);
    assert_eq!(hypot(inf, nan), inf);
    assert_eq!(pow(nan, 0.), 1.);
    assert_eq!(powf(1., nan), 1.);
    assert_eq!(powf(-1., -inf), 1.);
    assert_eq!(powf(-2., 3.), -8.);
    assert_eq!(powf(-2., -4.), 0.0625);
    assert_eq!(powf(-0., -3.), -inf);
    assert_eq!(powf(-0., 3.).to_bits(), (-0.0f64).to_bits());
    assert_eq!(powf(-inf, -3.).to_bits(), (-0.0f64).to_bits());
    assert_eq!(powf(-inf, 0.5), inf);
    assert_eq!(powf(-0.5, -inf), inf);
    assert_eq!(powf(1. + f64::EPSILON, 1e30), inf);
    assert_eq!(powf(1. - f64::EPSILON, 1e30), 0.);
}

#[test]
fn extreme_scales_and_subnormals() {
    let min = f64::from_bits(1);
    for x in [min, f64::MIN_POSITIVE, 1e-200, 1e200, f64::MAX] {
        assert_eq!(sqrt(x), x.sqrt());
        assert_eq!(hypot(x, 0.), x);
        assert!(cbrt(x).is_normal());
    }
    assert_eq!(hypot(1e-200, 1e-200), 1.414213562373095e-200);
    assert_eq!(hypot(min, min), min);
    assert_eq!(hypot(f64::MAX, f64::MAX), f64::INFINITY);
    assert_eq!(log2(min), -1074.);
    assert_eq!(exp2(-1074.), min);
    assert_eq!(exp2(-1075.), 0.);
    assert_eq!(exp2(1024.), f64::INFINITY);
    assert_eq!(sin(min), min);
    assert_eq!(atan(min), min);
    assert_eq!(powf(2., -1074.), min);
}

#[test]
fn chart_decades_use_the_shortest_decimal() {
    for e in -323..=308 {
        let value = pow10(e);
        assert_eq!(decimal_exponent(value), Some(e));
        assert_eq!(decimal_exponent(-value), Some(e));
        assert_eq!(
            decimal_exponent(f64::from_bits(value.to_bits() - 1)),
            Some(e - 1)
        );
    }
    for value in [0., -0., f64::NAN, f64::INFINITY] {
        assert_eq!(decimal_exponent(value), None);
    }
    assert_eq!(pow10(i32::MIN), 0.);
    assert_eq!(pow10(i32::MAX), f64::INFINITY);
}

#[test]
fn every_byte_survives_the_transfer_functions() {
    for i in 0..=255 {
        let v = i as f64 / 255.;
        assert_eq!((linear_to_srgb(srgb8_to_linear(i)) * 255.).round() as u8, i);
        assert_eq!((linear_to_srgb(srgb_to_linear(v)) * 255.).round() as u8, i);
        assert_eq!(
            (single::linear_to_srgb(single::srgb_to_linear(v as f32)) * 255.).round() as u8,
            i
        );
    }
}
