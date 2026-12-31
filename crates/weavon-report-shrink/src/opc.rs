use crate::{
    Codec, Format, Inventory, Result, Tree, Trials, Unsafe,
    archive::{cmp_ascii_icase, sort_charged},
    open_zip,
    privacy::Audit,
    text::xml_text,
    tree::{
        Output,
        Piece::{Pair, Part, Tag},
    },
    xml::{self, Attr, Event},
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use weavon_base::{BoundedVec, Fuel};
use weavon_opc_kernel::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Document,
    WordStyles,
    Numbering,
    Footnotes,
    Endnotes,
    Header,
    Footer,
    Layout,
    Sheet,
    Slide,
    Shared,
    CellStyles,
}
use Role::*;
macro_rules! schema {
    ($path:literal) => {
        concat!("http:/", "/schemas.openxmlformats.org/", $path)
    };
}
const REL: &str = schema!("officeDocument/2006/relationships");
const CT_NS: &str = schema!("package/2006/content-types");
const RELS_NS: &str = schema!("package/2006/relationships");
const REL_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";
const REL_START: &str = concat!(
    r#"<Relationships xmlns=""#,
    schema!("package/2006/relationships"),
    r#"">"#
);
const W: &str = schema!("wordprocessingml/2006/main");
const X: &str = schema!("spreadsheetml/2006/main");
const P: &str = schema!("presentationml/2006/main");
const A: &str = schema!("drawingml/2006/main");
const M: &str = schema!("officeDocument/2006/math");
const WORD: &str = "body sectPr p pPr r rPr t br tab b i u strike smallCaps caps vertAlign sz color jc spacing ind keepNext pageBreakBefore pStyle rStyle style name basedOn next tbl tblPr tblStyle tblGrid gridCol tr trPr tc tcPr gridSpan vMerge numPr ilvl numId bookmarkStart bookmarkEnd hyperlink fldSimple fldChar sym highlight abstractNum num abstractNumId lvl start numFmt lvlText lvlJc suff footnote endnote footnoteRef endnoteRef footnoteReference endnoteReference";
const SHEET: &str = "sheetData row c v is t f r rPr b i si mergeCells mergeCell cols col sheetViews sheetView pane pageSetup pageMargins printOptions headerFooter oddHeader oddFooter conditionalFormatting cfRule formula autoFilter borders border fills fill patternFill fonts font cellXfs xf";
const PRESENTATION: &str =
    "cSld spTree sp nvSpPr cNvPr cNvSpPr nvPr ph spPr txBody graphicFrame grpSp xfrm";
const DRAWING: &str = "bodyPr lstStyle p pPr r rPr t br endParaRPr buAutoNum buChar graphic graphicData tbl tblPr tblGrid gridCol tr tc tcPr txBody xfrm off ext prstGeom";
const MATH: &str = "oMath oMathPara r t f num den sSup sSub e sup sub rad deg";

fn main_part(format: Format) -> Result<(&'static str, &'static str, &'static str)> {
    match format {
        Format::Docx => Ok((
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "wordprocessingml.document.main",
        )),
        Format::Xlsx => Ok((
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "spreadsheetml.sheet.main",
        )),
        Format::Pptx => Ok((
            "ppt/presentation.xml",
            "ppt/_rels/presentation.xml.rels",
            "presentationml.presentation.main",
        )),
        _ => Err(Unsafe),
    }
}

const ROLE_TABLE: &str = concat!(
    "word/document.xml|w:document|wordprocessingml.document.main|\n",
    "word/styles.xml|w:styles|wordprocessingml.styles|styles\n",
    "word/numbering.xml|w:numbering|wordprocessingml.numbering|numbering\n",
    "word/footnotes.xml|w:footnotes|wordprocessingml.footnotes|footnotes\n",
    "word/endnotes.xml|w:endnotes|wordprocessingml.endnotes|endnotes\n",
    "word/header|w:hdr|wordprocessingml.header|header\n",
    "word/footer|w:ftr|wordprocessingml.footer|footer\n",
    "ppt/slideLayouts/slideLayout|p:sldLayout|presentationml.slideLayout|slideLayout\n",
    "xl/worksheets/sheet|worksheet|spreadsheetml.worksheet|worksheet\n",
    "ppt/slides/slide|p:sld|presentationml.slide|slide\n",
    "xl/sharedStrings.xml|sst|spreadsheetml.sharedStrings|sharedStrings\n",
    "xl/styles.xml|styleSheet|spreadsheetml.styles|styles",
);

