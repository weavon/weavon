macro_rules! family {
    ($(#[$meta:meta])* pub(crate) enum $family:ident { $($variant:ident $name:literal)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(
            clippy::enum_variant_names,
            reason = "a variant has the name of its primitive"
        )]
        pub(crate) enum $family {
            $(#[doc = concat!("`\\", $name, "`.")] $variant,)*
        }

        impl $family {
            const NAMES: &'static str = concat!($($name, "\n",)*);
            pub(crate) const ALL: &'static [$family] = &[$($family::$variant,)*];

            /// The name of the primitive, with no escape character.
            pub(crate) fn name(self) -> &'static str {
                Self::NAMES.split('\n').nth(self as usize).unwrap_or_default()
            }
        }
    };
}

family! {
    pub(crate) enum Expand {
        ExpandAfter "expandafter"
        NoExpand "noexpand"
        CsName "csname"
        String "string"
        Meaning "meaning"
        The "the"
        Number "number"
        RomanNumeral "romannumeral"
        JobName "jobname"
        FontName "fontname"
        FontSize "pdffontsize"
        Input "input"
        EndInput "endinput"
        Unless "unless"
        Unexpanded "unexpanded"
        Detokenize "detokenize"
        ScanTokens "scantokens"
        Expanded "expanded"
        StringCompare "pdfstrcmp"
        PatternMatch "pdfmatch"
        LastMatch "pdflastmatch"
        MdFiveSum "pdfmdfivesum"
        LeftMarginKern "leftmarginkern"
        RightMarginKern "rightmarginkern"
        EscapeString "pdfescapestring"
        EscapeName "pdfescapename"
        EscapeHex "pdfescapehex"
        UnescapeHex "pdfunescapehex"
        FileSize "pdffilesize"
        FileDate "pdffilemoddate"
        FileDump "pdffiledump"
        CreationDate "pdfcreationdate"
        PdfTexRevision "pdftexrevision"
        Banner "pdftexbanner"
        Primitive "pdfprimitive"
        ColorStackInit "pdfcolorstackinit"
        PageReference "pdfpageref"
        FormName "pdfxformname"
        ImageBounds "pdfximagebbox"
        FontResource "pdffontname"
        FontObject "pdffontobjnum"
        InsertHeight "pdfinsertht"
        UniformDeviate "pdfuniformdeviate"
        NormalDeviate "pdfnormaldeviate"
        Revision "eTeXrevision"
        Else "else"
        Or "or"
        Fi "fi"
        TopMark "topmark"
        FirstMark "firstmark"
        BotMark "botmark"
        SplitFirstMark "splitfirstmark"
        SplitBotMark "splitbotmark"
        TopMarks "topmarks"
        FirstMarks "firstmarks"
        BotMarks "botmarks"
        SplitFirstMarks "splitfirstmarks"
        SplitBotMarks "splitbotmarks"
    }
}

family! {
    /// The conditionals, in the order of the e-TeX command `\currentiftype`.
    pub(crate) enum Test {
        If "if"
        IfCat "ifcat"
        IfNum "ifnum"
        IfDim "ifdim"
        IfOdd "ifodd"
        IfVMode "ifvmode"
        IfHMode "ifhmode"
        IfMMode "ifmmode"
        IfInner "ifinner"
        IfVoid "ifvoid"
        IfHBox "ifhbox"
        IfVBox "ifvbox"
        IfX "ifx"
        IfEof "ifeof"
        IfTrue "iftrue"
        IfFalse "iffalse"
        IfCase "ifcase"
        IfDefined "ifdefined"
        IfCsName "ifcsname"
        IfFontChar "iffontchar"
        IfInCsName "ifincsname"
        IfPrimitive "ifpdfprimitive"
        IfAbsNum "ifpdfabsnum"
        IfAbsDim "ifpdfabsdim"
    }
}

