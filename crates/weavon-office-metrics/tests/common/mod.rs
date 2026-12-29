//! Builds small font files for the tests.
#![allow(dead_code, reason = "each test file uses a part of the module")]

/// The tables of a font file that the tests make.
#[derive(Clone)]
pub(crate) struct Font {
    pub(crate) magic: [u8; 4],
    pub(crate) units_per_em: u16,
    pub(crate) hhea: [i16; 3],
    pub(crate) os2: Option<Os2>,
    pub(crate) glyphs: u16,
    pub(crate) advances: Vec<u16>,
    pub(crate) names: Vec<Name>,
}

/// The fields of an `OS/2` table.
#[derive(Clone, Copy)]
pub(crate) struct Os2 {
    pub(crate) version: u16,
    pub(crate) weight: u16,
    pub(crate) selection: u16,
    pub(crate) typo: [i16; 3],
    pub(crate) win: [u16; 2],
}

/// A name record: platform, encoding, language, name ID and text.
pub(crate) type Name = (u16, u16, u16, u16, &'static str);

/// The metrics of Arial, with four glyphs and two advance widths.
pub(crate) fn arial() -> Font {
    Font {
        magic: [0, 1, 0, 0],
        units_per_em: 2048,
        hhea: [1854, -434, 67],
        os2: Some(Os2 {
            version: 3,
            weight: 400,
            selection: 0x40,
            typo: [1491, -431, 307],
            win: [1854, 434],
        }),
        glyphs: 4,
        advances: vec![1536, 1139],
        names: vec![(3, 1, 0x409, 1, "Arial"), (3, 1, 0x409, 2, "Regular")],
    }
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn len16(len: usize) -> [u8; 2] {
    u16::try_from(len).unwrap_or(u16::MAX).to_be_bytes()
}

fn len32(len: usize) -> [u8; 4] {
    u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes()
}

impl Font {
    /// The tables with their tags, in the order of the file.
    pub(crate) fn tables(&self) -> Vec<([u8; 4], Vec<u8>)> {
        let mut head = vec![0; 54];
        head.splice(18..20, self.units_per_em.to_be_bytes());

        let mut hhea = vec![0; 36];
        hhea.splice(4..10, self.hhea.into_iter().flat_map(i16::to_be_bytes));
        hhea.splice(34..36, len16(self.advances.len()));

        let mut maxp = vec![0; 6];
        maxp.splice(4..6, self.glyphs.to_be_bytes());

        let long = self.advances.iter().flat_map(|width| [*width, 0]);
        let bearings = usize::from(self.glyphs).saturating_sub(self.advances.len());
        let hmtx = long
            .chain(std::iter::repeat_n(0, bearings))
            .flat_map(u16::to_be_bytes)
            .collect();

        let mut tables = vec![
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"maxp", maxp),
            (*b"name", self.name_table()),
        ];
        if let Some(os2) = self.os2 {
            let mut table = vec![0; 78];
            table.splice(0..2, os2.version.to_be_bytes());
            table.splice(4..6, os2.weight.to_be_bytes());
            table.splice(62..64, os2.selection.to_be_bytes());
            table.splice(68..74, os2.typo.into_iter().flat_map(i16::to_be_bytes));
            table.splice(74..78, os2.win.into_iter().flat_map(u16::to_be_bytes));
            tables.push((*b"OS/2", table));
        }
        tables
    }

    fn name_table(&self) -> Vec<u8> {
        let mut table = [0_u16.to_be_bytes(), len16(self.names.len())].concat();
        table.extend(len16(6 + 12 * self.names.len()));
        let mut strings = Vec::new();
        for (platform, encoding, language, id, text) in &self.names {
            let text = if *platform == 1 {
                text.as_bytes().to_vec()
            } else {
                utf16(text)
            };
            for field in [platform, encoding, language, id] {
                table.extend(field.to_be_bytes());
            }
            table.extend(len16(text.len()));
            table.extend(len16(strings.len()));
            strings.extend(text);
        }
        table.extend(strings);
        table
    }

    /// The font file.
    pub(crate) fn build(&self) -> Vec<u8> {
        assemble(self.magic, &self.tables(), 0)
    }
}

/// Writes a table directory and the tables. `base` is the place of the font in
/// its file.
pub(crate) fn assemble(magic: [u8; 4], tables: &[([u8; 4], Vec<u8>)], base: usize) -> Vec<u8> {
    let mut directory = magic.to_vec();
    directory.extend(len16(tables.len()));
    directory.extend([0; 6]);
    let mut body: Vec<u8> = Vec::new();
    let body_start = base + 12 + 16 * tables.len();
    for (tag, table) in tables {
        directory.extend(tag);
        directory.extend([0; 4]);
        directory.extend(len32(body_start + body.len()));
        directory.extend(len32(table.len()));
        body.extend(table);
    }
    directory.extend(body);
    directory
}

/// A font collection with the faces `fonts`.
pub(crate) fn collection(fonts: &[Font]) -> Vec<u8> {
    let mut header = b"ttcf\0\x01\0\0".to_vec();
    header.extend(len32(fonts.len()));
    let mut faces = Vec::new();
    let faces_start = header.len() + 4 * fonts.len();
    for font in fonts {
        let base = faces_start + faces.len();
        header.extend(len32(base));
        faces.extend(assemble(font.magic, &font.tables(), base));
    }
    header.extend(faces);
    header
}