impl Role {
    #[inline(never)]
    fn spec(self) -> (&'static str, &'static str, &'static str, &'static str) {
        let row = ROLE_TABLE.split('\n').nth(self as usize).unwrap_or("");
        let mut parts = row.split('|');
        (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        )
    }
}

fn roles(format: Format) -> &'static [Role] {
    match format {
        Format::Docx => &[
            Document, WordStyles, Numbering, Footnotes, Endnotes, Header, Footer,
        ],
        Format::Xlsx => &[CellStyles, Shared, Sheet],
        Format::Pptx => &[Slide, Layout],
        _ => &[],
    }
}

fn has_ext(name: &str, ext: &[u8]) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= ext.len() && bytes[bytes.len() - ext.len()..].eq_ignore_ascii_case(ext)
}

fn is_rels(name: &str) -> bool {
    if name.eq_ignore_ascii_case("_rels/.rels") {
        return true;
    }
    has_ext(name, b".rels")
        && name.rsplit_once('/').is_some_and(|(dir, leaf)| {
            !leaf.is_empty()
                && (dir.eq_ignore_ascii_case("_rels")
                    || dir
                        .rsplit_once('/')
                        .is_some_and(|(_, tail)| tail.eq_ignore_ascii_case("_rels")))
        })
}

fn rels_source(name: &str) -> Result<Option<String>> {
    if name.eq_ignore_ascii_case("_rels/.rels") {
        return Ok(None);
    }
    let (dir, leaf) = name.rsplit_once('/').ok_or(Unsafe)?;
    let part = leaf
        .get(..leaf.len().saturating_sub(5))
        .filter(|s| !s.is_empty())
        .ok_or(Unsafe)?;
    if dir.eq_ignore_ascii_case("_rels") {
        return Ok(Some(String::from(part)));
    }
    let (parent, tail) = dir.rsplit_once('/').ok_or(Unsafe)?;
    if !tail.eq_ignore_ascii_case("_rels") {
        return Err(Unsafe);
    }
    let mut s = String::with_capacity(parent.len() + 1 + part.len());
    s.push_str(parent);
    s.push('/');
    s.push_str(part);
    Ok(Some(s))
}

fn resolve_target(source: Option<&str>, target: &str, f: &mut Fuel) -> Result<String> {
    let path = target.split_once('#').map_or(target, |p| p.0);
    if path.is_empty() && target.starts_with('#') {
        return Ok(String::from(source.unwrap_or("")));
    }
    if path.is_empty()
        || path.ends_with('/')
        || path.contains('\\')
        || matches!(path.rsplit('/').next(), Some("." | ".."))
    {
        return Err(Unsafe);
    }
    let mut segs = [""; 64];
    let mut n = 0usize;
    if !path.starts_with('/')
        && let Some((parent, _)) = source.and_then(|s| s.rsplit_once('/'))
    {
        for s in parent.split('/') {
            if n >= segs.len() {
                return Err(Unsafe);
            }
            segs[n] = s;
            n += 1;
        }
    }
    for s in path.strip_prefix('/').unwrap_or(path).split('/') {
        match s {
            "" => return Err(Unsafe),
            "." => {}
            ".." => {
                if n == 0 {
                    return Err(Unsafe);
                }
                n -= 1;
            }
            _ => {
                if n >= segs.len() {
                    return Err(Unsafe);
                }
                segs[n] = s;
                n += 1;
            }
        }
    }
    if n == 0 {
        return Err(Unsafe);
    }
    let mut out = Output::new(f);
    for (i, s) in segs[..n].iter().enumerate() {
        if i > 0 {
            out.byte(b'/');
        }
        out.push(s);
    }
    String::from_utf8(out.finish()?).map_err(|_| Unsafe)
}

