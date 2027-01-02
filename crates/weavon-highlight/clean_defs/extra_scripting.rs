//! Clean-room syntax definitions for scripting, build, and graphics languages:
//! ActionScript, Boo, Crystal, GDScript, Meson, Pike, PostScript, POV-Ray.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn actionscript() -> Syntax {
    let lang = contexts! { Lang::new(super::ACTIONSCRIPT)
        .list("keywords", AS_KEYWORDS)
        .list("control", AS_CONTROL)
        .list("types", AS_TYPES)
        .list("constants", "Infinity NaN false null true undefined");
        "Normal", Normal {
            use common::slash_comments;
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            words "control" ControlFlow, "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::quoted(
        lang,
        "Double String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    );
    common::quoted(
        lang,
        "Single String",
        '\'',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

pub(crate) fn boo() -> Syntax {
    let lang = contexts! { Lang::new(super::BOO)
        .list("keywords", BOO_KEYWORDS)
        .list("control", BOO_CONTROL)
        .list("types", BOO_TYPES)
        .list("constants", "false null self super true");
        "Normal", Normal {
            use common::hash_comment;
            use common::slash_comments;
            Str("\"\"\"") => String, Push("Triple String");
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            words "control" ControlFlow, "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?[fFdD]?") => Float;
            Re(r"[0-9]+[lL]?") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}@") => Operator;
        }
        "Triple String", String { Re(r"\\.") => SpecialChar; Str("\"\"\"") => String, Pop(1); }
    };
    let lang = common::hash_comment_context(lang);
    let lang = common::slash_comment_contexts(lang);
    let lang = common::quoted(
        lang,
        "Double String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    );
    common::quoted(
        lang,
        "Single String",
        '\'',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

pub(crate) fn crystal() -> Syntax {
    let lang = contexts! { Lang::new(super::CRYSTAL)
        .weak_delims("?!")
        .list("keywords", CRYSTAL_KEYWORDS)
        .list("control", CRYSTAL_CONTROL)
        .list("types", CRYSTAL_TYPES)
        .list("constants", "false nil self super true");
        "Normal", Normal {
            use common::hash_comment;
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            Re(r":[A-Za-z_][A-Za-z0-9_]*[?!]?") => Constant;
            Re(r"@@?[A-Za-z_][A-Za-z0-9_]*") => Variable;
            Re(r"\$[A-Za-z0-9_~?!]+") => Variable;
            Re(r"@\[[^\]]*\]") => Attribute;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[oO][0-7_]+") => BaseN;
            Re(r"[0-9][0-9_]*\.[0-9][0-9_]*(?:[eE][+-]?[0-9_]+)?(?:_?f(?:32|64))?") => Float;
            Re(r"[0-9][0-9_]*(?:_?[iu](?:8|16|32|64|128))?") => DecVal;
            Re(r"[A-Z][A-Za-z0-9_]*") => DataType;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
        "String", String {
            Re(r"\\.") => SpecialChar;
            Str("#{") => SpecialChar, Push("Interpolation");
            Char('"') => String, Pop(1);
        }
        "Interpolation", Normal { Char('}') => SpecialChar, Pop(1); include "Normal"; }
    };
    common::hash_comment_context(lang).build()
}

pub(crate) fn gdscript() -> Syntax {
    let lang = contexts! { Lang::new(super::GDSCRIPT)
        .list("keywords", GDSCRIPT_KEYWORDS)
        .list("control", GDSCRIPT_CONTROL)
        .list("types", GDSCRIPT_TYPES)
        .list("constants", "INF NAN PI TAU false null self true");
        "Normal", Normal {
            use common::hash_comment;
            Str("\"\"\"") => String, Push("Triple Double");
            Str("'''") => String, Push("Triple Single");
            Char('"') => String, Push("Double String");
            Char('\'') => String, Push("Single String");
            Re(r"@[A-Za-z_][A-Za-z0-9_]*") => Attribute;
            Re(r"[$%][A-Za-z_][A-Za-z0-9_/]*") => Variable;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f_]+|0[bB][01_]+") => BaseN;
            Re(r"[0-9][0-9_]*\.[0-9][0-9_]*(?:[eE][+-]?[0-9_]+)?") => Float;
            Re(r"[0-9][0-9_]*") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
        "Triple Double", String { Re(r"\\.") => SpecialChar; Str("\"\"\"") => String, Pop(1); }
        "Triple Single", String { Re(r"\\.") => SpecialChar; Str("'''") => String, Pop(1); }
    };
    let lang = common::hash_comment_context(lang);
    let lang = common::quoted(
        lang,
        "Double String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    );
    common::quoted(
        lang,
        "Single String",
        '\'',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

pub(crate) fn meson() -> Syntax {
    let lang = contexts! { Lang::new(super::MESON)
        .list("keywords", "and in not or")
        .list("control", "break continue elif else endforeach endif foreach if")
        .list("builtins", MESON_BUILTINS)
        .list("constants", "false true");
        "Normal", Normal {
            use common::hash_comment;
            Str("'''") => String, Push("Triple String");
            Char('\'') => String, Push("String");
            words "control" ControlFlow, "keywords" Keyword, "builtins" BuiltIn, "constants" Constant;
            Re(r"0[xX][0-9A-Fa-f]+|0[bB][01]+|0[oO][0-7]+") => BaseN;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!?:.,()[]{}") => Operator;
        }
        "Triple String", String { Re(r"\\.") => SpecialChar; Str("'''") => String, Pop(1); }
    };
    let lang = common::hash_comment_context(lang);
    common::quoted(lang, "String", '\'', String, Some((r"\\.", SpecialChar))).build()
}

pub(crate) fn pike() -> Syntax {
    let lang = contexts! { Lang::new(super::PIKE)
        .list("keywords", PIKE_KEYWORDS)
        .list("control", PIKE_CONTROL)
        .list("types", PIKE_TYPES);
        "Normal", Normal {
            use common::slash_comments;
            Re(r"#[ \t]*[a-z]+") => Preprocessor, Stay, first_non_space;
            Str("#\"") => String, Push("Multi String");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\.)'") => Char;
            words "control" ControlFlow, "keywords" Keyword, "types" DataType;
            Re(r"0[xX][0-9A-Fa-f]+|0[bB][01]+") => BaseN;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|^~?:;,.()[]{}") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    let lang = common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar)));
    common::quoted_multiline(
        lang,
        "Multi String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

pub(crate) fn postscript() -> Syntax {
    let lang = contexts! { Lang::new(super::POSTSCRIPT)
        .list("keywords", PS_KEYWORDS)
        .list("constants", "false null true");
        "Normal", Normal {
            Str("%%") => Preprocessor, Push("DSC Comment"), column(0);
            Char('%') => Comment, Push("Comment");
            Char('(') => String, Push("String");
            Str("<~") => VerbatimString, Push("Ascii85");
            Char('<') => BaseN, Push("Hex String");
            Re(r"//?[A-Za-z_][A-Za-z0-9_.+-]*") => Variable;
            words "keywords" Keyword, "constants" Constant;
            Re(r"[0-9]+#[0-9A-Za-z]+") => BaseN;
            Re(r"[+-]?[0-9]+\.[0-9]*(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[+-]?[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("{}[]") => Operator;
        }
        "DSC Comment", Preprocessor { Spaces => Preprocessor; end Pop(1); }
        "String", String {
            Re(r"\\.") => SpecialChar;
            Char('(') => String, Push("String");
            Char(')') => String, Pop(1);
        }
        "Ascii85", VerbatimString { Str("~>") => VerbatimString, Pop(1); }
        "Hex String", BaseN { Char('>') => BaseN, Pop(1); }
    };
    common::line_comment_context(lang, "Comment").build()
}

pub(crate) fn povray() -> Syntax {
    let lang = contexts! { Lang::new(super::POVRAY)
        .list("keywords", POVRAY_KEYWORDS)
        .list("constants", "false no off on true yes");
        "Normal", Normal {
            use common::slash_comments;
            Re(r"#[a-z_]+") => Preprocessor;
            Char('"') => String, Push("String");
            words "keywords" Keyword, "constants" Constant;
            Re(r"[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf("+-*/%=<>!&|?:;,.()[]{}") => Operator;
        }
    };
    let lang = common::slash_comment_contexts(lang);
    common::quoted(lang, "String", '"', String, Some((r"\\.", SpecialChar))).build()
}

const AS_KEYWORDS: &str = "
    as class const delete dynamic extends final function get implements import in include instanceof
    interface internal is namespace native new override package private protected public set static
    super this typeof use var void with
";

const AS_CONTROL: &str = "
    break case catch continue default do else finally for if return switch throw try while
";

const AS_TYPES: &str = "
    Array Boolean Date Error Function Number Object RegExp String Vector XML XMLList int uint
";

const BOO_KEYWORDS: &str = "
    abstract and as callable cast class constructor def destructor enum event final from get import
    in interface internal is isa macro namespace not of or override partial private protected public
    ref set static struct transient virtual
";

const BOO_CONTROL: &str = "
    break continue elif else ensure except for given goto if otherwise pass raise return try unless
    when while yield
";

const BOO_TYPES: &str = "
    bool byte char date decimal double duck int long object sbyte short single string timespan uint
    ulong ushort void
";

const CRYSTAL_KEYWORDS: &str = "
    abstract alias annotation as as? asm begin class def end enum extend fun in include
    instance_sizeof is_a? lib macro module nil? of offsetof out pointerof private protected require
    responds_to? select sizeof struct type typeof uninitialized union verbatim with
";

const CRYSTAL_CONTROL: &str = "
    break case do else elsif ensure for if next rescue return then unless until when while yield
";

const CRYSTAL_TYPES: &str = "
    Array Bool Char Float32 Float64 Hash Int128 Int16 Int32 Int64 Int8 Nil Number Object Proc Range
    Regex Set Slice String Struct Symbol Tuple UInt128 UInt16 UInt32 UInt64 UInt8 Value Void
";

const GDSCRIPT_KEYWORDS: &str = "
    and as assert await class class_name const enum extends func in is not or preload signal static
    super trait var void
";

const GDSCRIPT_CONTROL: &str = "
    break breakpoint continue elif else for if match pass return when while yield
";

const GDSCRIPT_TYPES: &str = "
    Array Basis Callable Color Dictionary Node NodePath Object Plane Quaternion RID Rect2 Signal
    String StringName Transform2D Transform3D Variant Vector2 Vector2i Vector3 Vector3i Vector4
    Vector4i bool float int
";

const MESON_BUILTINS: &str = "
    add_global_arguments add_project_arguments add_project_link_arguments assert benchmark
    both_libraries build_machine configure_file custom_target declare_dependency dependency error
    executable files find_program get_option host_machine import include_directories install_data
    install_headers install_man join_paths library meson message option project run_command
    shared_library static_library subdir summary target_machine test warning
";

const PIKE_KEYWORDS: &str = "
    class constant enum extern final import inherit inline lambda local nomask optional predef
    private protected public sscanf static this this_program typedef variant
";

const PIKE_CONTROL: &str = "
    break case catch continue default do else for foreach gauge if return switch throw while
";

const PIKE_TYPES: &str = "
    array float function int mapping mixed multiset object program string void
";

const PS_KEYWORDS: &str = "
    abs add arc arcn begin clear cleartomark clip closepath concat copy cos count curveto def dict
    div dup end eofill exch exit fill findfont for forall grestore gsave idiv if ifelse index lineto
    loop mark mod moveto mul neg newpath pop repeat rlineto rmoveto roll rotate scale scalefont
    setcmykcolor setfont setgray setlinewidth setrgbcolor show showpage sin sqrt stop stopped stroke
    sub translate
";

const POVRAY_KEYWORDS: &str = "
    angle background blob box camera clock color colour cone cylinder difference direction finish
    fog global_settings height_field interior intersection isosurface lathe light_source location
    look_at material matrix media merge mesh mesh2 normal object pigment plane polygon prism rgb
    rgbf rgbft rgbt right rotate scale sky_sphere sor sphere srgb superellipsoid text texture torus
    transform translate union up
";
