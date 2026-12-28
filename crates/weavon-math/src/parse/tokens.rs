//! The lists of tokens in the messages of parse failures.
//!
//! `build.rs` puts the texts into the compressed symbol table, so this file
//! must not depend on the rest of the crate.

macro_rules! tokens {
    ($($name:ident = $template:literal,)*) => {
        /// A list of the tokens that the parser accepts at some place.
        #[derive(Clone, Copy)]
        pub(crate) enum Tokens {
            $($name),*
        }

        /// The template of each list, in the order of [`Tokens`]. `#` and a
        /// letter stand for another list, `#T` for the names of the text
        /// commands, and `#E` for those of the environments.
        pub(crate) const TEMPLATES: [&str; [$($template),*].len()] = [$($template),*];
    };
}

tokens! {
    Skipped = r##""%", "\\label", "\\tag", "\\nonumber", whitespace, "\\allowbreak""##,
    Operator = r##""!", "'", "''", "'''", "''''", "*", "+", ",", "-", ".", "/", ":", ":=", ";", "<", "=", ">", "?", "@", "~""##,
    Digit = r##"digit, ".", #O, "_", "^", "'", "\\left", "\\lVert""##,
    Atom = "letter, #D, #H, #T",
    Reference = r##""\\hyperref", "``", "''", "`", "~""##,
    Unit = r##""em", "pt", "in", "cm", "mm", "ex", "mu", "pc" or "bp""##,
    Number = r##""+-", "+", "-", ",", "i", "x", " ""##,
    OnlySkipped = r##""%", "\\label", "\\tag", "\\nonumber", whitespace or "\\allowbreak""##,
    Delimiter = r##"#S, "\\", ".", "<", ">", "/", "\\backslash", "\\uparrow", "\\downarrow", "\\updownarrow", "\\Uparrow", "\\Downarrow" or "\\Updownarrow""##,
    SizedDelimiter = r##"#S, "\\" or #O"##,
    Columns = r##"#S, white space or "{""##,
    OperatorName = r##"letter, #S, "*", #O, "\\" or "{""##,
    SpacedOperatorName = r##"#S, "*", #O, "\\" or "{""##,
    DelimiterStart = r##"white space, "\\" or "}""##,
    SpacedDelimiterStart = r##"space, "\\", white space or "}""##,
    DelimiterEnd = r##"white space or "}""##,
    SpacedDelimiterEnd = r##"space or "}""##,
    SkippedDelimiterEnd = r##"#S, white space or "}""##,
    EndAfter = r##""\\", "{", "\\operatorname", #A or end of input"##,
    EndStart = r##"#S, "\\", "{", "\\operatorname", #A or end of input"##,
    Modulo = r##"#S, "\\", "{", "\\operatorname", letter, #D, #H or #T"##,
    Cell = r##""\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##,
    RowOpening = r##"#S, white space, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A or "&""##,
    RowWord = r##"letter, #S, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #D, #H, #T, "&" or white space"##,
    RowEnd = r##""%", "[", "\\label", "\\tag", "\\nonumber", whitespace, "\\allowbreak", "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##,
    RowSkip = r##"#S, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##,
    LaterCell = r##""&", "\\\\", "\\cr", white space or "\\end""##,
    EquationStart = r##"#S, white space, "\\end", "\\", "\\\\", "\\cr", "{", "\\operatorname", letter, #D, #H or #T"##,
    EquationAfter = r##""\\", "\\\\", "\\cr", "{", "\\operatorname", #A, white space or "\\end""##,
    Dollar = r##""\\", "{", "\\operatorname", #A or "$""##,
    DoubleDollar = r##""\\", "{", "\\operatorname", #A or "$$""##,
    BracketMathClose = r##""\\", "{", "\\operatorname", #A or "\\]""##,
    BracketStart = r##"white space, "\\", "]", "{", "\\operatorname", letter, #D, #H or #T"##,
    SpacedBracketStart = r##"space, "\\", "]", "{", "\\operatorname", #A or white space"##,
    BracketAfter = r##""\\", "]", "{", "\\operatorname", #A or white space"##,
    SlotDelimiter = r##""{", "\\" or #O"##,
    SlotOption = r##""{", #O or "\\""##,
    SlotMath = r##"#O, "\\" or "{""##,
    SlotOptionOrMath = r##""[", #O, "\\" or "{""##,
    SlotClass = r##""{", letter, digit, ".", #O, "_", "^", "'", "\\left", "\\lVert", "\\", #H or #T"##,
    Script = r##"#S, "\\operatorname", "{", letter, digit, #O, "_", "^", "'", "\\left", "\\lVert", "\\", #H or #T"##,
    TextArgument = r##"#S, "{", #T or "\\""##,
    Text = r##"text, "}", "\\", "{", "$$", "$", "\\(" or "\\[""##,
    TextStart = r##""}", text, "\\", "{", "$$", "$", "\\(" or "\\[""##,
    AfterTextWord = r##"letter, white space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
    AfterTextSymbol = r##"white space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
    AfterEmptyGroup = r##""{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
    AfterTextSpace = r##"space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
    AfterTextBackslash = r##"text, " ", "!", ",", ":", ";" or ">""##,
    SpacedWidth = "space, \"-\", digit or \".\"\n  expected a number",
    WidthStart = "white space, \"-\", digit or \".\"\n  expected a number",
    WidthAfterMinus = "#S, digit or \".\"\n  expected a number",
    WidthNumber = r##"digit, ".", white space, #U"##,
    WidthDot = "digit",
    WidthFraction = "digit, white space, #U",
    WidthUnit = "space, #U",
    WidthClose = r##"#S, white space or "}""##,
    NumberStart = r##"white space, #N or "}""##,
    SpacedNumberStart = r##"space, #N, white space or "}""##,
    NumberAfter = r##"#N, white space or "}""##,
    SpacedNumberEnd = r##"space or "}""##,
    Brace = r##"#S or "{""##,
    StarOrBrace = r##"#S, "*" or "{""##,
    OptionOrBrace = r##"#S, "[" or "{""##,
    OptionStart = r##"#S or "[""##,
    Style = r##"letter, #S, "{", "\\operatorname", #D, "\\", #H or #T"##,
    SpacedStyle = r##"#S, "{", "\\operatorname", letter, #D, "\\", #H or #T"##,
    SpacedEnvironment = "space or #E",
    Environment = "white space or #E",
    ColumnStart = r##"white space, letter, "|", "@", "!", ">", "<", "*" or "}""##,
    SpacedColumnStart = r##"space, letter, "|", "@", "!", ">", "<", "*", white space or "}""##,
    ColumnAfter = r##"letter, "|", "@", "!", ">", "<", "*", white space or "}""##,
}
