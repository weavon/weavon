//! Clean-room GLSL syntax.

use super::{Lang, M, Switch::*, common::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::GLSL)
        .list("keywords", KEYWORDS)
        .list("types", TYPES)
        .list("builtins", BUILTINS)
        .list("functions", "main");
        "Normal", Normal {
            use slash_comments;
            Char('#') => Preprocessor, Push("Directive"), first_non_space;
            use word_list_rules(&[("keywords", Keyword), ("types", DataType), ("builtins", BuiltIn), ("functions", Function)]);
            Re(r"[0-9]+\.\.[0-9]+") => Float;
            Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]+)?") => Float;
            Re(r"0[xX][0-9A-Fa-f]+|0[0-7]+\b") => BaseN;
            Re(r"[0-9]+") => DecVal;
            Re(r"[A-Za-z_]\w*(?=\s*\()") => Function;
            Ident => Normal;
            Char('.') => Operator, Push("Member");
            AnyOf(super::c::OPERATORS) => Operator;
        }
        "Member", Normal { Ident => Function, Pop(1); leave Pop(1); }
        "Directive", Preprocessor { end Pop(1); }
    };
    slash_comment_contexts(lang).build()
}

const BUILTINS: &str = "
    abs all any atan clamp cos cross dFdx distance dot exp faceforward fract fwidth gl_FragCoord
    gl_FragDepth gl_FrontFacing gl_GlobalInvocationID gl_InstanceID gl_PointSize gl_Position
    gl_SampleID gl_VertexID inversesqrt length max min mix normalize pow reflect refract sign sin
    smoothstep sqrt step texelFetch texture textureGrad textureLod transpose
";
const TYPES: &str = "
    attribute binding bool bvec2 bvec3 bvec4 centroid coherent component const double dvec2 flat
    float highp in index inout int isampler2D ivec2 ivec3 ivec4 location lowp mat2 mat2x3 mat3 mat4
    mat4x2 mediump noperspective out patch precision readonly restrict row_major sampler2D
    sampler2DArray sampler2DShadow sampler3D samplerCube shared smooth std140 std430 uint usampler2D
    uvec2 varying vec2 vec3 vec4 void volatile writeonly
";
const KEYWORDS: &str = "
    break buffer continue discard do else false for if invariant layout return struct subroutine
    true uniform while
";
