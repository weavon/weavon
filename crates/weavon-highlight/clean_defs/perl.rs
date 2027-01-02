//! Clean-room Perl, from the Perl documentation (`perlsyn`, `perlop`,
//! `perlfunc`, `perlre`) and black-box runs of the oracle.
//! `Raku` pushes the context `find_pattern` before the delimiter of a
//! pattern. A `/` starts a pattern unless it follows a value (a name, a
//! number, a variable or a closing bracket). `use` or `no` as the first
//! word of a line is `Import`, and the text after it up to the pragma or
//! module name is a comment. The body of a `<<'END'` here document is
//! `SpecialString`, and the text after `__END__` is a comment. The word
//! lists hold the names of `perlfunc` and `perlsyn` that the oracle
//! highlights with each attribute.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::PERL)
        .list("keywords", KEYWORDS)
        .list("control flow", CONTROL_FLOW)
        .list("operators", "and cmp eq ge gt le lt ne not or")
        .list("functions", FUNCTIONS)
        .list("imports", "no use");
        "Normal", Normal { use code; }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Pod", Comment { Re(r"^=cut\b.*") => Comment, Pop(1); }
        "Data", Normal {  }
        "End", Comment {  }
        "Use", Comment {
            Kw("keywords") => Keyword, Pop(1);
            Re(r"v[0-9][0-9._]*") => Keyword, Pop(1);
            Re(r"[\w:.]+") => Normal, Pop(1);
            end Pop(1);
        }
        "Variable Suffix", Normal {
            Str("->") => Normal;
            Str("::") => Normal;
            Re(r"\w+") => DataType;
            Re(r"\+\+|--") => Normal;
            leave Pop(1);
        }
        "Arrow Suffix", Normal { Str("->") => Normal, PopPush(1, "Variable Suffix"); leave Pop(1); }
        "Value End", Normal { Re(r"\s*//?") => Normal, Pop(1); leave Pop(1); }
        "Code Variable Suffix", Normal {
            include "Value End";
            include "Variable Suffix";
            leave Pop(1);
        }
        // The name after `sub` and `package`, and the word after a
        // package name.
        "Name", Normal {
            Spaces => Normal;
            Re(r"[A-Za-z_][\w:]*") => Function, Pop(1);
            leave Pop(1);
        }
        "Package Name", Normal {
            Spaces => Normal;
            Str("::") => Normal;
            Re(r"[A-Za-z_]\w*") => Function, Pop(1);
            leave Pop(1);
        }
        // After `=~` and `!~`, a `/` starts a pattern.
        "Match Operand", Normal {
            Spaces => Normal;
            Char('/') => Other, PopPush(1, "Pattern");
            leave Pop(1);
        }
        "String", String { Char('"') => Other, Pop(1); use interpolation; }
        "String SQ", SpecialString { Re(r"\\[\\']") => Char; Char('\'') => Other, Pop(1); }
    };
    let lang = quote_like_contexts(lang);
    let lang = heredoc_and_transliteration_contexts(lang);
    let lang = pattern_text_contexts(lang);
    bracket_contexts(lang).build()
}

fn quote_like_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // Quote-like operators. A context ends at the delimiter of the
        // rule that pushed it (capture 1).
        "Pattern", Other {
            Re("/[msixpodualngcer]*") => Other, Pop(1);
            Re(r"\$(?=/)") => Char;
            include "Pattern Text";
        }
        "Delimited Pattern", Other {
            dynamic;
            Re("%1[msixpodualngcer]*") => Other, Pop(1), dynamic;
            include "Pattern Text";
        }
        "Brace Pattern", Other {
            Re(r"\}[msixpodualngcer]*") => Other, Pop(1);
            Re(r"\$(?=\})") => Char;
            include "Pattern Text";
        }
        "Subst Pattern", Other {
            dynamic;
            Re("(%1)") => Other, PopPush(1, "Subst Text"), dynamic;
            include "Pattern Text";
        }
        "Subst Text", String {
            dynamic;
            Re("%1[msixpodualngcer]*") => Other, Pop(1), dynamic;
            include "Interpolation";
        }
        "Subst Brace Pattern", Other {
            Re(r"\}\s*\{") => Other, PopPush(1, "Subst Brace Text");
            include "Pattern Text";
        }
        "Subst Brace Text", String {
            Re(r"\}[msixpodualngcer]*") => Other, Pop(1);
            include "Interpolation";
        }
        "Subst Paren Pattern", Other {
            Re(r"\)\s*\(") => Other, PopPush(1, "Subst Paren Text");
            include "Pattern Text";
        }
        "Subst Paren Text", String {
            Re(r"\)[msixpodualngcer]*") => Other, Pop(1);
            include "Interpolation";
        }
        "Words", Normal { dynamic; Re("%1") => Other, Pop(1), dynamic; }
        "Quoted", String { dynamic; Re("%1") => Other, Pop(1), dynamic; include "Interpolation"; }
        "Quoted SQ", SpecialString {
            dynamic;
            Re("%1") => Other, Pop(1), dynamic;
            Re(r"\\[\\'(){}\[\]<>]") => Char;
        }
        "Quoted SQ Braces", SpecialString {
            Char('}') => Other, Pop(1);
            Char('{') => SpecialString, Push("Nested Braces");
        }
        "Nested Braces", SpecialString {
            Char('}') => SpecialString, Pop(1);
            Char('{') => SpecialString, Push("Nested Braces");
        }
        "Interpolation", String { use interpolation; }
    }
}

