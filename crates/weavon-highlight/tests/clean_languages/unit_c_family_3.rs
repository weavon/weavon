use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"cpp/attributes"#,
        r#"cpp"#,
        false,
        r#"struct __attribute__((packed) S
class W {};
}
struct __attribute__(packed)) S
class W {};
}
struct __attribute__(packed S
class W {};
}
struct __attribute__((packed S
class W {};
}
struct __attribute__((aligned(8) S
class W {};
}
struct __attribute__ S
class W {};
}
struct __attribute__((a("x"), b)) S"#,
        r#"kw	struct
--	 
ex	__attribute__((packed) S

kw	class
--	 W 
op	{};

op	}

kw	struct
--	 
ex	__attribute__(packed)) S

kw	class
--	 W 
op	{};

op	}

kw	struct
--	 
ex	__attribute__(packed S

ex	class W {};

ex	}

ex	struct __attribute__((packed S

ex	class W {};

ex	}

ex	struct __attribute__((aligned(8) S

kw	class
--	 W 
op	{};

op	}

kw	struct
--	 
ex	__attribute__ S

kw	class
--	 W 
op	{};

op	}

kw	struct
--	 
ex	__attribute__((a(
st	"x"
ex	), b))
--	 S

"#,
    ),
    (
        r#"cpp/fields"#,
        r#"cpp"#,
        false,
        r#""{} {1} {:x} {0:>5} {{ }} {a} {1:{2}} {a:b} {1 } { }"
char c = '{}'; auto r = R"({} \n %d)";
x // c\
and or not"#,
        r#"st	"
sc	{}
st	 
sc	{1}
st	 
sc	{:x}
st	 
sc	{0:>5}
st	 
sc	{{
st	 
sc	}}
st	 {a} 
sc	{1:{2}}
st	 {a:b} {1 } { }"

dt	char
--	 c 
op	=
--	 
ch	'{
er	}
ch	'
op	;
--	 
kw	auto
--	 r 
op	=
--	 
st	R"(
sc	{}
vs	 \\n 
sc	%d
st	)"
op	;

--	x 
co	// c
er	\\

co	and or not

"#,
    ),
    (
        r#"objectivec/directives"#,
        r#"objectivec"#,
        false,
        r#"#iport <a.h> x "b" // c
#define A <b> 1 "x" // c
#import "a" /* c */
#defineX 2 // TODO
#define X 2 // TODO
#if x // c
# foo
#
#pragma mark x // c
#7 x
if1.5e3 x1.0f .5 1.5.5 .1.0f
and or not xor bitand bitor compl and_eq or_eq not_eq
#include L"x"
#include <a
#if "a
#define A
#error x \"#,
        r#"pp	#iport 
im	<a.h>
pp	 x 
im	"b"
pp	 
co	// c

pp	#define A 
im	<b>
pp	 1 
im	"x"
pp	 
co	// c

pp	#import 
im	"a"
pp	 
co	/* c */

pp	#defineX 2 
co	// 
al	TODO

pp	#define X 2 
co	// 
al	TODO

pp	#if x 
co	// c

pp	# foo

pp	#

pp	#pragma mark x 
co	// c

pp	#7 x

--	if1
op	.
dv	5
--	e3 x1
op	.
dv	0
--	f 
fl	.5
--	 
fl	1.5
op	.
dv	5
--	 
fl	.1
op	.
dv	0
--	f

--	and or not xor bitand bitor compl and_eq or_eq not_eq

pp	#include L
im	"x"

pp	#include <a

pp	#if "a

pp	#define A

pp	#error x \\

"#,
    ),
    (
        r#"objectivecpp/directives"#,
        r#"objectivecpp"#,
        false,
        r#"#iport <a.h> x "b" // c
#define A <b> 1 "x" // c
#import "a" /* c */
#defineX 2 // TODO
#define X 2 // TODO
#if x // c
# foo
#
#pragma mark x // c
#7 x
if1.5e3 x1.0f .5 1.5.5 .1.0f
and or not xor bitand bitor compl and_eq or_eq not_eq
#include L"x"
#include <a
#if "a
#define A
#error x \"#,
        r#"pp	#iport 
im	<a.h>
pp	 x 
im	"b"
pp	 
co	// c

pp	#define A <b> 1 "x" // c

pp	#import 
im	"a"
pp	 
co	/* c */

pp	#defineX 2 // TODO

pp	#define X 2 // TODO

pp	#if x 
co	// c

pp	# foo

pp	#

pp	#pragma mark x 
co	// c

pp	#7 x

--	if1
op	.
dv	5
--	e3 x1
op	.
dv	0
--	f 
fl	.5
--	 
fl	1.5
op	.
dv	5
--	 
fl	.1
op	.
dv	0
--	f

kw	and
--	 
kw	or
--	 
kw	not
--	 
kw	xor
--	 
kw	bitand
--	 
kw	bitor
--	 
kw	compl
--	 
kw	and_eq
--	 
kw	or_eq
--	 
kw	not_eq

pp	#include L
im	"x"

pp	#include <a

pp	#if "a

pp	#define A

pp	#error x \\

"#,
    ),
];