family! {
    pub(crate) enum IntParam {
        PreTolerance "pretolerance"
        Tolerance "tolerance"
        LinePenalty "linepenalty"
        HyphenPenalty "hyphenpenalty"
        ExHyphenPenalty "exhyphenpenalty"
        ClubPenalty "clubpenalty"
        WidowPenalty "widowpenalty"
        DisplayWidowPenalty "displaywidowpenalty"
        BrokenPenalty "brokenpenalty"
        BinOpPenalty "binoppenalty"
        RelPenalty "relpenalty"
        PreDisplayPenalty "predisplaypenalty"
        PostDisplayPenalty "postdisplaypenalty"
        InterLinePenalty "interlinepenalty"
        DoubleHyphenDemerits "doublehyphendemerits"
        FinalHyphenDemerits "finalhyphendemerits"
        AdjDemerits "adjdemerits"
        Mag "mag"
        DelimiterFactor "delimiterfactor"
        Looseness "looseness"
        Time "time"
        Day "day"
        Month "month"
        Year "year"
        ShowBoxBreadth "showboxbreadth"
        ShowBoxDepth "showboxdepth"
        HBadness "hbadness"
        VBadness "vbadness"
        Pausing "pausing"
        TracingOnline "tracingonline"
        TracingMacros "tracingmacros"
        TracingStats "tracingstats"
        TracingParagraphs "tracingparagraphs"
        TracingPages "tracingpages"
        TracingOutput "tracingoutput"
        TracingLostChars "tracinglostchars"
        TracingCommands "tracingcommands"
        TracingRestores "tracingrestores"
        UcHyph "uchyph"
        OutputPenalty "outputpenalty"
        MaxDeadCycles "maxdeadcycles"
        HangAfter "hangafter"
        FloatingPenalty "floatingpenalty"
        GlobalDefs "globaldefs"
        Fam "fam"
        EscapeChar "escapechar"
        DefaultHyphenChar "defaulthyphenchar"
        DefaultSkewChar "defaultskewchar"
        EndLineChar "endlinechar"
        NewLineChar "newlinechar"
        Language "language"
        LeftHyphenMin "lefthyphenmin"
        RightHyphenMin "righthyphenmin"
        HoldingInserts "holdinginserts"
        ErrorContextLines "errorcontextlines"
        TracingAssigns "tracingassigns"
        TracingGroups "tracinggroups"
        TracingIfs "tracingifs"
        TracingScanTokens "tracingscantokens"
        TracingNesting "tracingnesting"
        PreDisplayDirection "predisplaydirection"
        LastLineFit "lastlinefit"
        SavingVDiscards "savingvdiscards"
        SavingHyphCodes "savinghyphcodes"
        TeXXeTState "TeXXeTstate"
        PdfOutput "pdfoutput"
        ProtrudeChars "pdfprotrudechars"
        AdjustSpacing "pdfadjustspacing"
        AdjustInterwordGlue "pdfadjustinterwordglue"
        PrependKern "pdfprependkern"
        AppendKern "pdfappendkern"
        TracingFonts "pdftracingfonts"
        ParTokenContext "partokencontext"
        PdfMajorVersion "pdfmajorversion"
        PdfMinorVersion "pdfminorversion"
        PdfCompressLevel "pdfcompresslevel"
        PdfObjCompressLevel "pdfobjcompresslevel"
        PdfDecimalDigits "pdfdecimaldigits"
        PdfPageBox "pdfpagebox"
        PdfForcePageBox "pdfforcepagebox"
        PdfAlwaysUsePageBox "pdfoptionalwaysusepdfpagebox"
        PdfInclusionErrorLevel "pdfinclusionerrorlevel"
        PdfInclusionCopyFonts "pdfinclusioncopyfonts"
        PdfImageResolution "pdfimageresolution"
        PdfImageHiColor "pdfimagehicolor"
        PdfImageApplyGamma "pdfimageapplygamma"
        PdfImageGamma "pdfimagegamma"
        PdfGamma "pdfgamma"
        PdfPkResolution "pdfpkresolution"
        PdfUniqueResName "pdfuniqueresname"
        PdfGenToUnicode "pdfgentounicode"
        PdfDraftMode "pdfdraftmode"
        PdfMoveChars "pdfmovechars"
        PdfOmitCharSet "pdfomitcharset"
        PdfOmitInfoDict "pdfomitinfodict"
        PdfOmitProcSet "pdfomitprocset"
        PdfInfoOmitDate "pdfinfoomitdate"
        PdfSuppressPtexInfo "pdfsuppressptexinfo"
        PdfSuppressDupDest "pdfsuppresswarningdupdest"
        PdfSuppressDupMap "pdfsuppresswarningdupmap"
        PdfSuppressPageGroup "pdfsuppresswarningpagegroup"
    }
}