fn heredoc_and_transliteration_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // Here documents: the rest of the start line is a keyword.
        "Heredoc Start", Normal {
            Re(r#""([A-Za-z_]\w*)".*"#) => Keyword, PopPush(1, "Heredoc");
            Re(r"'([A-Za-z_]\w*)'.*") => Keyword, PopPush(1, "Heredoc Raw");
            // The suffix accepts any text. Keep only the longest delimiter
            // so the matcher reads the rest of the line once.
            Re(r"([A-Za-z_]\w*+).*") => Keyword, PopPush(1, "Heredoc");
            otherwise Pop(1);
        }
        "Heredoc", String {
            dynamic;
            Re(r"^\s*%1$") => Keyword, Pop(1), dynamic;
            use interpolation;
        }
        "Heredoc Raw", SpecialString { dynamic; Re(r"^\s*%1$") => Keyword, Pop(1), dynamic; }
        // Each context consumes one span. Pass the same delimiter to the
        // replacement context when the first span ends.
        "Transliteration Search", Other {
            Re("(%1)") => Other, PopPush(1, "Transliteration Replacement"), dynamic;
            Re(r"\\.") => Other;
            end Pop(1);
        }
        "Transliteration Replacement", Other {
            Re("%1") => Other, Pop(1), dynamic;
            Re(r"\\.") => Other;
            end Pop(1);
        }
    }
}

fn pattern_text_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // The start of a pattern after `m`: the delimiter chooses the
        // context. `Raku` pushes it for `m:P5`.
        "find_pattern", Other {
            Char('/') => Other, PopPush(1, "Pattern");
            Char('{') => Other, PopPush(1, "Brace Pattern");
            Re(r"([^\w\s{(\[<])") => Other, PopPush(1, "Delimited Pattern");
            leave Pop(1);
        }
        // The text of a pattern. Before `/` and `}`, the pattern contexts
        // make `$` the end anchor.
        "Pattern Text", Other {
            Str("@{") => Other;
            Re(r"\\[QEULlu]") => Char;
            Re(r"\\(?:[0-9]+|x\{[0-9A-Fa-f]+\}|x[0-9A-Fa-f]{1,2})") => Warning;
            Re(r"\\[dDwWsSnrfeabBAzZGhHvVRNKX]") => BaseN;
            Re(r"\\.") => Other;
            Re(r"\[\^?") => Char, Push("Character Class");
            use variables(Place::Pattern);
            Re(r"\{[0-9]+(?:,[0-9]*)?\}") => Char;
            Re(r"\(\?(?:<[=!]|[:=!>]|<|P<|#)?") => Char;
            AnyOf("^$|*+?()") => Char;
        }
        "Character Class", BaseN { Re(r"\\.") => BaseN; Char(']') => Char, Pop(1); }
    }
}

