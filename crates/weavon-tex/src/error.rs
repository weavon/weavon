use std::fmt;
use std::rc::Rc;

/// A limit of [`Limits`](crate::Limits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// [`Limits::steps`](crate::Limits::steps).
    Steps,
    /// [`Limits::nesting`](crate::Limits::nesting).
    Nesting,
    /// [`Limits::input_depth`](crate::Limits::input_depth).
    InputDepth,
    /// [`Limits::pending_tokens`](crate::Limits::pending_tokens).
    PendingTokens,
    /// [`Limits::saved_values`](crate::Limits::saved_values).
    SavedValues,
    /// [`Limits::open_blocks`](crate::Limits::open_blocks).
    OpenBlocks,
    /// [`Limits::names`](crate::Limits::names).
    Names,
    /// [`Limits::live_bytes`](crate::Limits::live_bytes).
    LiveBytes,
    /// [`Limits::output_bytes`](crate::Limits::output_bytes).
    OutputBytes,
    /// [`Limits::box_nesting`](crate::Limits::box_nesting).
    BoxNesting,
    /// [`Limits::problems`](crate::Limits::problems).
    Problems,
    /// [`Limits::deadline`](crate::Limits::deadline).
    Deadline,
}

/// The reason that a run stopped before the end of its input. The engine
/// cannot continue after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    /// The run reached a limit.
    Limit(Limit),
    /// The run reached a command that only writes a PDF file, for example
    /// `\pdfximage`. pdfTeX also stops here when `\pdfoutput` is zero.
    PdfMode,
    /// A thread cancelled the token of [`Config::cancel`](crate::Config::cancel).
    Cancelled,
}

impl fmt::Display for Halt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let limit = match self {
            Halt::Limit(limit) => limit,
            Halt::PdfMode => return f.write_str("the TeX run needs the PDF mode of pdfTeX"),
            Halt::Cancelled => return f.write_str("the TeX run is cancelled"),
        };
        let name = match limit {
            Limit::Steps => "steps",
            Limit::Nesting => "nested expansions",
            Limit::InputDepth => "open token lists and files",
            Limit::PendingTokens => "tokens that wait",
            Limit::SavedValues => "saved values",
            Limit::OpenBlocks => "open groups or conditionals",
            Limit::Names => "control sequence names",
            Limit::LiveBytes => "bytes in memory",
            Limit::OutputBytes => "bytes of output",
            Limit::BoxNesting => "boxes in boxes",
            Limit::Problems => "problems",
            Limit::Deadline => return f.write_str("the TeX run reached its deadline"),
        };
        write!(f, "the TeX run reached the limit of {name}")
    }
}

impl std::error::Error for Halt {}

macro_rules! problems {
    ($($variant:ident $text:literal)*) => {
        /// The kind of a [`Diagnostic`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Problem {
            $(#[doc = concat!($text, ".")] $variant,)*
        }

        impl Problem {
            /// The text of the kind, with no detail.
            pub fn text(self) -> &'static str {
                match self { $(Problem::$variant => $text,)* }
            }
        }
    };
}

