use weavon_drawingml::*;
pub struct Metrics;
impl LabelMeasurer for Metrics {
    fn measure_text_emu(
        &mut self,
        text: &str,
        _: &str,
        size: i32,
        _: bool,
        _: bool,
        f: &mut Fuel,
    ) -> Result<(i64, i64), DrawingError> {
        f.step(text.len() + 1)?;
        Ok((
            text.chars().count() as i64 * size as i64 * 50,
            size as i64 * 100,
        ))
    }
}
