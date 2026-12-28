//! Reads the checked-in DUCET data for the build script and the parity test.

pub(crate) struct Legacy {
    pub(crate) entries: Vec<Entry>,
    pub(crate) decompositions: Vec<(u32, Vec<u32>)>,
    pub(crate) classes: Vec<(u32, u8)>,
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) code_points: Vec<u32>,
    pub(crate) weights: Vec<(u16, u16, u8)>,
}

impl Legacy {
    pub(crate) fn full_decomposition(&self, cp: u32) -> Vec<u32> {
        match self.decompositions.iter().find(|&&(from, _)| from == cp) {
            Some((_, parts)) => parts
                .iter()
                .flat_map(|&part| self.full_decomposition(part))
                .collect(),
            None => vec![cp],
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self, bytes: usize) -> Option<u32> {
        let (head, tail) = self.0.split_at_checked(bytes)?;
        self.0 = tail;
        let mut value = [0; 4];
        value[..bytes].copy_from_slice(head);
        Some(u32::from_le_bytes(value))
    }

    fn code_points(&mut self) -> Option<Vec<u32>> {
        (0..self.number(1)?).map(|_| self.number(3)).collect()
    }
}

pub(crate) fn read(data: &[u8]) -> Option<Legacy> {
    let mut reader = Reader(data.strip_prefix(b"RDUCET1\0")?);
    let entries = (0..reader.number(4)?)
        .map(|_| {
            let code_points = reader.code_points()?;
            let weights = (0..reader.number(1)?)
                .map(|_| {
                    Some((
                        u16::try_from(reader.number(2)?).ok()?,
                        u16::try_from(reader.number(2)?).ok()?,
                        u8::try_from(reader.number(1)?).ok()?,
                    ))
                })
                .collect::<Option<_>>()?;
            Some(Entry {
                code_points,
                weights,
            })
        })
        .collect::<Option<_>>()?;
    let decompositions = (0..reader.number(4)?)
        .map(|_| Some((reader.number(3)?, reader.code_points()?)))
        .collect::<Option<_>>()?;
    let classes = (0..reader.number(4)?)
        .map(|_| Some((reader.number(3)?, u8::try_from(reader.number(1)?).ok()?)))
        .collect::<Option<_>>()?;
    reader.0.is_empty().then_some(Legacy {
        entries,
        decompositions,
        classes,
    })
}
