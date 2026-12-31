use super::super::{
    digest::pad,
    form::decode_hex,
    grid::Grid,
    net::{Bit, Bits, I, Logic, O},
};
use super::{CAPACITY_PAGES, SOURCE_BYTES, UNITS};
use crate::{
    Error, Result, Statement,
    cms::{Algorithm, Policy},
};
use alloc::{format, vec, vec::Vec};

const CELL: usize = 40;
const LINE: &[u8] = b"0 -18 Td";
const WORD: &[u8] = b"0 -18 Td (";
const TOKEN: usize = 4098;

struct Layout {
    pdf: Vec<u8>,
    head: usize,
    cells: Vec<usize>,
}

fn layout(record: &[u8], pages: usize) -> Layout {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let count = 6 + 2 * pages;
    let mut xref = format!("xref\n0 {count}\n0000000000 65535 f \n");
    let mut obj = 0;
    let mut add = |pdf: &mut Vec<u8>, body: &[u8]| {
        obj += 1;
        xref += &format!("{:010} 00000 n \n", pdf.len());
        pdf.extend(format!("{obj} 0 obj\n").as_bytes());
        let pos = pdf.len();
        pdf.extend(body);
        pdf.extend(b"\nendobj\n");
        pos
    };
    add(
        &mut pdf,
        &[
            b"<< /Type /Catalog /Pages 5 0 R /AcroForm << /Fields [3 0 R] /SigFlags 3 >> /Record ("
                .as_slice(),
            record,
            b") >>",
        ]
        .concat(),
    );
    add(
        &mut pdf,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    add(&mut pdf,b"<< /Type /Annot /Subtype /Widget /Rect [0 0 0 0] /FT /Sig /T (Approval) /V 4 0 R /P 6 0 R >>");
    let range =
        b"<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 ";
    let pos = add(
        &mut pdf,
        &[
            range.as_slice(),
            &[0; 32],
            b"] /Contents <",
            &[0; 4096],
            b"> >>",
        ]
        .concat(),
    ) + range.len();
    let head = pos + 32 + b"] /Contents ".len();
    let kids = (0..pages)
        .map(|i| format!("{} 0 R", 6 + 2 * i))
        .collect::<Vec<_>>()
        .join(" ");
    add(
        &mut pdf,
        format!("<< /Type /Pages /Count {pages} /Kids [{kids}] >>").as_bytes(),
    );
    let mut cells = Vec::with_capacity(UNITS);
    for i in 0..pages {
        let annots = if i == 0 { " /Annots [3 0 R]" } else { "" };
        add(&mut pdf,format!("<< /Type /Page /Parent 5 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 2 0 R >> >> /Contents {} 0 R{annots} >>",7+2*i).as_bytes());
        let pairs = UNITS / 2;
        let n = 2 * (pairs * (i + 1) / pages - pairs * i / pages);
        let start = b"BT /F1 12 Tf 72 738 Td\n";
        let len = start.len() + n * CELL + 2;
        let prefix = format!("<< /Length {len} >>\nstream\n");
        let base = add(
            &mut pdf,
            &[
                prefix.as_bytes(),
                start,
                &vec![0; n * CELL],
                b"ET\nendstream",
            ]
            .concat(),
        ) + prefix.len()
            + start.len();
        cells.extend((0..n).map(|j| base + j * CELL));
    }
    let offset = pdf.len();
    pdf.extend(xref.as_bytes());
    pdf.extend(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF\n")
            .as_bytes(),
    );
    let tail = head + TOKEN;
    let ranges = format!("{head:010} {tail:010} {:010}", pdf.len() - tail);
    pdf[pos..pos + 32].copy_from_slice(ranges.as_bytes());
    Layout { pdf, head, cells }
}

pub(super) struct Form {
    pub seed: Bits,
    pub active: Bits,
    pub breaks: Bits,
    pub digests: Vec<Bits>,
}

fn operators() -> Vec<Vec<u8>> {
    (0..=25)
        .map(|n| {
            let mut op = match n {
                0 => vec![],
                25 => LINE.to_vec(),
                _ => [WORD, &vec![0; n], b") Tj"].concat(),
            };
            op.resize(CELL - 1, b' ');
            op.push(b'\n');
            op
        })
        .collect()
}

impl Grid {
    fn one_hot(&mut self, index: usize, n: usize) -> Bits {
        let mut bytes = vec![0; n.div_ceil(8)];
        bytes[index / 8] |= 1 << (index % 8);
        let mut bits = self.input(&bytes);
        bits.truncate(n);
        let mut seen = O;
        for &bit in &bits {
            let duplicate = self.and(seen, bit);
            self.zero(duplicate);
            seen = self.xor(seen, bit)
        }
        self.equal(&[seen], &[I]);
        bits
    }

    fn text_cell(&mut self, src: &[u8], ops: &[Vec<u8>], required: bool) -> (Bits, Bit, Bit, Bits) {
        let text = &src[WORD.len()..][..24];
        let index = if src.starts_with(WORD) {
            text.iter()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count()
        } else if src.starts_with(LINE) {
            25
        } else {
            0
        };
        let flags = self.one_hot(index, 26);
        if required {
            self.zero(flags[0]);
            self.zero(flags[25]);
        }
        let lengths = &flags[1..25];
        let mut op = self.constant_choice(&flags, ops);
        let mut word = self.input(text);
        let mut active = O;
        for (i, byte) in word.as_chunks_mut::<8>().0.iter_mut().enumerate().rev() {
            active = self.xor(active, lengths[i]);
            let allowed = self.allowed(byte);
            let bad = self.not(allowed);
            let fail = self.and(active, bad);
            self.zero(fail);
            for (dst, b) in op[8 * (WORD.len() + i)..].iter_mut().zip(byte) {
                *b = self.and(active, *b);
                *dst = self.xor(*dst, *b);
            }
        }
        let digest = self.word_digest(&word, lengths);
        (op, self.not(flags[0]), flags[25], digest)
    }

    fn signed_ranges(
        &mut self,
        source: &[Bit],
        layouts: &[Layout],
        pages: &[Bit],
        wide: bool,
    ) -> Bits {
        let head = layouts[0].head;
        let block = if wide { 128 } else { 64 };
        let pads: Vec<_> = layouts
            .iter()
            .map(|l| {
                let n = l.pdf.len() - TOKEN;
                let mut v = vec![0; n];
                v.extend(pad(n, wide));
                v
            })
            .collect();
        let mut m = self.constant_choice(pages, &pads);
        for (b, &src) in m.iter_mut().zip(
            source[..8 * head]
                .iter()
                .chain(&source[8 * (head + TOKEN)..]),
        ) {
            *b = self.xor(*b, src);
        }
        let mut ends = vec![O; m.len() / 8 / block];
        for (p, &flag) in pads.iter().zip(pages) {
            let j = p.len() / block - 1;
            ends[j] = self.xor(ends[j], flag);
        }
        self.padded(&m, wide, &ends)
    }

    pub(super) fn pages(&mut self, s: &Statement<'_>, tape: &[u8]) -> Result<Form> {
        let policy = Policy::parse(s.policy)?;
        let ed = policy.alg == Algorithm::Ed;
        let layouts: Vec<_> = (1..=CAPACITY_PAGES)
            .map(|p| layout(policy.record, p as usize))
            .collect();
        let actual = u32::from_be_bytes(tape[..4].try_into().map_err(|_| Error::Read)?) as usize;
        let idx = layouts
            .iter()
            .position(|l| l.pdf.len() == actual)
            .unwrap_or(0);
        let pages = self.one_hot(idx, layouts.len());
        let templates: Vec<_> = layouts
            .iter()
            .map(|l| [&(l.pdf.len() as u32).to_be_bytes()[..], &l.pdf].concat())
            .collect();
        let mut expected = self.constant_choice(&pages, &templates);
        expected.resize(8 * (4 + SOURCE_BYTES), O);
        let input = self.input(tape);
        let source = &tape[4..4 + SOURCE_BYTES];
        let digest = self.signed_ranges(&input[32..expected.len()], &layouts, &pages, ed);
        let pos = layouts[0].head + 1;
        let hex = self.cms(&policy, s.key_der, &decode_hex(&source[pos..]), &digest)?;
        expected[(pos + 4) * 8..][..hex.len()].copy_from_slice(&hex);

        let mut form = Form {
            seed: input[expected.len()..].to_vec(),
            active: vec![O; UNITS],
            breaks: vec![O; UNITS],
            digests: vec![vec![O; 256]; UNITS],
        };
        let ops = operators();
        let mut counts = [O; UNITS + 1];
        counts[0] = I;
        for (i, &offset) in layouts[idx].cells.iter().enumerate() {
            let (op, live, br, content) =
                self.text_cell(&source[offset..offset + CELL], &ops, i % 2 == 0);
            for (layout, &flag) in layouts.iter().zip(&pages) {
                let start = (4 + layout.cells[i]) * 8;
                for (dst, &bit) in expected[start..].iter_mut().zip(&op) {
                    let v = self.and(flag, bit);
                    *dst = self.xor(*dst, v);
                }
            }
            for j in (i / 2..=i).rev() {
                let at = self.and(counts[j], live);
                counts[j] = self.xor(counts[j], at);
                counts[j + 1] = self.xor(counts[j + 1], at);
                form.active[j] = self.xor(form.active[j], at);
                let new_break = self.and(at, br);
                form.breaks[j] = self.xor(form.breaks[j], new_break);
                for (dst, &bit) in form.digests[j].iter_mut().zip(&content) {
                    let v = self.and(at, bit);
                    *dst = self.xor(*dst, v);
                }
            }
        }
        self.equal(&input[..expected.len()], &expected);
        Ok(form)
    }
}
