//! Clean-room PHP, from the PHP manual and black-box runs of the oracle.
//! The full name is `PHP/PHP`. Text outside `<?php` is highlighted with the
//! rules of code, so `<` and `>` are operators and PHP words keep their
//! attributes. An open tag (`<?`, or `<?php` in any letter case) is a
//! keyword at the start of the first line, or after `?>` with no other text
//! between them. Elsewhere `<` is `Operator` and `?` is `Other`. `Org Mode`
//! includes the context `phpsource`, which ends before `?>`. The word lists
//! hold the names of the manual that the oracle highlights with each
//! attribute.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::PHP)
        .list("keywords", KEYWORDS)
        .list("control flow", CONTROL_FLOW)
        .list("types", "array bool float int iterable mixed never object readonly string void")
        .list("builtins", BUILTINS)
        .list("functions", FUNCTIONS)
        .list("operators", "and or xor");
        "Start", Normal {
            Re(r"^<\?(?i:php)?") => Keyword, Push("Source");
            otherwise Push("Markup");
        }
        "Markup", Normal { Str("?>") => Keyword, PopPush(1, "Closed"); use code; }
        "Source", Normal { Str("?>") => Keyword, PopPush(1, "Closed"); use code; }
        "Closed", Normal {
            Re(r"<\?(?i:php)?") => Keyword, PopPush(1, "Source");
            otherwise PopPush(1, "Markup");
        }
        "phpsource", Normal { Str("?>") => Keyword, Pop(1), lookahead; use code; }
        "Comment", Comment {
            Str("?>") => Comment, Pop(1), lookahead;
            Spaces => Comment;
            include "##Comments";
            end Pop(1);
        }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            Re(r"@[A-Za-z_]\w*") => Annotation, Push("Doc Type");
            include "##Comments";
        }
        "Doc Type", Comment {
            Spaces => Comment;
            Re(r"[A-Za-z_\\][\w\\|\[\]?]*") => CommentVar, Pop(1);
            leave Pop(1);
        }
        "Attribute", Normal { Char(']') => Attribute, Pop(1); }
        "Const Name", Normal {
            Spaces => Normal;
            Re(r"[A-Za-z_]\w*(?=\s*=)") => Function, Pop(1);
            leave Pop(1);
        }
        "String", String { Char('"') => String, Pop(1); use interpolation; }
        "String SQ", String { Re(r"\\[\\']") => SpecialChar; Char('\'') => String, Pop(1); }
        "Interpolation", String { use interpolation; }
        "String Variable", Normal {
            Re(r"->[A-Za-z_]\w*") => Normal, Pop(1);
            Char('[') => Normal, PopPush(1, "String Index");
            leave Pop(1);
        }
        "String Index", Normal {
            Char(']') => Normal, Pop(1);
            Re("[0-9]+") => DecVal;
            Re(r"\$[A-Za-z_]\w*") => Variable;
            end Pop(1);
        }
        "Complex Variable", Normal {
            Char('}') => Normal, Pop(1);
            Re(r"\$[A-Za-z_]\w*") => Variable;
            end Pop(1);
        }
        "Dollar Brace", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal;
            Re(r"[A-Za-z_]\w*") => Variable;
            end Pop(1);
        }
        "Heredoc", String {
            dynamic;
            Re(r"^\s*%1\b") => SpecialString, PopPush(1, "Heredoc End"), dynamic;
            use interpolation;
        }
        "Nowdoc", String {
            dynamic;
            Re(r"^\s*%1\b") => VerbatimString, PopPush(1, "Heredoc End"), dynamic;
        }
        "Heredoc End", Normal { Char(';') => Normal, Pop(1); leave Pop(1); }
    }
    .build()
}

