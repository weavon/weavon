//! Token types and highlighted lines.

weavon_ast::listed_enum! {
    names
    /// The kind of a highlighted token. `Keyword` corresponds to `dsKeyword` in
    /// a KDE syntax definition, and so on. The name of a kind has no suffix
    /// `Tok`, as in a JSON style.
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
}

impl TokenType {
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
