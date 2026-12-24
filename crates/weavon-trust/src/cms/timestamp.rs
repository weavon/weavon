use super::algorithm::hash_algorithm;
use crate::asn1::{
    BOOLEAN, DerError, GENERALIZED_TIME, INTEGER, OCTET_STRING, OID, Reader, SEQUENCE, context,
    read_stamp_time,
};
use crate::crypto::HashAlgorithm;

/// The parts of a `TSTInfo` (RFC 3161, 2.4.2) that tie a time to a digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TimeStamp {
    pub(crate) hash: Option<HashAlgorithm>,
    pub(crate) digest: Vec<u8>,
    pub(crate) time: i64,
}

impl TimeStamp {
    pub(crate) fn from_der(der: &[u8]) -> Result<Self, DerError> {
        let mut info = Reader::enter_only(der, SEQUENCE)?;
        if info.value(INTEGER)? != [1] {
            return Err(DerError(&"a TSTInfo has an unknown version"));
        }
        info.value(OID)?;
        let mut imprint = info.enter(SEQUENCE)?;
        let hash = hash_algorithm(imprint.enter(SEQUENCE)?)?;
        let digest = imprint.value(OCTET_STRING)?.to_vec();
        imprint.finish()?;
        info.value(INTEGER)?;
        let time = read_stamp_time(info.value(GENERALIZED_TIME)?)?;
        // The accuracy, `ordering`, the nonce, the name of the authority and
        // the extensions.
        for tag in [SEQUENCE, BOOLEAN, INTEGER, context(0), context(1)] {
            info.optional(tag)?;
        }
        info.finish()?;
        Ok(TimeStamp { hash, digest, time })
    }
}
