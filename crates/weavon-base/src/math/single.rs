//! The functions of the parent module for `f32`.

macro_rules! unary {
    ($($name:ident),*) => {$(
        #[doc = concat!("The `f32` form of [`", stringify!($name), "`](super::", stringify!($name), ").")]
        pub fn $name(x: f32) -> f32 {
            super::$name(x as f64) as f32
        }
    )*};
}
unary!(
    sin,
    cos,
    tan,
    atan,
    asin,
    acos,
    exp,
    exp2,
    ln,
    log2,
    log10,
    sqrt,
    cbrt,
    srgb_to_linear,
    linear_to_srgb
);

/// The `f32` form of [`atan2`](super::atan2).
pub fn atan2(y: f32, x: f32) -> f32 {
    super::atan2(y as f64, x as f64) as f32
}

/// The `f32` form of [`hypot`](super::hypot).
pub fn hypot(x: f32, y: f32) -> f32 {
    super::hypot(x as f64, y as f64) as f32
}

/// The `f32` form of [`powf`](super::powf).
pub fn powf(x: f32, y: f32) -> f32 {
    super::powf(x as f64, y as f64) as f32
}
pub use powf as pow;

macro_rules! pair {
    ($($name:ident),*) => {$(
        #[doc = concat!("The `f32` form of [`", stringify!($name), "`](super::", stringify!($name), ").")]
        pub fn $name(x: f32) -> (f32, f32) {
            let (s, c) = super::$name(x as f64);
            (s as f32, c as f32)
        }
    )*};
}
pair!(sin_cos, sin_cos_degrees, sin_cos_turns);
