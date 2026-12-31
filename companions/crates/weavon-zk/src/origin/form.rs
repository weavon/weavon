use super::{
    digest::pad,
    grid::Grid,
    net::{Bit, Bits, I, Logic, O, literal, number},
};
use crate::{
    Error, Result, SOURCE_BYTES, Statement,
    cms::{Algorithm, Policy},
};
use alloc::{format, vec, vec::Vec};
use weavon_disclose::Unit;

pub(super) struct Form {
    pub word: Bits,
    pub lengths: Vec<Bit>,
    pub seed: Bits,
    pub first: Bits,
    pub code: Bits,
}
struct Layout {
    pdf: Vec<u8>,
    head: usize,
    word: usize,
    first: usize,
    code: usize,
}

fn layout(record: &[u8], first: &str, n: usize, code: &str) -> Layout {
    let stream = format!(
        "BT /F1 12 Tf 72 720 Td ({first}) Tj 0 -18 Td ({}) Tj 0 -36 Td /Span << /Slot /code >> BDC ({code}) Tj EMC ET",
        "0".repeat(n)
    );
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut xref: alloc::string::String = "xref\n0 8\n0000000000 65535 f \n".into();
    let mut add = |i: usize, pdf: &mut Vec<u8>, body: &[u8]| {
        xref += &format!("{:010} 00000 n \n", pdf.len());
        pdf.extend(format!("{i} 0 obj\n").as_bytes());
        pdf.extend(body);
        pdf.extend(b"\nendobj\n");
    };
    add(
        1,
        &mut pdf,
        &[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /SigFlags 3 >> /Record ("
                .as_slice(),
            record,
            b") >>",
        ]
        .concat(),
    );
    add(2, &mut pdf, b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>");
    add(3,&mut pdf,b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>");
    add(
        4,
        &mut pdf,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    let start = pdf.len() + b"5 0 obj\n<< /Length 000 >>\nstream\nBT /F1 12 Tf 72 720 Td (".len();
    let word = start + first.len() + b") Tj 0 -18 Td (".len();
    let slot = word + n + b") Tj 0 -36 Td /Span << /Slot /code >> BDC (".len();
    add(
        5,
        &mut pdf,
        format!(
            "<< /Length {:03} >>\nstream\n{stream}\nendstream",
            stream.len()
        )
        .as_bytes(),
    );
    add(6,&mut pdf,b"<< /Type /Annot /Subtype /Widget /Rect [0 0 0 0] /FT /Sig /T (Approval) /V 7 0 R /P 3 0 R >>");
    let range =
        b"<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 ";
    let pos = pdf.len() + b"7 0 obj\n".len() + range.len();
    let head = pos + 32 + b"] /Contents ".len();
    let end = head + 4098;
    add(
        7,
        &mut pdf,
        &[
            range.as_slice(),
            &[0; 32],
            b"] /Contents <",
            &[0; 4096],
            b"> >>",
        ]
        .concat(),
    );
    let offset = pdf.len();
    pdf.extend(xref.as_bytes());
    pdf.extend(
        format!("trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{offset:04}\n%%EOF\n").as_bytes(),
    );
    let fields = format!("{head:010} {end:010} {:010}", pdf.len() - end);
    pdf[pos..pos + 32].copy_from_slice(fields.as_bytes());
    Layout {
        pdf,
        head,
        word,
        first: start,
        code: slot,
    }
}

impl Grid {
    pub(super) fn allowed(&mut self, b: &[Bit]) -> Bit {
        let mut ok = O;
        for (lo, hi) in [(48, 58), (65, 91), (97, 123)] {
            let l = self.less(b, &number(lo, 8));
            let h = self.less(b, &number(hi, 8));
            let range = self.xor(l, h);
            ok = self.xor(ok, range);
        }
        ok
    }
    pub(super) fn constant_choice(&mut self, lengths: &[Bit], choices: &[Vec<u8>]) -> Bits {
        let n = choices.iter().map(Vec::len).max().unwrap_or_default();
        let mut result = vec![O; n * 8];
        for (i, out) in result.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let first = choices[0].get(i).copied().unwrap_or(0);
            if choices
                .iter()
                .all(|c| c.get(i).copied().unwrap_or(0) == first)
            {
                out.copy_from_slice(&literal(&[first]));
                continue;
            }
            for (v, &s) in choices.iter().zip(lengths) {
                let b = v.get(i).copied().unwrap_or(0);
                for (j, x) in out.iter_mut().enumerate() {
                    if b >> j & 1 != 0 {
                        *x = self.xor(*x, s)
                    }
                }
            }
        }
        result
    }
    pub fn varying_hash(
        &mut self,
        choices: &[Vec<u8>],
        lengths: &[Bit],
        offset: usize,
        word: &[Bit],
        wide: bool,
    ) -> Bits {
        let block = if wide { 128 } else { 64 };
        let padded: Vec<_> = choices
            .iter()
            .map(|c| [c.as_slice(), &pad(c.len(), wide)].concat())
            .collect();
        let mut m = self.constant_choice(lengths, &padded);
        let mut ends = vec![O; m.len() / 8 / block];
        for (&s, c) in lengths.iter().zip(&padded) {
            let k = c.len() / block - 1;
            ends[k] = self.xor(ends[k], s);
        }
        for (b, &w) in m[offset * 8..].iter_mut().zip(word) {
            *b = self.xor(*b, w)
        }
        self.padded(&m, wide, &ends)
    }
    pub fn form(&mut self, s: &Statement<'_>, tape: &[u8]) -> Result<Form> {
        let p = Policy::parse(s.policy)?;
        let mut units = s.path.visible_units().map(|x| x.borrowed());
        let (
            Some(Unit::Word { text: first, .. }),
            Some(Unit::ParaBreak),
            Some(Unit::Fixed { value: code, .. }),
            None,
        ) = (units.next(), units.next(), units.next(), units.next())
        else {
            return Err(Error::Statement);
        };
        if !(1..=24).contains(&first.len())
            || code.len() != 4
            || !first
                .bytes()
                .chain(code.bytes())
                .all(|b| b.is_ascii_alphanumeric())
            || !s.path.mask_ids().eq(["m_1"])
        {
            return Err(Error::Statement);
        }
        let visible = crate::form_units(first, "", code);
        if !s
            .path
            .visible_units()
            .map(|x| x.borrowed())
            .eq([visible[0], visible[2], visible[3]])
        {
            return Err(Error::Statement);
        }
        let layouts: Vec<_> = (1..=24).map(|n| layout(p.record, first, n, code)).collect();
        let base = &layouts[0];
        let actual = usize::try_from(u32::from_be_bytes(
            tape[..4].try_into().map_err(|_| Error::Read)?,
        ))
        .map_err(|_| Error::Read)?;
        let idx = actual.saturating_sub(base.pdf.len()).min(23);
        let source = &tape[4..4 + SOURCE_BYTES];
        let mut selector = vec![0; 3];
        selector[idx / 8] |= 1 << (idx % 8);
        let lengths = self.input(&selector);
        let mut selected = O;
        let mut active = [O; 24];
        for (i, &s) in lengths.iter().enumerate().rev() {
            let duplicate = self.and(selected, s);
            self.zero(duplicate);
            selected = self.xor(selected, s);
            active[i] = selected;
        }
        self.equal(&[selected], &[I]);
        let input = self.input(tape);
        let first_bits = input[8 * (4 + base.first)..][..8 * first.len()].to_vec();
        self.equal(&first_bits, &literal(first.as_bytes()));
        let code_bits = self.input(&source[layouts[idx].code..][..4]);
        self.equal(&code_bits, &literal(code.as_bytes()));
        let mut word = vec![];
        for (i, &on) in active.iter().enumerate() {
            let b = &input[8 * (4 + base.word + i)..][..8];
            let ok = self.allowed(b);
            let bad = self.not(ok);
            let fail = self.and(on, bad);
            self.zero(fail);
            word.extend(b.iter().map(|&v| self.and(on, v)));
        }
        let mut choices = Vec::new();
        let mut signed = Vec::new();
        for (i, l) in layouts.iter().enumerate() {
            let mut pdf = l.pdf.clone();
            pdf[l.word..=l.word + i].fill(0);
            signed.push([&pdf[..l.head], &pdf[l.head + 4098..]].concat());
            pdf[l.code..l.code + 4].fill(0);
            let mut v = (pdf.len() as u32).to_be_bytes().to_vec();
            v.extend(pdf);
            choices.push(v);
        }
        let digest = self.varying_hash(&signed, &lengths, base.word, &word, p.alg == Algorithm::Ed);
        let mut expected = self.constant_choice(&lengths, &choices);
        expected.resize((4 + SOURCE_BYTES) * 8, O);
        for (v, &w) in expected[8 * (4 + base.word)..].iter_mut().zip(&word) {
            *v = self.xor(*v, w)
        }
        for (&flag, l) in lengths.iter().zip(&layouts) {
            for (dest, &src) in expected[8 * (4 + l.code)..].iter_mut().zip(&code_bits) {
                let bit = self.and(flag, src);
                *dest = self.xor(*dest, bit)
            }
        }
        let pos = layouts[idx].head + 1;
        let raw = decode_hex(&source[pos..]);
        let hex = self.cms(&p, s.key_der, &raw, &digest)?;
        let mut shifted = hex;
        for shift in 0..5 {
            let mut flag = O;
            for (i, &b) in lengths.iter().enumerate() {
                if i >> shift & 1 != 0 {
                    flag = self.xor(flag, b)
                }
            }
            let count = 8 << shift;
            shifted.resize(shifted.len() + count, O);
            for j in (0..shifted.len()).rev() {
                let prev = if j >= count { shifted[j - count] } else { O };
                shifted[j] = self.mux(flag, prev, shifted[j]);
            }
        }
        for (v, x) in expected[8 * (4 + base.head + 1)..].iter_mut().zip(shifted) {
            *v = self.xor(*v, x)
        }
        self.equal(&input[..expected.len()], &expected);
        Ok(Form {
            word,
            lengths,
            seed: input[expected.len()..].to_vec(),
            first: first_bits,
            code: code_bits,
        })
    }
}

pub(super) fn decode_hex(source: &[u8]) -> [u8; 2048] {
    let mut raw = [0; 2048];
    for (v, pair) in raw.iter_mut().zip(source.as_chunks::<2>().0) {
        let nibble = |a: u8| {
            if a.is_ascii_digit() {
                a - b'0'
            } else {
                a.wrapping_sub(b'a').wrapping_add(10)
            }
        };
        *v = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    raw
}
