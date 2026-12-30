//! Read-only comparison of internal dates and the geometry of extracted PDF text.
use std::collections::BTreeMap;
use weavon_base::Fuel;
use weavon_page_diff as visual;
use weavon_pages::{Page, PageImage, PageItem, PathOp, Point, VectorPath};

/// A single comparison budget shared by metadata and all unordered pairs.
pub struct Budget(Fuel);
impl Default for Budget {
    fn default() -> Self {
        Self(Fuel::new(128 << 20, 250_000_000, 64))
    }
}

#[derive(Default)]
struct MetaDates {
    modified: Option<String>,
    uncertain: bool,
    invalid: bool,
    conflict: bool,
}

impl MetaDates {
    fn record_modified(&mut self, raw: &str) {
        let Some((iso, uncertain)) = parse_utc(raw) else {
            self.invalid = true;
            return;
        };
        self.uncertain |= uncertain;
        if self.modified.as_deref().is_some_and(|old| old != iso) {
            self.conflict = true;
        }
        self.modified = Some(iso);
    }

    fn finish(self) -> Option<String> {
        if self.uncertain || self.invalid || self.conflict {
            None
        } else {
            self.modified
        }
    }
}

fn digits(s: &mut &str, n: usize) -> Option<i32> {
    let (head, tail) = s.split_at_checked(n)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    *s = tail;
    head.parse().ok()
}

fn days_in_month(y: i32, m: i32) -> i32 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn parse_zone(mut s: &str, pdf: bool) -> Option<i32> {
    if matches!(s, "" | "Z" | "z") || (pdf && s == "Z'") {
        return Some(0);
    }
    let sign = match *s.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        b'Z' if pdf => 0,
        _ => return None,
    };
    s = &s[1..];
    let width = if !pdf && (s.len() == 1 || s.as_bytes().get(1) == Some(&b':')) {
        1
    } else {
        2
    };
    let hours = digits(&mut s, width)?;
    let minutes = if s.is_empty() || (pdf && s == "'") {
        0
    } else {
        if s.starts_with(':') || (pdf && s.starts_with('\'')) {
            s = &s[1..];
        }
        let value = digits(&mut s, 2)?;
        if !(s.is_empty() || (pdf && s == "'")) {
            return None;
        }
        value
    };
    if hours > 23 || minutes > 59 || (sign == 0 && (hours != 0 || minutes != 0)) {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60))
}

fn parse_utc(raw: &str) -> Option<(String, bool)> {
    let mut s = raw.trim();
    if s.len() > 48 || !s.is_ascii() {
        return None;
    }
    let pdf = s.starts_with("D:");
    if pdf {
        s = &s[2..];
    }
    let mut y = digits(&mut s, 4)?;
    let (mut m, mut d, mut hour, mut min, mut sec, mut nanos) = (1, 1, 0, 0, 0, 0u32);
    let mut coarse = false;
    if pdf {
        for field in [&mut m, &mut d, &mut hour, &mut min, &mut sec] {
            if !s.starts_with(|c: char| c.is_ascii_digit()) {
                coarse = true;
                break;
            }
            *field = digits(&mut s, 2)?;
        }
    } else {
        s = s.strip_prefix('-')?;
        m = digits(&mut s, 2)?;
        s = s.strip_prefix('-')?;
        d = digits(&mut s, 2)?;
        if !s.is_empty() {
            s = s.strip_prefix(['T', 't', ' '])?;
            hour = digits(&mut s, 2)?;
            s = s.strip_prefix(':')?;
            min = digits(&mut s, 2)?;
            if let Some(tail) = s.strip_prefix(':') {
                s = tail;
                sec = digits(&mut s, 2)?;
                if let Some(tail) = s.strip_prefix('.') {
                    s = tail;
                    let n = s.bytes().take_while(u8::is_ascii_digit).count();
                    if !(1..=9).contains(&n) {
                        return None;
                    }
                    nanos = digits(&mut s, n)? as u32 * 10_u32.pow(9 - n as u32);
                }
            }
        }
    }
    if y == 0
        || !(1..=12).contains(&m)
        || !(1..=days_in_month(y, m)).contains(&d)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    if !pdf {
        s = s.trim_start();
    }
    let uncertain = coarse || s.is_empty() || s == "-00:00";
    let offset = parse_zone(s, pdf)?;
    let t = hour * 3600 + min * 60 + sec - offset;
    d += t.div_euclid(86400);
    if d == 0 {
        m -= 1;
        if m == 0 {
            m = 12;
            y -= 1;
        }
        d = days_in_month(y, m);
    } else if d > days_in_month(y, m) {
        d = 1;
        m += 1;
        if m == 13 {
            m = 1;
            y += 1;
        }
    }
    if !(1..=9999).contains(&y) {
        return None;
    }
    let secs = t.rem_euclid(86400);
    let mut out = format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    );
    if nanos != 0 {
        let (mut n, mut width) = (nanos, 9usize);
        while n % 10 == 0 {
            n /= 10;
            width -= 1;
        }
        out.push_str(&format!(".{n:0width$}"));
    }
    out.push('Z');
    Some((out, uncertain))
}