/// The rules of code.
fn code(c: Ctx) -> Ctx {
    rules! { c;
        Re("^#!.*") => Keyword;
        Char('#') => Comment, Push("Comment");
        Re("^=[A-Za-z]") => Comment, Push("Pod");
        Re("^__END__") => Keyword, Push("End");
        Re("^__DATA__") => Keyword, Push("Data");
        Kw("imports") => Import, Push("Use"), first_non_space;
        Re(r"sub\s+") => Keyword, Push("Name");
        Re(r"package\b") => Keyword, Push("Name");
        Re(r"[A-Za-z_]\w*::[A-Za-z_]\w*") => Function, Push("Package Name");
        Re(r"[=!]~") => Operator, Push("Match Operand");
        Re(r"(?:m|qr)/") => Other, Push("Pattern");
        Re(r"(?:m|qr)([^\w\s{(\[<])") => Other, Push("Delimited Pattern");
        Re(r"(?:m|qr)\{") => Other, Push("Brace Pattern");
        Re(r"s\{") => Other, Push("Subst Brace Pattern");
        Re(r"s\(") => Other, Push("Subst Paren Pattern");
        Re(r"s([^\w\s{(\[<])") => Other, Push("Subst Pattern");
        Re(r"(?:tr|y)([^\w\s{(\[<])") => Other, Push("Transliteration Search");
        Re(r"(?:tr|y)\{[^}\n]*\}\s*\{[^}\n]*\}[a-z]*") => Other;
        Re(r"qw([^\w\s{(\[<])") => Other, Push("Words");
        Re(r"qq([^\w\s{(\[<])") => Other, Push("Quoted");
        Re(r"q([^\w\s{(\[<])") => Other, Push("Quoted SQ");
        use bracketed;
        use variables(Place::Code);
        Char('"') => Other, Push("String");
        Char('\'') => Other, Push("String SQ");
        Re(r"<<(?=[\x22'A-Za-z_])") => Other, Push("Heredoc Start");
        Re("<[A-Z]+>") => Keyword;
        Re("0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[0-7_]+") => BaseN, Push("Value End");
        Re(r"[0-9][0-9_]*\.[0-9_]*(?:[eE][-+]?[0-9]+)?|[0-9][0-9_]*[eE][-+]?[0-9]+") => Float, Push("Value End");
        Re("[0-9][0-9_]*") => DecVal, Push("Value End");
        words "keywords" Keyword, "control flow" ControlFlow, "operators" Other, "functions" Function;
        Str("x=") => Normal;
        Re(r"[A-Za-z_]\w*") => Normal, Push("Value End");
        AnyOf(")]}") => Normal, Push("Value End");
        Char('/') => Other, Push("Pattern");
        Re(r"-[rwxoRWXOezsfdlpSbctugkTBAMC](?!\w)") => Other;
        Re(r"\*[A-Za-z_]\w*") => DataType, Push("Code Variable Suffix");
        Re(r##"\*[!"#&'+,\-./:;<>?\\^`|~]"##) => Warning;
        Re(r"\*(?=[\s)\[\]}])") => Other;
        AnyOf("!%&*+-<=>^|~") => Operator;
    }
}

/// `qw`, `qq` and `q` with a bracket as the delimiter: the patterns and
/// the contexts of the three operators, and the closing bracket.
const BRACKETS: [(&str, &str, &str, char); 4] = [
    (r"\(", "Words Paren", "Paren", ')'),
    (r"\{", "Words Brace", "Brace", '}'),
    (r"\[", "Words Bracket", "Bracket", ']'),
    ("<", "Words Angle", "Angle", '>'),
];

/// The context names of `qq` and `q` for each bracket.
fn quoted_names(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "Paren" => ("Quoted Paren", "Quoted SQ Paren"),
        "Brace" => ("Quoted Brace", "Quoted SQ Braces"),
        "Bracket" => ("Quoted Bracket", "Quoted SQ Bracket"),
        _ => ("Quoted Angle", "Quoted SQ Angle"),
    }
}

/// The rules that start `qw`, `qq` and `q` with a bracket.
fn bracketed(c: Ctx) -> Ctx {
    BRACKETS.iter().fold(c, |c, &(open, words, kind, _)| {
        let (quoted, quoted_sq) = quoted_names(kind);
        c.rule_pattern(format!("qw{open}"), Other, Push(words))
            .rule_pattern(format!("qq{open}"), Other, Push(quoted))
            .rule_pattern(format!("q{open}"), Other, Push(quoted_sq))
    })
}

