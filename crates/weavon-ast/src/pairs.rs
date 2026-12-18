//! Short codes for common pairs of ASCII bytes in fixed names and messages.
//! Only the encoder needs the reverse index. It runs at compile time.

pub(crate) const PAIRS: &[u8; 256] = b"\
    \x20' / f i, ---s: CoInPDTha abacad\
    alamanarataubabjbobubycacechcick\
    coctd dadedidoe eaecedelemeneres\
    exfafifog gehahticidifigilinitke\
    laldlelilom mamemimlmmmompnenoof\
    okolonoporotpapdptqurareriros sc\
    seshsisospssstsyt tatethtitotrts\
    ubueulumunupurusutveviwiwnxty yp";

const CODES: [u8; 128 * 128] = {
    let mut table = [0; 128 * 128];
    let mut i = 0;
    while i < 128 {
        table[(PAIRS[2 * i] as usize) * 128 + PAIRS[2 * i + 1] as usize] = 128 + i as u8;
        i += 1;
    }
    table
};

pub(crate) const fn encode(bytes: &[u8], dest: &mut [u8]) -> usize {
    let mut src = 0;
    let mut len = 0;
    while src < bytes.len() {
        let first = bytes[src];
        let code = if src + 1 < bytes.len() {
            CODES[first as usize * 128 + bytes[src + 1] as usize]
        } else {
            0
        };
        if !dest.is_empty() {
            dest[len] = if code == 0 { first } else { code };
        }
        src += if code == 0 { 1 } else { 2 };
        len += 1;
    }
    len
}
