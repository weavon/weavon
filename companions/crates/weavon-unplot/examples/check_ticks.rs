use std::{env, fs};
use weavon_unplot::{Axis, Scale, parse_pdf};

fn main() -> Result<(), String> {
    let path = env::args_os()
        .nth(1)
        .ok_or("Supply the density figure PDF.")?;
    let data = fs::read(path).map_err(|e| e.to_string())?;
    let fig = parse_pdf(&data).map_err(|e| format!("PDF import failed with {e:?}."))?;
    let mut labels = fig
        .text
        .iter()
        .filter(|s| s.text.starts_with("10"))
        .map(|s| (s.bounds.center().y, s.text.replace('−', "-")))
        .collect::<Vec<_>>();
    labels.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("Ticks {labels:?}");
    if fig
        .text
        .iter()
        .any(|s| s.text.chars().any(char::is_control))
        || labels.iter().map(|p| p.1.as_str()).collect::<Vec<_>>()
            != ["10^-2", "10^-1", "10^0", "10^1", "10^2", "10^3"]
    {
        return Err("The figure has incorrect tick labels or control characters.".into());
    }
    let axis = Axis::calibrate(labels[0].0, labels[5].0, labels)
        .map_err(|e| format!("Calibration failed with {e:?}."))?;
    if axis.scale != Scale::Log10 {
        return Err("Expected a logarithmic axis.".into());
    }
    let values = axis
        .ticks
        .iter()
        .filter_map(|t| t.value)
        .collect::<Vec<_>>();
    if values != [0.01, 0.1, 1., 10., 100., 1000.] {
        return Err(format!("Incorrect tick values {values:?}."));
    }
    println!("Scale {:?}, values {values:?}", axis.scale);
    Ok(())
}
