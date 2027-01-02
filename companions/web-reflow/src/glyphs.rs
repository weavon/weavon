//! Characters for the codes that a font leaves out of its character map.
//!
//! pdfTeX writes a map with gaps, for example for the large delimiters of
//! CMEX10. The painted glyph still has a name, in the font dictionary or in the
//! font program, and the name gives the character.
use super::{Error, Result, recover::problem};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt::Write as _,
};
use weavon_base::Fuel;
use weavon_pdf_decompile::cos::{Objects, Value};

/// Stands for a glyph that no evidence names. No printed character has this
/// code, so it cannot be confused with a square in the text.
pub const MARK: char = '\u{10fffd}';

/// Holds the code of an extension glyph until [`super::math`] has used it. The
/// code gives the size of the glyph, and the character does not.
const CODES: u32 = 0x10f000;

/// The characters of the TeX math extension encoding, from code 0.
const EXTENSION: &str = "()[]⌊⌋⌈⌉{}⟨⟩|‖/\\()()[]⌊⌋⌈⌉{}⟨⟩/\\()[]⌊⌋⌈⌉{}⟨⟩/\\/\\⎛⎞⎡⎤⎣⎦⎢⎥⎧⎫⎩⎭⎨⎬⎪│⎝⎠⎜⎟⟨⟩⊔⊔∮∮⊙⊙⊕⊕⊗⊗∑∏∫∪∩⊎∧∨∑∏∫∪∩⊎∧∨∐∐ˆˆˆ˜˜˜[]⌊⌋⌈⌉{}√√√√√│√‖↑↓⁀⁀‿‿⇑⇓";

/// The code of a glyph from a math extension font.
pub fn extension(c: char) -> Option<usize> {
    u32::from(c)
        .checked_sub(CODES)
        .filter(|n| *n < 128)
        .map(|n| n as usize)
}
/// The character to show for `c`.
pub fn plain(c: char) -> char {
    extension(c)
        .and_then(|n| EXTENSION.chars().nth(n))
        .unwrap_or(c)
}
/// Whether the name belongs to a font with the TeX math extension encoding.
pub fn extends(font: &Value) -> bool {
    let name = font.get("BaseFont").and_then(|n| n.name().ok());
    name.map(|n| n.split_once('+').map_or(n, |(_, n)| n))
        .is_some_and(|n| {
            ["CMEX", "LMMathExtension", "MTEX"]
                .iter()
                .any(|f| n.starts_with(f))
        })
}