family! {
    pub(crate) enum DimenParam {
        ParIndent "parindent"
        MathSurround "mathsurround"
        LineSkipLimit "lineskiplimit"
        HSize "hsize"
        VSize "vsize"
        MaxDepth "maxdepth"
        SplitMaxDepth "splitmaxdepth"
        BoxMaxDepth "boxmaxdepth"
        HFuzz "hfuzz"
        VFuzz "vfuzz"
        DelimiterShortfall "delimitershortfall"
        NullDelimiterSpace "nulldelimiterspace"
        ScriptSpace "scriptspace"
        PreDisplaySize "predisplaysize"
        DisplayWidth "displaywidth"
        DisplayIndent "displayindent"
        OverfullRule "overfullrule"
        HangIndent "hangindent"
        HOffset "hoffset"
        VOffset "voffset"
        EmergencyStretch "emergencystretch"
        PdfPxDimen "pdfpxdimen"
        PdfPageWidth "pdfpagewidth"
        PdfPageHeight "pdfpageheight"
        PdfHOrigin "pdfhorigin"
        PdfVOrigin "pdfvorigin"
        PdfLinkMargin "pdflinkmargin"
        PdfDestMargin "pdfdestmargin"
        PdfThreadMargin "pdfthreadmargin"
        PdfFirstLineHeight "pdffirstlineheight"
        PdfLastLineDepth "pdflastlinedepth"
        PdfEachLineHeight "pdfeachlineheight"
        PdfEachLineDepth "pdfeachlinedepth"
        PdfIgnoredDimen "pdfignoreddimen"
    }
}

family! {
    /// The last three have math units.
    pub(crate) enum GlueParam {
        LineSkip "lineskip"
        BaselineSkip "baselineskip"
        ParSkip "parskip"
        AboveDisplaySkip "abovedisplayskip"
        BelowDisplaySkip "belowdisplayskip"
        AboveDisplayShortSkip "abovedisplayshortskip"
        BelowDisplayShortSkip "belowdisplayshortskip"
        LeftSkip "leftskip"
        RightSkip "rightskip"
        TopSkip "topskip"
        SplitTopSkip "splittopskip"
        TabSkip "tabskip"
        SpaceSkip "spaceskip"
        XSpaceSkip "xspaceskip"
        ParFillSkip "parfillskip"
        ThinMuSkip "thinmuskip"
        MedMuSkip "medmuskip"
        ThickMuSkip "thickmuskip"
    }
}

family! {
    pub(crate) enum ToksParam {
        Output "output"
        EveryPar "everypar"
        EveryMath "everymath"
        EveryDisplay "everydisplay"
        EveryHBox "everyhbox"
        EveryVBox "everyvbox"
        EveryJob "everyjob"
        EveryCr "everycr"
        ErrHelp "errhelp"
        EveryEof "everyeof"
        PdfPageAttr "pdfpageattr"
        PdfPagesAttr "pdfpagesattr"
        PdfPageResources "pdfpageresources"
        PdfPkMode "pdfpkmode"
    }
}

family! {
    pub(crate) enum CodeTable {
        Cat "catcode"
        Lower "lccode"
        Upper "uccode"
        SpaceFactor "sfcode"
        Math "mathcode"
        Delimiter "delcode"
    }
}

family! {
    /// The values of the characters of a font. An assignment to them is always
    /// global.
    pub(crate) enum FontTable {
        LeftProtrusion "lpcode"
        RightProtrusion "rpcode"
        Expansion "efcode"
        SpaceWidth "knbscode"
        SpaceStretch "stbscode"
        SpaceShrink "shbscode"
        KernBefore "knbccode"
        KernAfter "knaccode"
    }
}

