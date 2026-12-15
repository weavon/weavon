/// The `Content-Transfer-Encoding` of a part (RFC 2045 section 6).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransferEncoding {
    /// `7bit`, the default.
    SevenBit,
    /// `8bit`.
    EightBit,
    /// `binary`.
    Binary,
    /// `quoted-printable`.
    QuotedPrintable,
    /// `base64`.
    Base64,
    /// Another encoding, in lowercase. The parser keeps the body unchanged.
    Other(String),
}

impl TransferEncoding {
    pub(super) fn parse(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            return TransferEncoding::SevenBit;
        };
        match value.to_ascii_lowercase().as_str() {
            "7bit" => TransferEncoding::SevenBit,
            "8bit" => TransferEncoding::EightBit,
            "binary" => TransferEncoding::Binary,
            "quoted-printable" => TransferEncoding::QuotedPrintable,
            "base64" => TransferEncoding::Base64,
            other => TransferEncoding::Other(other.to_owned()),
        }
    }
}

pub(super) struct Decoded {
    pub(super) bytes: Vec<u8>,
    pub(super) malformed: bool,
}

pub(super) struct OverCap;

pub(super) fn decode(
    encoding: &TransferEncoding,
    input: &[u8],
    cap: usize,
) -> Result<Decoded, OverCap> {
    match encoding {
        TransferEncoding::Base64 => base64(input, cap),
        TransferEncoding::QuotedPrintable => quoted_printable(input, cap),
        _ if input.len() > cap => Err(OverCap),
        _ => Ok(Decoded {
            bytes: input.to_vec(),
            malformed: false,
        }),
    }
}

struct Output {
    bytes: Vec<u8>,
    cap: usize,
}

impl Output {
    fn new(estimate: usize, cap: usize) -> Self {
        Output {
            bytes: Vec::with_capacity(estimate.min(cap)),
            cap,
        }
    }

    fn push(&mut self, byte: u8) -> Result<(), OverCap> {
        if self.bytes.len() == self.cap {
            return Err(OverCap);
        }
        self.bytes.push(byte);
        Ok(())
    }

    fn extend(&mut self, bytes: &[u8]) -> Result<(), OverCap> {
        if bytes.len() > self.cap - self.bytes.len() {
            return Err(OverCap);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

fn sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64(input: &[u8], cap: usize) -> Result<Decoded, OverCap> {
    let mut out = Output::new(input.len() / 4 * 3, cap);
    let mut malformed = false;
    let (mut acc, mut bits) = (0u32, 0u32);
    for &byte in input {
        if let Some(value) = sextet(byte) {
            acc = (acc << 6) | u32::from(value);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8)?;
                acc &= (1 << bits) - 1;
            }
        } else if byte == b'=' {
            malformed |= bits == 6;
            (acc, bits) = (0, 0);
        } else if !byte.is_ascii_whitespace() {
            malformed = true;
        }
    }
    Ok(Decoded {
        bytes: out.bytes,
        malformed: malformed || bits == 6,
    })
}

pub(super) fn hex(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// The decoder deletes the white space at the end of each line, as rule 3
/// of RFC 2045 section 6.7 requires.
fn quoted_printable(input: &[u8], cap: usize) -> Result<Decoded, OverCap> {
    let mut out = Output::new(input.len(), cap);
    let mut malformed = false;
    let mut rest = input;
    while !rest.is_empty() {
        let (line, eol, after) = match rest.iter().position(|&byte| byte == b'\n') {
            Some(at) => {
                let end = if at > 0 && rest[at - 1] == b'\r' {
                    at - 1
                } else {
                    at
                };
                (&rest[..end], &rest[end..=at], &rest[at + 1..])
            }
            None => (rest, &[][..], &[][..]),
        };
        rest = after;
        let line = line.trim_ascii_end();
        let (line, soft_break) = match line.strip_suffix(b"=") {
            Some(line) => (line, true),
            None => (line, false),
        };
        let mut index = 0;
        while let Some(&byte) = line.get(index) {
            let escaped = line
                .get(index + 1..index + 3)
                .and_then(|pair| Some(hex(pair[0])? << 4 | hex(pair[1])?));
            match (byte, escaped) {
                (b'=', Some(value)) => {
                    out.push(value)?;
                    index += 3;
                }
                (b'=', None) => {
                    malformed = true;
                    out.push(b'=')?;
                    index += 1;
                }
                _ => {
                    out.push(byte)?;
                    index += 1;
                }
            }
        }
        if !soft_break {
            out.extend(eol)?;
        }
    }
    Ok(Decoded {
        bytes: out.bytes,
        malformed,
    })
}
