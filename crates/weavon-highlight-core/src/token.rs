//! Token types and highlighted lines.

/// The kind of a highlighted token. `Keyword` corresponds to `dsKeyword` in
/// a KDE syntax definition, and so on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TokenType {
    /// `dsKeyword`.
    Keyword,
    /// `dsDataType`.
    DataType,
    /// `dsDecVal`.
    DecVal,
    /// `dsBaseN`.
    BaseN,
    /// `dsFloat`.
    Float,
    /// `dsConstant`.
    Constant,
    /// `dsChar`.
    Char,
    /// `dsSpecialChar`.
    SpecialChar,
    /// `dsString`.
    String,
    /// `dsVerbatimString`.
    VerbatimString,
    /// `dsSpecialString`.
    SpecialString,
    /// `dsImport`.
    Import,
    /// `dsComment`.
    Comment,
    /// `dsDocumentation`.
    Documentation,
    /// `dsAnnotation`.
    Annotation,
    /// `dsCommentVar`.
    CommentVar,
    /// `dsOthers`.
    Other,
    /// `dsFunction`.
    Function,
    /// `dsVariable`.
    Variable,
    /// `dsControlFlow`.
    ControlFlow,
    /// `dsOperator`.
    Operator,
    /// `dsBuiltIn`.
    BuiltIn,
    /// `dsExtension`.
    Extension,
    /// `dsPreprocessor`.
    Preprocessor,
    /// `dsAttribute`.
    Attribute,
    /// `dsRegionMarker`.
    RegionMarker,
    /// `dsInformation`.
    Information,
    /// `dsWarning`.
    Warning,
    /// `dsAlert`.
    Alert,
    /// `dsError`.
    Error,
    /// `dsNormal`.
    Normal,
}

impl TokenType {
    /// Each token type, in the order of declaration.
    pub const ALL: [TokenType; 31] = [
        TokenType::Keyword,
        TokenType::DataType,
        TokenType::DecVal,
        TokenType::BaseN,
        TokenType::Float,
        TokenType::Constant,
        TokenType::Char,
        TokenType::SpecialChar,
        TokenType::String,
        TokenType::VerbatimString,
        TokenType::SpecialString,
        TokenType::Import,
        TokenType::Comment,
        TokenType::Documentation,
        TokenType::Annotation,
        TokenType::CommentVar,
        TokenType::Other,
        TokenType::Function,
        TokenType::Variable,
        TokenType::ControlFlow,
        TokenType::Operator,
        TokenType::BuiltIn,
        TokenType::Extension,
        TokenType::Preprocessor,
        TokenType::Attribute,
        TokenType::RegionMarker,
        TokenType::Information,
        TokenType::Warning,
        TokenType::Alert,
        TokenType::Error,
        TokenType::Normal,
    ];

    /// The name without the suffix `Tok`, as in a JSON style.
    ///
    /// ```
    /// use weavon_highlight_core::TokenType;
    /// assert_eq!(TokenType::DecVal.name(), "DecVal");
    /// ```
    #[inline(never)]
    pub fn name(self) -> &'static str {
        const NAMES: weavon_ast::keyword::Column = weavon_ast::word_column!([
            "Keyword",
            "DataType",
            "DecVal",
            "BaseN",
            "Float",
            "Constant",
            "Char",
            "SpecialChar",
            "String",
            "VerbatimString",
            "SpecialString",
            "Import",
            "Comment",
            "Documentation",
            "Annotation",
            "CommentVar",
            "Other",
            "Function",
            "Variable",
            "ControlFlow",
            "Operator",
            "BuiltIn",
            "Extension",
            "Preprocessor",
            "Attribute",
            "RegionMarker",
            "Information",
            "Warning",
            "Alert",
            "Error",
            "Normal",
        ]);
        NAMES.get(self as usize)
    }

    /// Finds a token type by its name without the suffix `Tok`.
    ///
    /// ```
    /// use weavon_highlight_core::TokenType;
    /// assert_eq!(TokenType::from_name("Alert"), Some(TokenType::Alert));
    /// assert_eq!(TokenType::from_name("AlertTok"), None);
    /// ```
    pub fn from_name(name: &str) -> Option<TokenType> {
        TokenType::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The short HTML class of the token type, for example `kw` for
    /// `Keyword`. `Normal` has no class: its text has no `span`.
    pub fn html_class(self) -> &'static str {
        const CLASSES: &str = "kwdtdvbnflcnchscstvsssimcodoancvotfuvacfopbuexppatreinwaaler";
        let start = (self as usize) * 2;
        CLASSES.get(start..start + 2).unwrap_or_default()
    }

    /// The name of the LaTeX macro of the token type, without the backslash.
    pub fn latex_macro(self) -> String {
        weavon_ast::join_text!(self.name(), "Tok")
    }
}

/// A highlighted token: its type and its text.
pub type Token = (TokenType, String);

/// One line of highlighted code. The line has no newline character.
pub type SourceLine = Vec<Token>;
