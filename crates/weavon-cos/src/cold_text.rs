//! Macros for the packed cold messages of `weavon-cos`.

macro_rules! cold {
    ($text:literal) => {
        $crate::tables::cold(const { $crate::tables::cold_id($text, 0) })
    };
}

macro_rules! say {
    ($text:literal, $a:expr $(,)?) => {
        $crate::tables::show_one(const { $crate::tables::cold_id($text, 1) }, &$a)
    };
    ($text:literal, $a:expr, $b:expr $(,)?) => {
        $crate::tables::show_two(const { $crate::tables::cold_id($text, 2) }, &$a, &$b)
    };
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::tables::shown(
            const { $crate::tables::cold_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
}