fn unquote(s: &[u8]) -> &[u8] {
    match s {
        [b'"', inner @ .., b'"'] | [b'\'', inner @ .., b'\''] => inner,
        _ => s,
    }
}

fn read_yaml_modified(bytes: &[u8], meta: &mut MetaDates) {
    let data = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut lines = data.split_inclusive(|b| *b == b'\n');
    let Some(first) = lines.next() else {
        return;
    };
    let body = if first.trim_ascii_end() == b"---" {
        let mut end = None;
        let mut offset = first.len();
        for line in lines {
            let trimmed = line.trim_ascii_end();
            if matches!(trimmed, b"---" | b"...") {
                end = Some(offset);
                break;
            }
            offset += line.len();
        }
        let Some(end) = end else {
            return;
        };
        &data[first.len()..end]
    } else {
        return;
    };
    for line in body.split(|b| *b == b'\n') {
        let line = line.trim_ascii_end();
        if line.is_empty() || line[0].is_ascii_whitespace() || line.starts_with(b"#") {
            continue;
        }
        let Some(at) = line.iter().enumerate().find_map(|(i, &c)| {
            (c == b':' && line.get(i + 1).is_none_or(u8::is_ascii_whitespace)).then_some(i)
        }) else {
            continue;
        };
        let key = unquote(line[..at].trim_ascii_end());
        let Ok(key_str) = std::str::from_utf8(key) else {
            continue;
        };
        if ![
            "modified",
            "updated",
            "lastmod",
            "datemodified",
            "article:modified_time",
            "dcterms.modified",
        ]
        .iter()
        .any(|k| key_str.eq_ignore_ascii_case(k))
        {
            continue;
        }
        let raw = unquote(
            line[at + 1..]
                .split(|b| *b == b'#')
                .next()
                .unwrap_or_default()
                .trim_ascii(),
        );
        if !raw.is_empty() {
            meta.record_modified(std::str::from_utf8(raw).unwrap_or_default());
        }
    }
}

fn read_html_modified(bytes: &[u8], meta: &mut MetaDates) {
    let Ok(text) = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)) else {
        return;
    };
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = rest[..gt].trim();
        rest = &rest[gt + 1..];
        if !tag
            .get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case("meta"))
        {
            continue;
        }
        let attrs = &tag[4..];
        if attrs
            .as_bytes()
            .first()
            .is_none_or(|b| !b.is_ascii_whitespace())
        {
            continue;
        }
        let mut name = None;
        let mut content = None;
        let mut cursor = attrs;
        while let Some((k, after)) = cursor.split_once('=') {
            let key = k.split_whitespace().last().unwrap_or_default();
            let after = after.trim_ascii_start();
            let (val, next) =
                if let Some(q) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    match after[1..].split_once(q) {
                        Some((v, n)) => (v, n),
                        None => break,
                    }
                } else {
                    let end = after
                        .find(|c: char| c.is_ascii_whitespace() || c == '/')
                        .unwrap_or(after.len());
                    (&after[..end], &after[end..])
                };
            if key.eq_ignore_ascii_case("name") || key.eq_ignore_ascii_case("property") {
                name = Some(val);
            } else if key.eq_ignore_ascii_case("content") {
                content = Some(val);
            }
            cursor = next;
        }
        if let (Some(key), Some(val)) = (name, content)
            && [
                "modified",
                "dcterms.modified",
                "article:modified_time",
                "last-modified",
            ]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            meta.record_modified(val);
        }
    }
}