/// Glyph names and their characters, in pairs.
const NAMES: &str = "\
exclam ! quotedbl \" numbersign # dollar $ percent % ampersand & \
quoteright ’ quoteleft ‘ quotesingle ' parenleft ( parenright ) asterisk * plus + comma , \
hyphen - period . slash / zero 0 one 1 two 2 three 3 four 4 five 5 six 6 seven 7 eight 8 nine 9 \
colon : semicolon ; less < equal = greater > question ? at @ bracketleft [ backslash \\ \
bracketright ] underscore _ braceleft { bar | braceright } asciitilde ~ asciicircum ^ grave ` \
endash – emdash — quotedblleft “ quotedblright ” quotedblbase „ quotesinglbase ‚ bullet • \
ellipsis … dagger † daggerdbl ‡ section § paragraph ¶ germandbls ß dotlessi ı fi ﬁ fl ﬂ ff ﬀ \
ffi ﬃ ffl ﬄ acute ´ dieresis ¨ macron ¯ breve ˘ caron ˇ circumflex ˆ tilde ˜ ring ˚ cedilla ¸ \
dotaccent ˙ hungarumlaut ˝ hat ˆ \
Gamma Γ Delta Δ Theta Θ Lambda Λ Xi Ξ Pi Π Sigma Σ Upsilon Υ Phi Φ Psi Ψ Omega Ω \
alpha α beta β gamma γ delta δ epsilon ε epsilon1 ϵ zeta ζ eta η theta θ theta1 ϑ iota ι kappa κ \
lambda λ mu μ nu ν xi ξ pi π pi1 ϖ rho ρ rho1 ϱ sigma σ sigma1 ς tau τ upsilon υ phi φ phi1 ϕ \
chi χ psi ψ omega ω partialdiff ∂ lscript ℓ weierstrass ℘ dotlessj ȷ \
floorleft ⌊ floorright ⌋ ceilingleft ⌈ ceilingright ⌉ angbracketleft ⟨ angbracketright ⟩ \
vextendsingle | vextenddouble ‖ bardbl ‖ parenlefttp ⎛ parenrighttp ⎞ parenleftbt ⎝ \
parenrightbt ⎠ parenleftex ⎜ parenrightex ⎟ bracketlefttp ⎡ bracketrighttp ⎤ bracketleftbt ⎣ \
bracketrightbt ⎦ bracketleftex ⎢ bracketrightex ⎥ bracelefttp ⎧ bracerighttp ⎫ braceleftbt ⎩ \
bracerightbt ⎭ braceleftmid ⎨ bracerightmid ⎬ braceex ⎪ arrowvertex │ arrowvertexdbl ‖ \
arrowtp ↑ arrowbt ↓ arrowdbltp ⇑ arrowdblbt ⇓ radical √ radicalbt √ radicalvertex │ \
radicaltp √ bracehtipdownleft ⁀ bracehtipdownright ⁀ bracehtipupleft ‿ bracehtipupright ‿ \
summation ∑ product ∏ coproduct ∐ integral ∫ contintegral ∮ union ∪ intersection ∩ \
unionmulti ⊎ unionsq ⊔ intersectionsq ⊓ logicaland ∧ logicalor ∨ circledot ⊙ circleplus ⊕ \
circlemultiply ⊗ circleminus ⊖ circledivide ⊘ circlecopyrt ○ openbullet ◦ minus − \
periodcentered · multiply × asteriskmath ∗ divide ÷ diamondmath ⋄ plusminus ± minusplus ∓ \
equivasymptotic ≍ equivalence ≡ reflexsubset ⊆ reflexsuperset ⊇ lessequal ≤ greaterequal ≥ \
precedesequal ≼ followsequal ≽ similar ∼ approxequal ≈ propersubset ⊂ propersuperset ⊃ \
lessmuch ≪ greatermuch ≫ precedes ≺ follows ≻ arrowleft ← arrowright → arrowup ↑ arrowdown ↓ \
arrowboth ↔ arrownortheast ↗ arrowsoutheast ↘ similarequal ≃ arrowdblleft ⇐ arrowdblright ⇒ \
arrowdblup ⇑ arrowdbldown ⇓ arrowdblboth ⇔ arrownorthwest ↖ arrowsouthwest ↙ proportional ∝ \
prime ′ infinity ∞ element ∈ owner ∋ triangle △ triangleinv ▽ mapsto ↦ universal ∀ \
existential ∃ logicalnot ¬ emptyset ∅ Rfractur ℜ Ifractur ℑ latticetop ⊤ perpendicular ⊥ \
aleph ℵ turnstileleft ⊢ turnstileright ⊣ nabla ∇ wreathproduct ≀ squareimage ⊑ \
squareoriginal ⊒ club ♣ diamond ♢ heart ♡ spade ♠ square □ squaresolid ■ planckover2pi1 ℏ \
planckover2pi ℏ degree ° copyright © registered ® trademark ™";

fn known(name: &str) -> Option<char> {
    let mut words = NAMES.split(' ');
    if name == "space" {
        return Some(' ');
    }
    while let Some(word) = words.next() {
        let value = words.next()?;
        if word == name {
            return value.chars().next();
        }
    }
    None
}

