use weavon_core::Context;
use weavon_vector::JpegSamples;

use super::super::image::{ColorSpace, Failure, skip};
use super::scale::{downscale_buffers, target_dimensions};
use super::{DecodedImage, source_decode_budget};

pub(in super::super) fn decode_jpeg(
    bytes: &[u8],
    context: &Context,
    max_bytes: usize,
) -> Result<DecodedImage, Failure> {
    let keep_going = || context.check_deadline().is_ok();
    let decoded = weavon_vector::decode_jpeg(bytes, source_decode_budget(max_bytes), &keep_going);
    context.check_deadline()?;
    let Some(JpegSamples {
        width,
        height,
        channels,
        data,
    }) = decoded
    else {
        return skip(note!("the JPEG file is damaged or too large"));
    };
    let (dst_w, dst_h) = target_dimensions(width, height, channels, false, max_bytes)?;
    let (color, _) = downscale_buffers(width, height, channels, data, None, dst_w, dst_h);
    Ok(DecodedImage {
        width: dst_w,
        height: dst_h,
        color_space: match channels {
            1 => ColorSpace::Gray,
            _ => ColorSpace::Rgb,
        },
        color,
        alpha: None,
    })
}