#[cfg(any(feature = "pdf-edit", feature = "format-office"))]
fn read_xml_modified(xml_bytes: &[u8], odf: bool, fuel: &mut Fuel, meta: &mut MetaDates) {
    let Ok(text) =
        std::str::from_utf8(xml_bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(xml_bytes))
    else {
        return;
    };
    let mut reader = weavon_base::xml::XmlReader::new(text, fuel);
    let mut capture = false;
    let mut buf = String::new();
    while let Ok(Some(ev)) = reader.read_event() {
        match ev {
            weavon_base::xml::XmlEvent::Start {
                name,
                attributes,
                empty,
            } => {
                let local = name.rsplit_once(':').map_or(name, |(_, l)| l);
                for attr in &attributes {
                    let attr_local = attr.name.rsplit_once(':').map_or(attr.name, |(_, l)| l);
                    if attr_local.eq_ignore_ascii_case("ModifyDate") {
                        meta.record_modified(&attr.value);
                    }
                }
                let wanted = if odf {
                    local == "date"
                } else {
                    local == "modified" || local == "ModifyDate"
                };
                if wanted && !empty {
                    capture = true;
                    buf.clear();
                }
            }
            weavon_base::xml::XmlEvent::Text(t) | weavon_base::xml::XmlEvent::Cdata(t)
                if capture =>
            {
                buf.push_str(&t);
            }
            weavon_base::xml::XmlEvent::End(_) if capture => {
                capture = false;
                if !buf.trim().is_empty() {
                    meta.record_modified(&buf);
                }
                buf.clear();
            }
            _ => {}
        }
    }
}

#[cfg(feature = "pdf-edit")]
fn read_pdf_modified(bytes: &[u8], fuel: &mut Fuel, meta: &mut MetaDates) {
    let source = crate::byte_source::SliceSource(bytes);
    let Ok(doc) = weavon_cos::CosDoc::open(&source, weavon_cos::CosLimits::default()) else {
        return;
    };
    if let Some(info_ref) = doc.info()
        && let Ok(obj) = doc.get_object(info_ref)
        && let Some(dict) = obj.dict()
        && let Some(val) = dict.get(b"ModDate").and_then(weavon_cos::Object::as_string)
    {
        meta.record_modified(&val.to_text());
    }
    if let Some(root_ref) = doc.root()
        && let Ok(root_obj) = doc.get_object(root_ref)
        && let Some(root_dict) = root_obj.dict()
        && let Some(meta_ref) = root_dict.get_ref(b"Metadata")
        && let Ok(meta_obj) = doc.get_object(meta_ref)
        && let Some(stream) = meta_obj.as_stream()
        && let Ok(xmp) = doc.decode_stream(stream)
    {
        read_xml_modified(&xmp, false, fuel, meta);
    }
}

#[cfg(feature = "format-office")]
fn read_zip_modified(bytes: &[u8], odf: bool, fuel: &mut Fuel, meta: &mut MetaDates) {
    let Ok(mut archive) =
        weavon_archive::zip::Archive::open(bytes, weavon_archive::zip::ArchiveLimits::default())
    else {
        return;
    };
    let target = if odf { "meta.xml" } else { "docProps/core.xml" };
    if let Ok(Some(part)) = archive.read(target) {
        read_xml_modified(&part, odf, fuel, meta);
    }
}

impl Budget {
    /// The internal modified date alone. An unzoned or conflicting date is unknown.
    pub fn modified(&mut self, name: &str, bytes: &[u8]) -> Option<String> {
        self.0.step(bytes.len().max(1)).ok()?;
        let mut meta = MetaDates::default();
        let ext = name.rsplit('.').next().unwrap_or_default();
        let fmt = crate::FormatId::from_name(&ext.to_ascii_lowercase());
        if bytes.starts_with(b"%PDF-") {
            #[cfg(feature = "pdf-edit")]
            read_pdf_modified(bytes, &mut self.0, &mut meta);
        } else if bytes.starts_with(b"PK") {
            let odf = matches!(fmt, Some(crate::FormatId::Odt))
                || ext.eq_ignore_ascii_case("ods")
                || ext.eq_ignore_ascii_case("odp");
            #[cfg(feature = "format-office")]
            read_zip_modified(bytes, odf, &mut self.0, &mut meta);
            let _ = odf;
        } else if matches!(fmt, Some(crate::FormatId::Html))
            || ext.eq_ignore_ascii_case("htm")
            || ext.eq_ignore_ascii_case("xhtml")
        {
            read_html_modified(bytes, &mut meta);
        } else {
            read_yaml_modified(bytes, &mut meta);
        }
        meta.finish()
    }

