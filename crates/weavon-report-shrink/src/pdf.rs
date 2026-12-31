use crate::{
    Codec, Inventory, Limit, Result, Tree, Unsafe,
    privacy::Audit,
    tree::{
        Output,
        Piece::{Page, Pair},
    },
    zlib::{decode_zlib, encode_zlib},
};
use alloc::{borrow::Cow, vec::Vec};
use weavon_base::{BoundedVec, Fuel};

mod file;
mod syntax;
use file::File;
pub(crate) use syntax::integer as parse_usize;
use syntax::{strings, trim, value};

const OPS: &str = "Tj|(w) Tj\n;TJ|[(w)] TJ\n;'|(w) '\n;\"|0 0 (w) \"\n;Td|0 0 Td\n;TD|0 0 TD\n;Tm|1 0 0 1 0 0 Tm\n;T*|T*\n;Tc|0 Tc\n;Tw|0 Tw\n;Tz|100 Tz\n;TL|12 TL\n;Tr|0 Tr\n;Ts|0 Ts\n;cm|1 0 0 1 0 0 cm\n;re|0 0 1 1 re\n;m|0 0 m\n;l|1 1 l\n;c|0 0 1 1 0 0 c\n;v|0 0 1 1 v\n;y|0 0 1 1 y\n;h|h\n;f|f\n;F|f\n;f*|f*\n;S|S\n;s|s\n;B|B\n;B*|B*\n;n|n\n;W|W\n;W*|W*\n;w|1 w\n;J|0 J\n;j|0 j\n;d|[] 0 d\n;M|1 M\n;rg|0 0 0 rg\n;RG|0 0 0 RG\n;g|0 g\n;G|0 G\n;k|0 0 0 0 k\n;K|0 0 0 0 K\n";

fn lookup_op(token: &[u8]) -> Option<&'static str> {
    for entry in OPS.split(';') {
        if let Some((k, v)) = entry.split_once('|')
            && k.as_bytes() == token
        {
            return Some(v);
        }
    }
    None
}

#[inline(never)]
pub(crate) fn build(
    source: &[u8],
    t: &mut Tree,
    inv: &mut Inventory,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    let file = File::open(source, inv, f, codec)?;
    file.inventory(inv, f, codec)?;
    for id in file.pages(f)?.iter() {
        let refs = file.contents(*id, f)?;
        let mut compressed = false;
        let mut decoded = Output::new(f);
        for &stream in refs.iter() {
            let (mut capped, cap_bytes, steps) = inv.decode_cap(decoded.fuel)?;
            let res = file.stream(stream, &mut capped, codec);
            inv.decode_commit(decoded.fuel, capped, cap_bytes, steps)?;
            let (flate, content) = res?;
            inv.decoded(&content, decoded.fuel)?;
            compressed |= flate;
            decoded.raw(&content);
            decoded.byte(b'\n');
        }
        let data = decoded.finish()?;
        let i = t.start(Page(compressed), false, f)?;
        strings(&data, f, &mut |s, f| inv.payload(s, f))?;
        operators(&mut data.as_slice(), None, t, f)?;
        t.end(i, f)?;
    }
    Ok(())
}

fn operators(s: &mut &[u8], close: Option<&[u8]>, t: &mut Tree, f: &mut Fuel) -> Result<()> {
    while !trim(s).is_empty() {
        let token = value(s, 0)?;
        f.step(token.len())?;
        if matches!(token[0], b'(' | b'<' | b'[' | b'/') {
            continue;
        }
        if token
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
        {
            continue;
        }
        if Some(token) == close {
            return Ok(());
        }
        if matches!(token, b"BT" | b"q" | b"BDC" | b"BMC") {
            let (left, right, end) = match token {
                b"BT" => ("BT\n/F1 12 Tf\n", "ET\n", "ET"),
                b"BDC" => ("/Span << /MCID 0 >> BDC\n", "EMC\n", "EMC"),
                b"BMC" => ("/Span BMC\n", "EMC\n", "EMC"),
                _ => ("q\n", "Q\n", "Q"),
            };
            let i = t.start(Pair(left, right), false, f)?;
            operators(s, Some(end.as_bytes()), t, f)?;
            t.end(i, f)?;
            continue;
        }
        if matches!(
            token,
            b"Tf" | b"Do" | b"gs" | b"CS" | b"cs" | b"sh" | b"MP" | b"DP"
        ) {
            continue;
        }
        let op = lookup_op(token).ok_or(Unsafe)?;
        t.leaf(op, f)?;
    }
    if close.is_some() { Err(Unsafe) } else { Ok(()) }
}

