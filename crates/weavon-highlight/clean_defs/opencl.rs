//! Clean-room OpenCL syntax.

use super::{Ctx, Lang, M, Switch::*, common::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::OPENCL)
        .list("keywords", KEYWORDS)
        .list("types", TYPES);
        "Normal", Normal {
            use directives;
            use slash_comments;
            use word_list_rules(&[("keywords", Keyword), ("types", DataType)]);
            Re(super::objectivec::CHAR_LITERAL) => Char;
            Char('"') => String, Push("String");
            Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?[fF]?") => Float;
            Re(r"0[xX][0-9A-Fa-f]+|0[0-7]+") => BaseN;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            AnyOf(super::c::OPERATORS) => Operator;
        }
        "Directive", Other { use slash_comments; LineContinue('\\') => Other; end Pop(1); }
        "Define", Other { LineContinue('\\') => Other; end Pop(1); }
        "Unknown Directive", Error { end Pop(1); }
    };
    let lang = quoted(
        lang,
        "String",
        '"',
        String,
        Some((super::objectivec::ESCAPE, Char)),
    );
    slash_comment_contexts(lang).build()
}

fn directives(c: Ctx) -> Ctx {
    let first = opts().first_non_space();
    c.rule_with(M::Re(r"#\s*(?i:define)\b"), Other, Push("Define"), first)
        .rule_with(M::Re(r"#\s*(?:(?i:include|if|ifdef|ifndef|elif|else|endif|undef|line|error|warning|pragma)\b|[0-9])"), Other, Push("Directive"), first)
        .rule_with(M::Char('#'), Error, Push("Unknown Directive"), first)
}

const TYPES: &str = "
    bool char char16 char2 char3 char4 char8 const double double16 double2 double3 double4 double8
    event_t float float16 float2 float3 float4 float8 half half16 half2 half3 half4 half8 image1d_t
    image2d_t image3d_t int int16 int2 int3 int4 int8 long long16 long2 long3 long4 long8 restrict
    sampler_t short short16 short2 short3 short4 short8 signed static uchar uchar16 uchar2 uchar3
    uchar4 uchar8 uint uint16 uint2 uint3 uint4 uint8 ulong ulong16 ulong2 ulong3 ulong4 ulong8
    unsigned ushort ushort16 ushort2 ushort3 ushort4 ushort8 void volatile
";
const KEYWORDS: &str = "
    __constant __global __kernel __local __private __read_only __write_only break case constant
    continue default do else enum for global goto if inline kernel local private read_only return
    sizeof struct switch typedef union while write_only
";
