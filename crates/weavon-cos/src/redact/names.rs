use std::collections::{BTreeMap, BTreeSet};

use crate::content::Item;
use crate::error::Result;
use crate::object::{Dict, Name, Object};
use crate::overlay::{Node, Overlay};
use crate::redact::pattern::{self, Pattern};
use crate::sort::insert_all;
use crate::text;

/// The names of the PDF syntax with three characters or more (ISO 32000-1).
const SYNTAX: &str = "A85 ADBE AESV2 AESV3 AFRelationship AHx AIS ASCII85Decode ASCIIHexDecode \
    AbsoluteColorimetric AccurateScreens AcroForm Action ActualText \
    Adobe.PPKLite After All AllOff AllOn AllPages Alpha Alt Alternate \
    AlternatePresentations Alternates Alternative And Angle Annot Annots \
    AntiAlias AnyOff AnyOn AppDefault Approved Art ArtBox Artifact Ascent \
    Aside Attached AuthEvent Author Auto AvgWidth BBox BG2 BPC Background \
    BackgroundColor Base BaseEncoding BaseFont BaseState BaseVersion \
    BaselineShift Bead Before BibEntry BitsPerComponent BitsPerCoordinate \
    BitsPerFlag BitsPerSample Black BlackIs1 BlackPoint BleedBox Blinds \
    Block BlockAlign BlockQuote Blue Border BorderColor BorderStyle \
    BorderThickness Both Bottom Bounds Box BoxColorInfo Btn Butt ByteRange \
    CCF CCITTFaxDecode CFM CIDFontType0 CIDFontType0C CIDFontType2 CIDSet \
    CIDSystemInfo CIDToGIDMap CMYK CMap CMapName CRLs CalGray CalRGB Cap \
    CapHeight Caption Caret Catalog Category Center CenterWindow Cert Certs \
    Changes CharProcs CharSet CheckSum Checked Circle ClassMap ClosedArrow \
    Code ColSpan Collection CollectionField CollectionItem CollectionSchema \
    CollectionSort CollectionSubitem Color ColorBurn ColorDodge ColorSpace \
    ColorTransform Colorants Colors Column ColumnCount ColumnGap \
    ColumnWidths Columns Comment Compatible Components Condensed Configs \
    ContactInfo Contents Coords Count Courier Courier-Bold \
    Courier-BoldOblique Courier-Oblique Cover CreationDate Creator \
    CreatorInfo CropBox Crypt Cyan DCT DCTDecode DOS DSS DW2 \
    DamagedRowsBeforeError Darken Dashed Data Decimal Decode DecodeParms \
    Default DefaultCMYK DefaultForPrinting DefaultGray DefaultRGB Desc \
    DescendantFonts Descent Design Dest DestOutputProfile \
    DestOutputProfileRef Dests DeviceCMYK DeviceGray DeviceN DeviceRGB \
    Diamond Difference Differences DigestMethod Direction Disc \
    DisplayDocTitle Dissolve Div DocMDP DocOpen DocTimeStamp Document \
    DocumentFragment Domain DotGain Dotted Double Draft Duplex \
    DuplexFlipLongEdge DuplexFlipShortEdge Dur EFF EFOpen \
    ETSI.CAdES.detached ETSI.RFC3161 EarlyChange EmbeddedFile EmbeddedFiles \
    Encode EncodedByteAlign Encoding Encrypt EncryptMetadata \
    EncryptedPayload End EndIndent EndOfBlock EndOfLine Enforce Event ExData \
    Exclude Exclusion Expanded Export ExportState ExtGState Extend Extends \
    ExtensionLevel Extensions ExtraCondensed ExtraExpanded FDecodeParms \
    FENote FFilter Fade False FieldMDP Fields Figure FileAttachment Filespec \
    Filter Final First FirstChar FirstPage Fit FitB FitBH FitBV FitH FitR \
    FitV FitWindow FixedPrint Flags FlateDecode Fly Font FontBBox \
    FontDescriptor FontFamily FontFile FontFile2 FontFile3 FontMatrix \
    FontName FontStretch FontWeight Footer Form FormData FormType Formula \
    FreeText FreeTextCallout FreeTextTypeWriter Frequency FullScreen \
    Function FunctionType Functions GTS_PDFA1 GTS_PDFX GTS_PDFXConformance \
    GTS_PDFXVersion Gamma Glitter GlyphOrientationVertical GoTo GoTo3DView \
    GoToE GoToR Graph Gray Green Groove Group Halftone HalftoneName \
    HalftoneType HardLight Header Headers Height Height2 Help Helv Helvetica \
    Helvetica-Bold Helvetica-BoldOblique Helvetica-Oblique Hidden Hide \
    HideMenubar HideToolbar HideWindowUI Highlight Hue ICCBased IDS IDTree \
    IRT Identity Identity-H Identity-V Image ImageB ImageC ImageI ImageMask \
    ImportData Include Index Indexed Info Ink InkList Inline InlineAlign \
    Insert Inset Intent Interpolate IsMap Isolated ItalicAngle JBIG2Decode \
    JBIG2Globals JPXDecode JavaScript Justify Key Keywords Kids Knockout L2R \
    LBody LLE LLO LZW LZWDecode Lab Lang Language Last LastChar LastModified \
    LastPage Launch Layout Lbl Leading Left Legal Length Length1 Length2 \
    Length3 Lighten Limits Line LineArrow LineDimension LineHeight \
    LineThrough Link List ListMode ListNumbering Location Lock Locked \
    LowerAlpha LowerRoman LrTb Luminosity MCID MCR MMType1 Mac \
    MacExpertEncoding MacRomanEncoding Magenta MarkInfo Marked Mask Matrix \
    Matte MaxLen MaxWidth Measure MediaBox Metadata Middle MissingWidth \
    MixingHints ModDate Movie Msg Multiply NChannel Name Named Names \
    Namespace Namespaces NeedAppearances NeedsRendering NewParagraph \
    NewWindow Next NextPage NonFullScreenPageMode NonStruct None Normal Not \
    Note NumCopies NumberFormat Nums OBJR OCG OCGs OCMD OCProperties OCSPs \
    OFF OPI OPM Obj ObjStm Off OneColumn Open OpenAction OpenArrow OpenType \
    Operation Opt Order Ordering Outlines OutputCondition \
    OutputConditionIdentifier OutputIntent OutputIntents Outset Overlay \
    OverlayText Overline PDF PDFDocEncoding Padding Page PageElement \
    PageLabel PageLabels PageLayout PageMode Pages Pagination PaintType \
    Panose Paperclip Paragraph Params Parent ParentTree ParentTreeNextKey \
    Part Path Pattern PatternType Perceptual Perms Phoneme PhoneticAlphabet \
    PickTrayByPDFSize PieceInfo Placement PolyLine Polygon PolygonCloud \
    Popup Poster Predictor Preferred PresSteps PreserveRB Prev PrevPage \
    Print PrintArea PrintClip PrintField PrintPageRange PrintScaling \
    PrintState PrinterMark PrintingOrder Private ProcSet Process Producer \
    Prop_AuthTime Prop_AuthType Prop_Build Properties Push PushPin \
    QuadPoints Quote R2L RBGroups RClosedArrow RGB ROpenArrow Range Reason \
    Recipients Rect Red Redact Ref Reference Registry RegistryName \
    RelativeColorimetric Rendition Renditions Repeat Requirements ResFork \
    ResetForm Resources RichMedia Ridge Right RlTb Role RoleMap RoleMapNS \
    Root Rotate Row RowSpan Rows Ruby RubyAlign RubyPosition RunLengthDecode \
    SMask SMaskInData Saturation Schema Scope Screen Sect SemiCondensed \
    SemiExpanded Separation SeparationInfo SetOCGState Shading ShadingType \
    Sig SigFieldLock SigFlags SigRef Simplex SinglePage Size Slash SoftLight \
    Solid Solidities Sound Source SpaceAfter SpaceBefore Span SpiderInfo \
    Split SpotFunction Square Squiggly Stamp Standard StandardEncoding Start \
    StartIndent State StateModel StdCF StemH StemV Stm StmF StmOwn StrF \
    StrikeOut Strong StructElem StructParent StructParents StructTreeRoot \
    Style Sub SubFilter Subj Subject SubmitForm Subtype Summary Supplement \
    Suspects Symbol TBody TBorderStyle TFoot THead TOC TOCI TPadding TR2 \
    Table Tabs Tag TbRl Template TemplateInstantiated Text TextAlign \
    TextDecorationColor TextDecorationThickness TextDecorationType \
    TextIndent Thread Threads Thumb TilingType Times-Bold Times-BoldItalic \
    Times-Italic Times-Roman Title ToUnicode Top Trans TransferFunction \
    TransformMethod TransformParams Transparency TrapNet Trapped TrimBox \
    True TrueType TwoColumnLeft TwoColumnRight TwoPageLeft TwoPageRight Type \
    Type0 Type1 Type1C Type3 UCR UCR2 UR3 URI URLS UltraCondensed \
    UltraExpanded Unchanged Uncover Underline Unix Unknown Unspecified \
    UpperAlpha UpperRoman Usage UseAttachments UseCMap UseNone UseOC \
    UseOutlines UseThumbs User UserProperties UserUnit VRI Version Vertices \
    VerticesPerRow View ViewArea ViewClip ViewState ViewerPreferences \
    Viewport VisiblePages WMode Warichu Watermark WhitePoint Widget Width \
    Width2 Widths Win WinAnsiEncoding Wipe WritingMode XFA XHeight XML \
    XObject XRef XRefStm XStep XYZ Xsquare YStep Yellow Yes Ysquare ZaDb \
    ZapfDingbats Zoom adbe.pkcs7.detached adbe.pkcs7.sha1 adbe.x509.rsa_sha1";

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
                let new: Vec<Option<Object>> = items.iter().map(|item| self.clean(item)).collect();
                return new.iter().any(Option::is_some).then(|| {
                    let pairs = new.into_iter().zip(items);
                    Object::Array(pairs.map(|(new, old)| new.unwrap_or(old.clone())).collect())
                });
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
        let mut new = Dict::new();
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
            new.insert(
                new_key.unwrap_or_else(|| key.clone()),
                new_value.unwrap_or_else(|| value.clone()),
            );
        }
        changed.then_some(new)
    }
}
