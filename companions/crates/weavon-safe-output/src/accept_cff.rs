use crate::cursor::{Cursor, Parse, ensure};
use weavon_base::Fuel;

fn dict_offset(c: &mut Cursor<'_>) -> Parse<usize> {
    let value = match c.byte()? {
        n @ 139..=246 => i32::from(n) - 139,
        n @ 247..=250 => 108 + 256 * (i32::from(n) - 247) + i32::from(c.byte()?),
        28 => i16::from_be_bytes(c.array()?).into(),
        29 => i32::from_be_bytes(c.array()?),
        _ => return Err(c.err()),
    };
    value.try_into().map_err(|_| c.err())
}

fn offset(c: &mut Cursor<'_>, width: usize) -> Parse<usize> {
    let bytes = c.take(width)?;
    Ok(bytes.iter().fold(0, |n, b| (n << 8) | usize::from(*b)))
}

fn index<'a>(c: &mut Cursor<'a>, v2: bool, count: u16) -> Parse<(Cursor<'a>, usize)> {
    if v2 {
        c.literal(&[0; 2])?;
    }
    c.literal(&count.to_be_bytes())?;
    let width = usize::from(c.byte()?);
    c.require((1..=4).contains(&width))?;
    let mut offsets = c.split((usize::from(count) + 1) * width)?;
    ensure(offset(&mut offsets, width)? == 1, offsets.pos())?;
    Ok((offsets, width))
}

fn single<'a>(c: &mut Cursor<'a>, v2: bool) -> Parse<Cursor<'a>> {
    let (mut offsets, width) = index(c, v2, 1)?;
    let len = offset(&mut offsets, width)?.checked_sub(1);
    c.split(len.ok_or(offsets.err())?)
}

fn charstring(c: &mut Cursor<'_>, v2: bool) -> Parse<()> {
    let mut args = 0usize;
    let mut moved = false;
    while !c.rest().is_empty() {
        let b = c.byte()?;
        if b >= 32 || b == 28 {
            c.take(match b {
                28 => 2,
                247..=254 => 1,
                255 => 4,
                _ => 0,
            })?;
            args += 1;
            c.require(args <= 48)?;
            continue;
        }
        c.require(match b {
            14 => !v2 && c.rest().is_empty() && args == 0,
            4 | 22 => args == 1,
            21 => args == 2,
            5 => moved && args >= 2 && args.is_multiple_of(2),
            6 | 7 => moved && args > 0,
            8 => moved && args >= 6 && args.is_multiple_of(6),
            24 => moved && args >= 8 && args.is_multiple_of(2),
            25 => moved && args >= 8 && args % 6 == 2,
            26 | 27 | 30 | 31 => moved && args >= 4 && args % 4 <= 1,
            _ => false,
        })?;
        if b == 14 {
            return Ok(());
        }
        moved = true;
        args = 0;
    }
    c.require(v2 && args == 0)
}

pub fn outline_set(c: &mut Cursor<'_>, v2: bool, count: u16, fuel: &mut Fuel) -> Parse<()> {
    let base = c.pos();
    let mut top = if v2 {
        c.literal(&[2, 0, 5])?;
        let len = c.be16()?;
        c.split(len.into())?
    } else {
        c.literal(&[1, 0, 4])?;
        let width = c.byte()?;
        c.require((1..=4).contains(&width))?;
        let name = single(c, false)?;
        c.require(!name.rest().is_empty() && name.rest().iter().all(u8::is_ascii_graphic))?;
        single(c, false)?
    };
    let start = dict_offset(&mut top)?;
    top.literal(&[17])?;
    c.literal(&[0; 4])?;
    if v2 {
        let fonts = dict_offset(&mut top)?;
        top.literal(&[12, 36])?;
        c.require(c.pos() - base == fonts)?;
        let mut font = single(c, true)?;
        font.literal(&[139])?;
        let private = dict_offset(&mut font)?;
        font.literal(&[18])?;
        c.require(font.rest().is_empty() && private == c.pos() - base)?;
    }
    top.require(top.rest().is_empty() && start == c.pos() - base)?;
    let (mut offsets, width) = index(c, v2, count)?;
    let mut previous = 1;
    for _ in 0..count {
        fuel.step(1)?;
        let end = offset(&mut offsets, width)?;
        let size = end.checked_sub(previous).ok_or(offsets.err())?;
        charstring(&mut c.split(size)?, v2)?;
        previous = end;
    }
    c.require(c.rest().is_empty())
}
