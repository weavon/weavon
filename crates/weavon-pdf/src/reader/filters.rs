use std::rc::Rc;

use weavon_cos::{CosError, CosLimits, Filter, FilterParms, ParsePolicy};

use super::parser::Dict;

/// Why a stream did not decode.
#[derive(Debug)]
pub(crate) enum FilterError {
    /// The decoded data is larger than the limit.
    Limit,
    /// The filter is not supported or the data is not valid.
    Other(String),
}

type FilterResult = std::result::Result<Vec<u8>, FilterError>;

fn other(message: impl Into<String>) -> FilterError {
    FilterError::Other(message.into())
}

impl From<CosError> for FilterError {
    fn from(error: CosError) -> Self {
        match error {
            CosError::Malformed { reason, .. } => other(match reason {
                "the Flate data is not valid" => cold!("the compressed stream data is not valid"),
                "ASCIIHexDecode data has a byte that is not a hex digit" => {
                    cold!("the ASCIIHexDecode data is not valid")
                }
                "ASCII85Decode data has a byte outside the alphabet" => {
                    cold!("the ASCII85Decode data is not valid")
                }
                "ASCII85Decode data ends in a group of one character" => {
                    cold!("the ASCII85Decode data ends in a partial group")
                }
                "an ASCII85Decode group is too large" => cold!("an ASCII85 group is too large"),
                "the predictor has a Colors, BitsPerComponent or Columns value out of range" => {
                    cold!("the predictor parameters are not valid")
                }
                reason => reason,
            }),
            _ => FilterError::Limit,
        }
    }
}

/// The largest number of filters in one stream.
pub(crate) const MAX_FILTERS: usize = 8;