family! {
    pub(crate) enum Registers {
        Count "count"
        Dimen "dimen"
        Skip "skip"
        MuSkip "muskip"
        Toks "toks"
    }
}

family! {
    pub(crate) enum Shorthand {
        Char "chardef"
        MathChar "mathchardef"
        Count "countdef"
        Dimen "dimendef"
        Skip "skipdef"
        MuSkip "muskipdef"
        Toks "toksdef"
    }
}

family! {
    pub(crate) enum Definition {
        Def "def"
        GDef "gdef"
        EDef "edef"
        XDef "xdef"
    }
}

family! {
    pub(crate) enum Prefix {
        Global "global"
        Long "long"
        Outer "outer"
        Protected "protected"
    }
}

family! {
    pub(crate) enum Arithmetic {
        Advance "advance"
        Multiply "multiply"
        Divide "divide"
    }
}

family! {
    pub(crate) enum MathFont {
        Text "textfont"
        Script "scriptfont"
        ScriptScript "scriptscriptfont"
    }
}

family! {
    pub(crate) enum BoxSize {
        Width "wd"
        Height "ht"
        Depth "dp"
    }
}

family! {
    pub(crate) enum Shape {
        ParShape "parshape"
        InterLinePenalties "interlinepenalties"
        ClubPenalties "clubpenalties"
        WidowPenalties "widowpenalties"
        DisplayWidowPenalties "displaywidowpenalties"
    }
}

family! {
    /// The integers that belong to the page builder or to the paragraph
    /// builder. An assignment to them is always global.
    pub(crate) enum PageInt {
        SpaceFactor "spacefactor"
        PrevGraf "prevgraf"
        DeadCycles "deadcycles"
        InsertPenalties "insertpenalties"
        InteractionMode "interactionmode"
    }
}

family! {
    /// The dimensions that belong to the page builder. An assignment to them
    /// is always global.
    pub(crate) enum PageDimen {
        PrevDepth "prevdepth"
        Goal "pagegoal"
        Total "pagetotal"
        Stretch "pagestretch"
        FilStretch "pagefilstretch"
        FillStretch "pagefillstretch"
        FilllStretch "pagefilllstretch"
        Shrink "pageshrink"
        Depth "pagedepth"
    }
}

family! {
    pub(crate) enum Assign {
        Let "let"
        FutureLet "futurelet"
        Read "read"
        ReadLine "readline"
        Font "font"
        FontDimen "fontdimen"
        HyphenChar "hyphenchar"
        SkewChar "skewchar"
        CopyFont "pdfcopyfont"
        LetterSpaceFont "letterspacefont"
        FontExpand "pdffontexpand"
        GlyphToUnicode "pdfglyphtounicode"
        NoLigatures "pdfnoligatures"
        BatchMode "batchmode"
        NonStopMode "nonstopmode"
        ScrollMode "scrollmode"
        ErrorStopMode "errorstopmode"
    }
}

family! {
    pub(crate) enum Query {
        InputLineNo "inputlineno"
        Badness "badness"
        LastPenalty "lastpenalty"
        LastKern "lastkern"
        LastSkip "lastskip"
        LastNodeType "lastnodetype"
        Version "eTeXversion"
        PdfTexVersion "pdftexversion"
        ShellEscape "pdfshellescape"
        LastXPosition "pdflastxpos"
        LastYPosition "pdflastypos"
        LastObject "pdflastobj"
        LastForm "pdflastxform"
        LastImage "pdflastximage"
        LastImagePages "pdflastximagepages"
        LastImageDepth "pdflastximagecolordepth"
        LastAnnotation "pdflastannot"
        LastLink "pdflastlink"
        ReturnValue "pdfretval"
        RandomSeed "pdfrandomseed"
        ElapsedTime "pdfelapsedtime"
        GroupLevel "currentgrouplevel"
        GroupType "currentgrouptype"
        IfLevel "currentiflevel"
        IfType "currentiftype"
        IfBranch "currentifbranch"
        GlueStretch "gluestretch"
        GlueShrink "glueshrink"
        GlueStretchOrder "gluestretchorder"
        GlueShrinkOrder "glueshrinkorder"
        GlueToMu "gluetomu"
        MuToGlue "mutoglue"
        NumExpr "numexpr"
        DimExpr "dimexpr"
        GlueExpr "glueexpr"
        MuExpr "muexpr"
        ParShapeLength "parshapelength"
        ParShapeIndent "parshapeindent"
        ParShapeDimen "parshapedimen"
        FontCharWidth "fontcharwd"
        FontCharHeight "fontcharht"
        FontCharDepth "fontchardp"
        FontCharItalic "fontcharic"
    }
}

