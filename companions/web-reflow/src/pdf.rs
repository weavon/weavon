use super::{
    Editor, Error, LINE, Result, fuel,
    text::{self, EAST, FONTS, Flow, Mark, SYMBOLS},
    width,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};
use weavon_font_subset::{SubsetRequest, subset};

const NAMES: [&str; 3] = ["Arimo", "Arimo-Bold", "DejaVuSans"];

/// A font that each PDF reader supplies, so the file does not hold its glyphs.
struct Supplied {
    name: &'static str,
    ordering: &'static str,
    supplement: u8,
    encoding: &'static str,
    descriptor: &'static str,
}
const SUPPLIED: [Supplied; 3] = [
    Supplied {
        name: "STSong-Light",
        ordering: "GB1",
        supplement: 4,
        encoding: "UniGB-UTF16-H",
        descriptor: "/Flags 6 /FontBBox [-25 -254 1000 880] /Ascent 752 /Descent -271 /StemV 58",
    },
    Supplied {
        name: "HeiseiKakuGo-W5",
        ordering: "Japan1",
        supplement: 5,
        encoding: "UniJIS-UTF16-H",
        descriptor: "/Flags 4 /FontBBox [-92 -250 1010 922] /Ascent 752 /Descent -221 /StemV 114",
    },
    Supplied {
        name: "HYGoThic-Medium",
        ordering: "Korea1",
        supplement: 2,
        encoding: "UniKS-UTF16-H",
        descriptor: "/Flags 4 /FontBBox [-6 -145 1003 880] /Ascent 752 /Descent -271 /StemV 58",
    },
];

struct Pdf {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}
/// The objects of the faces in use, and the new number of each glyph.
struct Fonts {
    objects: [Option<usize>; 6],
    glyphs: [BTreeMap<u16, u16>; 3],
}

fn hex(out: &mut String, c: char) {
    for unit in c.encode_utf16(&mut [0; 2]) {
        let _ = write!(out, "{unit:04X}");
    }
}

impl Pdf {
    fn object(&mut self, body: &str, stream: Option<&[u8]>) -> usize {
        self.offsets.push(self.bytes.len());
        self.bytes
            .extend_from_slice(format!("{} 0 obj\n<< {body}", self.offsets.len()).as_bytes());
        if let Some(data) = stream {
            self.bytes
                .extend_from_slice(format!(" /Length {} >>\nstream\n", data.len()).as_bytes());
            self.bytes.extend_from_slice(data);
            self.bytes.extend_from_slice(b"\nendstream\nendobj\n");
        } else {
            self.bytes.extend_from_slice(b" >>\nendobj\n")
        }
        self.offsets.len()
    }
    fn embed(
        &mut self,
        face: usize,
        request: &SubsetRequest,
    ) -> Result<(usize, BTreeMap<u16, u16>)> {
        let font = subset(FONTS[face], request, &mut fuel()).map_err(|_| Error::Pdf)?;
        let name = NAMES[face];
        let next = self.offsets.len() + 1;
        self.object(&format!("/Type /Font /Subtype /Type0 /BaseFont /REFLOW+{name} /Encoding /Identity-H /DescendantFonts [{} 0 R] /ToUnicode {} 0 R",next+1,next+4),None);
        self.object(&format!("/Type /Font /Subtype /CIDFontType2 /BaseFont /REFLOW+{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /FontDescriptor {} 0 R {}",next+2,font.widths),None);
        self.object(
            &format!(
                "/Type /FontDescriptor /FontName /REFLOW+{name} /Flags 32 /FontFile2 {} 0 R {}",
                next + 3,
                font.descriptor
            ),
            None,
        );
        self.object(&format!("/Length1 {}", font.font.len()), Some(&font.font));
        self.object("", Some(font.to_unicode.as_bytes()));
        Ok((next, font.old_to_new.into_iter().collect()))
    }
    fn supply(&mut self, font: &Supplied, used: &BTreeSet<char>) -> usize {
        let Supplied {
            name,
            ordering,
            supplement,
            encoding,
            descriptor,
        } = font;
        let next = self.offsets.len() + 1;
        self.object(&format!("/Type /Font /Subtype /Type0 /BaseFont /{name}-{encoding} /Encoding /{encoding} /DescendantFonts [{} 0 R] /ToUnicode {} 0 R",next+1,next+3),None);
        self.object(&format!("/Type /Font /Subtype /CIDFontType0 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement {supplement} >> /DW 1000 /FontDescriptor {} 0 R",next+2),None);
        self.object(
            &format!(
                "/Type /FontDescriptor /FontName /{name} {descriptor} /ItalicAngle 0 /CapHeight 737"
            ),
            None,
        );
        let mut map = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Reflow-UTF16 def\n/CMapType 2 def\n3 begincodespacerange\n<0000> <D7FF>\n<D800DC00> <DBFFDFFF>\n<E000> <FFFF>\nendcodespacerange\n",
        );
        let used = used.iter().collect::<Vec<_>>();
        for part in used.chunks(100) {
            let _ = writeln!(map, "{} beginbfchar", part.len());
            for c in part {
                let mut code = String::new();
                hex(&mut code, **c);
                let _ = writeln!(map, "<{code}> <{code}>");
            }
            map.push_str("endbfchar\n");
        }
        map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend");
        self.object("", Some(map.as_bytes()));
        next
    }
    fn finish(mut self) -> Vec<u8> {
        let start = self.bytes.len();
        let size = self.offsets.len() + 1;
        let mut tail = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for pos in self.offsets {
            let _ = writeln!(tail, "{pos:010} 00000 n ");
        }
        let _ = writeln!(
            tail,
            "trailer\n<< /Root 1 0 R /Size {size} >>\nstartxref\n{start}\n%%EOF"
        );
        self.bytes.extend_from_slice(tail.as_bytes());
        self.bytes
    }
}

