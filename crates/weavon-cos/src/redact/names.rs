use std::collections::{BTreeMap, BTreeSet};

use crate::content::Item;
use crate::error::Result;
use crate::object::{Dict, Name, Object};
use crate::overlay::{Node, Overlay};
use crate::redact::pattern::{self, Pattern};
use crate::sort::insert_all;
use crate::text;

/// The usual names of the PDF syntax with three characters or more (ISO
/// 32000-1).
const SYNTAX: &str = "AFRelationship AIS ASCII85Decode ASCIIHexDecode AbsoluteColorimetric \
    AcroForm Action ActualText After All Alpha Alt Alternate Alternates And \
    Angle Annot Annots AntiAlias AppDefault Approved Art ArtBox Artifact \
    Ascent Aside Attached Author Auto AvgWidth BBox BG2 BPC Background \
    BackgroundColor Base BaseEncoding BaseFont BaseState Before BibEntry \
    BitsPerComponent BitsPerCoordinate BitsPerFlag BitsPerSample Black \
    BlackIs1 BlackPoint BleedBox Block BlockAlign BlockQuote Blue Border \
    BorderColor BorderStyle Both Bottom Bounds Box Btn Butt ByteRange \
    CCITTFaxDecode CIDFontType0 CIDFontType0C CIDFontType2 CIDSet \
    CIDSystemInfo CIDToGIDMap CMYK CMap CMapName CalGray CalRGB Cap \
    CapHeight Caption Caret Catalog Category Center CenterWindow Cert Certs \
    Changes CharProcs CharSet CheckSum Checked Circle ClassMap ClosedArrow \
    Code ColSpan Collection Color ColorBurn ColorDodge ColorSpace \
    ColorTransform Colorants Colors Column ColumnCount ColumnGap \
    ColumnWidths Columns Comment Compatible Components Condensed Configs \
    ContactInfo Contents Coords Count Courier Courier-Bold \
    Courier-BoldOblique Courier-Oblique Cover CreationDate Creator \
    CreatorInfo CropBox Crypt Cyan DCTDecode DOS DW2 DamagedRowsBeforeError \
    Darken Dashed Data Decimal Decode DecodeParms Default DefaultCMYK \
    DefaultGray DefaultRGB Desc DescendantFonts Descent Design Dest \
    DestOutputProfile Dests DeviceCMYK DeviceGray DeviceN DeviceRGB Diamond \
    Difference Differences Direction Disc DisplayDocTitle Div Document \
    Domain Dotted Double Draft Duplex Dur EarlyChange EmbeddedFile \
    EmbeddedFiles Encode EncodedByteAlign Encoding Encrypt End EndIndent \
    EndOfBlock EndOfLine Event ExData Exclude Exclusion Expanded Export \
    ExportState ExtGState Extend Extensions Fade False Fields Figure \
    FileAttachment Filespec Filter Final First FirstChar FirstPage Fit FitB \
    FitBH FitBV FitH FitR FitV FitWindow Flags FlateDecode Fly Font FontBBox \
    FontDescriptor FontFamily FontFile FontFile2 FontFile3 FontMatrix \
    FontName FontStretch FontWeight Footer Form FormType Formula FreeText \
    Frequency FullScreen Function FunctionType Functions GTS_PDFA1 GTS_PDFX \
    Gamma GoTo GoToR Graph Gray Green Groove Group Halftone HalftoneType \
    HardLight Header Headers Height Help Helv Helvetica Helvetica-Bold \
    Helvetica-BoldOblique Helvetica-Oblique Hidden Hide HideMenubar \
    HideToolbar HideWindowUI Highlight Hue ICCBased IDTree IRT Identity \
    Identity-H Identity-V Image ImageB ImageC ImageI ImageMask Include Index \
    Indexed Info Ink InkList Inline InlineAlign Insert Inset Intent \
    Interpolate Isolated ItalicAngle JBIG2Decode JBIG2Globals JPXDecode \
    JavaScript Justify Key Keywords Kids Knockout LBody LZW LZWDecode Lab \
    Lang Language Last LastChar LastModified LastPage Launch Layout Lbl \
    Leading Left Length Length1 Length2 Length3 Lighten Limits Line \
    LineArrow LineHeight Link List ListMode ListNumbering Location Lock \
    Locked Luminosity MCID MCR Mac MacRomanEncoding Magenta MarkInfo Marked \
    Mask Matrix Matte MaxLen MaxWidth Measure MediaBox Metadata Middle \
    MissingWidth MixingHints ModDate Movie Msg Multiply Name Named Names \
    Namespace Namespaces NeedAppearances Next NextPage NonStruct None Normal \
    Not Note Nums OBJR OCG OCGs OCMD OCProperties OFF Obj Off OneColumn Open \
    OpenAction OpenArrow OpenType Operation Opt Order Ordering Outlines \
    OutputCondition OutputConditionIdentifier OutputIntent OutputIntents \
    Outset Overlay Overline PDF PDFDocEncoding Padding Page PageElement \
    PageLabel PageLabels PageLayout PageMode Pages Pagination PaintType \
    Panose Paragraph Params Parent ParentTree ParentTreeNextKey Part Path \
    Pattern PatternType Perceptual Perms PieceInfo Placement PolyLine \
    Polygon Popup Poster Predictor Preferred Prev PrevPage Print PrintArea \
    PrintScaling PrintState PrinterMark Private ProcSet Process Producer \
    Properties Push QuadPoints Quote RGB Range Reason Rect Red Redact Ref \
    Reference Registry RegistryName RelativeColorimetric Repeat ResetForm \
    Resources RichMedia Ridge Right Role RoleMap Root Rotate Row RowSpan \
    Rows Ruby RunLengthDecode SMask SMaskInData Saturation Schema Scope \
    Screen Sect Separation Shading ShadingType Sig SigFlags SinglePage Size \
    Slash SoftLight Solid Sound Source SpaceAfter SpaceBefore Span Split \
    Square Squiggly Stamp Standard StandardEncoding Start StartIndent State \
    StemH StemV Stm StrikeOut Strong StructElem StructParent StructParents \
    StructTreeRoot Style Sub SubFilter Subj Subject SubmitForm Subtype \
    Summary Supplement Suspects Symbol TBody TFoot THead TOC TOCI Table Tabs \
    Tag Template Text TextAlign TextIndent Thread Threads Thumb TilingType \
    Times-Bold Times-BoldItalic Times-Italic Times-Roman Title ToUnicode Top \
    Trans TransferFunction Transparency Trapped TrimBox True TrueType \
    TwoColumnLeft TwoColumnRight TwoPageLeft TwoPageRight Type Type0 Type1 \
    Type1C Type3 URI Unchanged Underline Unix Unknown Usage UseAttachments \
    UseCMap UseNone UseOC UseOutlines UseThumbs User UserUnit Version \
    Vertices VerticesPerRow View ViewArea ViewState ViewerPreferences \
    Viewport WMode Warichu Watermark WhitePoint Widget Width Widths Win \
    WinAnsiEncoding Wipe WritingMode XFA XHeight XML XObject XStep XYZ YStep \
    Yellow Yes ZaDb ZapfDingbats Zoom";