family! {
    pub(crate) enum Action {
        Relax "relax"
        BeginGroup "begingroup"
        EndGroup "endgroup"
        EndCsName "endcsname"
        AfterAssignment "afterassignment"
        AfterGroup "aftergroup"
        IgnoreSpaces "ignorespaces"
        Message "message"
        ErrMessage "errmessage"
        UpperCase "uppercase"
        LowerCase "lowercase"
        OpenIn "openin"
        CloseIn "closein"
        Immediate "immediate"
        ParTokenName "partokenname"
        SetRandomSeed "pdfsetrandomseed"
        ResetTimer "pdfresettimer"
        Par "par"
        End "end"
        Dump "dump"
        Show "show"
        ShowThe "showthe"
        ShowTokens "showtokens"
        ShowBox "showbox"
        ShowLists "showlists"
        ShowGroups "showgroups"
        ShowIfs "showifs"
    }
}

family! {
    pub(crate) enum Command {
        SetBox "setbox"
        Box "box"
        Copy "copy"
        LastBox "lastbox"
        VSplit "vsplit"
        VTop "vtop"
        VBox "vbox"
        HBox "hbox"
        VCenter "vcenter"
        HAlign "halign"
        VAlign "valign"
        NoAlign "noalign"
        Omit "omit"
        Span "span"
        Cr "cr"
        CrCr "crcr"
        Insert "insert"
        VAdjust "vadjust"
        ShipOut "shipout"
        Leaders "leaders"
        CLeaders "cleaders"
        XLeaders "xleaders"
        MoveLeft "moveleft"
        MoveRight "moveright"
        Raise "raise"
        Lower "lower"
        UnHBox "unhbox"
        UnHCopy "unhcopy"
        UnVBox "unvbox"
        UnVCopy "unvcopy"
        PageDiscards "pagediscards"
        SplitDiscards "splitdiscards"
        HSkip "hskip"
        HFil "hfil"
        HFill "hfill"
        HSs "hss"
        HFilNeg "hfilneg"
        VSkip "vskip"
        VFil "vfil"
        VFill "vfill"
        VSs "vss"
        VFilNeg "vfilneg"
        MSkip "mskip"
        Kern "kern"
        MKern "mkern"
        Penalty "penalty"
        UnPenalty "unpenalty"
        UnKern "unkern"
        UnSkip "unskip"
        HRule "hrule"
        VRule "vrule"
        Indent "indent"
        NoIndent "noindent"
        Char "char"
        ControlSpace " "
        Accent "accent"
        ItalicCorrection "/"
        Hyphen "-"
        Discretionary "discretionary"
        NoBoundary "noboundary"
        QuitVMode "quitvmode"
        SetLanguage "setlanguage"
        BeginL "beginL"
        EndL "endL"
        BeginR "beginR"
        EndR "endR"
        Mark "mark"
        Marks "marks"
        Special "special"
        SavePosition "pdfsavepos"
        Write "write"
        OpenOut "openout"
        CloseOut "closeout"
        Hyphenation "hyphenation"
        Patterns "patterns"
        MathChar "mathchar"
        MathAccent "mathaccent"
        Radical "radical"
        Delimiter "delimiter"
        MathChoice "mathchoice"
        MathOrd "mathord"
        MathOp "mathop"
        MathBin "mathbin"
        MathRel "mathrel"
        MathOpen "mathopen"
        MathClose "mathclose"
        MathPunct "mathpunct"
        MathInner "mathinner"
        Underline "underline"
        Overline "overline"
        Limits "limits"
        NoLimits "nolimits"
        DisplayLimits "displaylimits"
        DisplayStyle "displaystyle"
        TextStyle "textstyle"
        ScriptStyle "scriptstyle"
        ScriptScriptStyle "scriptscriptstyle"
        NonScript "nonscript"
        Over "over"
        Atop "atop"
        Above "above"
        OverWithDelims "overwithdelims"
        AtopWithDelims "atopwithdelims"
        AboveWithDelims "abovewithdelims"
        Left "left"
        Middle "middle"
        Right "right"
        EqNo "eqno"
        LEqNo "leqno"
    }
}