    /// Checks geometry for every text run, vector path, image, and invisible run,
    /// including pages present on only one side. Images without supplied content
    /// digests mark the comparison incomplete.
    pub fn compare(&mut self, a: &[Page], b: &[Page]) -> Coverage {
        let empty = BTreeMap::new();
        self.compare_with_images(a, &empty, b, &empty)
    }

    /// Checks geometry and raster image content for every text run, vector path,
    /// image, and invisible run, including pages present on only one side.
    pub fn compare_with_images(
        &mut self,
        a: &[Page],
        a_images: &BTreeMap<String, [u8; 32]>,
        b: &[Page],
        b_images: &BTreeMap<String, [u8; 32]>,
    ) -> Coverage {
        let mut coverage = Coverage {
            complete: true,
            ..Coverage::default()
        };
        for index in 0..a.len().max(b.len()) {
            if self
                .page(
                    a.get(index),
                    a_images,
                    b.get(index),
                    b_images,
                    &mut coverage,
                )
                .is_err()
            {
                coverage.complete = false;
                break;
            }
        }
        coverage
    }

    fn page(
        &mut self,
        a: Option<&Page>,
        a_images: &BTreeMap<String, [u8; 32]>,
        b: Option<&Page>,
        b_images: &BTreeMap<String, [u8; 32]>,
        counts: &mut Coverage,
    ) -> visual::Result<()> {
        let (left, left_hidden) = atoms(a, a_images, &mut self.0, counts)?;
        let (right, right_hidden) = atoms(b, b_images, &mut self.0, counts)?;
        let matched = visual::diff_page_atoms(
            &left,
            &right,
            visual::TolerancePt::new(0.)?,
            &visual::MatcherRules::default(),
            &mut self.0,
        )?;
        let cover = visual::build_visual_only_cover(&left, &right, &mut self.0)?;
        counts.complete &= cover.input_assignments.len() == left.len()
            && cover.reference_assignments.len() == right.len();

        counts.unmatched += matched.summary.input_only_count + matched.summary.reference_only_count;
        counts.moved += matched.summary.moved_count;
        counts.visibility += matched.visibility.hazards.len() as u64;
        if left_hidden != right_hidden {
            counts.visibility += left_hidden.len().abs_diff(right_hidden.len()).max(1) as u64;
        }
        Ok(())
    }
}

/// Evidence for the extracted runs, independent of clause matching.
#[derive(Default)]
pub struct Coverage {
    /// Each extracted item was accounted for.
    pub complete: bool,
    /// Runs on both sides.
    pub runs: u64,
    /// Vector paths on both sides.
    pub paths: u64,
    /// Runs the PDF reader found outside the clip.
    pub clipped: u64,
    /// Unpaired atoms, with no inference about which version came first.
    pub unmatched: u64,
    /// Atoms at different positions.
    pub moved: u64,
    /// Visibility differences.
    pub visibility: u64,
}

