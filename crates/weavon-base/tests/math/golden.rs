use weavon_base::math::*;

pub(crate) fn check() {
    let cases = [
        (sin(1e6), 0xbfd6664b2568d867),
        (cos(1e6), 0x3fedf9df9906d32c),
        (tan(1e6), 0xbfd7e9768ab734c0),
        (atan(0.5), 0x3fddac670561bb4f),
        (asin(0.5), 0x3fe0c152382d7366),
        (acos(0.5), 0x3ff0c152382d7366),
        (exp(0.75), 0x4000ef9db467dcf8),
        (exp2(0.5), 0x3ff6a09e667f3bcd),
        (ln(1.5), 0x3fd9f323ecbf984c),
        (log2(1.5), 0x3fe2b803473f7ad1),
        (log10(1.5), 0x3fc68a288b60b7fc),
        (sqrt(2.0), 0x3ff6a09e667f3bcd),
        (cbrt(-10.0), 0xc0013c484138704f),
        (srgb_to_linear(0.5), 0x3fcb65b3392f5350),
        (linear_to_srgb(0.5), 0x3fe7880b5e230e4f),
        (hypot(1e200, 1e200), 0x697d8f9811335b57),
        (atan2(-3.0, -4.0), 0xc003fc176b7a8560),
        (powf(1.5, -3.5), 0x3fcef765426d3deb),
        (
            powf(1.0 + f64::EPSILON, 4503599627370496.0),
            0x4005bf0a8b145769,
        ),
        (sin_cos(0.5).0, 0x3fdeaee8744b05f0),
        (sin_cos(0.5).1, 0x3fec1528065b7d50),
        (sin_cos_degrees(30.0).0, 0x3fe0000000000000),
        (sin_cos_degrees(30.0).1, 0x3febb67ae8584caa),
        (sin_cos_turns(0.125).0, 0x3fe6a09e667f3bcd),
        (sin_cos_turns(0.125).1, 0x3fe6a09e667f3bcd),
    ];
    for (i, (actual, expected)) in cases.into_iter().enumerate() {
        assert_eq!(actual.to_bits(), expected, "case {i} got {actual}");
    }
}