/// The contexts of `qw`, `qq` and `q` with a bracket. `q{` counts nested
/// braces.
fn bracket_contexts(lang: Lang) -> Lang {
    BRACKETS
        .iter()
        .fold(lang, |lang, &(_, words, kind, close)| {
            let (quoted, quoted_sq) = quoted_names(kind);
            let lang = contexts! { lang;
                words, Normal { Char(close) => Other, Pop(1); }
                quoted, String { Char(close) => Other, Pop(1); include "Interpolation"; }
            };
            if kind == "Brace" {
                lang
            } else {
                contexts! { lang;
                    quoted_sq, SpecialString {
                        Char(close) => Other, Pop(1);
                        Re(r"\\[\\'(){}\[\]<>]") => Char;
                    }
                }
            }
        })
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Code,
    String,
    Pattern,
}

/// Special variables are warnings. In a string or a pattern, `$_` takes no
/// suffix, a punctuation variable takes a suffix only after `->`, and a
/// pattern has no hash variables.
fn variables(c: Ctx, place: Place) -> Ctx {
    let (named, special, punctuation) = match place {
        Place::Code => {
            let suffix = Push("Code Variable Suffix");
            (suffix, suffix, suffix)
        }
        Place::String | Place::Pattern => (Push("Variable Suffix"), Stay, Push("Arrow Suffix")),
    };
    let c = c
        .rule(M::Re(r"\$#\$*[A-Za-z_]\w*"), DataType, named)
        .rule(M::Str("$#"), Warning, Stay)
        .rule(M::Re(r"[$@]\{[A-Za-z_]\w*\}"), DataType, named)
        .rule(M::Re(r"\$_(?!\w)"), Warning, special)
        .rule(
            M::Re(r"\$(?:ENV|ARGV|INC|SIG)(?!\w)|\$[0-9]+|@(?:ARGV|INC)(?!\w)"),
            Warning,
            named,
        )
        .rule(M::Re(r"@[-+](?!\w)"), Warning, named)
        .rule(
            M::Re(r#"\$[!@/\\,;.&+<>\[\]^|~?*"`'-]"#),
            Warning,
            punctuation,
        );
    let c = if place == Place::Pattern {
        c
    } else {
        c.rule(M::Re(r"%(?:ENV|INC|SIG)(?!\w)|%[-+]"), Warning, named)
            .rule(M::Re(r"%\{[A-Za-z_]\w*\}|%\w+"), DataType, named)
    };
    c.rule(M::Re(r"[$@]\$*(?:::)?[A-Za-z_]\w*|@_"), DataType, named)
        .rule(M::Re(r"\$(?=\{)|@(?=\S)"), DataType, Stay)
}

/// The rules of an interpolating string.
fn interpolation(c: Ctx) -> Ctx {
    variables(c.rule(M::Re(r"\\."), Char, Stay), Place::String)
}

const KEYWORDS: &str = "
    BEGIN END __FILE__ __LINE__ __PACKAGE__ bytes constant do integer local my our state strict utf8
    vars warnings
";

const CONTROL_FLOW: &str = "
    break continue default defer each else elsif for foreach given if last next redo return unless
    until when while
";

const FUNCTIONS: &str = "
    abs accept alarm atan2 bind binmode bless caller chdir chmod chomp chop chown chr chroot close
    closedir connect cos crypt dbmclose dbmopen defined delete die dump endgrent endhostent
    endnetent endprotoent endpwent endservent eof eval exec exists exit exp fcntl fileno flock fork
    format formline getc getgrent getgrgid getgrnam gethostbyaddr gethostbyname gethostent getlogin
    getnetbyaddr getnetbyname getnetent getpeername getpgrp getppid getpriority getprotobyname
    getprotobynumber getprotoent getpwent getpwnam getpwuid getservbyname getservbyport getservent
    getsockname getsockopt glob gmtime goto grep hex import index int ioctl join keys kill lc
    lcfirst length link listen localtime lock log lstat map mkdir msgctl msgget msgrcv msgsnd no oct
    open opendir ord pack pipe pop pos print printf prototype push quotemeta rand read readdir
    readline readlink recv ref rename require reset reverse rewinddir rindex rmdir say scalar seek
    seekdir select semctl semget semop send setgrent sethostent setnetent setpgrp setpriority
    setprotoent setpwent setservent setsockopt shift shmctl shmget shmread shmwrite shutdown sin
    sleep socket socketpair sort splice split sprintf sqrt srand stat study substr symlink syscall
    sysread sysseek system syswrite tell telldir tie time times truncate uc ucfirst umask undef
    unlink unpack unshift untie use utime values vec wait waitpid wantarray warn write
";
