/// Converts the pixels per metre of a PNG `pHYs` chunk to dots per inch. A tie
/// rounds to the even number.
///
/// ```
/// use weavon_base::png_dpi_from_ppm;
///
/// assert_eq!(png_dpi_from_ppm(11_811), 300);
/// assert_eq!(png_dpi_from_ppm(2_500), 64); // 63.5
/// assert_eq!(png_dpi_from_ppm(7_500), 190); // 190.5
/// ```
pub fn png_dpi_from_ppm(ppm: u32) -> u64 {
    let scaled = u64::from(ppm) * 254;
    let dpi = scaled / 10_000;
    match scaled % 10_000 {
        0..5_000 => dpi,
        5_000 => dpi.next_multiple_of(2),
        _ => dpi + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::png_dpi_from_ppm;

    #[test]
    fn rounds_to_the_nearest_dot_and_a_tie_to_the_even_one() {
        for (ppm, dpi) in [
            (0, 0),
            (1, 0),
            (19, 0),
            (20, 1),
            (39, 1),
            (2_499, 63),
            (2_500, 64),
            (2_501, 64),
            (7_499, 190),
            (7_500, 190),
            (7_501, 191),
            (u32::MAX - 1, 109_092_169),
            (u32::MAX, 109_092_169),
        ] {
            assert_eq!(png_dpi_from_ppm(ppm), dpi, "{ppm}");
        }
    }
}
