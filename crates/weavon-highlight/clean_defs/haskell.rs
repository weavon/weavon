//! Clean-room Haskell, from the Haskell 2010 report and black-box runs of
//! the oracle. PureScript includes the context `code`, and Cabal includes
//! the list `language_pragmas`. The word lists hold the words that the
//! oracle highlights with each attribute.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::HASKELL)
        .list("functions", FUNCTIONS)
        .list("import keywords", "as hiding qualified")
        .list("keywords", KEYWORDS)
        // Cabal does not highlight extension names in the forms that the
        // oracle runs showed, so no word is known to belong to it.
        .list("language_pragmas", "");
        "code", Normal {
            Str("{-#") => Other, Push("Pragma");
            Char2('{', '-') => Comment, Push("Comment");
            Re(LINE_COMMENT) => Comment;
            Re(OPERATOR_SIGNATURE) => Other;
            Re(SPACED_COLONS) => Other;
            Re(RESERVED_OPERATOR) => Other;
            Re(QUALIFIED_OPERATOR) => Operator;
            Re(OPERATOR) => Operator;
            Char('`') => Other, Push("Infix");
            Char('"') => String, Push("String");
            Re(r"'(?:\\.[^'\n]*|[^'\\])'") => Char;
            Re("0[xX][0-9a-fA-F]+") => BaseN;
            Re("0[oO][0-7]+") => BaseN;
            Re(FLOAT) => Float;
            Re("[0-9]+") => DecVal;
            Word("import") => Keyword, Push("Import");
            words "keywords" Keyword, "functions" Function;
            Re(SIGNATURE) => Other;
            Re(QUALIFIED_NAME) => Normal;
            Re(CONSTRUCTOR) => DataType;
            Re(r"[a-z_][\w']*") => Normal;
        }
        "Import", Normal {
            words "import keywords" Keyword;
            Spaces => Normal;
            Re(r"[a-z_][\w']*") => Normal;
            Re(OPERATOR) => Operator;
            include "code";
            end Pop(1);
        }
        "Pragma", Other { Str("#-}") => Other, Pop(1); }
        // A name in backticks; without its closing backtick it goes on.
        "Infix", Other { Char('`') => Other, Pop(1); }
        "Comment", Comment {
            Char2('{', '-') => Comment, Push("Comment");
            Char2('-', '}') => Comment, Pop(1);
        }
        "String", String { Re(r"\\.") => String; Char('"') => String, Pop(1); }
    }
    .build()
}

/// A line comment: two or more `-` that do not start an operator.
const LINE_COMMENT: &str = r"--+(?![!#$%&*+./<=>?@\\^|~:]).*";

/// A name and `::`, with the spaces before it.
const SIGNATURE: &str = r"\s*[a-z_][\w']*\s*::(?![!#$%&*+./<=>?@\\^|~:-])";

/// An operator in parentheses and `::`.
const OPERATOR_SIGNATURE: &str = r"\s*\([!#$%&*+./<=>?@\\^|~:-]+\)\s*::(?![!#$%&*+./<=>?@\\^|~:-])";

/// `::` with the spaces before it.
const SPACED_COLONS: &str = r"\s+::(?![!#$%&*+./<=>?@\\^|~:-])";

/// The reserved operators that the oracle highlights as `Other`.
const RESERVED_OPERATOR: &str = r"(?:=>|->|<-|::|=)(?![!#$%&*+./<=>?@\\^|~:-])";

const QUALIFIED_OPERATOR: &str = r"[A-Z](?:[\w']|\.(?=[A-Z]))*\.[!#$%&*+./<=>?@\\^|~:-]+";

const OPERATOR: &str = r"[!#$%&*+./<=>?@\\^|~:-]+";

const QUALIFIED_NAME: &str = r"[A-Z](?:[\w']|\.(?=[A-Z]))*\.[a-z_][\w']*";

/// A constructor, a type or a module name, also qualified.
const CONSTRUCTOR: &str = r"[A-Z](?:[\w']|\.(?=[A-Z]))*";

const FLOAT: &str = r"[0-9]+(?:\.[0-9]+(?:[eE][+-]?[0-9]+)?|[eE][+-]?[0-9]+)";

const FUNCTIONS: &str = "
    abs acos acosh all and any appendFile approxRational asTypeOf asin asinh atan atan2 atanh break
    catch ceiling chr compare concat concatMap const cos cosh curry cycle decodeFloat denominator
    digitToInt div divMod drop dropWhile either elem encodeFloat enumFrom enumFromThen
    enumFromThenTo enumFromTo error even exp exponent fail filter flip floatDigits floatRadix
    floatRange floor fmap foldMap foldl foldl1 foldr foldr1 fromEnum fromInteger fromIntegral
    fromRational fst gcd getChar getContents getLine group head id inRange index init intToDigit
    interact ioError isAlpha isAlphaNum isAscii isControl isDenormalized isDigit isHexDigit isIEEE
    isInfinite isLower isNaN isNegativeZero isOctDigit isPrint isSpace isUpper iterate last lcm
    length lex lexDigits lexLitChar lines log logBase lookup map mapM mapM_ mappend max maxBound
    maximum maybe mconcat mempty min minBound minimum mod negate not notElem null numerator odd or
    ord otherwise pack pi pred print product properFraction pure putChar putStr putStrLn quot
    quotRem range rangeSize read readDec readFile readFloat readHex readIO readInt readList
    readLitChar readLn readOct readParen readSigned reads readsPrec realToFrac recip rem repeat
    replicate return reverse round scaleFloat scanl scanl1 scanr scanr1 seq sequence sequenceA
    sequence_ show showChar showInt showList showLitChar showParen showSigned showString shows
    showsPrec significand signum sin sinh snd sort span splitAt sqrt subtract succ sum tail take
    takeWhile tan tanh toEnum toInteger toLower toRational toUpper traverse truncate uncurry
    undefined unlines until unwords unzip unzip3 userError words writeFile zip zip3 zipWith zipWith3
";

const KEYWORDS: &str = "
    case class data deriving do else family forall if import in infixl infixr instance let module
    newtype of pattern primitive then type where
";