family! {
    /// The commands that write a PDF file. pdfTeX stops at each of them when
    /// `\pdfoutput` is zero.
    pub(crate) enum PdfMode {
        Literal "pdfliteral"
        ColorStack "pdfcolorstack"
        SetMatrix "pdfsetmatrix"
        Save "pdfsave"
        Restore "pdfrestore"
        Object "pdfobj"
        RefObject "pdfrefobj"
        Form "pdfxform"
        RefForm "pdfrefxform"
        Image "pdfximage"
        RefImage "pdfrefximage"
        Annotation "pdfannot"
        StartLink "pdfstartlink"
        EndLink "pdfendlink"
        Outline "pdfoutline"
        Destination "pdfdest"
        Thread "pdfthread"
        StartThread "pdfstartthread"
        EndThread "pdfendthread"
        Info "pdfinfo"
        Catalog "pdfcatalog"
        Names "pdfnames"
        Trailer "pdftrailer"
        TrailerId "pdftrailerid"
        MapFile "pdfmapfile"
        MapLine "pdfmapline"
        FontAttr "pdffontattr"
        IncludeChars "pdfincludechars"
        SpaceFont "pdfspacefont"
        InterwordSpaceOn "pdfinterwordspaceon"
        InterwordSpaceOff "pdfinterwordspaceoff"
        FakeSpace "pdffakespace"
        RunningLinkOn "pdfrunninglinkon"
        RunningLinkOff "pdfrunninglinkoff"
        SnapY "pdfsnapy"
        SnapYComp "pdfsnapycomp"
        SnapRefPoint "pdfsnaprefpoint"
        NoBuiltinToUnicode "pdfnobuiltintounicode"
    }
}

macro_rules! primitives {
    ($($family:ident)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Primitive {
            $($family($family),)*
        }

        impl Primitive {
            pub(crate) fn name(self) -> &'static str {
                match self { $(Primitive::$family(code) => code.name(),)* }
            }

            pub(crate) fn number(self) -> u16 {
                let mut before = 0;
                $(
                    if let Primitive::$family(code) = self {
                        return before + code as u16;
                    }
                    before += $family::ALL.len() as u16;
                )*
                before
            }

            pub(crate) fn from_number(number: u16) -> Option<Primitive> {
                let mut rest = usize::from(number);
                $(
                    if let Some(code) = $family::ALL.get(rest) {
                        return Some(Primitive::$family(*code));
                    }
                    rest -= $family::ALL.len();
                )*
                let _ = rest;
                None
            }

            pub(crate) fn with_name(name: &str) -> Option<Primitive> {
                $(
                    let index = $family::NAMES.split('\n').position(|own| own == name);
                    if let Some(code) = index.and_then(|index| $family::ALL.get(index)) {
                        return Some(Primitive::$family(*code));
                    }
                )*
                None
            }

            pub(crate) fn try_each<E>(
                mut add: impl FnMut(&'static str, Primitive) -> Result<(), E>,
            ) -> Result<(), E> {
                $(for (name, code) in $family::NAMES.split('\n').zip($family::ALL) {
                    add(name, Primitive::$family(*code))?;
                })*
                Ok(())
            }
        }
    };
}

primitives! {
    Expand Test IntParam DimenParam GlueParam ToksParam CodeTable FontTable Registers Shorthand
    Definition Prefix Arithmetic MathFont BoxSize Shape PageInt PageDimen Assign Query
    Action Command PdfMode
}