/// Returns `true` for text that an operator shows. Its bytes are the codes of
/// a font.
pub(crate) fn is_shown_text(operator: &[u8], operand: &Object) -> bool {
    matches!(operator, b"Tj" | b"TJ" | b"'" | b"\"")
        && matches!(operand, Object::String(_) | Object::Array(_))
}

pub(crate) struct Names<'p> {
    pub(crate) patterns: &'p [Pattern],
    /// The new name of each name, or `None` for a name that holds no text.
    renamed: BTreeMap<Name, Option<Name>>,
    destinations: BTreeSet<Name>,
    /// The glyph names and the names of the encodings. A font program or a
    /// reader gives them their meaning.
    fixed: BTreeSet<Name>,
    /// Names of the file that can be equal to a new name.
    taken: BTreeSet<Name>,
    /// The strings and the names of [`Names::clean`] that lost text.
    pub(crate) cleaned: u64,
}

impl<'p> Names<'p> {
    pub(crate) fn new(patterns: &'p [Pattern]) -> Self {
        Names {
            patterns,
            renamed: BTreeMap::new(),
            destinations: BTreeSet::new(),
            fixed: BTreeSet::new(),
            taken: BTreeSet::new(),
            cleaned: 0,
        }
    }

    pub(crate) fn read(&mut self, overlay: &Overlay<'_, '_>) -> Result<()> {
        for r in overlay.reachable()? {
            overlay.limits().check()?;
            match overlay.get(r)? {
                Node::Object(object) => self.take(&object, false),
                Node::Stream(stream) => self.take(&Object::Dict(stream.dict), false),
            }
        }
        Ok(())
    }

    fn take(&mut self, object: &Object, is_fixed: bool) {
        match object {
            Object::Name(name) => {
                if is_fixed {
                    self.fixed.insert(name.clone());
                }
                if name.as_bytes().contains(&b'~') {
                    self.taken.insert(name.clone());
                }
            }
            Object::Array(items) => items.iter().for_each(|item| self.take(item, is_fixed)),
            Object::Dict(dict) => {
                for (key, value) in dict.iter() {
                    self.take(&Object::Name(key.clone()), false);
                    self.take(
                        value,
                        matches!(key.as_bytes(), b"Differences" | b"Encoding"),
                    );
                }
            }
            _ => {}
        }
    }

