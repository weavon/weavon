use weavon_base::{
    Fuel,
    deflate::{Encoding, encode_raw},
};
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

pub fn package(path: &str, xml: &str, deflate: bool) -> Vec<u8> {
    let raw = xml.as_bytes();
    let data = if deflate {
        encode_raw(raw, Encoding::Fixed, &mut Fuel::new(1 << 24, 1 << 24, 32)).unwrap_or_default()
    } else {
        raw.to_vec()
    };
    let mut buf = Vec::new();
    let mut central = 0;
    for directory in [false, true] {
        if directory {
            central = buf.len();
            buf.extend_from_slice(b"PK\x01\x02\x14\0");
        } else {
            buf.extend_from_slice(b"PK\x03\x04");
        }
        buf.extend_from_slice(&[20, 0, 0, 0, if deflate { 8 } else { 0 }, 0, 0, 0, 33, 0]);
        for field in [crc32(raw), data.len() as u32, raw.len() as u32] {
            buf.extend(field.to_le_bytes());
        }
        buf.extend((path.len() as u16).to_le_bytes());
        buf.extend([0; 2]);
        if directory {
            buf.extend([0; 14]);
        }
        buf.extend(path.as_bytes());
        if !directory {
            buf.extend(&data);
        }
    }
    let size = buf.len() - central;
    buf.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    buf.extend((size as u32).to_le_bytes());
    buf.extend((central as u32).to_le_bytes());
    buf.extend([0; 2]);
    buf
}
