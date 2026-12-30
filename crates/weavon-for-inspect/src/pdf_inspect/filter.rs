//! The stream filters that keep their data byte for byte, backed by `weavon-cos`.

use weavon_cos::{CosError, CosLimits, Dict, Filter, FilterParms};

use super::file::{obj_integer, obj_name};

/// The reason that a stream gives no data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilterError {
    /// An image codec, or a filter that PDF does not define.
    Unsupported(String),
    Damaged,
    OverLimit,
}

/// Runs one filter by its long name or its inline-image abbreviation.
pub(super) fn run(
    name: &str,
    parameters: &Dict,
    input: &[u8],
    limit: usize,
) -> Result<Vec<u8>, FilterError> {
    if name == "Crypt"
        && matches!(
            parameters.get(b"Name").and_then(obj_name),
            None | Some("Identity")
        )
    {
        if input.len() > limit {
            return Err(FilterError::OverLimit);
        }
        return Ok(input.to_vec());
    }
    let Some(filter) = Filter::from_name(name.as_bytes()) else {
        return Err(FilterError::Unsupported(name.to_owned()));
    };
    let parms = FilterParms::new(|key| parameters.get(key.as_bytes()).and_then(obj_integer));
    let limits = CosLimits {
        max_decoded_len: limit as u64,
        max_total_decoded_len: limit as u64,
        ..CosLimits::default()
    };
    let mut out = Vec::new();
    filter
        .decode(input, &parms, &limits, &mut out)
        .map_err(map_cos_error)?;
    let out = filter
        .undo_predictor(out, &parms, &limits)
        .map_err(map_cos_error)?;
    if out.len() > limit {
        return Err(FilterError::OverLimit);
    }
    Ok(out)
}

fn map_cos_error(error: CosError) -> FilterError {
    match error {
        CosError::Limit(_) => FilterError::OverLimit,
        CosError::UnsupportedFilter(name) => FilterError::Unsupported(name.into_string_lossy()),
        _ => FilterError::Damaged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_cos::Object;

    fn dict(entries: &[(&str, f64)]) -> Dict {
        let mut out = Dict::new();
        for &(key, value) in entries {
            out.insert(key, Object::Real(value));
        }
        out
    }

    #[test]
    fn the_lzw_example_of_the_pdf_standard_expands() -> Result<(), FilterError> {
        let encoded = [0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01];
        let out = run("LZWDecode", &Dict::new(), &encoded, 1 << 10)?;
        assert_eq!(out, [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        Ok(())
    }

    #[test]
    fn ascii_filters_expand() -> Result<(), FilterError> {
        let plain = Dict::new();
        assert_eq!(
            run("A85", &plain, b"87cUR D]j7BEbo7~>", 99)?,
            b"Hello world"
        );
        assert_eq!(run("AHx", &plain, b"48 65 6C>junk", 99)?, b"Hel");
        assert_eq!(
            run("RL", &plain, &[1, b'a', b'b', 254, b'c', 128], 99)?,
            b"abccc"
        );
        Ok(())
    }

    #[test]
    fn a_png_predictor_is_undone() -> Result<(), FilterError> {
        let rows = [1, 10, 1, 1, 2, 1, 1, 1];
        let mut zlib = Vec::new();
        {
            use std::io::Write;
            let mut enc = flate2::write::ZlibEncoder::new(&mut zlib, flate2::Compression::fast());
            enc.write_all(&rows).map_err(|_| FilterError::Damaged)?;
            enc.finish().map_err(|_| FilterError::Damaged)?;
        }
        let parameters = dict(&[("Predictor", 15.0), ("Columns", 3.0)]);
        assert_eq!(
            run("FlateDecode", &parameters, &zlib, 64)?,
            [10, 11, 12, 11, 12, 13]
        );
        Ok(())
    }

    #[test]
    fn an_image_codec_is_not_expanded() {
        let error = run("DCTDecode", &Dict::new(), b"", 1);
        assert_eq!(error, Err(FilterError::Unsupported("DCTDecode".to_owned())));
    }
}