/// The character that a glyph name stands for.
fn named(name: &str) -> Option<char> {
    let name = name.split('.').next().filter(|n| !n.is_empty())?;
    let mut letters = name.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        return c.is_ascii_alphanumeric().then_some(c);
    }
    let hex = |digits: &str| {
        (4..=6)
            .contains(&digits.len())
            .then(|| u32::from_str_radix(digits, 16).ok())
            .flatten()
            .and_then(char::from_u32)
            .filter(|&c| printable(c))
    };
    let code = name.strip_prefix("uni").filter(|d| d.len() == 4);
    if let Some(c) = code.or_else(|| name.strip_prefix('u')).and_then(hex) {
        return Some(c);
    }
    known(name).or_else(|| {
        [
            "bigg", "Bigg", "big", "Big", "display", "text", "widest", "wider", "wide",
        ]
        .iter()
        .find_map(|size| known(name.strip_suffix(size)?))
    })
}

fn printable(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{fffd}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        && !matches!(c, '\u{fdd0}'..='\u{fdef}')
        && u32::from(c) & 0xfffe != 0xfffe
}

/// The words of a CMap or of a font program. A string in angle brackets is one
/// word with its brackets.
fn words(data: &[u8]) -> impl Iterator<Item = &str> {
    let mut rest = data;
    std::iter::from_fn(move || {
        loop {
            let start = rest.iter().position(|b| !b.is_ascii_whitespace())?;
            rest = &rest[start..];
            let end = match rest[0] {
                b'%' => {
                    let end = rest.iter().position(|b| matches!(b, b'\r' | b'\n'));
                    rest = &rest[end.unwrap_or(rest.len())..];
                    continue;
                }
                b'[' | b']' => 1,
                b'<' if rest.get(1) != Some(&b'<') => rest
                    .iter()
                    .position(|&b| b == b'>')
                    .map_or(rest.len(), |n| n + 1),
                _ => {
                    1 + rest[1..]
                        .iter()
                        .position(|b| b.is_ascii_whitespace() || b"[]</%".contains(b))
                        .unwrap_or(rest.len() - 1)
                }
            };
            let (word, tail) = rest.split_at(end);
            rest = tail;
            return Some(std::str::from_utf8(word).unwrap_or(""));
        }
    })
}

fn hex(word: &str) -> Option<Vec<u8>> {
    let digits = word
        .strip_prefix('<')?
        .strip_suffix('>')?
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<Vec<_>>>()?;
    Some(
        digits
            .chunks(2)
            .map(|d| d[0] << 4 | d.get(1).copied().unwrap_or(0))
            .collect(),
    )
}
fn code(word: &str) -> Option<usize> {
    let bytes = hex(word)?;
    (1..=4)
        .contains(&bytes.len())
        .then(|| bytes.iter().fold(0, |n, &b| n << 8 | usize::from(b)))
}
fn utf16(bytes: &[u8], add: usize) -> Option<String> {
    let mut units = bytes
        .as_chunks()
        .0
        .iter()
        .map(|b| u16::from_be_bytes(*b))
        .collect::<Vec<_>>();
    if let Some(last) = units.last_mut() {
        *last = last.checked_add(u16::try_from(add).ok()?)?;
    }
    String::from_utf16(&units)
        .ok()
        .filter(|s| !s.is_empty() && s.chars().all(printable))
}

type Codes<T> = [Option<T>; 256];
fn empty<T>() -> Codes<T> {
    std::array::from_fn(|_| None)
}

/// Read the entries of a character map for a font with one-byte codes.
fn mapped(data: &[u8]) -> Codes<String> {
    let mut map = empty();
    let mut words = words(data);
    while let Some(word) = words.next() {
        let range = match word {
            "beginbfchar" => false,
            "beginbfrange" => true,
            _ => continue,
        };
        while let Some(low) = words.next().and_then(code) {
            let high = if range {
                words.next().and_then(code)
            } else {
                Some(low)
            };
            let (Some(high), Some(first)) = (high, words.next()) else {
                break;
            };
            let codes = low..=high.min(255);
            if first == "[" {
                for (at, word) in codes.zip(words.by_ref().take_while(|w| *w != "]")) {
                    map[at] = hex(word).and_then(|b| utf16(&b, 0));
                }
            } else if let Some(bytes) = hex(first) {
                for at in codes {
                    map[at] = utf16(&bytes, at - low);
                }
            }
        }
    }
    map
}

