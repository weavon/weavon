use crate::{Codec, Limit, MAX_DECODED, Result, Unsafe};
use alloc::vec::Vec;
use weavon_base::hash::adler32;
use weavon_base::{BoundedBuf, Fuel};

pub(crate) fn decode_zlib(raw: &[u8], fuel: &mut Fuel, codec: &mut dyn Codec) -> Result<Vec<u8>> {
    if raw.len() < 6 {
        return Err(Unsafe);
    }
    let cmf = raw[0];
    let flg = raw[1];
    if (cmf & 0x0f) != 8
        || (cmf >> 4) > 7
        || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0
        || (flg & 0x20) != 0
    {
        return Err(Unsafe);
    }
    let body = &raw[2..raw.len() - 4];
    let expected = &raw[raw.len() - 4..];
    let cap = fuel.bytes_left().min(MAX_DECODED);
    codec.start_decode(cap as u64)?;
    let mut out = BoundedBuf::new();
    let mut offset = 0;
    let mut scratch = [0u8; 4096];
    loop {
        let rest = &body[offset..];
        let step = codec.decode(rest, true, &mut scratch, fuel)?;
        if step.read > rest.len() || step.written > scratch.len() {
            return Err(Unsafe);
        }
        fuel.step(step.read.max(step.written).max(1))?;
        if out.len().saturating_add(step.written) > cap {
            return Err(Limit);
        }
        out.extend_from_slice(&scratch[..step.written], fuel)?;
        offset += step.read;
        if step.done {
            break;
        }
        if step.read == 0 && step.written == 0 {
            return Err(Unsafe);
        }
    }
    if offset != body.len() || adler32(&out) != expected {
        return Err(Unsafe);
    }
    Ok(out.into_vec())
}

pub(crate) fn encode_raw(plain: &[u8], fuel: &mut Fuel, codec: &mut dyn Codec) -> Result<Vec<u8>> {
    let mut out = BoundedBuf::new();
    codec.start_encode()?;
    let mut offset = 0;
    let mut scratch = [0u8; 4096];
    loop {
        let rest = &plain[offset..];
        let step = codec.encode(rest, &mut scratch, fuel)?;
        if step.read > rest.len() || step.written > scratch.len() {
            return Err(Unsafe);
        }
        fuel.step(step.read.max(step.written).max(1))?;
        out.extend_from_slice(&scratch[..step.written], fuel)?;
        offset += step.read;
        if step.done && offset == plain.len() {
            break;
        }
        if step.read == 0 && step.written == 0 {
            return Err(Unsafe);
        }
    }
    Ok(out.into_vec())
}

pub(crate) fn encode_zlib(plain: &[u8], fuel: &mut Fuel, codec: &mut dyn Codec) -> Result<Vec<u8>> {
    let mut out = BoundedBuf::new();
    out.extend_from_slice(&[0x78, 0x9c], fuel)?;
    let deflated = encode_raw(plain, fuel, codec)?;
    out.extend_from_slice(&deflated, fuel)?;
    out.extend_from_slice(&adler32(plain), fuel)?;
    Ok(out.into_vec())
}
