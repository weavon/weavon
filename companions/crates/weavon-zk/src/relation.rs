use crate::{Entropy, Error, Fuel, ReadAt, Result, Statement, cms, codec, scoped, trace};
use weavon_base::{BoundedBuf, hash::Sha256};
use weavon_disclose::{ApprovedPlan, MaskId, Unit};

pub const SOURCE_BYTES: usize = 8192;
pub const WITNESS_BYTES: usize = 4 + SOURCE_BYTES + 32;

pub struct TreeCoins {
    seed: [u8; 32],
    counter: u64,
}
impl Drop for TreeCoins {
    fn drop(&mut self) {
        self.seed.fill(0);
        core::hint::black_box(&self.seed);
    }
}
impl TreeCoins {
    pub fn new(seed: [u8; 32]) -> Self {
        Self { seed, counter: 0 }
    }
}
impl Entropy for TreeCoins {
    fn fill(&mut self, dst: &mut [u8], f: &mut Fuel) -> weavon_disclose::Result<()> {
        for p in dst.chunks_mut(32) {
            f.step(128)?;
            if self.counter >= 200_000 {
                return Err(weavon_disclose::Error::Entropy);
            }
            let mut h = Sha256::new();
            h.update(b"weavon.zk.tree.v1\0");
            h.update(&self.seed);
            h.update(&self.counter.to_be_bytes());
            self.counter += 1;
            p.copy_from_slice(&h.finalize().as_bytes()[..p.len()]);
        }
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (b, rest) = self.bytes.split_at_checked(n).ok_or(Error::Source)?;
        self.bytes = rest;
        self.offset += n;
        Ok(b)
    }
    fn literal(&mut self, b: &[u8]) -> Result<()> {
        if self.take(b.len())? != b {
            return Err(Error::Source);
        }
        Ok(())
    }
    fn number(&mut self, n: usize) -> Result<usize> {
        self.take(n)?.iter().try_fold(0usize, |a, &x| {
            if !x.is_ascii_digit() {
                return Err(Error::Source);
            }
            a.checked_mul(10)
                .and_then(|n| n.checked_add(usize::from(x - b'0')))
                .ok_or(Error::Source)
        })
    }
    fn text(&mut self) -> Result<&'a str> {
        self.literal(b"(")?;
        let n = self
            .bytes
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if !(1..=24).contains(&n) {
            return Err(Error::Extraction);
        }
        let text = core::str::from_utf8(self.take(n)?).map_err(|_| Error::Extraction)?;
        self.literal(b") Tj")?;
        Ok(text)
    }
}

pub fn form_units<'a>(first: &'a str, second: &'a str, code: &'a str) -> [Unit<'a>; 4] {
    let word = |text| Unit::Word {
        text,
        style: Sha256::digest(b"Helvetica 12 WinAnsi"),
        outline: Sha256::digest(text.as_bytes()),
        cell: None,
    };
    [
        word(first),
        word(second),
        Unit::ParaBreak,
        Unit::Fixed {
            template: "form.record",
            slot: "code",
            width: 4,
            value: code,
            outline: Sha256::digest(code.as_bytes()),
        },
    ]
}

