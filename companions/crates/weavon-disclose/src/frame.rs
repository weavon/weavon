use crate::{BoundedBuf, Error, Fuel, PublicPath, Result, decode, encode, list};

pub const WEAVON_DISCLOSURE_V1: &[u8; 8] = b"WVDISC01";
const HEADER: usize = 16;

impl PublicPath {
    pub(crate) fn envelope(&self) -> Result<u32> {
        self.commitment
            .capacity
            .envelope(self.handle.detached_bytes() != 0)
    }
    fn fit(&self, len: usize) -> Result<()> {
        let used = (len as u64)
            .checked_add(HEADER as u64)
            .and_then(|v| v.checked_add(self.handle.detached_bytes()));
        let padded = self.envelope()?;
        if used.is_none_or(|n| n > u64::from(padded)) {
            return Err(Error::EnvelopeOverflow);
        }
        Ok(())
    }
}

pub struct Decoded<'a> {
    pub(crate) public: PublicPath,
    pub(crate) artifact: &'a [u8],
}

impl Decoded<'_> {
    pub fn path(&self) -> &PublicPath {
        &self.public
    }
}

pub fn encode_logical_json(path: &PublicPath, f: &mut Fuel) -> Result<BoundedBuf> {
    let bytes = encode::payload(path, f)?;
    path.fit(bytes.len())?;
    Ok(bytes)
}

pub fn encode_frame(path: &PublicPath, f: &mut Fuel) -> Result<BoundedBuf> {
    let payload = encode_logical_json(path, f)?;
    let padded = path.envelope()?;
    f.step(padded as usize)?;
    let mut out = list(padded as usize, f)?;
    out.extend_from_slice(WEAVON_DISCLOSURE_V1, f)?;
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes(), f)?;
    out.extend_from_slice(&padded.to_be_bytes(), f)?;
    out.extend_from_slice(&payload, f)?;
    out.extend_zeroed(padded as usize - out.len(), f)?;
    Ok(out)
}

pub fn decode_logical_json<'a>(bytes: &'a [u8], f: &mut Fuel) -> Result<Decoded<'a>> {
    let public = decode::parse(bytes, f)?;
    encode_logical_json(&public, f)?;
    Ok(Decoded {
        public,
        artifact: bytes,
    })
}

pub fn decode_frame<'a>(frame: &'a [u8], f: &mut Fuel) -> Result<Decoded<'a>> {
    f.step(HEADER)?;
    if frame.len() < HEADER || &frame[..8] != WEAVON_DISCLOSURE_V1 {
        return Err(Error::Frame);
    }
    let word = |s: &[u8]| -> Result<usize> {
        Ok(u32::from_be_bytes(s.try_into().map_err(|_| Error::Frame)?) as usize)
    };
    let len = word(&frame[8..12])?;
    let padded = word(&frame[12..16])?;
    if padded != frame.len() {
        return Err(Error::Frame);
    }
    if len > padded - HEADER {
        return Err(Error::EnvelopeOverflow);
    }
    let (payload, tail) = frame[HEADER..].split_at(len);
    f.step(tail.len())?;
    if tail.iter().any(|&b| b != 0) {
        return Err(Error::Frame);
    }
    let public = decode::parse(payload, f)?;
    if public.envelope()? as usize != padded {
        return Err(Error::Frame);
    }
    let canonical = encode_logical_json(&public, f)?;
    f.step(len)?;
    if payload != &canonical[..] {
        return Err(Error::Frame);
    }
    Ok(Decoded {
        public,
        artifact: frame,
    })
}