/// Decodes `data` with each filter in order. `parms` has the decode
/// parameters of each filter.
///
/// The output of each filter is at most `max_stream` bytes. Each output,
/// complete or partial, takes its size from `budget`. A filter that finds
/// `budget` too small stops with [`FilterError::Limit`].
pub(crate) fn decode(
    data: &[u8],
    filters: &[Rc<str>],
    parms: &[Option<Dict>],
    max_stream: usize,
    budget: &mut usize,
) -> FilterResult {
    if filters.len() > MAX_FILTERS {
        return Err(other(note!("too many stream filters")));
    }
    if filters.is_empty() {
        if data.len() > max_stream.min(*budget) {
            return Err(FilterError::Limit);
        }
        *budget -= data.len();
        return Ok(data.to_vec());
    }
    let mut current: Option<Vec<u8>> = None;
    for (index, name) in filters.iter().enumerate() {
        let input = current.as_deref().unwrap_or(data);
        let parms = parms.get(index).and_then(Option::as_ref);
        let int = |key: &str| parms?.get(key)?.as_i64();
        let parms = FilterParms::new(int);
        let limits = CosLimits {
            policy: ParsePolicy::Repair,
            max_decoded_len: max_stream.min(*budget) as u64,
            ..CosLimits::default()
        };
        if &**name == "BrotliDecode" {
            let bytes = weavon_cos::decode_brotli(input, &parms, &limits)
                .map_err(|error| other(format!("filter {index} /BrotliDecode: {error}")))?;
            *budget = budget.saturating_sub(bytes.len());
            current = Some(bytes);
            continue;
        }
        let filter = Filter::from_name(name.as_bytes()).ok_or_else(|| {
            let name: String = name.chars().take(128).collect();
            other(say!("the stream filter /{} is not supported", name))
        })?;
        let mut output = Vec::new();
        let result = filter.decode(input, &parms, &limits, &mut output);
        *budget = budget.saturating_sub(output.len());
        result?;
        let output = filter.undo_predictor(output, &parms, &limits);
        current = Some(output.map_err(|error| match (int("Predictor"), error) {
            (
                Some(predictor),
                CosError::Malformed {
                    reason: "the predictor is not 1, 2 or 10 to 15",
                    ..
                },
            ) => other(say!("the predictor {} is not supported", predictor)),
            (_, error) => error.into(),
        })?);
    }
    Ok(current.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::parser::Object;
    use std::io::Write;

    fn zlib(bytes: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn run(data: &[u8], filters: &[&str], parms: &[Option<Dict>], limit: usize) -> FilterResult {
        let filters: Vec<Rc<str>> = filters.iter().map(|&name| name.into()).collect();
        let mut budget = usize::MAX;
        decode(data, &filters, parms, limit, &mut budget)
    }

    #[test]
    fn filter_aliases_charge_the_same_partial_output() {
        for (long, short, data, output) in [
            (
                "ASCIIHexDecode",
                "AHx",
                b"4 1 2>".as_slice(),
                b"A ".as_slice(),
            ),
            ("ASCII85Decode", "A85", b"<~z~>", &[0; 4]),
            ("RunLengthDecode", "RL", &[255, 65, 128], b"AA"),
            ("LZWDecode", "LZW", &[128, 16, 96, 32], b"A"),
            ("FlateDecode", "Fl", &zlib(b"AB"), b"AB"),
        ] {
            for filter in [long, short] {
                let mut left = 8;
                let bytes = decode(data, &[filter.into()], &[], 8, &mut left).unwrap();
                assert_eq!(bytes, output);
                assert_eq!(left, 8 - output.len());
            }
        }
        let mut left = 8;
        let error = decode(b"4142Q", &["AHx".into()], &[], 8, &mut left);
        assert!(matches!(error, Err(FilterError::Other(text)) if text.contains("ASCIIHexDecode")));
        assert_eq!(left, 6);
    }

    #[test]
    fn flate_stops_at_the_limit() {
        let bomb = zlib(&vec![0u8; 1 << 20]);
        assert!(matches!(
            run(&bomb, &["FlateDecode"], &[], 1000),
            Err(FilterError::Limit)
        ));
    }

    #[test]
    fn middle_and_failed_outputs_take_from_the_budget() {
        // The first filter inflates 4,000 bytes. The second filter fails
        // on them. The budget still loses the 4,000 bytes.
        let inflated = zlib(&[b'x'; 4000]);
        let filters: [Rc<str>; 2] = ["FlateDecode".into(), "ASCIIHexDecode".into()];
        let mut budget = 1 << 20;
        assert!(matches!(
            decode(&inflated, &filters, &[], 1 << 20, &mut budget),
            Err(FilterError::Other(_))
        ));
        assert_eq!(budget, (1 << 20) - 4000);
        // A predictor that fails after the inflate also keeps the charge.
        let mut parms = Dict::new();
        parms.insert("Predictor".into(), Object::Int(99));
        let mut budget = 1 << 20;
        assert!(
            decode(
                &inflated,
                &filters[..1],
                &[Some(parms)],
                1 << 20,
                &mut budget
            )
            .is_err()
        );
        assert_eq!(budget, (1 << 20) - 4000);
        // A used-up budget stops the next stream.
        let mut budget = 3000;
        assert!(matches!(
            decode(&inflated, &filters[..1], &[], 1 << 20, &mut budget),
            Err(FilterError::Limit)
        ));
        assert_eq!(budget, 0);
    }

    #[test]
    fn predictors_of_each_component_size_apply() {
        let parms = |predictor, colors| {
            let mut parms = Dict::new();
            for (key, value) in [
                ("Predictor", predictor),
                ("Colors", colors),
                ("BitsPerComponent", 4),
                ("Columns", 2),
            ] {
                parms.insert(key.into(), Object::Int(value));
            }
            Some(parms)
        };
        let png = run(&zlib(&[1, 1, 2, 3]), &["Fl"], &[parms(12, 3)], 100).unwrap();
        assert_eq!(png, [1, 2, 4], "a pixel of 12 bits has 2 bytes");
        let tiff = run(&zlib(&[0x12]), &["Fl"], &[parms(2, 1)], 100).unwrap();
        assert_eq!(tiff, [0x13]);
    }

    #[test]
    fn unsupported_filters_are_errors() {
        assert!(matches!(
            run(b"x", &["DCTDecode"], &[], 100),
            Err(FilterError::Other(_))
        ));
    }
}
