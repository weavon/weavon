#[path = "../examples/page/mod.rs"]
mod page;
use weavon_vector_raster::*;

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires Arial.ttf and STIXGeneral.otf"
)]
fn letter_at_300_dpi() -> Result<()> {
    let mut f = page::fuel();
    let c = page::render(300, &page::Faces::load(), &mut f)?;
    assert_eq!(c.size(), (2550, 3300));
    let pixel = |x, y| c.pixel(x * 300usize / 72, y * 300usize / 72);
    assert_eq!(pixel(0, 0), Some([249, 248, 243, 255]));
    assert_eq!(pixel(75, 250), Some([216, 239, 236, 255]));
    assert_eq!(pixel(200, 410), Some([164, 208, 212, 255]));
    assert_eq!(pixel(120, 570), Some([11, 49, 38, 255]));
    let ink = |lo: usize, hi: usize| {
        c.pixels()[lo * 2550 * 4..hi * 2550 * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] < 50)
            .count()
    };
    assert!(ink(340, 560) > 10000);
    assert!(ink(2400, 2570) > 1000);
    let png = c.png(&mut f)?;
    assert_eq!(&png[16..24], &[0, 0, 9, 246, 0, 0, 12, 228]);
    assert_eq!(f.depth(), 0);
    Ok(())
}