struct Form<'a> {
    ranges: [&'a [u8]; 2],
    contents: [u8; 2048],
    units: [Unit<'a>; 4],
}

fn byte(v: u8) -> Result<u8> {
    match v {
        b'0'..=b'9' => Ok(v - b'0'),
        b'a'..=b'f' => Ok(v - b'a' + 10),
        _ => Err(Error::Source),
    }
}
fn parse<'a>(pdf: &'a [u8], policy: &cms::Policy<'_>) -> Result<Form<'a>> {
    let mut r = Reader {
        bytes: pdf,
        offset: 0,
    };
    r.literal(b"%PDF-1.7\n")?;
    let mut offsets = [0; 7];
    offsets[0] = r.offset;
    r.literal(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /SigFlags 3 >> /Record (")?;
    r.literal(policy.record)?;
    r.literal(b") >>\nendobj\n")?;
    offsets[1] = r.offset;
    r.literal(b"2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n")?;
    offsets[2] = r.offset;
    r.literal(b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>\nendobj\n")?;
    offsets[3] = r.offset;
    r.literal(b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>\nendobj\n")?;
    offsets[4] = r.offset;
    r.literal(b"5 0 obj\n<< /Length ")?;
    let len = r.number(3)?;
    r.literal(b" >>\nstream\n")?;
    let stream = r.offset;
    r.literal(b"BT /F1 12 Tf 72 720 Td ")?;
    let first = r.text()?;
    r.literal(b" 0 -18 Td ")?;
    let second = r.text()?;
    r.literal(b" 0 -36 Td /Span << /Slot /code >> BDC ")?;
    let code = r.text()?;
    r.literal(b" EMC ET")?;
    if code.len() != 4 || r.offset - stream != len {
        return Err(Error::Extraction);
    }
    r.literal(b"\nendstream\nendobj\n")?;
    offsets[5] = r.offset;
    r.literal(b"6 0 obj\n<< /Type /Annot /Subtype /Widget /Rect [0 0 0 0] /FT /Sig /T (Approval) /V 7 0 R /P 3 0 R >>\nendobj\n")?;
    offsets[6] = r.offset;
    r.literal(b"7 0 obj\n<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 ")?;
    let a = r.number(10)?;
    r.literal(b" ")?;
    let b = r.number(10)?;
    r.literal(b" ")?;
    let tail = r.number(10)?;
    r.literal(b"] /Contents ")?;
    if a != r.offset {
        return Err(Error::Source);
    }
    r.literal(b"<")?;
    let mut contents = [0; 2048];
    for v in &mut contents {
        let pair = r.take(2)?;
        *v = (byte(pair[0])? << 4) | byte(pair[1])?;
    }
    r.literal(b">")?;
    if b != r.offset || tail != r.bytes.len() {
        return Err(Error::Source);
    }
    r.literal(b" >>\nendobj\n")?;
    let xref = r.offset;
    r.literal(b"xref\n0 8\n0000000000 65535 f \n")?;
    for expected in offsets {
        if r.number(10)? != expected {
            return Err(Error::Source);
        }
        r.literal(b" 00000 n \n")?;
    }
    r.literal(b"trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n")?;
    if r.number(4)? != xref {
        return Err(Error::Source);
    }
    r.literal(b"\n%%EOF\n")?;
    if !r.bytes.is_empty() {
        return Err(Error::Source);
    }
    Ok(Form {
        ranges: [&pdf[..a], &pdf[b..]],
        contents,
        units: form_units(first, second, code),
    })
}

pub(crate) struct Private(pub BoundedBuf);
impl Drop for Private {
    fn drop(&mut self) {
        self.0.fill(0);
        core::hint::black_box(&self.0);
    }
}

pub(crate) fn read(w: &mut dyn ReadAt, f: &mut Fuel) -> Result<Private> {
    read_size(w, WITNESS_BYTES, f)
}
pub(crate) fn read_size(w: &mut dyn ReadAt, size: usize, f: &mut Fuel) -> Result<Private> {
    let mut tape = Private(BoundedBuf::new());
    tape.0.extend_zeroed(size, f)?;
    f.step(size)?;
    w.exact(0, &mut tape.0, f)?;
    Ok(tape)
}

pub fn check_witness(
    s: &Statement<'_>,
    w: &mut dyn ReadAt,
    interpret: bool,
    f: &mut Fuel,
) -> Result<()> {
    scoped(f, |f| {
        codec::context(s, &codec::PRODUCTION, f)?;
        let private = read(w, f)?;
        evaluate(s, &private, interpret, f)
    })
}

pub(crate) fn evaluate(
    s: &Statement<'_>,
    tape: &Private,
    interpret: bool,
    f: &mut Fuel,
) -> Result<()> {
    let p = cms::Policy::parse(s.policy)?;
    let mut checked = Private(BoundedBuf::new());
    let data = if interpret {
        checked.0 = trace::replay(&tape.0, f)?;
        &checked.0
    } else {
        &tape.0
    };
    f.step(WITNESS_BYTES * 16)?;
    let size = u32::from_be_bytes(data[..4].try_into().map_err(|_| Error::Source)?) as usize;
    let (padded, seed) = data[4..].split_at(SOURCE_BYTES);
    let (pdf, tail) = padded.split_at_checked(size).ok_or(Error::Source)?;
    if tail.iter().any(|b| *b != 0) {
        return Err(Error::Source);
    }
    let form = parse(pdf, &p)?;
    cms::check(&p, s.key_der, &form.contents, form.ranges, f)?;
    let mut coins = TreeCoins::new(seed.try_into().map_err(|_| Error::Commitment)?);
    let tree = weavon_disclose::commit(&form.units, s.path.commitment().capacity, &mut coins, f)?;
    if tree.commitment() != s.path.commitment() {
        return Err(Error::Commitment);
    }
    let opened = weavon_disclose::open(
        &tree,
        &ApprovedPlan {
            visible: &[0..1, 2..4],
            masks: &[MaskId("m_1")],
            handle: s.path.handle(),
            output: s.path.output_pin(),
        },
        f,
    )?;
    f.step(
        s.path
            .artifact_bytes()
            .try_into()
            .map_err(|_| Error::Commitment)?,
    )?;
    if &opened != s.path.path() {
        return Err(Error::Commitment);
    }
    Ok(())
}