    pub(crate) fn rename_destinations(&mut self, dests: &Dict) -> Dict {
        let names = dests.iter().map(|(name, _)| name.clone());
        self.destinations = insert_all(names);
        dests
            .iter()
            .map(|(name, dest)| {
                let new = self.destination(name).unwrap_or_else(|| name.clone());
                (new, dest.clone())
            })
            .collect()
    }

    fn holds_text(&self, name: &Name) -> bool {
        let mut patterns = self.patterns.iter();
        patterns.any(|pattern| pattern::in_name(pattern, name))
    }

    /// Returns `true` when a name that the file chooses holds the text.
    pub(crate) fn remains(&self, name: &Name) -> bool {
        self.holds_text(name) && !self.is_syntax(name)
    }

    /// Returns `true` for a name that has its meaning from the PDF syntax or
    /// from a font, so a rename breaks the file.
    fn is_syntax(&self, name: &Name) -> bool {
        let bytes = name.as_bytes();
        bytes.len() < 3
            || self.fixed.contains(name)
            || SYNTAX.split(' ').any(|word| word.as_bytes() == bytes)
    }

    fn escaped(&mut self, name: &Name) -> Option<Name> {
        let new = self.rename(name)?;
        (!self.is_syntax(name)).then_some(new)
    }

    fn destination(&mut self, name: &Name) -> Option<Name> {
        match self.destinations.contains(name) {
            true => self.rename(name),
            false => self.escaped(name),
        }
    }

    fn rename(&mut self, name: &Name) -> Option<Name> {
        if let Some(new) = self.renamed.get(name) {
            return new.clone();
        }
        let holds = self.holds_text(name);
        let clean = holds.then(|| pattern::scrub(self.patterns, &pattern::name_text(name)));
        let new = clean.flatten().and_then(|clean| {
            (1u64..)
                .map(|number| Name::from(format!("{clean}~{number}").as_str()))
                .find(|new| !self.taken.contains(new))
        });
        self.taken.extend(new.clone());
        self.renamed.insert(name.clone(), new.clone());
        new
    }

    /// Cleans the operands that are not shown text.
    pub(crate) fn clean_items(&mut self, items: &mut [Item]) -> bool {
        let mut changed = false;
        for item in items {
            match item {
                Item::Op { operands, operator } => {
                    for operand in operands {
                        if !is_shown_text(operator, operand)
                            && let Some(new) = self.clean(operand)
                        {
                            *operand = new;
                            changed = true;
                        }
                    }
                }
                Item::Image { dict, .. } => {
                    if let Some(new) = self.clean_dict(dict) {
                        *dict = new;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Removes the text from each string and each name of `object`. Returns
    /// `None` when nothing changes.
    pub(crate) fn clean(&mut self, object: &Object) -> Option<Object> {
        let clean = match object {
            Object::Name(name) => Object::Name(self.escaped(name)?),
            Object::String(string) => {
                let clean = pattern::scrub(self.patterns, &text::decode(&string.bytes))?;
                Object::String(text::text_string(&clean))
            }
            Object::Array(items) => {
                let mut new = None;
                for (index, item) in items.iter().enumerate() {
                    if let Some(item) = self.clean(item) {
                        new.get_or_insert_with(|| items.clone())[index] = item;
                    }
                }
                return new.map(Object::Array);
            }
            Object::Dict(dict) => return self.clean_dict(dict).map(Object::Dict),
            _ => return None,
        };
        self.cleaned += 1;
        Some(clean)
    }

    /// Cleans the values of `dict` as [`Names::clean`] does. A date or a
    /// language that holds the text goes with its key.
    pub(crate) fn clean_dict(&mut self, dict: &Dict) -> Option<Dict> {
        let mut changed = false;
        let mut new = Vec::with_capacity(dict.len());
        for (key, value) in dict.iter() {
            let new_key = self.escaped(key);
            let new_value = match value {
                Object::Name(dest) if matches!(key.as_bytes(), b"Dest" | b"D") => {
                    self.destination(dest).map(Object::Name)
                }
                _ => self.clean(value),
            };
            changed |= new_key.is_some() || new_value.is_some();
            let is_typed = matches!(
                key.as_bytes(),
                b"CreationDate" | b"ModDate" | b"M" | b"Lang"
            );
            if is_typed && matches!(new_value, Some(Object::String(_))) {
                continue;
            }
            new.push((
                new_key.unwrap_or_else(|| key.clone()),
                new_value.unwrap_or_else(|| value.clone()),
            ));
        }
        changed.then(|| new.into_iter().collect())
    }
}
