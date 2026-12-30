use super::*;

const ASCII: &str = "space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft parenright asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon semicolon less equal greater question at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z bracketleft backslash bracketright asciicircum underscore grave a b c d e f g h i j k l m n o p q r s t u v w x y z braceleft bar braceright asciitilde";

pub(crate) fn names(enc: &[u8]) -> Result<BTreeMap<u16, Vec<u8>>> {
    let mut map = BTreeMap::new();
    let (base, diff) = if enc.starts_with(b"<<") {
        (
            get(enc, b"/BaseEncoding")?.unwrap_or(b"/StandardEncoding".as_slice()),
            get(enc, b"/Differences")?,
        )
    } else {
        (enc, None)
    };
    if matches!(
        base,
        b"/WinAnsiEncoding" | b"/StandardEncoding" | b"/Builtin" | b"/MacRomanEncoding"
    ) {
        for (i, s) in ASCII.split_ascii_whitespace().enumerate() {
            let name = match (base, i + 32) {
                (b"/StandardEncoding" | b"/Builtin", 39) => "quoteright",
                (b"/StandardEncoding" | b"/Builtin", 96) => "quoteleft",
                _ => s,
            };
            map.insert(i as u16 + 32, format!("/{name}").into_bytes());
        }
    }
    if let Some(d) = diff {
        let mut t = Tokens(d);
        check(t.pop()? == b"[")?;
        let mut next = 256;
        let mut replaced = [false; 256];
        loop {
            let v = t.pop()?;
            if v == b"]" {
                break;
            }
            if v.starts_with(b"/") {
                check(next < 256 && !replaced[next] && v.len() <= 128)?;
                replaced[next] = true;
                map.insert(next as u16, crate::pdf::name(v)?.into_owned());
                next += 1;
            } else {
                next = std::str::from_utf8(v)
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .ok_or(Invalid)?;
            }
        }
    }
    Ok(map)
}

pub(super) fn text(enc: &[u8]) -> Result<BTreeMap<u16, String>> {
    let mut map = BTreeMap::new();
    let base = if enc.starts_with(b"<<") {
        get(enc, b"/BaseEncoding")?.unwrap_or(b"/StandardEncoding")
    } else {
        enc
    };
    if base == b"/MacRomanEncoding" {
        for (i,c) in "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ".chars().enumerate(){
            map.insert(128+i as u16,c.to_string());
        }
    }
    if base == b"/WinAnsiEncoding" {
        for code in 160..=255u8 {
            map.insert(u16::from(code), char::from(code).to_string());
        }
        for (i, c) in "€•‚ƒ„…†‡ˆ‰Š‹Œ•Ž••‘’“”•–—˜™š›œ•žŸ".chars().enumerate()
        {
            map.insert(128 + i as u16, c.to_string());
        }
    }
    for (code, name) in names(enc)? {
        map.remove(&code);
        let n = std::str::from_utf8(&name[1..]).map_err(|_| Invalid)?;
        let c = match n {
            "quoteright" => '’',
            "quoteleft" => '‘',
            "fi" => 'ﬁ',
            "fl" => 'ﬂ',
            "Euro" => '€',
            "bullet" => '•',
            "emdash" => '—',
            "endash" => '–',
            _ if n.starts_with("uni") && n.len() == 7 => {
                let Some(c) = u32::from_str_radix(&n[3..], 16)
                    .ok()
                    .and_then(char::from_u32)
                else {
                    continue;
                };
                c
            }
            _ => {
                let Some(i) = ASCII.split_ascii_whitespace().position(|x| x == n) else {
                    continue;
                };
                char::from(i as u8 + 32)
            }
        };
        map.insert(code, c.to_string());
    }
    Ok(map)
}

pub(super) fn sid(name: &[u8]) -> Option<u16> {
    match name {
        b"/quoteright" => Some(8),
        b"/quoteleft" => Some(65),
        b"/quotesingle" => Some(104),
        b"/grave" => Some(124),
        b"/fi" => Some(109),
        b"/fl" => Some(110),
        _ => ASCII
            .split_ascii_whitespace()
            .position(|s| Some(s.as_bytes()) == name.get(1..))
            .map(|i| i as u16 + 1),
    }
}

