use super::{syntax::*, *};

enum Slot {
    Missing,
    Free,
    Direct(usize, usize),
    Packed(usize, usize),
    Loaded(Vec<u8>),
}

pub(super) struct File<'a> {
    data: &'a [u8],
    slots: BoundedVec<Slot>,
    root: usize,
}

struct Object<'a> {
    body: &'a [u8],
    stream: Option<&'a [u8]>,
}

fn object_at<'a>(
    mut s: &'a [u8],
    expected: Option<(usize, usize)>,
    file: Option<&File<'_>>,
    f: &mut Fuel,
) -> Result<Object<'a>> {
    let id = (number(&mut s)?, number(&mut s)?);
    if expected.is_some_and(|key| key != id) || token(&mut s)? != b"obj" {
        return Err(Unsafe);
    }
    let body = value(&mut s, 0)?;
    f.step(body.len())?;
    let mut end = token(&mut s)?;
    let mut stream = None;
    if end == b"stream" {
        let mut len = field(body, b"/Length").ok_or(Unsafe)?;
        let n = if let Ok(n) = integer(len) {
            n
        } else {
            let id = reference(&mut len)?;
            integer(file.ok_or(Unsafe)?.scalar(id, f)?)?
        };
        let data = s
            .strip_prefix(b"\r\n")
            .or_else(|| s.strip_prefix(b"\n"))
            .ok_or(Unsafe)?;
        stream = Some(data.get(..n).ok_or(Unsafe)?);
        s = &data[n..];
        if token(&mut s)? != b"endstream" {
            return Err(Unsafe);
        }
        end = token(&mut s)?;
    }
    if end != b"endobj" {
        return Err(Unsafe);
    }
    Ok(Object { body, stream })
}

impl<'a> Object<'a> {
    fn decode(&self, f: &mut Fuel, codec: &mut dyn Codec) -> Result<(bool, Cow<'a, [u8]>)> {
        let raw = self.stream.ok_or(Unsafe)?;
        f.step(raw.len())?;
        let Some(mut filter) = field(self.body, b"/Filter") else {
            return Ok((false, Cow::Borrowed(raw)));
        };
        if filter.starts_with(b"[") {
            filter = array(filter)?.trim_ascii();
        }
        if filter != b"/FlateDecode" {
            return Err(Unsafe);
        }
        let mut bytes = decode_zlib(raw, f, codec)?;
        if let Some(params) = field(self.body, b"/DecodeParms") {
            let dict = if params.starts_with(b"[") {
                array(params)?.trim_ascii()
            } else {
                params
            };
            let predictor = field(dict, b"/Predictor")
                .map(integer)
                .transpose()?
                .unwrap_or(1);
            if predictor != 1 {
                let columns = field(dict, b"/Columns")
                    .map(integer)
                    .transpose()?
                    .unwrap_or(1);
                if !(10..=15).contains(&predictor)
                    || columns == 0
                    || columns >= bytes.len()
                    || bytes.len() % (columns + 1) != 0
                {
                    return Err(Unsafe);
                }
                let mut out = 0;
                for i in (0..bytes.len()).step_by(columns + 1) {
                    let method = bytes[i];
                    for j in 0..columns {
                        let left = if j > 0 { bytes[out - 1] } else { 0 };
                        let up = if i > 0 { bytes[out - columns] } else { 0 };
                        let delta = match method {
                            0 => 0,
                            1 => left,
                            2 => up,
                            3 => ((left as u16 + up as u16) / 2) as u8,
                            4 => {
                                let diag = if j > 0 && i > 0 {
                                    bytes[out - columns - 1]
                                } else {
                                    0
                                };
                                let p = left as i16 + up as i16 - diag as i16;
                                let pa = (p - left as i16).abs();
                                let pb = (p - up as i16).abs();
                                let pc = (p - diag as i16).abs();
                                if pa <= pb && pa <= pc {
                                    left
                                } else if pb <= pc {
                                    up
                                } else {
                                    diag
                                }
                            }
                            _ => return Err(Unsafe),
                        };
                        bytes[out] = bytes[i + j + 1].wrapping_add(delta);
                        out += 1;
                    }
                }
                bytes.truncate(out);
            }
        }
        Ok((true, Cow::Owned(bytes)))
    }
}