/// The rules of PHP code.
fn code(c: Ctx) -> Ctx {
    rules! { c;
        Str("//") => Comment, Push("Comment");
        Str("#[") => Attribute, Push("Attribute");
        Char('#') => Comment, Push("Comment");
        Str("/*") => Comment, Push("Block Comment");
        Re(r"\$+[A-Za-z_\x{80}-\x{10FFFF}][\w\x{80}-\x{10FFFF}]*") => Variable;
        Char('"') => String, Push("String");
        Char('\'') => String, Push("String SQ");
        Re(r"<<<\s*'([A-Za-z_]\w*)'") => VerbatimString, Push("Nowdoc");
        Re(r#"<<<\s*"?([A-Za-z_]\w*)"?"#) => SpecialString, Push("Heredoc");
        Re("0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[0-7_]+") => BaseN;
        Re(r"(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][-+]?[0-9]+)?|[0-9][0-9_]*[eE][-+]?[0-9]+") => Float;
        Re("[0-9][0-9_]*") => DecVal;
        Re(r"const\b") => Keyword, Push("Const Name");
        words "keywords" Keyword, "control flow" ControlFlow, "types" DataType, "builtins" BuiltIn;
        words "functions" Function, "operators" Operator;
        Re(r"[A-Z_][A-Z0-9_]*\b") => Constant;
        Re(r"[A-Za-z_\x{80}-\x{10FFFF}][\w\x{80}-\x{10FFFF}]*") => Normal;
        Re("->|=>|::") => Normal;
        Str("??") => Operator;
        AnyOf("?:;,") => Other;
        Char('@') => Preprocessor;
        AnyOf("-+*/%=<>!&|^~.") => Operator;
    }
}

/// The rules of a string with variables.
fn interpolation(c: Ctx) -> Ctx {
    rules! { c;
        Re(r#"\\(?:[nrtvef\\$"0-7]|x[0-9A-Fa-f]|u\{)"#) => SpecialChar;
        Re(r"\$[A-Za-z_]\w*") => Variable, Push("String Variable");
        Re(r"\{(?=\$)") => Normal, Push("Complex Variable");
        Re(r"\$(?=\{)") => Variable, Push("Dollar Brace");
    }
}

const KEYWORDS: &str = "
    FALSE NULL TRUE __halt_compiler abstract as callable class clone declare echo empty enddeclare
    enum eval extends false final fn function global implements include include_once instanceof
    insteadof interface isset list namespace new null parent print private protected public require
    require_once self static trait true unset use var
";

const CONTROL_FLOW: &str = "
    break case catch continue default die do else elseif endfor endforeach endif endswitch endwhile
    exit finally for foreach goto if match return switch throw try while yield
";

const BUILTINS: &str = "
    ArgumentCountError ArithmeticError ArrayAccess ArrayIterator ArrayObject
    BadFunctionCallException BadMethodCallException Closure Countable DateInterval DateTime
    DateTimeImmutable DivisionByZeroError DomainException Error ErrorException Exception Fiber
    Generator InvalidArgumentException Iterator IteratorAggregate JsonSerializable LengthException
    LogicException OutOfBoundsException OutOfRangeException OverflowException PDO PDOException
    PDOStatement RangeException ReflectionClass RuntimeException Serializable SplObjectStorage
    SplQueue SplStack Stringable Throwable Traversable TypeError UnderflowException
    UnexpectedValueException ValueError WeakMap __call __callStatic __clone __construct __debugInfo
    __destruct __get __invoke __isset __serialize __set __set_state __sleep __toString __unserialize
    __unset __wakeup stdClass
";

const FUNCTIONS: &str = "
    abs addslashes array_chunk array_column array_combine array_diff array_fill array_fill_keys
    array_filter array_flip array_intersect array_is_list array_key_exists array_key_first
    array_key_last array_keys array_map array_merge array_pad array_pop array_product array_push
    array_reduce array_reverse array_search array_shift array_slice array_splice array_sum
    array_unique array_unshift array_values array_walk arsort asort base64_decode base64_encode
    basename boolval call_user_func call_user_func_array ceil checkdate class_exists compact
    constant copy cos count crc32 date date_default_timezone_set define defined dirname
    error_reporting exp explode extract fclose feof fgets file_exists file_get_contents
    file_put_contents floatval floor fmod fopen fread func_get_args function_exists fwrite get_class
    get_parent_class gettype glob hash header html_entity_decode htmlentities htmlspecialchars
    implode in_array ini_set intdiv intval is_array is_bool is_callable is_dir is_file is_float
    is_int is_integer is_iterable is_null is_numeric is_object is_string iterator_to_array join
    json_decode json_encode krsort ksort lcfirst log log10 ltrim max mb_strlen mb_strtolower
    mb_strtoupper mb_substr md5 method_exists microtime min mkdir mktime mt_rand mt_srand nl2br
    number_format ob_get_clean ob_start pathinfo pi pow preg_match preg_match_all preg_quote
    preg_replace preg_replace_callback preg_split print_r printf property_exists rand random_int
    range rawurlencode realpath rename rmdir round rsort rtrim serialize session_start
    set_error_handler setcookie settype sha1 shuffle sin sizeof sleep sort spl_autoload_register
    sprintf sqrt str_contains str_ends_with str_ireplace str_pad str_repeat str_replace str_split
    str_starts_with strip_tags stripos stripslashes strlen strpos strrev strrpos strtolower
    strtotime strtoupper strval substr substr_count tan time trigger_error trim uasort ucfirst
    ucwords uksort unlink unserialize urldecode urlencode usleep usort var_dump var_export vsprintf
";
