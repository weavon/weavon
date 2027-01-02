use super::*;
use alloc::format;
use core::fmt::Write;
fn append(b: &mut String, args: core::fmt::Arguments<'_>) -> Result<()> {
    b.write_fmt(args).map_err(|_| Error::Limit)
}
/// Encode two-byte CIDs as UTF-16BE strings.
pub fn to_unicode(map: &Map<u16, Vec<char>>, fuel: &mut Fuel) -> Result<String> {
    metered(fuel, |m| encode(map, m))
}
pub(super) fn encode(map: &Map<u16, Vec<char>>, m: &Meter) -> Result<String> {
    charge(m, map.len() + 1, 1024 + map.len() * 192)?;
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Weavon-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let mut singles = Vec::new();
    let mut ranges = Vec::new();
    let mut iter = map.iter().peekable();
    while let Some((&start, seq)) = iter.next() {
        charge(m, seq.len(), seq.len().checked_mul(32).ok_or(Error::Limit)?)?;
        if seq.is_empty() {
            return Err(Error::Invalid);
        }
        let mut end = start;
        let first = seq[0] as u32;
        if seq.len() == 1 && first <= 65535 {
            while let Some(&(&g, text)) = iter.peek() {
                let next = first + u32::from(g - start);
                if end.checked_add(1) != Some(g)
                    || g >> 8 != start >> 8
                    || next >> 8 != first >> 8
                    || text.len() != 1
                    || text[0] as u32 != next
                {
                    break;
                }
                end = g;
                iter.next();
            }
        }
        if end > start {
            ranges.push(format!("<{start:04X}> <{end:04X}> <{first:04X}>\n"))
        } else {
            let mut row = format!("<{start:04X}> <");
            for c in seq {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    append(&mut row, format_args!("{unit:04X}"))?
                }
            }
            row.push_str(">\n");
            singles.push(row)
        }
    }
    for (kind, rows) in [("bfchar", singles), ("bfrange", ranges)] {
        for chunk in rows.chunks(100) {
            append(&mut s, format_args!("{} begin{kind}\n", chunk.len()))?;
            for row in chunk {
                s.push_str(row)
            }
            append(&mut s, format_args!("end{kind}\n"))?
        }
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    Ok(s)
}
pub(super) fn properties(t: &Tables, metrics: &Metrics, m: &Meter) -> Result<(String, String)> {
    charge(m, metrics.len() + 1, metrics.len() * 80 + 512)?;
    let get = |tag: &Tag| t.get(tag).map(|b| Data(b, m)).ok_or(Error::Missing(*tag));
    let head = get(b"head")?;
    let h = get(b"hhea")?;
    let upm = head.i(18)?;
    let scale = |x: i32| (x * 1000 + upm / 2).div_euclid(upm);
    let widths: Vec<_> = metrics.iter().map(|p| scale(p.0.into())).collect();
    let mut w = String::from("/W [");
    let mut i = 0;
    while i < widths.len() {
        let a = i;
        i += 1;
        if widths.get(i) == Some(&widths[a]) {
            while widths.get(i) == Some(&widths[a]) {
                i += 1
            }
            append(&mut w, format_args!("{a} {} {} ", i - 1, widths[a]))?
        } else {
            while i < widths.len() && widths.get(i + 1) != Some(&widths[i]) {
                i += 1
            }
            append(&mut w, format_args!("{a} ["))?;
            for n in &widths[a..i] {
                append(&mut w, format_args!("{n} "))?
            }
            w.push_str("] ")
        }
    }
    w.push(']');
    let os = get(b"OS/2").ok();
    let cap = match os {
        Some(d) if d.u(0)? >= 2 => d.i(88)?,
        _ => h.i(4)?,
    };
    let angle = get(b"post")?.long(4)? as i32 as f64 / 65536.0;
    let weight = match os {
        Some(d) => d.n(4)?,
        _ => 400,
    };
    let descriptor = format!(
        "/FontBBox [{} {} {} {}] /Ascent {} /Descent {} /CapHeight {} /ItalicAngle {} /StemV {}",
        scale(head.i(36)?),
        scale(head.i(38)?),
        scale(head.i(40)?),
        scale(head.i(42)?),
        scale(h.i(4)?),
        scale(h.i(6)?),
        scale(cap),
        angle,
        50 + weight * weight / 4225
    );
    Ok((w, descriptor))
}