fn decode_capped<'a>(
    obj: &Object<'a>,
    inv: &Inventory,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<(bool, Cow<'a, [u8]>)> {
    let (mut capped, cap_bytes, steps) = inv.decode_cap(f)?;
    let res = obj.decode(&mut capped, codec);
    inv.decode_commit(f, capped, cap_bytes, steps)?;
    res
}

fn big_endian(s: &mut &[u8], n: usize) -> Result<usize> {
    let bytes = s.get(..n).ok_or(Unsafe)?;
    *s = &s[n..];
    let mut v = 0usize;
    for &b in bytes {
        v = v
            .checked_mul(256)
            .and_then(|v| v.checked_add(b as usize))
            .ok_or(Unsafe)?;
    }
    Ok(v)
}

impl<'a> File<'a> {
    pub(super) fn open(
        data: &'a [u8],
        inv: &mut Inventory,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<Self> {
        f.step(data.len())?;
        if !data.starts_with(b"%PDF-") {
            return Err(Unsafe);
        }
        let end = data.trim_ascii_end().strip_suffix(b"%%EOF").ok_or(Unsafe)?;
        let i = end
            .windows(9)
            .rposition(|b| b == b"startxref")
            .ok_or(Unsafe)?;
        let mut tail = &end[i + 9..];
        let mut offset = number(&mut tail)?;
        if !trim(tail).is_empty() || offset >= i {
            return Err(Unsafe);
        }
        let mut file = Self {
            data,
            slots: BoundedVec::new(),
            root: 0,
        };
        let mut max_size = 0;
        loop {
            f.step(1)?;
            let mut section = data.get(offset..).ok_or(Unsafe)?;
            let trailer = if let Some(s) = section.strip_prefix(b"xref") {
                section = s;
                while !trim(section).starts_with(b"trailer") {
                    let start = number(&mut section)?;
                    let count = number(&mut section)?;
                    for id in start..start.checked_add(count).ok_or(Unsafe)? {
                        let pos = number(&mut section)?;
                        let generation = number(&mut section)?;
                        let entry = match token(&mut section)? {
                            b"n" if pos < data.len() => Slot::Direct(pos, generation),
                            b"f" => Slot::Free,
                            _ => return Err(Unsafe),
                        };
                        file.record(id, entry, f)?;
                    }
                }
                if token(&mut section)? != b"trailer" {
                    return Err(Unsafe);
                }
                let dict = value(&mut section, 0)?;
                if let Some(extra) = field(dict, b"/XRefStm") {
                    file.xref_stream(integer(extra)?, inv, f, codec)?;
                }
                dict
            } else {
                file.xref_stream(offset, inv, f, codec)?
            };
            if field(trailer, b"/Encrypt").is_some() {
                return Err(Unsafe);
            }
            let size = integer(field(trailer, b"/Size").ok_or(Unsafe)?)?;
            if max_size == 0 {
                max_size = size;
            }
            if size > max_size || file.slots.len() > max_size {
                return Err(Unsafe);
            }
            if file.root == 0
                && let Some(mut root) = field(trailer, b"/Root")
            {
                file.root = reference(&mut root)?;
            }
            let Some(prev) = field(trailer, b"/Prev") else {
                break;
            };
            let prev = integer(prev)?;
            if prev >= offset {
                return Err(Unsafe);
            }
            offset = prev;
        }
        for id in 0..file.slots.len() {
            if let Slot::Packed(stream, _) = file.slots[id] {
                file.load_packed(stream, inv, f, codec)?;
                if !matches!(file.slots[id], Slot::Loaded(_)) {
                    return Err(Unsafe);
                }
            }
        }
        Ok(file)
    }

    fn record(&mut self, id: usize, slot: Slot, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        if id > crate::MAX_DECODED / core::mem::size_of::<Slot>() {
            return Err(Limit);
        }
        while self.slots.len() <= id {
            self.slots.push(Slot::Missing, f)?;
        }
        if matches!(self.slots[id], Slot::Missing) {
            self.slots[id] = slot;
        }
        Ok(())
    }

    fn xref_stream(
        &mut self,
        offset: usize,
        inv: &mut Inventory,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<&'a [u8]> {
        let obj = object_at(self.data.get(offset..).ok_or(Unsafe)?, None, None, f)?;
        let dict = obj.body;
        if field(dict, b"/Type") != Some(b"/XRef") || field(dict, b"/Encrypt").is_some() {
            return Err(Unsafe);
        }
        let mut widths = array(field(dict, b"/W").ok_or(Unsafe)?)?;
        let [a, b, c] = [
            number(&mut widths)?,
            number(&mut widths)?,
            number(&mut widths)?,
        ];
        if !trim(widths).is_empty() || a.max(b).max(c) > 8 || a + b + c == 0 {
            return Err(Unsafe);
        }
        let size = integer(field(dict, b"/Size").ok_or(Unsafe)?)?;
        let mut index = field(dict, b"/Index").map(array).transpose()?;
        let (_, decoded) = decode_capped(&obj, inv, f, codec)?;
        inv.decoded(&decoded, f)?;
        let mut rows = decoded.as_ref();
        loop {
            let (start, count) = match &mut index {
                Some(s) => (number(s)?, number(s)?),
                None => (0, size),
            };
            let stop = start
                .checked_add(count)
                .filter(|&end| end <= size)
                .ok_or(Unsafe)?;
            for id in start..stop {
                let kind = if a == 0 { 1 } else { big_endian(&mut rows, a)? };
                let pos = big_endian(&mut rows, b)?;
                let generation = big_endian(&mut rows, c)?;
                let slot = match kind {
                    0 => Slot::Free,
                    1 if pos < self.data.len() => Slot::Direct(pos, generation),
                    2 => Slot::Packed(pos, generation),
                    _ => return Err(Unsafe),
                };
                self.record(id, slot, f)?;
            }
            if index.is_none_or(|s| trim(s).is_empty()) {
                break;
            }
        }
        if !rows.is_empty() {
            return Err(Unsafe);
        }
        Ok(dict)
    }

    fn load_packed(
        &mut self,
        stream: usize,
        inv: &mut Inventory,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<()> {
        let Some(&Slot::Direct(offset, generation)) = self.slots.get(stream) else {
            return Err(Unsafe);
        };
        let obj = object_at(
            &self.data[offset..],
            Some((stream, generation)),
            Some(self),
            f,
        )?;
        if field(obj.body, b"/Type") != Some(b"/ObjStm") {
            return Err(Unsafe);
        }
        let count = integer(field(obj.body, b"/N").ok_or(Unsafe)?)?;
        let first = integer(field(obj.body, b"/First").ok_or(Unsafe)?)?;
        let (_, decoded) = decode_capped(&obj, inv, f, codec)?;
        inv.decoded(&decoded, f)?;
        let mut table = decoded.get(..first).ok_or(Unsafe)?;
        let mut locations: BoundedVec<usize> = BoundedVec::new();
        for _ in 0..count {
            let id = number(&mut table)?;
            let start = first.checked_add(number(&mut table)?).ok_or(Unsafe)?;
            locations.push(id, f)?;
            locations.push(start, f)?;
        }
        locations.push(0, f)?;
        locations.push(decoded.len(), f)?;
        for i in 0..count {
            let (id, start, end) = (locations[i * 2], locations[i * 2 + 1], locations[i * 2 + 3]);
            let body = decoded.get(start..end).ok_or(Unsafe)?;
            if matches!(self.slots.get(id), Some(&Slot::Packed(owner, index)) if owner == stream && index == i)
            {
                let mut s = body;
                let raw = value(&mut s, 0)?;
                if !trim(s).is_empty() {
                    return Err(Unsafe);
                }
                f.reserve(raw.len())?;
                self.slots[id] = Slot::Loaded(raw.to_vec());
            }
        }
        Ok(())
    }

    fn scalar(&self, id: usize, f: &mut Fuel) -> Result<&[u8]> {
        match self.slots.get(id) {
            Some(Slot::Loaded(raw)) => Ok(raw),
            Some(&Slot::Direct(offset, generation)) => {
                let obj = object_at(&self.data[offset..], Some((id, generation)), None, f)?;
                if obj.stream.is_some() {
                    return Err(Unsafe);
                }
                Ok(obj.body)
            }
            _ => Err(Unsafe),
        }
    }

    fn object(&self, id: usize, f: &mut Fuel) -> Result<Object<'_>> {
        match self.slots.get(id) {
            Some(&Slot::Direct(offset, generation)) => {
                object_at(&self.data[offset..], Some((id, generation)), Some(self), f)
            }
            Some(Slot::Loaded(raw)) => Ok(Object {
                body: raw,
                stream: None,
            }),
            _ => Err(Unsafe),
        }
    }

    pub(super) fn inventory(
        &self,
        inv: &mut Inventory,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<()> {
        for (id, slot) in self.slots.iter().enumerate() {
            if matches!(slot, Slot::Free | Slot::Missing) {
                continue;
            }
            let object = self.object(id, f)?;
            strings(object.body, f, &mut |s, f| inv.payload(s, f))?;
            if field(object.body, b"/Type") == Some(b"/Metadata")
                || field(object.body, b"/Subtype") == Some(b"/XML")
            {
                let (_, data) = decode_capped(&object, inv, f, codec)?;
                inv.decoded(&data, f)?;
                inv.payload(&data, f)?;
            }
        }
        Ok(())
    }

    pub(super) fn pages(&self, f: &mut Fuel) -> Result<BoundedVec<usize>> {
        let root = self.object(self.root, f)?;
        let pages = reference(&mut field(root.body, b"/Pages").ok_or(Unsafe)?)?;
        let mut result = BoundedVec::new();
        let mut seen = weavon_base::alloc_zeroed_bounded(self.slots.len(), f)?;
        self.walk(pages, &mut result, &mut seen, f)?;
        if result.is_empty() {
            return Err(Unsafe);
        }
        Ok(result)
    }

    fn walk(
        &self,
        id: usize,
        pages: &mut BoundedVec<usize>,
        seen: &mut [u8],
        f: &mut Fuel,
    ) -> Result<()> {
        if f.depth() >= 64 {
            return Err(Limit);
        }
        f.enter()?;
        let result = (|| {
            let flag = seen.get_mut(id).ok_or(Unsafe)?;
            if *flag != 0 {
                return Err(Unsafe);
            }
            *flag = 1;
            let obj = self.object(id, f)?;
            match field(obj.body, b"/Type").ok_or(Unsafe)? {
                b"/Pages" => {
                    let mut kids = array(field(obj.body, b"/Kids").ok_or(Unsafe)?)?;
                    while !trim(kids).is_empty() {
                        self.walk(reference(&mut kids)?, pages, seen, f)?;
                    }
                }
                b"/Page" => pages.push(id, f)?,
                _ => return Err(Unsafe),
            }
            Ok(())
        })();
        f.leave()?;
        result
    }

    pub(super) fn contents(&self, id: usize, f: &mut Fuel) -> Result<BoundedVec<usize>> {
        let obj = self.object(id, f)?;
        let mut refs = BoundedVec::new();
        if let Some(mut s) = field(obj.body, b"/Contents") {
            if s.starts_with(b"[") {
                let mut list = array(s)?;
                while !trim(list).is_empty() {
                    refs.push(reference(&mut list)?, f)?;
                }
            } else {
                refs.push(reference(&mut s)?, f)?;
            }
        }
        Ok(refs)
    }

    pub(super) fn stream(
        &self,
        id: usize,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<(bool, Cow<'_, [u8]>)> {
        self.object(id, f)?.decode(f, codec)
    }

    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }
}
