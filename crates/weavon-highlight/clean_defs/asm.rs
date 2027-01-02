//! Clean-room FASM, GNU Assembler and NASM syntaxes.

use super::{Ctx, Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn nasm() -> Syntax {
    let lang = contexts! { Lang::new(super::NASM)
        .weak_delims(".%")
        .list("instructions", INSTRUCTIONS)
        .list("keywords", "abs align bits common extern global loop rel section segment syscall")
        .list("control", NASM_CONTROL)
        .list("types", NASM_TYPES)
        .list("directives", NASM_DIRECTIVES)
        .list("registers", REGISTERS)
        .list("extended registers", EXTENDED_REGISTERS);
        "Normal", Normal {
            use common::line_comment(";", "Comment");
            use labels;
            words_i "directives" Other;
            Char('%') => Other, Stay, first_non_space;
            Re(r"\.[A-Za-z_]\w*") => Normal, Stay, first_non_space;
            words_i "control" ControlFlow, "types" DataType, "instructions" Keyword, "keywords" Keyword;
            words_i "registers" Keyword, "extended registers" Keyword;
            Re(VECTOR_REGISTER) => Keyword;
            Re(r"\.[A-Za-z_]\w*") => Function;
            AnyOf("+-*/%&|^~[](),:$=<>") => Operator;
            use intel_values;
        }
    };
    intel_strings(lang).build()
}

pub(crate) fn fasm() -> Syntax {
    let lang = contexts! { Lang::new(super::FASM)
        .list("instructions", INSTRUCTIONS)
        .list("builtins", FASM_BUILTINS)
        .list("control", FASM_CONTROL)
        .list("types", "byte db dd dq dt dw dword file ptr qword rb rd rq rt rw tword word")
        .list("preprocessor", FASM_PREPROCESSOR)
        .list("registers", REGISTERS)
        .list("operators", "defined used");
        "Normal", Normal {
            use common::line_comment(";", "Comment");
            use labels;
            Char('{') => Operator, Push("Structure Body");
            Word("equ") => Preprocessor, Stay, first_non_space.insensitive;
            words_i "preprocessor" Preprocessor, "control" ControlFlow, "types" DataType, "instructions" BuiltIn;
            words_i "builtins" BuiltIn, "registers" Keyword;
            Re(VECTOR_REGISTER) => Keyword;
            Re(r"(?i:r(?:[89]|1[0-5]))\b") => Keyword;
            words_i "operators" Operator;
            Re(r"\.[A-Za-z_]\w*") => Normal, Stay, first_non_space;
            use intel_values;
            AnyOf(".+-*/%&|^~[]()},:$=<>") => Operator;
        }
        "Structure Body", Normal {
            Spaces => Normal;
            Re(r"\.[A-Za-z_]\w*") => Normal, Pop(1);
            leave Pop(1);
        }
    };
    intel_strings(lang).build()
}

pub(crate) fn gnu_assembler() -> Syntax {
    let lang = contexts! { Lang::new(super::GNUASSEMBLER)
        .weak_delims(".")
        .list("keywords", GNU_KEYWORDS)
        .list("control", "call ja jae jb jbe jc je jg jge jl jle jmp jne jnz jz ret")
        .list("registers", REGISTERS)
        .list("extended registers", EXTENDED_REGISTERS);
        "Normal", Normal {
            use common::hash_comment;
            Char('@') => Comment, Push("Hash Comment");
            Str("/*") => Comment, Push("Block Comment");
            use labels;
            words_i "keywords" Keyword, "control" ControlFlow;
            Char('%') => Operator, Push("Register");
            Char('"') => String, Push("Double Quote");
            Re(r"'(?:\\.|[^'])'") => Char;
            Re(r"0[bB][01]+|0[xX][0-9A-Fa-f]+|0[0-7]+") => BaseN;
            Re(r"\$?[0-9]+") => DecVal;
            AnyOf("+-*/&|^~[](),:=<>") => Operator;
            Ident => Normal;
        }
        "Register", Normal {
            KwI("registers") => Keyword, Pop(1);
            KwI("extended registers") => Keyword, Pop(1);
            Re(VECTOR_REGISTER) => Keyword, Pop(1);
            otherwise Pop(1);
        }
        "Block Comment", Comment { Str("*/") => Comment, Pop(1); include "##Comments"; }
    };
    let lang = common::hash_comment_context(lang);
    common::quoted(
        lang,
        "Double Quote",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

fn labels(c: Ctx) -> Ctx {
    c.rule(M::Re(r"(?:\.?[A-Za-z_]\w*|[0-9]+):"), Function, Stay)
}

fn intel_values(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"0[xX][0-9A-Fa-f]+|0[bB][01]+") => BaseN;
        Re(r"[0-9][0-9A-Fa-f]*[hH]\b|[01]+[bB]\b|[0-7]+[oOqQ]\b") => BaseN;
        Float => Float;
        Re(r"[0-9]+") => DecVal;
        Char('"') => String, Push("Double Quote");
        Char('\'') => String, Push("Single Quote");
        Ident => Normal;
    }
}

fn intel_strings(lang: Lang) -> Lang {
    let lang = common::line_comment_context(lang, "Comment");
    let lang = common::quoted(lang, "Double Quote", '"', String, None);
    common::quoted(lang, "Single Quote", '\'', String, None)
}

const INSTRUCTIONS: &str = "
    adc add and bswap bt btc btr bts cdq clc cld cli cmc cmp cmpsb cmpsd cmpsq cmpsw cpuid cwd cwde
    daa das dec div enter hlt idiv imul in inc int into invd lea leave lodsb lodsd lodsq lodsw mov
    movaps movd movdqa movdqu movsb movsd movsq movss movsw movsx movsxd movzx mul neg nop not or
    out pop popa popad popf push pusha pushad pushf rcl rcr rdtsc rol ror sahf sal sar sbb scasb
    scasd scasq scasw shl shld shr shrd stc std sti stosb stosd stosq stosw sub test vaddps vmovdqa
    xadd xchg xor
";

const NASM_CONTROL: &str = "
    call iret iretd iretq ja jae jb jbe jc je jg jge jl jle jmp jna jnae jnb jnbe jnc jne jng jnge
    jnl jnle jno jnp jns jnz jo jp jpe jpo js jz ret retf retn
";

const NASM_TYPES: &str = "
    byte db dd do dq dt dw dword dy dz equ oword ptr qword resb resd reso resq rest resw resy resz
    times tword word yword zword
";

const NASM_DIRECTIVES: &str = "
    %assign %define %elif %else %endif %endmacro %endrep %error %if %ifdef %ifndef %imacro %include
    %macro %rep %undef %unmacro %warning
";

const FASM_BUILTINS: &str = "
    align entry extrn format include load org public section segment store use16 use32 use64
";

const FASM_CONTROL: &str = "
    call iret iretd iretq ja jae jb jbe jc je jg jge jl jle jmp jna jnae jnb jnbe jnc jne jng jnge
    jnl jnle jno jnp jns jnz jo jp jpe jpo js jz ret retf retn syscall
";

const FASM_PREPROCESSOR: &str = "
    common display else end err fix if irp irps label local macro match purge repeat rept restore
    restruc reverse struc virtual while
";

const GNU_KEYWORDS: &str = "
    .align .ascii .asciz .att_syntax .balign .byte .data .else .end .endif .endm .equ .file .fill
    .global .globl .hidden .if .include .intel_syntax .long .macro .org .p2align .quad .section .set
    .size .space .string .text .type .weak .word .zero addl addq andl andq cmpb cmpl cmpq decl decq
    incl incq leal leaq movb movl movq movw orl orq popq pushq subl subq syscall test testb testl
    testq xorl xorq
";

const EXTENDED_REGISTERS: &str = "
    bpl dil eflags eip r10 r10b r10d r10w r11 r11b r11d r11w r12 r12b r12d r12w r13 r13b r13d r13w
    r14 r14b r14d r14w r15 r15b r15d r15w r8 r8b r8d r8w r9 r9b r9d r9w rip
";

const VECTOR_REGISTER: &str = r"(?i:[xyz]mm(?:[0-9]|[12][0-9]|3[01]))\b";

const REGISTERS: &str = "
    ah al ax bh bl bp bx ch cl cs cx dh di dl ds dx eax ebp ebx ecx edi edx es esi esp fs gs rax rbp
    rbx rcx rdi rdx rsi rsp si sp ss
";