problems! {
    UndefinedControlSequence "Undefined control sequence"
    WrongUse "Use of a macro does not match its definition"
    ArgumentBrace "Argument of a macro has an extra right brace"
    ParagraphInArgument "Paragraph ended before the arguments of a macro were complete"
    EndInScan "The input ended or an outer macro came before a scan was complete"
    ParameterOrder "Parameters must have the numbers 1 to 9 in order"
    ParameterNumber "Illegal parameter number in a macro definition"
    MissingLeftBrace "Missing left brace"
    MissingEndCsName "Missing \\endcsname"
    MissingControlSequence "Missing control sequence"
    MissingNumber "Missing number, treated as zero"
    MissingRelation "Missing relation, treated as an equals sign"
    MissingTo "Missing `to`"
    BadCharacterConstant "Improper alphabetic constant"
    NumberTooBig "Number too big"
    DimensionTooLarge "Dimension too large"
    BadUnit "Illegal unit of measure"
    MixedUnits "Incompatible glue units"
    BadMagnification "\\mag has a different value or is not from 1 to 32768"
    BadRegister "Bad register code"
    BadCode "Invalid code"
    ArithmeticOverflow "Arithmetic overflow"
    MissingParenthesis "Missing right parenthesis in an expression"
    ExtraElse "Extra \\else, \\or or \\fi"
    BadUnless "\\unless needs a conditional that is true or false"
    IncompleteConditional "The input ended in a conditional"
    IncompleteGroup "The input ended in a group"
    ExtraGroupEnd "The end of a group does not match its start"
    NotAllowed "The command is not allowed here"
    BadPrefix "A prefix cannot apply to this command"
    InvalidCharacter "The input has an invalid character"
    FileNotFound "File not found"
    NoTerminal "\\read needs a terminal, and a run has no terminal"
    BadWrite "\\write needs a balanced text"
    MissingFont "Missing font identifier"
    MissingBox "Missing box"
    MissingMathShift "Missing math shift character"
    MissingDelimiter "Missing delimiter"
    BadFont "The metrics of a font are not correct"
    LeadersWithoutGlue "Leaders not followed by proper glue"
    IncompatibleList "The list of a box does not agree with the current list"
    InsertPage "\\insert255 is not possible"
    ImproperDiscretionary "Improper discretionary list"
    MathDiscretionary "Illegal math \\discretionary"
    LongDiscretionary "Discretionary list is too long"
    InfiniteShrink "Infinite glue shrinkage"
    BadHyphenation "Improper \\hyphenation"
    BadPatterns "Bad \\patterns"
    BadMatchPattern "Invalid pattern of \\pdfmatch"
    LatePatterns "Too late for \\patterns"
    DuplicatePattern "Duplicate pattern"
    NotLetter "Not a letter"
    InsertNeedsVBox "Insertions can only be added to a vbox"
    SplitNeedsVBox "\\vsplit needs a \\vbox"
    PageBoxNotVoid "\\box255 is not void"
    PageBoxNotUsed "Output routine did not use all of \\box255"
    OutputLoop "The output routine did not ship a page many times"
    UnbalancedOutput "Unbalanced output routine"
    HugePage "Huge page cannot be shipped out"
    ImproperAlignment "Improper \\halign inside math"
    MissingParameter "Missing # in alignment preamble"
    TwoParameters "Only one # is allowed per tab"
    InterwovenAlignment "Interwoven alignment preambles are not allowed"
    ExtraTab "Extra alignment tab"
    MisplacedTab "Misplaced alignment tab, \\cr or \\span"
    MissingRowEnd "Missing \\cr"
    DoubleSuperscript "Double superscript"
    DoubleSubscript "Double subscript"
    MissingMathFonts "Math formula deleted because of insufficient fonts"
    UndefinedFamily "A math font family has no font"
    AmbiguousFraction "Ambiguous fraction"
    MisplacedLimits "Limit controls must follow a math operator"
    ExtraFence "Extra \\middle or \\right"
    BadSpecial "Incorrect \\special for a drawing, a color or a character"
    NeedsPdfMode "The command is only for the PDF mode of pdfTeX"
    LatePdfOutput "\\pdfoutput can only change before the first page"
    MissingObject "The object of the PDF file does not exist"
    BadPdfOperand "Incorrect or missing operand of a command of the PDF mode"
    BadColorStack "Unknown color stack, or a missing action for it"
    EmptyColorStack "The color stack has no color to pop"
    BadImage "The engine cannot read the picture"
    UnbalancedSave "\\pdfsave and \\pdfrestore do not agree"
    UnbalancedLink "\\pdfendlink without \\pdfstartlink"
    MarkInForm "A link, an annotation or a destination cannot be in a form"
    ErrorMessage "\\errmessage"
}

#[derive(Debug)]
pub(crate) struct ClippedDetail {
    text: String,
    room: usize,
}

impl ClippedDetail {
    const MAX_CHARS: usize = 1_000;

    pub(crate) fn new() -> ClippedDetail {
        ClippedDetail {
            text: String::new(),
            room: Self::MAX_CHARS,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.text.len()
    }

    pub(crate) fn into_text(self) -> String {
        self.text
    }
}

impl fmt::Write for ClippedDetail {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if let Some((end, _)) = text.char_indices().nth(self.room) {
            self.text.push_str(&text[..end]);
            self.room = 0;
            return Err(fmt::Error);
        }
        self.text.push_str(text);
        self.room -= text.chars().count();
        Ok(())
    }
}

/// One problem that a run reported and recovered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// The kind of the problem.
    pub problem: Problem,
    /// The token, the name or the text that has the problem.
    pub detail: String,
    /// The name of the input file.
    pub file: Rc<str>,
    /// The line in the input file. The first line is 1.
    pub line: u32,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.problem.text())?;
        if !self.detail.is_empty() {
            write!(f, ": {}", self.detail)?;
        }
        Ok(())
    }
}
