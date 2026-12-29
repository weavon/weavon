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
use core::fmt::Write;
use weavon_base::{BoundedVec, Fuel};

mod file;
mod syntax;
use file::File;
use syntax::{strings, trim, value};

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
            let (flate, content) = inv.decode(decoded.fuel, |f| file.stream(stream, f, codec))?;
            inv.decoded(&content, decoded.fuel)?;
            compressed |= flate;
            decoded.raw(&content)?;
            decoded.raw(b"\n")?;
        }
        let data = decoded.finish();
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
            .all(|b| b.is_ascii_digit() || b"+-.".contains(b))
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
        let op = match token {
            b"Tf" | b"Do" | b"gs" | b"CS" | b"cs" | b"sh" | b"MP" | b"DP" => continue,
            b"Tj" => "(w) Tj\n",
            b"TJ" => "[(w)] TJ\n",
            b"'" => "(w) '\n",
            b"\"" => "0 0 (w) \"\n",
            b"Td" => "0 0 Td\n",
            b"TD" => "0 0 TD\n",
            b"Tm" => "1 0 0 1 0 0 Tm\n",
            b"T*" => "T*\n",
            b"Tc" => "0 Tc\n",
            b"Tw" => "0 Tw\n",
            b"Tz" => "100 Tz\n",
            b"TL" => "12 TL\n",
            b"Tr" => "0 Tr\n",
            b"Ts" => "0 Ts\n",
            b"cm" => "1 0 0 1 0 0 cm\n",
            b"re" => "0 0 1 1 re\n",
            b"m" => "0 0 m\n",
            b"l" => "1 1 l\n",
            b"c" => "0 0 1 1 0 0 c\n",
            b"v" => "0 0 1 1 v\n",
            b"y" => "0 0 1 1 y\n",
            b"h" => "h\n",
            b"f" | b"F" => "f\n",
            b"f*" => "f*\n",
            b"S" => "S\n",
            b"s" => "s\n",
            b"B" => "B\n",
            b"B*" => "B*\n",
            b"n" => "n\n",
            b"W" => "W\n",
            b"W*" => "W*\n",
            b"w" => "1 w\n",
            b"J" => "0 J\n",
            b"j" => "0 j\n",
            b"d" => "[] 0 d\n",
            b"M" => "1 M\n",
            b"rg" => "0 0 0 rg\n",
            b"RG" => "0 0 0 RG\n",
            b"g" => "0 g\n",
            b"G" => "0 G\n",
            b"k" => "0 0 0 0 k\n",
            b"K" => "0 0 0 0 K\n",
            _ => return Err(Unsafe),
        };
        t.leaf(op, f)?;
    }
    if close.is_some() { Err(Unsafe) } else { Ok(()) }
}

fn object(out: &mut Output<'_>, offsets: &mut BoundedVec<usize>) -> Result<()> {
    offsets.push(out.bytes.len(), out.fuel)?;
    writeln!(out, "{} 0 obj", offsets.len())?;
    Ok(())
}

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
    out.write_str("%PDF-1.4\n")?;
    object(&mut out, &mut offsets)?;
    out.write_str("<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")?;
    object(&mut out, &mut offsets)?;
    write!(out, "<< /Type /Pages /Count {count} /Kids [")?;
    for i in 0..count {
        write!(out, "{} 0 R ", 3 + 2 * i)?;
    }
    out.write_str("] >>\nendobj\n")?;
    for (n, i) in t.children(None).enumerate() {
        let Page(compressed) = t.piece(i) else {
            return Err(Unsafe);
        };
        let mut stream = Output::reuse(page, out.fuel);
        t.emit(Some(i), &mut stream)?;
        if stream.bytes.is_empty() {
            stream.write_str("q\nQ\n")?;
        }
        *page = stream.finish();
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
        writeln!(
            out,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources <<{font} >> /Contents {} 0 R >>\nendobj",
            4 + 2 * n
        )?;
        object(&mut out, &mut offsets)?;
        writeln!(out, "<< /Length {}{filter} >>\nstream", content.len())?;
        out.raw(content)?;
        out.write_str("\nendstream\nendobj\n")?;
    }
    let xref = out.bytes.len();
    let size = offsets.len() + 1;
    writeln!(out, "xref\n0 {size}\n0000000000 65535 f ")?;
    for pos in offsets.iter() {
        writeln!(out, "{pos:010} 00000 n ")?;
    }
    writeln!(
        out,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )?;
    Ok(out.finish())
}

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