/// Write the glyphs of a line. A square carries the character that it replaces.
fn paint(
    out: &mut String,
    line: &str,
    marks: &[Mark],
    fonts: &Fonts,
    size: usize,
    bold: bool,
) -> Result<()> {
    let mut face = None;
    let mut rise = 0;
    let mut back = 0;
    for mark in marks {
        if face != Some(mark.face) {
            if face.is_some() {
                out.push_str(">] TJ ");
            }
            let heavy = bold && mark.face >= SYMBOLS;
            let _ = write!(out, "/F{} {size} Tf ", mark.face);
            if heavy {
                let pen = if mark.face < EAST { 0.03 } else { 0.015 };
                let _ = write!(out, "2 Tr {:.2} w ", size as f64 * pen);
            } else if bold {
                out.push_str("0 Tr ");
            }
            out.push_str("[<");
            face = Some(mark.face);
        }
        if rise != mark.y {
            rise = mark.y;
            let _ = write!(
                out,
                ">] TJ {:.3} Ts [<",
                f64::from(rise) * size as f64 / 1000.
            );
        }
        if mark.lost {
            out.push_str(">] TJ /Span << /ActualText <FEFF");
            line[mark.text.clone()].chars().for_each(|c| hex(out, c));
            out.push_str("> >> BDC [<");
        }
        let shift = back - mark.x;
        if shift != 0 {
            let _ = write!(out, "> {shift} <");
        }
        if mark.face < EAST {
            let old = u16::try_from(mark.code).map_err(|_| Error::Pdf)?;
            let new = fonts.glyphs[mark.face].get(&old).ok_or(Error::Pdf)?;
            let _ = write!(out, "{new:04X}");
        } else {
            hex(out, char::from_u32(mark.code).ok_or(Error::Pdf)?);
        }
        if mark.lost {
            out.push_str(">] TJ EMC [<");
        }
        back = text::natural(mark)? - mark.advance + mark.x;
    }
    if face.is_some() {
        out.push_str(">] TJ ");
    }
    if rise != 0 {
        out.push_str("0 Ts ");
    }
    if bold {
        out.push_str("0 Tr ");
    }
    Ok(())
}

