use super::*;

#[derive(Clone, Copy)]
enum Format {
    Legacy,
    Apple,
    Extended(u16),
}

fn pairs(t: Data<'_>, map: &Gids, format: Format) -> Result<Vec<u8>> {
    let coverage = t.u(4)?;
    let (mut out, count, start) = match format {
        Format::Extended(version) => {
            if t.b(7)? != 0 || coverage & 0x2000 != 0 || (version >= 4 && t.long(8)? != 0) {
                return Err(Error::Unsupported(*b"kerx"));
            }
            (words(&[0, 0, coverage & 0xc000, 0]), t.w(12)?, 28)
        }
        Format::Apple if coverage & 0x20ff == 0 => (t.cut(0, 8)?.copy()?, t.n(8)?, 16),
        Format::Legacy if coverage >> 8 == 0 && t.u(0)? == 0 => (t.cut(0, 6)?.copy()?, t.n(6)?, 14),
        _ => return Err(Error::Unsupported(*b"kern")),
    };
    let head = out.len();
    out.resize(head + 8, 0);
    t.cut(start, count.checked_mul(6).ok_or(Error::Invalid)?)?;
    t.work(count, 6)?;
    for j in 0..count {
        let p = start + j * 6;
        if let (Some(&a), Some(&b)) = (map.get(&t.u(p)?), map.get(&t.u(p + 2)?)) {
            push(&mut out, a);
            push(&mut out, b);
            push(&mut out, t.u(p + 4)?);
        }
    }
    let n = (out.len() - head - 8) / 6;
    if n == 0 {
        return Ok(vec![]);
    }
    let len = out.len();
    if head == 8 {
        put32(&mut out, 0, len as u32)?
    } else {
        put(&mut out, 2, small(len)?)?
    }
    let power = n.ilog2();
    let range = 6usize << power;
    put(&mut out, head, small(n)?)?;
    put(&mut out, head + 2, range as u16)?;
    put(&mut out, head + 4, power as u16)?;
    put(&mut out, head + 6, (6 * n - range) as u16)?;
    Ok(out)
}

pub(super) fn write(
    tag: Tag,
    t: Data<'_>,
    map: &Gids,
    out: &mut Tables,
    dropped: &mut Dropped,
) -> Result<()> {
    let format = match (&tag, t.u(0)?) {
        (b"kerx", version @ 2..=4) => Format::Extended(version),
        (b"kern", 1) if t.u(2)? == 0 => Format::Apple,
        (b"kern", 0) => Format::Legacy,
        _ => return Err(Error::Unsupported(tag)),
    };
    let apple = !matches!(format, Format::Legacy);
    let (mut p, count) = if apple {
        (8, t.long(4)? as usize)
    } else {
        (4, t.n(2)?)
    };
    let header_len = match format {
        Format::Legacy => 6,
        Format::Apple => 8,
        Format::Extended(_) => 12,
    };
    let mut b = if apple {
        words(&[1, 0, 0, 0])
    } else {
        words(&[0, 0])
    };
    let mut kept = 0;
    for i in 0..count {
        t.work(1, 64)?;
        let len = if apple { t.w(p) } else { t.n(p + 2) };
        let n = match len {
            Ok(n) if n >= header_len => n,
            Err(e) if e != Error::Invalid => return Err(e),
            _ => {
                dropped.insert((tag, 0, small(i)?));
                break;
            }
        };
        match t.cut(p, n).and_then(|d| pairs(d, map, format)) {
            Ok(v) if !v.is_empty() => {
                b.extend(v);
                kept += 1;
            }
            Ok(_) => (),
            Err(Error::Invalid | Error::Unsupported(_)) => {
                dropped.insert((tag, 0, small(i)?));
            }
            Err(e) => return Err(e),
        }
        p += n;
    }
    if kept > 0 {
        if apple {
            put32(&mut b, 4, kept)?
        } else {
            put(&mut b, 2, kept as u16)?
        }
        out.insert(*b"kern", b);
    }
    Ok(())
}