/// The glyph names that a Type 1 font program gives to its codes.
fn program(data: &[u8]) -> Codes<char> {
    let mut map = empty();
    let clear = data
        .windows(5)
        .position(|w| w == b"eexec")
        .map_or(data, |end| &data[..end]);
    let mut words = words(clear).skip_while(|w| *w != "/Encoding");
    while let Some(word) = words.next() {
        match word {
            "dup" => {
                let code = words.next().and_then(|n| n.parse::<usize>().ok());
                let name = words.next().and_then(|n| n.strip_prefix('/'));
                if let (Some(code @ 0..=255), Some(name)) = (code, name) {
                    map[code] = named(name);
                }
            }
            "def" | "readonly" => break,
            _ => {}
        }
    }
    map
}

/// The characters that the glyph names of a font give to its codes.
fn names(objects: &Objects<'_>, font: &Value, f: &mut Fuel) -> Result<Codes<char>> {
    let mut map = empty();
    let encoding = objects.get(font, "Encoding").map_err(problem)?;
    let base = encoding.and_then(|e| {
        e.name()
            .ok()
            .or_else(|| e.get("BaseEncoding").and_then(|b| b.name().ok()))
    });
    if let Some(base) = base {
        for (at, slot) in map.iter_mut().enumerate() {
            *slot = match (base, at as u8) {
                ("StandardEncoding", b'\'') => Some('’'),
                ("StandardEncoding", b'`') => Some('‘'),
                (_, c @ 0x20..=0x7e) => Some(char::from(c)),
                ("WinAnsiEncoding", c @ 0xa1..=0xff) => Some(char::from(c)),
                _ => None,
            };
        }
    } else if let Some(descriptor) = objects.get(font, "FontDescriptor").map_err(problem)?
        && let Some(file) = descriptor.get("FontFile")
    {
        map = program(&objects.stream(file, f).map_err(problem)?);
    }
    let differences = match encoding.map(|e| objects.get(e, "Differences")) {
        Some(Ok(Some(list))) => list.array().unwrap_or(&[]),
        _ => &[],
    };
    let mut next = 0;
    for item in differences {
        match item {
            Value::Num(_) => next = item.int().map_err(problem)? as usize,
            Value::Name(name) => {
                if let Some(slot) = map.get_mut(next) {
                    *slot = named(name);
                }
                next += 1;
            }
            _ => {}
        }
    }
    if extends(font) {
        for ((slot, c), code) in map.iter_mut().zip(EXTENSION.chars()).zip(CODES..) {
            if slot.is_none_or(|named| named == c) {
                *slot = char::from_u32(code);
            }
        }
    }
    Ok(map)
}

