//! Clean-room Objective-C++ syntax.

use crate::syntax::Syntax;

#[cold]
pub(crate) fn syntax() -> Syntax {
    super::objectivec::family(super::OBJECTIVECPP, KEYWORDS, TYPES, DIRECTIVES, false)
}

const TYPES: &[&str] = &[
    "auto", "bool", "char", "const", "double", "float", "int", "long", "mutable", "register",
    "short", "signed", "static", "unsigned", "void", "volatile", "wchar_t",
];
const KEYWORDS: &[&str] = &[
    "and",
    "and_eq",
    "asm",
    "bitand",
    "bitor",
    "catch",
    "class",
    "compl",
    "const_cast",
    "delete",
    "dynamic_cast",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "friend",
    "inline",
    "namespace",
    "new",
    "not",
    "not_eq",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "reinterpret_cast",
    "self",
    "sizeof",
    "static_cast",
    "struct",
    "super",
    "template",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "xor",
];
const DIRECTIVES: &[&str] = &[
    "@class",
    "@defs",
    "@encode",
    "@end",
    "@implementation",
    "@interface",
    "@private",
    "@protected",
    "@protocol",
    "@public",
    "@selector",
];
