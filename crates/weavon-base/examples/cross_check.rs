//! Answers the requests of `tools/cross_check.py`, which compares the digests and the Deflate codec
//! with the Python standard library.
//!
//! A request is one mode byte, a length of four little-endian bytes and the data.

use std::io::{self, Read, Write};
use weavon_base::Fuel;
use weavon_base::deflate::{Encoding, Trailing, decode_raw, decode_zlib, encode_raw, encode_zlib};
use weavon_base::hash::{Sha256, Sha512};

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut mode = [0; 1];
    while input.read(&mut mode)? != 0 {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let len = u32::from_le_bytes(size) as usize;
        let mut bytes =
            weavon_base::alloc_zeroed_bounded(len, &mut Fuel::new(32 * 1024 * 1024, 0, 0))
                .map_err(|_| io::ErrorKind::InvalidData)?;
        input.read_exact(&mut bytes)?;
        match mode[0] {
            b'h' => {
                let mut x = Sha256::new();
                let mut y = Sha512::new();
                for chunk in bytes.chunks(17) {
                    x.update(chunk);
                    y.update(chunk);
                }
                let a = Sha256::digest(&bytes);
                let b = Sha512::digest(&bytes);
                assert_eq!(x.finalize(), a);
                assert_eq!(y.finalize(), b);
                out.write_all(a.as_bytes())?;
                out.write_all(b.as_bytes())?;
            }
            b'r' | b'z' | b's' | b'S' | b'f' | b'F' => {
                let mut fuel = Fuel::new(32 * 1024 * 1024, 128 * 1024 * 1024, 0);
                let data = match mode[0] {
                    b'r' => decode_raw(&bytes, &mut fuel),
                    b'z' => decode_zlib(&bytes, Trailing::Strict, &mut fuel),
                    b's' => encode_raw(&bytes, Encoding::Stored, &mut fuel),
                    b'S' => encode_zlib(&bytes, Encoding::Stored, &mut fuel),
                    b'f' => encode_raw(&bytes, Encoding::Fixed, &mut fuel),
                    _ => encode_zlib(&bytes, Encoding::Fixed, &mut fuel),
                }
                .map_err(|error| io::Error::other(format!("{error:?}")))?;
                out.write_all(&(data.len() as u32).to_le_bytes())?;
                out.write_all(&data)?;
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        out.flush()?;
    }
    Ok(())
}