pub(super) fn simple_ids(data: &[u8], enc: &[u8], f: &mut Fuel) -> Result<BTreeMap<u16, u16>> {
    let table = table(data, b"cmap").map_err(|_| Unsupported)?;
    let mut maps = Vec::new();
    let count = usize::from(u16_at(table, 2)?);
    if count > 128 {
        return Err(Limit);
    }
    for i in 0..count {
        let off = 4 + i * 8;
        let platform = u16_at(table, off)?;
        let encoding = u16_at(table, off + 2)?;
        let start = u32_at(table, off + 4)?;
        let sub = table.get(start..).ok_or(Invalid)?;
        let format = u16_at(sub, 0)?;
        if matches!(format, 0 | 4 | 6 | 12) {
            let rank = match (platform, encoding) {
                (3, 0) if enc == b"/Builtin" => 0,
                (3, 10) | (0, _) => 1,
                (3, 1) => 2,
                (1, 0) => 3,
                _ => continue,
            };
            maps.push((rank, sub));
        }
    }
    maps.sort_by_key(|x| x.0);
    let mut ids = BTreeMap::new();
    let unicode = text(enc)?;
    for code in 0..=255u16 {
        for &(rank, sub) in &maps {
            let id = if rank == 0 {
                let mut gid = 0;
                for base in [0, 0xf000, 0xf100, 0xf200] {
                    gid = lookup(sub, base + code, f)?;
                    if gid != 0 {
                        break;
                    }
                }
                gid
            } else if rank == 3 && matches!(enc, b"/MacRomanEncoding" | b"/Builtin") {
                lookup(sub, code, f)?
            } else if let Some(c) = unicode.get(&code).and_then(|s| s.chars().next()) {
                if rank == 3 && !c.is_ascii() {
                    continue;
                }
                lookup(sub, c as u16, f)?
            } else {
                continue;
            };
            if id != 0 {
                ids.insert(code, id);
                break;
            }
        }
    }
    Ok(ids)
}

fn lookup(t: &[u8], code: u16, f: &mut Fuel) -> Result<u16> {
    f.step(32)?;
    match u16_at(t, 0)? {
        0 => Ok(t.get(6 + usize::from(code)).copied().map_or(0, u16::from)),
        6 => {
            let start = u16_at(t, 6)?;
            let n = u16_at(t, 8)?;
            if code >= start && code - start < n {
                u16_at(t, 10 + 2 * usize::from(code - start))
            } else {
                Ok(0)
            }
        }
        4 => {
            let count = usize::from(u16_at(t, 6)?) / 2;
            let mut lo = 0;
            let mut hi = count;
            while lo < hi {
                let mid = (lo + hi) / 2;
                if u16_at(t, 14 + 2 * mid)? < code {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            if lo == count {
                return Ok(0);
            }
            let start = 16 + count * 2 + 2 * lo;
            let low = u16_at(t, start)?;
            if code < low {
                return Ok(0);
            }
            let delta = u16_at(t, start + count * 2)?;
            let offset = start + count * 4;
            let range = usize::from(u16_at(t, offset)?);
            if range == 0 {
                return Ok(code.wrapping_add(delta));
            }
            let id = u16_at(t, offset + range + 2 * usize::from(code - low))?;
            Ok(if id == 0 { 0 } else { id.wrapping_add(delta) })
        }
        12 => {
            let mut lo = 0;
            let mut hi = u32_at(t, 12)?;
            check(hi <= t.len() / 12)?;
            let code = usize::from(code);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let pos = 16 + 12 * mid;
                let start = u32_at(t, pos)?;
                if code < start {
                    hi = mid
                } else if code > u32_at(t, pos + 4)? {
                    lo = mid + 1
                } else {
                    return (u32_at(t, pos + 8)? + code - start)
                        .try_into()
                        .map_err(|_| Invalid);
                }
            }
            Ok(0)
        }
        _ => Err(Unsupported),
    }
}