fn object(out: &mut Output<'_>, offsets: &mut BoundedVec<usize>) -> Result<()> {
    offsets.push(out.bytes.len(), out.fuel)?;
    out.uint(offsets.len());
    out.push(" 0 obj\n");
    Ok(())
}

#[inline(never)]
pub(crate) fn render(
    t: &Tree,
    bytes: &mut Vec<u8>,
    page: &mut Vec<u8>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let count = t.children(None).count();
    if count == 0 {
        return Err(Unsafe);
    }
    let mut out = Output::reuse(bytes, f);
    let mut offsets = BoundedVec::new();
    out.push("%PDF-1.4\n");
    object(&mut out, &mut offsets)?;
    out.push("<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    object(&mut out, &mut offsets)?;
    out.push("<< /Type /Pages /Count ");
    out.uint(count);
    out.push(" /Kids [");
    for i in 0..count {
        out.uint(3 + 2 * i);
        out.push(" 0 R ");
    }
    out.push("] >>\nendobj\n");
    for (n, i) in t.children(None).enumerate() {
        let Page(compressed) = t.piece(i) else {
            return Err(Unsafe);
        };
        let mut stream = Output::reuse(page, out.fuel);
        t.emit(Some(i), &mut stream)?;
        if stream.bytes.is_empty() {
            stream.push("q\nQ\n");
        }
        *page = stream.finish()?;
        let font = if page.windows(3).any(|s| s == b"/F1") {
            " /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>"
        } else {
            ""
        };
        let encoded;
        let (content, filter) = if compressed {
            encoded = encode_zlib(page, out.fuel, codec)?;
            (encoded.as_slice(), " /Filter /FlateDecode")
        } else {
            (page.as_slice(), "")
        };
        object(&mut out, &mut offsets)?;
        out.push("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources <<");
        out.push(font);
        out.push(" >> /Contents ");
        out.uint(4 + 2 * n);
        out.push(" 0 R >>\nendobj\n");
        object(&mut out, &mut offsets)?;
        out.push("<< /Length ");
        out.uint(content.len());
        out.push(filter);
        out.push(" >>\nstream\n");
        out.raw(content);
        out.push("\nendstream\nendobj\n");
    }
    let xref = out.bytes.len();
    let size = offsets.len() + 1;
    out.push("xref\n0 ");
    out.uint(size);
    out.push("\n0000000000 65535 f \n");
    for &pos in offsets.iter() {
        out.uint10(pos);
        out.push(" 00000 n \n");
    }
    out.push("trailer\n<< /Size ");
    out.uint(size);
    out.push(" /Root 1 0 R >>\nstartxref\n");
    out.uint(xref);
    out.push("\n%%EOF\n");
    out.finish()
}

#[inline(never)]
pub(crate) fn verify(
    bytes: &[u8],
    audit: &mut Audit<'_>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    let mut check = Inventory::new(bytes, crate::Format::Pdf, f)?;
    let file = File::open(bytes, &mut check, f, codec)?;
    let pages = file.pages(f)?;
    if file.len() != 3 + 2 * pages.len() {
        return Err(Unsafe);
    }
    for (n, &id) in pages.iter().enumerate() {
        let streams = file.contents(id, f)?;
        if id != 3 + 2 * n || streams.as_ref() != [id + 1] {
            return Err(Unsafe);
        }
        let (_, content) = file.stream(id + 1, f, codec)?;
        let text = core::str::from_utf8(&content).map_err(|_| Unsafe)?;
        audit.syntax(text)?;
        strings(&content, f, &mut |run, f| {
            audit.text(core::str::from_utf8(run).map_err(|_| Unsafe)?, f)
        })?;
        let mut parsed = Tree::new(crate::Format::Pdf);
        operators(&mut content.as_ref(), None, &mut parsed, f)?;
    }
    Ok(())
}