fn cmap(map: &Codes<String>, names: &Codes<char>) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CMapName /Reflow-Codes def\n/CMapType 2 def\n\
         1 begincodespacerange\n<00> <FF>\nendcodespacerange\n",
    );
    for start in [0, 100, 200] {
        let end = 256.min(start + 100);
        let _ = writeln!(out, "{} beginbfchar", end - start);
        for at in start..end {
            let _ = write!(out, "<{at:02X}> <");
            let text = match (names[at], &map[at]) {
                (Some(c), _) if extension(c).is_some() => c.into(),
                (_, Some(text)) => text.clone(),
                (named, None) => named.unwrap_or(MARK).into(),
            };
            for unit in text.encode_utf16() {
                let _ = write!(out, "{unit:04X}");
            }
            out.push_str(">\n");
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

/// A copy of the file with a complete character map for each simple font. The
/// copy is an incremental update of the original, so every byte of it stays.
pub fn complete(input: &[u8], f: &mut Fuel) -> Result<Vec<u8>> {
    let (objects, root) = Objects::parse(input, f).map_err(problem)?;
    let Value::Ref(root, root_generation) = root else {
        return Err(Error::Recovery);
    };
    let mut maps = BTreeMap::<(u32, u32), Codes<char>>::new();
    for font in objects.values() {
        if font.is("Type", "Font")
            && !font.is("Subtype", "Type0")
            && let Some(&Value::Ref(id, generation)) = font.get("ToUnicode")
        {
            f.reserve(size_of::<Codes<char>>())
                .map_err(|_| Error::Budget)?;
            let new = names(&objects, font, f)?;
            match maps.entry((id, generation)) {
                Entry::Vacant(slot) => {
                    slot.insert(new);
                }
                Entry::Occupied(mut slot) => {
                    for (old, new) in slot.get_mut().iter_mut().zip(new) {
                        *old = old.filter(|c| Some(*c) == new);
                    }
                }
            }
        }
    }
    if maps.is_empty() || maps.len() > 256 {
        return Err(Error::Unsupported("unmapped glyph"));
    }
    let word = |at: usize| {
        input
            .get(at..)
            .and_then(|tail| tail.split(u8::is_ascii_whitespace).find(|w| !w.is_empty()))
            .and_then(|w| std::str::from_utf8(w).ok())
    };
    let start = input
        .windows(9)
        .rposition(|s| s == b"startxref")
        .and_then(|at| word(at + 9)?.parse::<usize>().ok())
        .filter(|at| *at < input.len())
        .ok_or(Error::Data)?;
    let size = input[start..]
        .windows(5)
        .position(|s| s == b"/Size")
        .and_then(|at| {
            let digits = word(start + at + 5)?;
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            digits[..end].parse::<u32>().ok()
        })
        .ok_or(Error::Data)?;
    let top = maps.keys().map(|k| k.0 + 1).max().unwrap_or(0).max(size);
    f.reserve(input.len()).map_err(|_| Error::Budget)?;
    let mut copy = input.to_vec();
    copy.push(b'\n');
    let mut rows = Vec::with_capacity(maps.len() + 1);
    for ((id, generation), names) in maps {
        let old = objects
            .stream(&Value::Ref(id, generation), f)
            .map_err(problem)?;
        let new = cmap(&mapped(&old), &names);
        f.reserve(new.len() + 256).map_err(|_| Error::Budget)?;
        if copy.len() + new.len() > 48 << 20 {
            return Err(Error::Size);
        }
        rows.push((id, generation, copy.len()));
        copy.extend_from_slice(
            format!(
                "{id} {generation} obj\n<< /Length {} >>\nstream\n{new}endstream\nendobj\n",
                new.len()
            )
            .as_bytes(),
        );
    }
    let at = copy.len();
    let keys = format!("/Root {root} {root_generation} R /Prev {start}");
    if word(start) == Some("xref") {
        let mut table = String::from("xref\n");
        for (id, generation, offset) in rows {
            let _ = writeln!(table, "{id} 1\n{offset:010} {generation:05} n ");
        }
        let _ = writeln!(table, "trailer\n<< /Size {top} {keys} >>");
        copy.extend_from_slice(table.as_bytes());
    } else {
        rows.push((top, 0, at));
        let mut index = String::new();
        let mut data = Vec::with_capacity(rows.len() * 7);
        for (id, generation, offset) in rows {
            let _ = write!(index, "{id} 1 ");
            data.push(1);
            data.extend_from_slice(
                &u32::try_from(offset)
                    .map_err(|_| Error::Size)?
                    .to_be_bytes(),
            );
            data.extend_from_slice(
                &u16::try_from(generation)
                    .map_err(|_| Error::Data)?
                    .to_be_bytes(),
            );
        }
        copy.extend_from_slice(
            format!(
                "{top} 0 obj\n<< /Type /XRef /Size {} /W [1 4 2] /Index [{}] {keys} /Length {} >>\nstream\n",
                top + 1,
                index.trim_end(),
                data.len()
            )
            .as_bytes(),
        );
        copy.extend_from_slice(&data);
        copy.extend_from_slice(b"\nendstream\nendobj\n");
    }
    copy.extend_from_slice(format!("startxref\n{at}\n%%EOF\n").as_bytes());
    Ok(copy)
}