fn atoms(
    page: Option<&Page>,
    image_digests: &BTreeMap<String, [u8; 32]>,
    fuel: &mut Fuel,
    counts: &mut Coverage,
) -> visual::Result<(Vec<visual::PageAtom>, Vec<String>)> {
    use visual::{Bbox, PageAtom, Point2D, Sha256Hex, SingleLineIdentifier};
    let mut atoms = Vec::new();
    let mut hidden_runs = Vec::new();
    let Some(page) = page else {
        return Ok((atoms, hidden_runs));
    };
    fuel.step(page.items.len())?;
    for (i, item) in page.items.iter().enumerate() {
        let run = match item {
            PageItem::GlyphRun(run) => run,
            PageItem::Path(path) if !path.ops.is_empty() => {
                fuel.reserve(size_of::<PageAtom>() + 64)?;
                fuel.step(path.ops.len())?;
                if let Some(atom) = vector(path, page.number.get().into(), i)? {
                    atoms.push(atom);
                    counts.paths += 1;
                }
                continue;
            }
            PageItem::Image(image) => {
                fuel.reserve(size_of::<PageAtom>() + image.key.len() + 64)?;
                fuel.step(1)?;
                if let Some(atom) = raster_image(image, image_digests, page.number.get().into(), i)?
                {
                    atoms.push(atom);
                } else {
                    counts.complete = false;
                }
                continue;
            }
            _ => continue,
        };
        counts.clipped += u64::from(run.clipped_out);
        if run.text.is_empty() {
            continue;
        }
        if run.is_invisible() {
            hidden_runs.push(run.text.clone());
            continue;
        }
        fuel.reserve(size_of::<PageAtom>() + run.text.len() + run.font.len() + 64)?;
        fuel.step(run.glyphs.len() + run.text.len())?;
        let rect = run.bbox;
        let (x, y) = run
            .glyphs
            .first()
            .map_or((rect.x0(), rect.y0()), |g| (g.origin.x(), g.origin.y()));
        let advance = run.glyphs.iter().map(|g| f64::from(g.advance)).sum();
        let mut signature = weavon_base::hash::Sha256::new();
        signature.update(run.font.as_bytes());
        for glyph in &run.glyphs {
            signature.update(&glyph.glyph_id.to_le_bytes());
        }
        counts.runs += 1;
        atoms.push(PageAtom::GlyphRun {
            atom_id: source_id(page.number.get().into(), i, run.node_id, run.mcid)?,
            paint_order: i as u64,
            bbox_pt: Bbox::new(
                rect.x0().into(),
                rect.y0().into(),
                rect.x1().into(),
                rect.y1().into(),
            )?,
            clip_id: None,
            transform: Some(visual::Matrix2D::new(
                run.transform.coefficients().map(f64::from),
            )?),
            text: run.text.clone(),
            font_id: SingleLineIdentifier::parse(&run.font)?,
            font_size_pt: run.font_size.into(),
            origin_pt: Point2D::new(x.into(), y.into())?,
            advance_pt: advance,
            outline_digest_sha256: Sha256Hex::from_bytes(*signature.finalize().as_bytes()),
            glyph_count: run.glyphs.len() as u64,
        });
    }
    Ok((atoms, hidden_runs))
}

fn raster_image(
    image: &PageImage,
    image_digests: &BTreeMap<String, [u8; 32]>,
    page: u64,
    index: usize,
) -> visual::Result<Option<visual::PageAtom>> {
    if image.width == 0 || image.height == 0 {
        return Ok(None);
    }
    let place_key = format!("{}@{page}:{index}", image.key);
    let Some(&digest) = image_digests
        .get(&place_key)
        .or_else(|| image_digests.get(&image.key))
    else {
        return Ok(None);
    };
    let r = image.bbox;
    let width_pt = f64::from(r.width());
    if !width_pt.is_finite() || width_pt <= 0.0 {
        return Ok(None);
    }
    let effective_dpi = f64::from(image.width) / (width_pt / 72.0);
    if !effective_dpi.is_finite() || effective_dpi <= 0.0 {
        return Ok(None);
    }
    Ok(Some(visual::PageAtom::RasterImage {
        atom_id: source_id(page, index, image.node_id, image.mcid)?,
        paint_order: index as u64,
        bbox_pt: visual::Bbox::new(r.x0().into(), r.y0().into(), r.x1().into(), r.y1().into())?,
        clip_id: None,
        transform: Some(visual::Matrix2D::new(
            image.transform.coefficients().map(f64::from),
        )?),
        pixel_width: u64::from(image.width),
        pixel_height: u64::from(image.height),
        pixel_digest_sha256: visual::Sha256Hex::from_bytes(digest),
        color_space: visual::RasterColorSpace::DeviceRGB,
        effective_dpi,
    }))
}

fn source_id(
    page: u64,
    index: usize,
    node: Option<u64>,
    mark: Option<u32>,
) -> visual::Result<visual::AtomId> {
    let id = match (node, mark) {
        (Some(n), _) => format!("a_{page}_{index}_n{n}"),
        (_, Some(m)) => format!("a_{page}_{index}_m{m}"),
        _ => format!("a_{page}_{index}"),
    };
    visual::AtomId::parse(&id)
}