impl Editor {
    fn lines(&self, index: usize) -> impl Iterator<Item = (usize, usize, &str, &str)> {
        let cells = self.rows[index].cells.iter();
        cells
            .zip(&self.measures[index].lines)
            .enumerate()
            .flat_map(|(cell, (whole, ends))| {
                let starts = std::iter::once(0).chain(ends.iter().copied());
                starts
                    .zip(ends)
                    .enumerate()
                    .map(move |(line, (start, &end))| (cell, line, &whole[start..end], &whole[..]))
            })
    }
    fn fonts(&self, pdf: &mut Pdf) -> Result<Fonts> {
        let mut embedded: [BTreeMap<u16, String>; 3] = Default::default();
        let mut supplied: [BTreeSet<char>; 3] = Default::default();
        let square = text::line("□", "□", false)?;
        for mark in &square {
            embedded[mark.face].insert(mark.code as u16, "□".into());
        }
        for index in 0..self.rows.len() {
            let bold = self.rows[index].bold();
            for (_, _, line, whole) in self.lines(index) {
                for mark in text::line(line, whole, bold)? {
                    if mark.face < EAST {
                        let gid = u16::try_from(mark.code).map_err(|_| Error::Pdf)?;
                        let name = embedded[mark.face].entry(gid).or_default();
                        if name.is_empty() && !mark.lost {
                            name.push_str(&line[mark.text]);
                        }
                    } else {
                        supplied[mark.face - EAST].extend(char::from_u32(mark.code));
                    }
                }
            }
        }
        let mut fonts = Fonts {
            objects: [None; 6],
            glyphs: Default::default(),
        };
        for (face, used) in embedded.iter().enumerate().filter(|(_, u)| !u.is_empty()) {
            let request = SubsetRequest::shaped(used.iter().map(|(g, s)| (*g, s.as_str())));
            let (object, glyphs) = pdf.embed(face, &request)?;
            fonts.objects[face] = Some(object);
            fonts.glyphs[face] = glyphs;
        }
        for (i, used) in supplied.iter().enumerate().filter(|(_, u)| !u.is_empty()) {
            fonts.objects[EAST + i] = Some(pdf.supply(&SUPPLIED[i], used));
        }
        Ok(fonts)
    }
    pub fn pdf(&self) -> Result<Vec<u8>> {
        let mut pdf = Pdf {
            bytes: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(),
            offsets: vec![],
        };
        pdf.object("/Type /Catalog /Pages 2 0 R", None);
        let place = pdf.bytes.len();
        let kids = self.pages.len();
        let list = kids * "0000000 0 R ".len();
        pdf.object(
            &format!("/Type /Pages /Count {kids} /Kids [{}]", " ".repeat(list)),
            None,
        );
        let fonts = self.fonts(&mut pdf)?;
        let mut used = String::new();
        for (i, object) in fonts.objects.iter().enumerate() {
            if let Some(object) = object {
                let _ = write!(used, "/F{i} {object} 0 R ");
            }
        }
        let first = pdf.offsets.len() + 1;
        for page in &self.pages {
            let mut out = String::from("0.07 0.11 0.16 rg 0.07 0.11 0.16 RG\n");
            for (col, range) in page.iter().enumerate() {
                let mut top = 732;
                let left = 50 + col * 268;
                for index in range.clone() {
                    self.block(&mut out, index, left, top, &fonts)?;
                    top -= self.measures[index].height * LINE;
                }
            }
            let stream = pdf.offsets.len() + 2;
            pdf.object(&format!("/Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << {used}>> >> /Contents {stream} 0 R"),None);
            pdf.object("", Some(out.as_bytes()));
            if pdf.bytes.len() > 48 << 20 {
                return Err(Error::Size);
            }
        }
        let list = (0..kids)
            .map(|i| format!("{:07} 0 R ", first + i * 2))
            .collect::<String>();
        let at = pdf.bytes[place..]
            .iter()
            .position(|b| *b == b'[')
            .ok_or(Error::Pdf)?
            + place
            + 1;
        pdf.bytes
            .get_mut(at..at + list.len())
            .ok_or(Error::Pdf)?
            .copy_from_slice(list.as_bytes());
        Ok(pdf.finish())
    }
    fn block(
        &self,
        out: &mut String,
        index: usize,
        left: usize,
        top: usize,
        fonts: &Fonts,
    ) -> Result<()> {
        let row = &self.rows[index];
        let w = width(self.columns) as f64 / row.cells.len() as f64;
        let bold = row.bold();
        let size = row.size();
        let pad = if row.table == 0 { 0 } else { 3 };
        if row.table != 0 {
            let h = self.measures[index].height * LINE;
            out.push_str("q 0.65 0.69 0.73 RG 0.5 w ");
            for j in 0..row.cells.len() {
                let x = left as f64 + j as f64 * w;
                let _ = write!(out, "{x:.2} {} {w:.2} {h} re ", top - h);
            }
            out.push_str("S Q\n");
        }
        for (j, k, line, whole) in self.lines(index) {
            let marks = text::line(line, whole, bold)?;
            let y = top - row.lead() - size - k * row.leading() - pad;
            let mut x = left as f64 + j as f64 * w + pad as f64;
            if Flow::of(whole) == Flow::Left {
                let used = marks.iter().map(|m| m.advance).sum::<i32>();
                x += w - 2. * pad as f64 - f64::from(used) * size as f64 / 1000.;
            }
            let _ = write!(out, "BT {x:.2} {y} Td ");
            paint(out, line, &marks, fonts, size, bold)?;
            out.push_str("ET\n");
        }
        Ok(())
    }
}
