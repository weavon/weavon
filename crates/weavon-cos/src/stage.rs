use std::cell::RefCell;
use std::rc::Rc;

use crate::{CosError, CosLimits, FilterParms, Limit, Name, error::Result, filters};

/// A host decoder receives one coded stage, before predictor reversal.
pub trait StreamStageDecoder {
    /// Decode up to `cap` bytes, including on a cache hit.
    fn brotli(&self, coded: &[u8], cap: usize) -> Result<Vec<u8>>;
}

thread_local! {
    static DECODER: RefCell<Option<Rc<dyn StreamStageDecoder>>> = const { RefCell::new(None) };
}

/// Restores the previous stream decoder on drop.
pub struct StreamDecoderGuard(Option<Rc<dyn StreamStageDecoder>>);

impl Drop for StreamDecoderGuard {
    #[inline(never)]
    fn drop(&mut self) {
        DECODER.replace(self.0.take());
    }
}

/// Installs a stream decoder for this thread until the returned guard drops.
#[inline(never)]
pub fn enter_stream_decoder(decoder: Rc<dyn StreamStageDecoder>) -> StreamDecoderGuard {
    StreamDecoderGuard(DECODER.replace(Some(decoder)))
}

/// Use a decoder for synchronous PDF operations on this thread. Nested calls
/// restore their caller's decoder even when the operation unwinds.
pub fn with_stream_decoder<T>(decoder: Rc<dyn StreamStageDecoder>, run: impl FnOnce() -> T) -> T {
    let _restore = enter_stream_decoder(decoder);
    run()
}

/// Decode a Brotli stage and apply its TIFF or PNG predictor.
pub fn decode_brotli(coded: &[u8], parms: &FilterParms, limits: &CosLimits) -> Result<Vec<u8>> {
    limits.check()?;
    let decoder = DECODER
        .with_borrow(Clone::clone)
        .ok_or_else(|| CosError::UnsupportedFilter(Name::from("BrotliDecode")))?;
    let cap = usize::try_from(limits.max_decoded_len).unwrap_or(usize::MAX);
    let cap = cap.min(coded.len().saturating_mul(128).saturating_add(65536));
    if cap == 0 || coded.len() > 16 << 20 {
        return Err(CosError::Limit(Limit::DecodedLen));
    }
    let data = decoder.brotli(coded, cap)?;
    limits.check()?;
    if data.len() > cap {
        return Err(CosError::Limit(Limit::DecodedLen));
    }
    filters::predict(data, parms, limits)
}
