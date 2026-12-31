//! The files and the names of X.509 certificates.

use crate::Result;
use crate::lists::CollectVec as _;
use std::hint::black_box;
use std::path::Path;

use weavon_archive::media::base64_decode;
use weavon_trust::Certificate;

use crate::subcommands::document::read_in_folder;

pub(in crate::subcommands) const MAX_FILE: usize = 1 << 20;

pub(in crate::subcommands) const INTEGER: u8 = 0x02;
pub(in crate::subcommands) const OCTET_STRING: u8 = 0x04;
pub(in crate::subcommands) const OID: u8 = 0x06;
pub(in crate::subcommands) const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const BMP_STRING: u8 = 0x1E;

const BEGIN: &str = "-----BEGIN ";

/// The attributes of a name that a person reads (RFC 4514, 3).
const ATTRIBUTES: [(&[u8], &str); 5] = [
    (&[0x55, 0x04, 0x03], "CN"),
    (&[0x55, 0x04, 0x0B], "OU"),
    (&[0x55, 0x04, 0x0A], "O"),
    (&[0x55, 0x04, 0x07], "L"),
    (&[0x55, 0x04, 0x06], "C"),
];

pub(in crate::subcommands) struct Secret(pub(in crate::subcommands) Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.fill(0);
        black_box(&self.0);
    }
}

/// Takes one DER element from the start of `input`, and returns its tag and
/// its value.
#[cold]
#[inline(never)]
fn any<'a>(input: &mut &'a [u8]) -> Option<(u8, &'a [u8])> {
    let (&[tag, len], rest) = input.split_first_chunk::<2>()?;
    let (len, rest) = match len {
        0..=0x7F => (usize::from(len), rest),
        0x81 => (usize::from(*rest.first()?), &rest[1..]),
        0x82 => {
            let (len, rest) = rest.split_first_chunk::<2>()?;
            (usize::from(u16::from_be_bytes(*len)), rest)
        }
        _ => return None,
    };
    let (value, rest) = rest.split_at_checked(len)?;
    *input = rest;
    Some((tag, value))
}

/// Takes the DER element with this tag from the start of `input`, and returns
/// its value.
pub(in crate::subcommands) fn element<'a>(input: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    any(input)
        .filter(|(found, _)| *found == tag)
        .map(|(_, value)| value)
}

/// Returns the value of the only DER element of `input`.
pub(in crate::subcommands) fn only(mut input: &[u8], tag: u8) -> Option<&[u8]> {
    element(&mut input, tag).filter(|_| input.is_empty())
}

pub(in crate::subcommands) struct Block<'a> {
    /// The label of a PEM block (RFC 7468). A DER file has no label.
    pub(in crate::subcommands) label: Option<&'a str>,
    /// The DER bytes, or `None` for a block with a password.
    pub(in crate::subcommands) der: Option<Secret>,
}

/// Returns `None` for a damaged PEM file.
#[cold]
#[inline(never)]
pub(in crate::subcommands) fn blocks(file: &[u8]) -> Option<Vec<Block<'_>>> {
    let mut rest = match std::str::from_utf8(file) {
        Ok(text) if text.contains(BEGIN) => text,
        _ => {
            return Some(vec![Block {
                label: None,
                der: Some(Secret(file.to_vec())),
            }]);
        }
    };
    let mut blocks = Vec::new();
    while let Some((_, found)) = rest.split_once(BEGIN) {
        let (label, found) = found.split_once("-----")?;
        let (body, found) = found.split_once(&say!("-----END {}-----", label))?;
        rest = found;
        // Only the header lines of RFC 1421 (4.4) have a colon, and a blank
        // line ends them.
        let (headers, data) = match body.contains(':') {
            true => ["\n\n", "\n\r\n"]
                .into_iter()
                .filter_map(|end| body.split_once(end))
                .min_by_key(|(headers, _)| headers.len())?,
            false => ("", body),
        };
        let has_password = label.starts_with("ENCRYPTED") || has_password_header(headers);
        let der = match has_password {
            true => None,
            false => Some(Secret(base64_decode(data)?)),
        };
        blocks.push(Block {
            label: Some(label),
            der,
        });
    }
    Some(blocks)
}

/// Returns `true` for the headers of a block with a password (RFC 1421, 4.6).
/// The case of a header has no meaning, and a line that starts with a space
/// continues the line before it (RFC 822, 3.1.1).
fn has_password_header(headers: &str) -> bool {
    let headers = headers.to_ascii_lowercase().replace("\r\n", "\n");
    let headers = headers.replace("\n ", " ").replace("\n\t", " ");
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(name, value)| match name.trim() {
            "dek-info" => true,
            "proc-type" => value.split(',').map(str::trim).eq(["4", "encrypted"]),
            _ => false,
        })
}

#[cold]
#[inline(never)]
pub(in crate::subcommands) fn certificates(
    blocks: Option<Vec<Block<'_>>>,
) -> std::result::Result<Vec<Certificate>, String> {
    let mut found = Vec::new();
    for block in blocks.ok_or_else(|| cold!("has a damaged PEM block"))? {
        if matches!(block.label, None | Some("CERTIFICATE")) {
            let der = block
                .der
                .ok_or_else(|| cold!("has a certificate with a password"))?;
            let certificate = Certificate::from_der(&der.0)
                .map_err(|error| say!("has a damaged certificate, because {}", display: error))?;
            found.push(certificate);
        }
    }
    match found.is_empty() {
        true => Err(cold!("has no certificate").to_owned()),
        false => Ok(found),
    }
}

/// Reads the certificates of a PEM or a DER file.
#[cold]
#[inline(never)]
pub(super) fn read_certificates(path: &str, sandbox: bool) -> Result<Vec<Certificate>> {
    let file = match sandbox {
        true => read_in_folder(path, MAX_FILE as u64)?,
        false => weavon::read_regular_nofollow_file(Path::new(path), Some(MAX_FILE))
            .map_err(|error| crate::native::hints::native_io_error(path, &error))?,
    };
    certificates(blocks(&file)).map_err(|problem| {
        opt_err!(
            "weavon check: {} {}. Give a PEM or DER file with certificates.",
            path,
            problem
        )
    })
}

#[cold]
#[inline(never)]
pub(super) fn name_text(der: &[u8]) -> String {
    let mut parts = Vec::new();
    let mut name = only(der, SEQUENCE).unwrap_or_default();
    while let Some(mut set) = element(&mut name, SET) {
        while let Some(mut attribute) = element(&mut set, SEQUENCE) {
            let kind = element(&mut attribute, OID).unwrap_or_default();
            let label = ATTRIBUTES.iter().find(|(oid, _)| *oid == kind);
            if let (Some((_, label)), Some((tag, value))) = (label, any(&mut attribute)) {
                let value = match tag {
                    BMP_STRING => {
                        let units = value.as_chunks::<2>().0.iter();
                        let units: Vec<u16> =
                            units.map(|unit| u16::from_be_bytes(*unit)).collect_vec();
                        String::from_utf16_lossy(&units)
                    }
                    _ => String::from_utf8_lossy(value).into_owned(),
                };
                parts.push(weavon_data::concat3(label, "=", &value));
            }
        }
    }
    // RFC 4514 (2.1) starts with the last attribute.
    parts.reverse();
    parts.join(", ")
}
