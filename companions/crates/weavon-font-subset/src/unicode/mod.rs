use super::*;

fn code(row: &[u8]) -> u32 {
    u32::from_be_bytes([row[0], row[1], row[2], row[3]])
}
fn lookup<const N: usize>(data: &'static [u8], c: u32) -> Option<&'static [u8]> {
    let rows = data.as_chunks::<N>().0;
    let i = rows.binary_search_by_key(&c, |r| code(r)).ok()?;
    Some(&rows[i][4..])
}
pub(super) fn compatibility(c: char) -> bool {
    let rows = include_bytes!("compat.bin").as_chunks::<8>().0;
    let i = rows.partition_point(|r| code(r) <= c as u32);
    i > 0 && c as u32 <= code(&rows[i - 1][4..])
}

pub(super) fn source(c: char, requested: &Set<char>) -> Vec<char> {
    if let Some(row) = lookup::<20>(include_bytes!("presentation.bin"), c as u32) {
        let letters: Vec<_> = row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|r| code(r))
            .take_while(|&x| x != 0)
            .filter_map(char::from_u32)
            .collect();
        if letters.iter().all(|x| requested.contains(x)) {
            return letters;
        }
    }
    vec![c]
}

pub(super) fn closure(input: &Set<char>, m: &Meter) -> Result<Set<char>> {
    let mut all = Set::new();
    let mut pending = Vec::new();
    let mut insert = |c: u32, pending: &mut Vec<u32>| -> Result<()> {
        let c = char::from_u32(c).ok_or(Error::Invalid)?;
        if all.insert(c) {
            charge(m, 1, 64)?;
            pending.push(c as u32)
        }
        Ok(())
    };
    for &c in input {
        insert(c as u32, &mut pending)?;
    }
    while let Some(c) = pending.pop() {
        if let Some(row) = lookup::<8>(include_bytes!("mirror.bin"), c) {
            insert(code(row), &mut pending)?;
        }
        if let Some(row) = lookup::<12>(include_bytes!("decompose.bin"), c) {
            insert(code(row), &mut pending)?;
            let b = code(&row[4..]);
            if b != 0 {
                insert(b, &mut pending)?;
            }
        }
        match c {
            0x0e33 => {
                insert(0x0e4d, &mut pending)?;
                insert(0x0e32, &mut pending)?;
            }
            0x0eb3 => {
                insert(0x0ecd, &mut pending)?;
                insert(0x0eb2, &mut pending)?;
            }
            0x2011 => insert(0x2010, &mut pending)?,
            0xac00..=0xd7a3 => {
                let s = c - 0xac00;
                insert(0x1100 + s / 588, &mut pending)?;
                insert(0x1161 + s % 588 / 28, &mut pending)?;
                if s % 28 != 0 {
                    insert(0x11a7 + s % 28, &mut pending)?;
                    insert(c - s % 28, &mut pending)?;
                }
            }
            _ => {}
        }
    }
    let rows = include_bytes!("compose.bin").as_chunks::<12>().0;
    charge(m, rows.len(), 0)?;
    for row in rows {
        let has = |x| char::from_u32(x).is_some_and(|c| all.contains(&c));
        if has(code(&row[4..])) && has(code(&row[8..])) {
            charge(m, 1, 48)?;
            all.insert(char::from_u32(code(row)).ok_or(Error::Invalid)?);
        }
    }
    for l in 0x1100..=0x1112 {
        if !char::from_u32(l).is_some_and(|c| all.contains(&c)) {
            continue;
        }
        for v in 0x1161..=0x1175 {
            if !char::from_u32(v).is_some_and(|c| all.contains(&c)) {
                continue;
            }
            let base = 0xac00 + ((l - 0x1100) * 21 + v - 0x1161) * 28;
            for t in 0..28 {
                if t == 0 || char::from_u32(0x11a7 + t).is_some_and(|c| all.contains(&c)) {
                    charge(m, 1, 48)?;
                    all.insert(char::from_u32(base + t).ok_or(Error::Invalid)?);
                }
            }
        }
    }
    Ok(all)
}
