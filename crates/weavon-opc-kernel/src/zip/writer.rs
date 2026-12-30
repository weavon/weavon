use super::*;
use crate::session::Packed;

fn narrow(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The output so far. Each write moves the position.
struct Output<'w, 'e> {
    emit: &'w mut Emit<'e>,
    at: u64,
}
impl Output<'_, '_> {
    fn put(&mut self, chunk: &[u8], fuel: &mut Fuel) -> Result<()> {
        let end = self.at.checked_add(chunk.len() as u64);
        self.at = end.ok_or(BudgetError::Overflow)?;
        (self.emit)(chunk, fuel)
    }
}

/// The ZIP64 extra field for the values that do not fit in 32 bits.
struct Extra {
    bytes: [u8; 28],
    len: usize,
}
impl Extra {
    /// A local header has both sizes when one of them needs the field.
    fn local(sizes: [u64; 2]) -> Self {
        let is_wide = sizes.iter().any(|&n| narrow(n) == u32::MAX);
        Self::new(if is_wide { &sizes } else { &[] })
    }
    fn central(values: [u64; 3]) -> Self {
        let mut wide = [0; 3];
        let mut count = 0;
        for value in values.into_iter().filter(|&n| narrow(n) == u32::MAX) {
            wide[count] = value;
            count += 1;
        }
        Self::new(&wide[..count])
    }
    fn new(values: &[u64]) -> Self {
        let mut bytes = [0; 28];
        if values.is_empty() {
            return Self { bytes, len: 0 };
        }
        bytes[0] = 1;
        bytes[2] = (values.len() * 8) as u8;
        for (dst, value) in bytes[4..].as_chunks_mut::<8>().0.iter_mut().zip(values) {
            *dst = value.to_le_bytes();
        }
        let len = 4 + values.len() * 8;
        Self { bytes, len }
    }
    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// An entry of the new archive.
pub(crate) enum Item<'i> {
    /// The bytes of an entry of a source archive.
    Copy(Member<'i>),
    /// Content to compress.
    Encode { name: &'i str, data: &'i [u8] },
}

/// What the directory needs to know about a written entry.
struct Placed {
    offset: u64,
    packed: u64,
    crc: u32,
    method: u16,
}

/// The fields that a local header and a central header share, from the version
/// needed to the length of the name.
fn shared_fields(placed: &Placed, name: &str, length: u64, wide: bool) -> [u8; 24] {
    let mut h = [0; 24];
    h[0] = if wide { ZIP64_VERSION as u8 } else { 20 };
    h[2..4].copy_from_slice(&UTF8_NAME.to_le_bytes());
    h[4..6].copy_from_slice(&placed.method.to_le_bytes());
    h[6..10].copy_from_slice(&UNSET_TIME);
    h[10..14].copy_from_slice(&placed.crc.to_le_bytes());
    h[14..18].copy_from_slice(&narrow(placed.packed).to_le_bytes());
    h[18..22].copy_from_slice(&narrow(length).to_le_bytes());
    h[22..24].copy_from_slice(&(name.len() as u16).to_le_bytes());
    h
}

fn encode(
    name: &str,
    data: &[u8],
    out: &mut Output<'_, '_>,
    s: &mut Session<'_>,
) -> Result<Placed> {
    s.checkpoint(data.len())?;
    let packed = s.pack(data)?;
    let length = data.len() as u64;
    let placed = Placed {
        offset: out.at,
        packed: match packed {
            Packed::Stored => length,
            Packed::Deflated(len) => len as u64,
        },
        crc: s.crc32(data),
        method: match packed {
            Packed::Stored => 0,
            Packed::Deflated(_) => DEFLATED,
        },
    };
    let extra = Extra::local([length, placed.packed]);
    let mut fields = shared_fields(&placed, name, length, extra.len != 0);
    if extra.len != 0 {
        fields[14..22].fill(0xFF);
    }
    let fuel = &mut s.fuel;
    out.put(b"PK\x03\x04", fuel)?;
    out.put(&fields, fuel)?;
    out.put(&(extra.len as u16).to_le_bytes(), fuel)?;
    out.put(name.as_bytes(), fuel)?;
    out.put(extra.bytes(), fuel)?;
    match packed {
        Packed::Stored => out.put(data, fuel)?,
        Packed::Deflated(len) => out.put(&s.packed[..len], fuel)?,
    }
    Ok(placed)
}

fn central_header(
    name: &str,
    length: u64,
    placed: &Placed,
    out: &mut Output<'_, '_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let extra = Extra::central([length, placed.packed, placed.offset]);
    out.put(b"PK\x01\x02\x2d\x00", fuel)?;
    out.put(&shared_fields(placed, name, length, extra.len != 0), fuel)?;
    out.put(&(extra.len as u16).to_le_bytes(), fuel)?;
    out.put(&[0; 10], fuel)?;
    out.put(&narrow(placed.offset).to_le_bytes(), fuel)?;
    out.put(name.as_bytes(), fuel)?;
    out.put(extra.bytes(), fuel)
}

/// Writes the entries in order, then the directory. It keeps no header in memory,
/// only the place of each entry.
pub(crate) fn assemble(items: &[Item<'_>], s: &mut Session<'_>, emit: &mut Emit<'_>) -> Result<()> {
    let out = &mut Output { emit, at: 0 };
    let mut places = BoundedVec::new();
    places.try_reserve_exact(items.len(), &mut s.fuel)?;
    for item in items {
        s.checkpoint(1)?;
        let placed = match *item {
            Item::Copy(member) => {
                let offset = out.at;
                member.copy_raw(s, &mut |chunk, fuel| out.put(chunk, fuel))?;
                Placed {
                    offset,
                    packed: 0,
                    crc: 0,
                    method: 0,
                }
            }
            Item::Encode { name, data } => encode(name, data, out, s)?,
        };
        places.push(placed, &mut s.fuel)?;
    }
    let start = out.at;
    for (item, placed) in items.iter().zip(places.iter()) {
        s.checkpoint(CENTRAL)?;
        let fuel = &mut s.fuel;
        match *item {
            Item::Copy(member) => {
                let header = member.central_header();
                fuel.step(header.len())?;
                let moved = CentralHeader::parse(header)
                    .and_then(|header| header.at(placed.offset))
                    .ok_or(Size)?;
                for part in moved.parts() {
                    out.put(part, fuel)?;
                }
            }
            Item::Encode { name, data } => {
                central_header(name, data.len() as u64, placed, out, fuel)?;
            }
        }
    }
    finish(start, items.len() as u64, out, &mut s.fuel)
}

fn finish(start: u64, count: u64, out: &mut Output<'_, '_>, fuel: &mut Fuel) -> Result<()> {
    let end = out.at;
    let len = end - start;
    let short_count = u16::try_from(count).unwrap_or(u16::MAX);
    if short_count == u16::MAX || narrow(start.max(len)) == u32::MAX {
        out.put(b"PK\x06\x06", fuel)?;
        out.put(&44u64.to_le_bytes(), fuel)?;
        out.put(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0], fuel)?;
        for value in [count, count, len, start] {
            out.put(&value.to_le_bytes(), fuel)?;
        }
        out.put(b"PK\x06\x07\0\0\0\0", fuel)?;
        out.put(&end.to_le_bytes(), fuel)?;
        out.put(&1u32.to_le_bytes(), fuel)?;
    }
    out.put(b"PK\x05\x06\0\0\0\0", fuel)?;
    out.put(&short_count.to_le_bytes(), fuel)?;
    out.put(&short_count.to_le_bytes(), fuel)?;
    out.put(&narrow(len).to_le_bytes(), fuel)?;
    out.put(&narrow(start).to_le_bytes(), fuel)?;
    out.put(&[0, 0], fuel)
}

impl Index<'_> {
    fn replace(
        &self,
        edits: &[(&str, &[u8])],
        s: &mut Session<'_>,
        emit: &mut Emit<'_>,
    ) -> Result<()> {
        if edits.is_empty() {
            return self.copy_all(s, emit);
        }
        let mut items = BoundedVec::new();
        items.try_reserve_exact(self.len(), &mut s.fuel)?;
        for member in self.members() {
            items.push(Item::Copy(member), &mut s.fuel)?;
        }
        for &(name, data) in edits {
            charge_sort(self.len(), name.len(), &mut s.fuel)?;
            let i = self.position(name).ok_or(InvalidEdit)?;
            match items[i] {
                Item::Copy(member) if !member.is_directory() => {
                    let name = member.name();
                    items[i] = Item::Encode { name, data };
                }
                _ => return Err(InvalidEdit),
            }
        }
        assemble(&items, s, emit)
    }

    /// Writes the archive with new content for some entries, and copies each other
    /// entry without a call of the codec. An edit names one entry, and each entry
    /// can have one edit.
    ///
    /// The entries keep their order. The new archive has no archive comment. With
    /// no edit, the output is a copy of all the bytes of the source.
    ///
    /// This operation does not check the CRC-32 of the entries that it copies, or
    /// the rules of a package.
    pub fn write_replacing_to(
        &self,
        edits: &[(&str, &[u8])],
        s: &mut Session<'_>,
        sink: &mut dyn Sink,
    ) -> Result<()> {
        self.replace(edits, s, &mut |chunk, _| sink.write_all(chunk))
    }

    /// Returns the bytes that [`Index::write_replacing_to`] writes.
    pub fn write_replacing(&self, edits: &[(&str, &[u8])], s: &mut Session<'_>) -> Result<Vec<u8>> {
        s.collect(0, |s, emit| self.replace(edits, s, emit))
    }
}

fn create<'a>(
    items: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    s: &mut Session<'_>,
    emit: &mut Emit<'_>,
) -> Result<()> {
    let mut sorted = BoundedVec::new();
    s.checkpoint(1)?;
    for (name, data) in items {
        s.fuel.step(name.len())?;
        validate_name(name)?;
        if name.ends_with('/') && !data.is_empty() {
            return Err(Size);
        }
        sorted.push((name, data), &mut s.fuel)?;
    }
    for (name, _) in sorted.iter() {
        charge_sort(sorted.len(), name.len(), &mut s.fuel)?;
    }
    weavon_base::sort::sort_unstable_by(&mut sorted, |a, b| cmp(a.0, b.0));
    if sorted.windows(2).any(|p| cmp(p[0].0, p[1].0).is_eq()) {
        return Err(DuplicateName);
    }
    let mut items = BoundedVec::new();
    items.try_reserve_exact(sorted.len(), &mut s.fuel)?;
    for &(name, data) in sorted.iter() {
        items.push(Item::Encode { name, data }, &mut s.fuel)?;
    }
    assemble(&items, s, emit)
}

/// Writes a new archive with the entries in the order of their names.
///
/// Each entry has the date 1980-01-01, and it is compressed only when that makes it
/// smaller. So the same entries in any order give the same bytes.
pub fn write_to<'a>(
    items: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    s: &mut Session<'_>,
    sink: &mut dyn Sink,
) -> Result<()> {
    create(items, s, &mut |chunk, _| sink.write_all(chunk))
}

/// Returns the bytes that [`write_to`] writes.
pub fn write<'a>(
    items: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    s: &mut Session<'_>,
) -> Result<Vec<u8>> {
    s.collect(0, |s, emit| create(items, s, emit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip64_local_extra_has_both_sizes() {
        for sizes in [[(1u64 << 32) + 5, 42], [42, u32::MAX.into()]] {
            let extra = Extra::local(sizes);
            let bytes = extra.bytes();
            assert_eq!(&bytes[..4], &[1, 0, 16, 0]);
            assert_eq!(u64le(bytes, 4), sizes[0]);
            assert_eq!(u64le(bytes, 12), sizes[1]);
        }
    }
}