fn vector(path: &VectorPath, page: u64, index: usize) -> visual::Result<Option<visual::PageAtom>> {
    use visual::{PathPaintOp as Paint, VectorColorSpace as Space};
    use weavon_pages::{Color, FillRule};
    let fill = path
        .fill
        .as_ref()
        .filter(|f| f.opacity > 0. && !matches!(f.color, Color::Transparent));
    let stroke = path
        .stroke
        .as_ref()
        .filter(|s| s.opacity > 0. && !matches!(s.color, Color::Transparent));
    let (paint_op, color) = match (fill, stroke) {
        (Some(f), Some(s)) => (
            match f.rule {
                FillRule::NonZero => Paint::fill_and_stroke_nonzero(s.width.into())?,
                FillRule::EvenOdd => Paint::fill_and_stroke_evenodd(s.width.into())?,
            },
            f.color,
        ),
        (Some(f), None) => (
            match f.rule {
                FillRule::NonZero => Paint::FillNonZero,
                FillRule::EvenOdd => Paint::FillEvenOdd,
            },
            f.color,
        ),
        (None, Some(s)) => (Paint::stroke(s.width.into())?, s.color),
        (None, None) => return Ok(None),
    };
    let mut signature = weavon_base::hash::Sha256::new();
    let mut add = |op: u8, points: &[Point]| {
        signature.update(&[op]);
        for point in points {
            signature.update(&(point.x() - path.bbox.x0()).to_le_bytes());
            signature.update(&(point.y() - path.bbox.y0()).to_le_bytes());
        }
    };
    for op in &path.ops {
        match *op {
            PathOp::MoveTo { to } => add(0, &[to]),
            PathOp::LineTo { to } => add(1, &[to]),
            PathOp::CubicTo { c1, c2, to } => add(2, &[c1, c2, to]),
            PathOp::Close => add(3, &[]),
            _ => {
                return Err(visual::Error::InvalidGeometry {
                    path: "path".into(),
                    detail: "unknown path operation".into(),
                });
            }
        }
    }
    let r = path.bbox;
    Ok(Some(visual::PageAtom::VectorPath {
        atom_id: source_id(page, index, path.node_id, path.mcid)?,
        bbox_pt: visual::Bbox::new(r.x0().into(), r.y0().into(), r.x1().into(), r.y1().into())?,
        paint_order: index as u64,
        clip_id: None,
        transform: None,
        paint_op,
        segment_count: path.ops.len() as u64,
        path_digest_sha256: visual::Sha256Hex::from_bytes(*signature.finalize().as_bytes()),
        color_space: match color {
            Color::Cmyk { .. } => Space::DeviceCMYK,
            Color::Gray { .. } => Space::DeviceGray,
            _ => Space::DeviceRGB,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_pages::{PageBoxes, PageNumber, Rect, Transform2D};

    fn page_with_image(key: &str) -> Page {
        let mut page = Page::new(
            PageNumber::new(1).expect("page 1"),
            PageBoxes::new(Rect::new(0.0, 0.0, 200.0, 200.0).expect("media")),
        );
        page.items.push(PageItem::Image(PageImage::new(
            key,
            1,
            1,
            Rect::new(50.0, 50.0, 150.0, 150.0).expect("bbox"),
            Transform2D::IDENTITY,
        )));
        page
    }

    #[test]
    fn raster_image_comparison_detects_changed_pixel_digests_and_marks_missing_digests_incomplete()
    {
        let left = [page_with_image("5 0 R")];
        let right = [page_with_image("5 0 R")];
        let red = BTreeMap::from([("5 0 R".to_owned(), [0xAA; 32])]);
        let blue = BTreeMap::from([("5 0 R".to_owned(), [0xBB; 32])]);

        let mut budget = Budget::default();
        let diff = budget.compare_with_images(&left, &red, &right, &blue);
        assert!(diff.complete);
        assert_eq!(diff.unmatched, 2);

        let same = budget.compare_with_images(&left, &red, &right, &red);
        assert!(same.complete);
        assert_eq!(same.unmatched, 0);

        let missing = budget.compare(&left, &right);
        assert!(!missing.complete);
    }

    #[test]
    fn parse_utc_handles_pdf_and_iso_dates_and_rejects_unzoned() {
        assert_eq!(
            parse_utc("D:20261230120000Z"),
            Some(("2026-12-30T12:00:00Z".to_owned(), false))
        );
        assert_eq!(
            parse_utc("2026-12-30T07:00:00-05:00"),
            Some(("2026-12-30T12:00:00Z".to_owned(), false))
        );
        let (_, uncertain) = parse_utc("2026-12-30").expect("coarse date");
        assert!(uncertain);
    }
}