fn role(format: Format, name: &str) -> Option<Role> {
    roles(format).iter().copied().find(|role| {
        let path = role.spec().0;
        if path.ends_with(".xml") {
            return name.eq_ignore_ascii_case(path);
        }
        if !has_ext(name, b".xml") {
            return false;
        }
        let base = &name[..name.len() - 4];
        if *role == Layout {
            return base.rsplit_once('/').is_some_and(|(dir, leaf)| {
                dir.eq_ignore_ascii_case("ppt/slideLayouts") && !leaf.is_empty()
            });
        }
        base.get(..path.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(path))
            && (matches!(role, Header | Footer) && !base[path.len()..].contains('/')
                || base.len() > path.len()
                    && base[path.len()..].bytes().all(|b| b.is_ascii_digit()))
    })
}

fn req_attr<'a>(attrs: &'a [Attr<'a>], name: &str) -> Result<&'a str> {
    find_attr(attrs, name)
        .filter(|s| !s.is_empty())
        .ok_or(Unsafe)
}

fn is_trash_part(name: &str) -> bool {
    name.strip_prefix("[trash]/")
        .and_then(|n| n.strip_suffix(".dat"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn find_attr<'a>(attrs: &'a [Attr<'a>], name: &str) -> Option<&'a str> {
    let idx = attrs
        .binary_search_by(|a| (a.ns.as_ref(), a.local).cmp(&("", name)))
        .ok()?;
    Some(attrs[idx].value.as_ref())
}

struct ContentTypes {
    defaults: BoundedVec<(String, String)>,
    overrides: BoundedVec<(String, String)>,
}

impl ContentTypes {
    fn parse(bytes: &[u8], trials: &mut Option<&mut Trials<'_>>, f: &mut Fuel) -> Result<Self> {
        let text = xml::decode_text(bytes, f)?;
        let mut defaults: BoundedVec<(String, String)> = BoundedVec::new();
        let mut overrides: BoundedVec<(String, String)> = BoundedVec::new();
        let mut depth = 0usize;
        xml::walk(&text, true, trials, f, &mut |ev, f| {
            match ev {
                Event::Start { ns, local, attrs } => {
                    if depth == 0 {
                        if ns != CT_NS || local != "Types" {
                            return Err(Unsafe);
                        }
                    } else if depth == 1 && ns == CT_NS {
                        let ct = req_attr(attrs, "ContentType")?;
                        if local == "Default" {
                            let ext = req_attr(attrs, "Extension")?;
                            f.reserve(ext.len() + ct.len())?;
                            defaults.push((String::from(ext), String::from(ct)), f)?;
                        } else if local == "Override" {
                            let part = req_attr(attrs, "PartName")?
                                .strip_prefix('/')
                                .filter(|s| !s.is_empty())
                                .ok_or(Unsafe)?;
                            f.reserve(part.len() + ct.len())?;
                            overrides.push((String::from(part), String::from(ct)), f)?;
                        } else {
                            return Err(Unsafe);
                        }
                    } else {
                        return Err(Unsafe);
                    }
                    depth += 1;
                }
                Event::End => depth -= 1,
                Event::Text(t) if !t.bytes().all(|b| b.is_ascii_whitespace()) => {
                    return Err(Unsafe);
                }
                _ => {}
            }
            Ok(())
        })?;
        sort_charged(
            &mut defaults,
            f,
            |(e, _)| e.len(),
            |a, b| cmp_ascii_icase(&a.0, &b.0),
        )?;
        if defaults
            .windows(2)
            .any(|w| cmp_ascii_icase(&w[0].0, &w[1].0) == core::cmp::Ordering::Equal)
        {
            return Err(Unsafe);
        }
        sort_charged(
            &mut overrides,
            f,
            |(p, _)| p.len(),
            |a, b| cmp_ascii_icase(&a.0, &b.0),
        )?;
        if overrides
            .windows(2)
            .any(|w| cmp_ascii_icase(&w[0].0, &w[1].0) == core::cmp::Ordering::Equal)
        {
            return Err(Unsafe);
        }
        if let Some(t) = trials.as_deref_mut() {
            t.check()?;
        }
        Ok(Self {
            defaults,
            overrides,
        })
    }

    fn content_type(&self, name: &str) -> Option<&str> {
        if let Ok(idx) = self
            .overrides
            .binary_search_by(|(p, _)| cmp_ascii_icase(p, name))
        {
            return Some(self.overrides[idx].1.as_str());
        }
        let leaf = name.rsplit('/').next().unwrap_or(name);
        let (_, ext) = leaf.rsplit_once('.')?;
        let idx = self
            .defaults
            .binary_search_by(|(e, _)| cmp_ascii_icase(e, ext))
            .ok()?;
        Some(self.defaults[idx].1.as_str())
    }
}

fn check_rels(
    name: &str,
    data: &[u8],
    has_entry: &dyn Fn(&str) -> bool,
    inv: Option<&mut Inventory>,
    trials: &mut Option<&mut Trials<'_>>,
    f: &mut Fuel,
) -> Result<()> {
    let verify_mode = inv.is_none();
    let source = rels_source(name)?;
    if let Some(src) = source.as_deref()
        && !has_entry(src)
    {
        return Err(Unsafe);
    }
    let text = xml::decode_text(data, f)?;
    let mut ids: BoundedVec<String> = BoundedVec::new();
    let mut depth = 0usize;
    let mut inv = inv;
    xml::walk(&text, !verify_mode, trials, f, &mut |ev, f| {
        match ev {
            Event::Start { ns, local, attrs } => {
                if depth == 0 {
                    if ns != RELS_NS || local != "Relationships" {
                        return Err(Unsafe);
                    }
                } else if depth == 1 && ns == RELS_NS && local == "Relationship" {
                    let id = req_attr(attrs, "Id")?;
                    let _ty = req_attr(attrs, "Type")?;
                    let target = req_attr(attrs, "Target")?;
                    let external = match find_attr(attrs, "TargetMode") {
                        None => false,
                        Some(m) if m.eq_ignore_ascii_case("Internal") => false,
                        Some(m) if m.eq_ignore_ascii_case("External") => true,
                        Some(_) => return Err(Unsafe),
                    };
                    f.reserve(id.len())?;
                    ids.push(String::from(id), f)?;
                    if let Some(inv) = inv.as_deref_mut() {
                        inv.payload(target.as_bytes(), f)?;
                    }
                    if external {
                        if verify_mode {
                            return Err(Unsafe);
                        }
                    } else {
                        let resolved = resolve_target(source.as_deref(), target, f)?;
                        if resolved.eq_ignore_ascii_case("[Content_Types].xml")
                            || is_rels(&resolved)
                        {
                            return Err(Unsafe);
                        }
                        if verify_mode && !has_entry(&resolved) {
                            return Err(Unsafe);
                        }
                    }
                } else {
                    return Err(Unsafe);
                }
                depth += 1;
            }
            Event::End => depth -= 1,
            Event::Text(t) if !t.bytes().all(|b| b.is_ascii_whitespace()) => return Err(Unsafe),
            _ => {}
        }
        Ok(())
    })?;
    sort_charged(&mut ids, f, String::len, Ord::cmp)?;
    if ids.windows(2).any(|w| w[0] == w[1]) {
        return Err(Unsafe);
    }
    if let Some(t) = trials.as_deref_mut() {
        t.check()?;
    }
    Ok(())
}

fn read_member_capped(
    member: weavon_opc_kernel::zip::Member<'_>,
    inv: &Inventory,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let (capped, cap_bytes, steps) = inv.decode_cap(f)?;
    let mut session = Session::new(capped, codec);
    let res = member.read(&mut session);
    inv.decode_commit(f, session.fuel, cap_bytes, steps)?;
    Ok(res?)
}

#[inline(never)]
pub(crate) fn build(
    source: &[u8],
    t: &mut Tree,
    inv: &mut Inventory,
    trials: &mut Trials<'_>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    trials.check()?;
    let (capped, cap_bytes, steps) = inv.decode_cap(f)?;
    let (index_res, rem_fuel) = {
        let mut session = Session::new(capped, &mut *codec);
        let res = open_zip(source, &mut session);
        (res, session.fuel)
    };
    inv.decode_commit(f, rem_fuel, cap_bytes, steps)?;
    let index = index_res?;
    trials.check()?;

    let ct_member = index
        .member("[Content_Types].xml")
        .filter(|m| m.name() == "[Content_Types].xml")
        .ok_or(Unsafe)?;
    let ct_bytes = read_member_capped(ct_member, inv, f, codec)?;
    inv.decoded(&ct_bytes, f)?;
    let mut deadline = Some(trials);
    let types = ContentTypes::parse(&ct_bytes, &mut deadline, f)?;

    let (main, _, _) = main_part(t.format)?;
    let mut found_main = false;
    let has_entry = |n: &str| {
        index.member(n).is_some_and(|m| {
            !m.is_directory() && m.name() != "[Content_Types].xml" && !is_trash_part(m.name())
        })
    };

    let mut members: BoundedVec<weavon_opc_kernel::zip::Member<'_>> = BoundedVec::new();
    for m in index.members() {
        members.push(m, f)?;
    }
    sort_charged(
        &mut members,
        f,
        |m| m.name().len(),
        |a, b| cmp_ascii_icase(a.name(), b.name()),
    )?;
    if let Some(t) = deadline.as_deref_mut() {
        t.check()?;
    }

    for (idx, &member) in members.iter().enumerate() {
        if idx & 63 == 0
            && let Some(t) = deadline.as_deref_mut()
        {
            t.check()?;
        }
        let path = member.name();
        if path == "[Content_Types].xml" || member.is_directory() || is_trash_part(path) {
            continue;
        }
        let ct = types.content_type(path).ok_or(Unsafe)?;
        let rels_part = is_rels(path);
        if rels_part != ct.eq_ignore_ascii_case(REL_TYPE) {
            return Err(Unsafe);
        }
        let data = read_member_capped(member, inv, f, codec)?;
        inv.decoded(&data, f)?;
        if rels_part {
            check_rels(path, &data, &has_entry, Some(inv), &mut deadline, f)?;
            continue;
        }
        if !has_ext(path, b".xml") {
            continue;
        }
        let text = xml::decode_text(&data, f)?;
        let selected = role(t.format, path);
        let is_main = path.eq_ignore_ascii_case(main);
        let plain_xml = ct.eq_ignore_ascii_case("application/xml");
        build_xml_part(
            &text,
            t,
            inv,
            selected,
            is_main,
            plain_xml,
            &mut found_main,
            &mut deadline,
            f,
        )?;
    }
    if !found_main {
        return Err(Unsafe);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct BuildFrame {
    local: &'static str,
    c_type: u8,
    saw_text: bool,
    saw_tr: bool,
    node: Option<usize>,
    is_formula: bool,
}

const EMIT_ATTRS: &str = concat!(
    "w:sym| w:font=\"Symbol\" w:char=\"0041\"\n",
    "w:highlight| w:val=\"yellow\"\n",
    "w:fldSimple| w:instr=\"REF w\"\n",
    "w:style| w:type=\"paragraph\"\n",
    "w:pStyle| w:val=\"w0\"\n",
    "w:rStyle| w:val=\"w0\"\n",
    "w:tblStyle| w:val=\"w0\"\n",
    "w:name| w:val=\"w0\"\n",
    "w:basedOn| w:val=\"w0\"\n",
    "w:next| w:val=\"w0\"\n",
    "w:jc| w:val=\"center\"\n",
    "w:gridSpan| w:val=\"1\"\n",
    "w:vMerge| w:val=\"1\"\n",
    "w:ilvl| w:val=\"1\"\n",
    "w:numId| w:val=\"1\"\n",
    "w:sz| w:val=\"1\"\n",
    ":mergeCell| ref=\"A1:B1\"\n",
    ":pageSetup| fitToWidth=\"1\" fitToHeight=\"1\"\n",
    "a:buAutoNum| type=\"arabicPeriod\"",
);

fn emit_attr(prefix: &str, local: &str) -> &'static str {
    for row in EMIT_ATTRS.split('\n') {
        if let Some((key, val)) = row.split_once('|')
            && let Some((p, l)) = key.split_once(':')
            && p == prefix
            && l == local
        {
            return val;
        }
    }
    ""
}

const EMPTY_FRAME: BuildFrame = BuildFrame {
    local: "",
    c_type: 0,
    saw_text: false,
    saw_tr: false,
    node: None,
    is_formula: false,
};

#[allow(clippy::too_many_arguments, reason = "streaming OPC part builder")]
fn build_xml_part(
    text: &str,
    t: &mut Tree,
    inv: &mut Inventory,
    selected: Option<Role>,
    is_main: bool,
    plain_xml: bool,
    found_main: &mut bool,
    trials: &mut Option<&mut Trials<'_>>,
    f: &mut Fuel,
) -> Result<()> {
    let mut stack = [EMPTY_FRAME; xml::MAX_DEPTH + 1];
    let mut depth = 0usize;
    let mut skipped_depth = 0usize;
    let mut root_part: Option<usize> = None;

    xml::walk(text, true, trials, f, &mut |ev, f| {
        match ev {
            Event::Start { ns, local, attrs } => {
                for a in attrs {
                    if matches!(
                        a.local,
                        "author"
                            | "name"
                            | "styleId"
                            | "descr"
                            | "title"
                            | "instr"
                            | "alt"
                            | "val"
                            | "font"
                    ) {
                        inv.payload(a.value.as_bytes(), f)?;
                    }
                }
                let is_formula = matches!(local, "f" | "formula");
                if depth == 0 {
                    if is_main {
                        *found_main = true;
                        if !matches!(
                            (t.format, local),
                            (Format::Docx, "document")
                                | (Format::Xlsx, "workbook")
                                | (Format::Pptx, "presentation")
                        ) {
                            return Err(Unsafe);
                        }
                    }
                    if let Some(r) = selected {
                        let expected = r.spec().1.rsplit(':').next().ok_or(Unsafe)?;
                        if local != expected {
                            return Err(Unsafe);
                        }
                        root_part = Some(t.start(Part(r, plain_xml), r == Document, f)?);
                    }
                    stack[0] = BuildFrame {
                        is_formula,
                        ..EMPTY_FRAME
                    };
                    depth = 1;
                    return Ok(());
                }
                if selected == Some(Shared) && skipped_depth == 0 && ns == X {
                    let parent = &mut stack[depth - 1];
                    if (parent.local == "si" && matches!(local, "t" | "r"))
                        || (parent.local == "r" && local == "t")
                    {
                        parent.saw_tr = true;
                    }
                }
                let mut node = None;
                let mut kept_local: &'static str = "";
                let mut c_type = 0u8;
                if let Some(r) = selected {
                    if skipped_depth > 0 {
                        skipped_depth += 1;
                    } else if let Some((prefix, allowed)) = match ns {
                        W => Some(("w", WORD)),
                        X => Some(("", SHEET)),
                        P => Some(("p", PRESENTATION)),
                        A => Some(("a", DRAWING)),
                        M => Some(("m", MATH)),
                        _ => None,
                    } && let Some(matched) =
                        allowed.split_ascii_whitespace().find(|n| *n == local)
                    {
                        kept_local = matched;
                        let attr = if prefix.is_empty() && matched == "c" {
                            match find_attr(attrs, "t") {
                                Some("s") => " t=\"s\"",
                                Some("inlineStr") => " t=\"inlineStr\"",
                                Some("b") => " t=\"b\"",
                                Some("e") => {
                                    c_type = 1;
                                    " t=\"e\""
                                }
                                Some("str") => {
                                    c_type = 2;
                                    " t=\"str\""
                                }
                                _ => "",
                            }
                        } else {
                            emit_attr(prefix, matched)
                        };
                        let required =
                            matches!(matched, "body" | "sheetData" | "spTree" | "cSld" | "v")
                                || r == Shared && matches!(matched, "r" | "t");
                        node = Some(t.start(Tag(prefix, matched, attr), required, f)?);
                    } else {
                        skipped_depth = 1;
                    }
                }
                stack[depth] = BuildFrame {
                    local: kept_local,
                    c_type,
                    saw_text: false,
                    saw_tr: false,
                    node,
                    is_formula,
                };
                depth += 1;
            }
            Event::Text(value) => {
                handle_text(
                    value.as_ref(),
                    false,
                    selected,
                    skipped_depth,
                    &mut stack[..depth],
                    t,
                    inv,
                    f,
                )?;
            }
            Event::Cdata(value) => {
                handle_text(
                    value.as_ref(),
                    false,
                    selected,
                    skipped_depth,
                    &mut stack[..depth],
                    t,
                    inv,
                    f,
                )?;
            }
            Event::Comment(value) => {
                handle_text(
                    value.as_ref(),
                    true,
                    selected,
                    skipped_depth,
                    &mut stack[..depth],
                    t,
                    inv,
                    f,
                )?;
            }
            Event::End => {
                depth -= 1;
                let frame = stack[depth];
                if depth == 0 {
                    if let Some(root) = root_part.take() {
                        t.end(root, f)?;
                    }
                } else if skipped_depth > 0 {
                    skipped_depth -= 1;
                } else if let Some(n) = frame.node {
                    if selected == Some(Shared)
                        && matches!(frame.local, "si" | "r")
                        && !frame.saw_tr
                    {
                        t.fixed("<t>w</t>", f)?;
                    }
                    t.end(n, f)?;
                }
            }
        }
        Ok(())
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "shared text/cdata/comment handler"
)]
fn handle_text(
    value: &str,
    is_comment: bool,
    selected: Option<Role>,
    skipped_depth: usize,
    stack: &mut [BuildFrame],
    t: &mut Tree,
    inv: &mut Inventory,
    f: &mut Fuel,
) -> Result<()> {
    let is_formula = stack.last().is_some_and(|fr| fr.is_formula);
    let content = if is_formula {
        value.split_once('(').map_or(value, |(_, args)| args)
    } else {
        value
    };
    inv.payload(content.as_bytes(), f)?;
    if is_comment || skipped_depth > 0 {
        return Ok(());
    }
    let Some(r) = selected else {
        return Ok(());
    };
    let len = stack.len();
    if len < 2 {
        return Ok(());
    }
    let parent_c_type = stack[len - 2].c_type;
    let cur = &mut stack[len - 1];
    if cur.saw_text || cur.node.is_none() {
        return Ok(());
    }
    cur.saw_text = true;
    if value.trim().is_empty() {
        return Ok(());
    }
    match cur.local {
        "t" | "oddHeader" | "oddFooter" => t.fixed("w", f)?,
        "v" => t.fixed(
            match parent_c_type {
                1 => "#N/A",
                2 => "w",
                _ => "0",
            },
            f,
        )?,
        "f" if r == Sheet => t.fixed(formula(value), f)?,
        "formula" => t.fixed(formula(value), f)?,
        _ => {}
    }
    Ok(())
}

pub(crate) fn formula(value: &str) -> &'static str {
    match value.trim_start_matches('=').split_once('(').map(|p| p.0) {
        Some("SUM") => "SUM(B1:B2)",
        Some("AVERAGE") => "AVERAGE(B1:B2)",
        Some("IF") => "IF(0,0,0)",
        Some("COUNT") => "COUNT(B1:B2)",
        Some("MAX") => "MAX(B1:B2)",
        Some("MIN") => "MIN(B1:B2)",
        _ if value.contains('*') => "A1*0",
        _ if value.contains('/') => "A1/1",
        _ if value.contains('-') => "A1-0",
        _ if value.contains('+') => "A1+0",
        _ => "0",
    }
}

mod render;
pub(crate) mod syntax;
pub(crate) use render::render;

#[inline(never)]
pub(crate) fn verify(
    bytes: &[u8],
    format: Format,
    audit: &mut Audit<'_>,
    trials: &mut Trials<'_>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    let taken = core::mem::replace(f, Fuel::new(0, 0, 0));
    let mut session = Session::new(taken, codec);
    let mut deadline = Some(trials);
    let res = (|| -> Result<()> {
        let index = open_zip(bytes, &mut session)?;
        let (main, rels, _) = main_part(format)?;
        if index.member(main).is_none() {
            return Err(Unsafe);
        }
        let ct_member = index
            .member("[Content_Types].xml")
            .filter(|m| m.name() == "[Content_Types].xml")
            .ok_or(Unsafe)?;
        let ct_bytes = ct_member.read(&mut session)?;
        let _types = ContentTypes::parse(&ct_bytes, &mut deadline, &mut session.fuel)?;
        let has_entry = |n: &str| {
            index
                .member(n)
                .is_some_and(|m| !m.is_directory() && m.name() != "[Content_Types].xml")
        };
        for entry in index.members() {
            if let Some(t) = deadline.as_deref_mut() {
                t.check()?;
            }
            let n = entry.name();
            if !matches!(n, "[Content_Types].xml" | "_rels/.rels")
                && n != main
                && n != rels
                && !(format == Format::Pptx
                    && n.starts_with("ppt/slides/_rels/slide")
                    && n.ends_with(".xml.rels"))
                && role(format, n).is_none()
            {
                return Err(Unsafe);
            }
            let data = entry.read(&mut session)?;
            if is_rels(n) {
                check_rels(n, &data, &has_entry, None, &mut deadline, &mut session.fuel)?;
            }
            xml_text(&data, format, audit, &mut deadline, &mut session.fuel)?;
        }
        Ok(())
    })();
    *f = session.fuel;
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RedactVerifier, Redactions};

    #[derive(Default)]
    struct Scan(Vec<String>);

    impl RedactVerifier for Scan {
        fn scan(&mut self, value: &str) -> Result<Redactions> {
            self.0.push(value.into());
            Ok(Redactions::default())
        }
    }

    #[test]
    fn reopened_xml_rejects_private_fields_and_text() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 64);
        let source = b"Quincefield center average";
        let mut inventory = Inventory::new(source, Format::Xlsx, &mut f)?;
        inventory.payload(source, &mut f)?;
        inventory.seal(&mut f)?;
        let id = alloc::format!(r#"<w:bookmarkStart w:id="{}"/>"#, source.len());
        for fragment in [
            &id[..],
            r#"<w:jc w:val="Quincefield"/>"#,
            r#"<w:highlight w:val="center"/>"#,
            r#"<w:jc val="center"/>"#,
            r#"<w:jc Target="Quincefield"/>"#,
            r#"<w:t>Quincefield</w:t>"#,
            r#"<w:t>center</w:t>"#,
            r#"<a:t>Quincefield</a:t>"#,
            r#"<t>AVERAGE(B1:B2)</t>"#,
            r#"<v>Quincefield</v>"#,
            r#"<oddHeader>Quincefield</oddHeader>"#,
            r#"<oddFooter>Quincefield</oddFooter>"#,
            r#"<m:t>Quincefield</m:t>"#,
            r#"<m:f>AVERAGE(B1:B2)</m:f>"#,
            r#"<f><![CDATA[AVERAGE(B1:B2)]]></f>"#,
            r#"<f>AVERAGE(Quincefield)</f>"#,
            r#"<formula>AVERAGE(B1:B3)</formula>"#,
            r#"<f>AVERAGE(B1:B2)<![CDATA[0]]></f>"#,
        ] {
            let xml = alloc::format!(
                r#"<root xmlns="{X}" xmlns:w="{W}" xmlns:a="{A}" xmlns:m="{M}">{fragment}</root>"#
            );
            let mut scan = Scan::default();
            let mut audit = Audit::new(&inventory, &mut scan);
            assert_eq!(
                xml_text(xml.as_bytes(), Format::Xlsx, &mut audit, &mut None, &mut f),
                Err(Unsafe),
                "{fragment}"
            );
        }
        Ok(())
    }

    #[test]
    fn fixed_values_reach_the_verifier_without_joining_cell_text() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 64);
        let inventory = Inventory::new(b"original", Format::Xlsx, &mut f)?;
        let mut scan = Scan::default();
        let mut audit = Audit::new(&inventory, &mut scan);
        let formulas = [
            "SUM(B1:B2)",
            "AVERAGE(B1:B2)",
            "IF(0,0,0)",
            "COUNT(B1:B2)",
            "MAX(B1:B2)",
            "MIN(B1:B2)",
            "A1*0",
            "A1/1",
            "A1-0",
            "A1+0",
            "0",
        ];
        for formula in formulas {
            let xml =
                alloc::format!(r#"<c xmlns="{X}" t="inlineStr"><f>{formula}</f><v>w</v></c>"#);
            xml_text(xml.as_bytes(), Format::Xlsx, &mut audit, &mut None, &mut f)?;
        }
        audit.finish(&mut f)?;
        for value in formulas.into_iter().chain([X, "inlineStr"]) {
            assert!(scan.0.iter().any(|v| v == value), "{value}");
        }
        assert_eq!(scan.0.last(), Some(&"w".repeat(formulas.len())));
        Ok(())
    }
}
