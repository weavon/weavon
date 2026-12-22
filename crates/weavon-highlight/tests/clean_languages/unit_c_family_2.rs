use super::Case;

pub(super) const CASES: &[Case] = &[(
    r#"cpp/literals"#,
    r#"cpp"#,
    false,
    r#"#define A(L,u,U,Lx,ux,Ux,uxy,LUA_X,R,a) L u U Lx ux R x
#define A if else for sizeof int void struct true FILE uint8_t LL u8 u8x L1
#define Lfoo Ubar
#define f(x) x.u + x->Lx + ux
#define A "a" L"b" u8"c" 'c' L'c'
#define A 08 0x1G 1.5e 0b12 1abc 0b 0x 09.5 08e1 1u8
#define Z do { x; } while (0)
#define A(if) if
#define if 1
#define L 1
#define   L u
  L if x
#define A x // c
#define A TODO // TODO
# define foo
#define
#define A(
#define A @ $ ` \ #x ##y
#undef L
#undef foo bar if
#if L if x
#ifdef L
#error if L
#pragma once L
#include <a.h
#include "a.h
#include L
#include <a.h> if L // c
#include "a.h" /* c */ L
#include
#include_next <a.h>
#include <a b.h> x
#include 'x'
#include x.h
#INCLUDE <a>
#IF x
#ELIF x
#ELSE
#elif x
#if
#else x if
#endif x
#line 3 "x"
# 3 "x"
#foo if
#embed "x"
#warning "x" if
#elifdef L
#define A "a
#define A 'a
"\1 \12 \123 \1234 \0 \8 \x1 \x12 \x123 \xg \u1234 \u123 \U00012345 \e \E \? \c \`"
"% %d %-5d %s%% %y %l %5 %.3f %*d %I64d %ld %lld %hhx %n %p %a"
'\n'
'\12'
'\1234'
'\n\n'
'\x41'
'a'b
''a'
\ x
1.5e+
1.5e+3
1e5
1e
0x
0x1.p1
0x1.8
0x.8p1
.5
.
.5.5
1.5.5
5..
0b1.2
0x1'F
0'1
1.5l
1.5f
1.5F
1.5u
1u
1U
1ULL
1LLU
1lu
1Ll
1ull;
1u.
1.f
0.f
0.5
00.5
0e1
1'0.5
0b
1L"a"
1 2
1'
1'a'
0xF.f
1.e3
"\0 \01 \012 \033 \0333 \07x \00"
foo_t Foo_t footype my_type My_type Mytype x_type x_t _t t_ g_x gx m_x s_x l_x a_ A_ Ab_ aB_ a__ ab_c_ _a_ _a A_B_ x_1_ x_1 m_ m_X io_x
get_type value_type size_type Get_Type Type T_ t_x p_x c_x k_x kX eX
$ @ ` $a a$ \ é a_é
[[noreturn]] [[a::b("x", 1)]] [[ x
std::string std::foo<int> std ::std::x
::a a::b A::B<int>::c
assert(x) __FILE__ __func__ __cplusplus linux __unix__ NULL nullptr errno EOF stdin
1_km 1.5_km "a"_s "a"s 1s 1.5h 1min 1ms 1us 1ns 1i 1il 1if 1.5i 0x1_a 1z 1uz 1zu
'a'_c
R"(a)b)" R"x(a)"b)x" u8R"(z)" LR"(z)"_s
template<typename T> concept C = requires { a; };
x <=> y; x->*y; .*
#include <a> // c
#  define X(a) #a
#pragma omp x // c
#pragma TODO "x"
#error foo "x" /* c */
#line 3 "x" z
#ifdef A B
#ifndef A // c
#if defined(A) && 1 /* x */ || "s"
#undef A
#if 0
#else
#endif // A
#import <a>
#ident "x"
#warning x
#assert x
1d 1y 1sv 2d 1.5d "a"sv "a"x "a"sx
0x1p 0x1p+ 0x 0x. 0x.1
01'2 01'
0b1'0
1__a 1_
1u'a'
#undef foo + "x" 1 // c
#undef std::x @
#define A std::x __FILE__ assert foo_t m_x "a"_s
#define
#define A
#include L x
#include <a
#include <a> // c
#include <a>x
#include "a"
#ifdef
#elif
#if  // c
#else // c
#else/**/x
#endif x // y
# if x
#embed <a> x(1)
#embed "a
#elifdef
#elifndef x
#error
#line
#pragma
[[a]] [[ "x" 1 a.b [c] ]] y
'\x' '\u12' '\u1234' '\0' '\012' '\01a'
'ab
'\nab'
"%-+ #05.3lu %% %5% %.* %.*s %ls %Lf %jd %zd %td %S %C %m"
a#b
a @ b
x\y"#,
    r#"pp	#define A
op	(
--	L
op	,
--	u
op	,
--	U
op	,
--	Lx
op	,
--	ux
op	,
--	Ux
op	,
--	uxy
op	,
--	LUA_X
op	,
--	R
op	,
--	a
op	)
pp	 
--	L
pp	 
--	u
pp	 
--	U
pp	 
--	Lx
pp	 
--	ux
pp	 
--	R
pp	 
--	x

pp	#define A 
cf	if
pp	 
cf	else
pp	 
cf	for
pp	 
kw	sizeof
pp	 
dt	int
pp	 
dt	void
pp	 
kw	struct
pp	 
kw	true
pp	 
dt	FILE
pp	 
dt	uint8_t
pp	 
--	LL
pp	 
--	u8
pp	 
--	u8x
pp	 
--	L1

pp	#define Lfoo 
--	Ubar

pp	#define f
op	(
--	x
op	)
pp	 
--	x
op	.
--	u
pp	 
op	+
pp	 
--	x
op	->
--	Lx
pp	 
op	+
pp	 
--	ux

pp	#define A 
st	"a"
pp	 
st	L"b"
pp	 
st	u8"c"
pp	 
ch	'c'
pp	 
ch	L'c'

pp	#define A 
dv	0
er	8
pp	 
bn	0x1
er	G
pp	 
fl	1.5
er	e
pp	 
bn	0b1
er	2
pp	 
dv	1
er	abc
pp	 
dv	0
er	b
pp	 
dv	0
er	x
pp	 
fl	09.5
pp	 
fl	08e1
pp	 
dv	1
er	u8

pp	#define Z 
cf	do
pp	 
op	{
pp	 
--	x
op	;
pp	 
op	}
pp	 
cf	while
pp	 
op	(
dv	0
op	)

pp	#define A
op	(
cf	if
op	)
pp	 
cf	if

pp	#define if 
dv	1

pp	#define L 
dv	1

pp	#define   L 
--	u

--	  L 
cf	if
--	 x

pp	#define A 
--	x
pp	 
co	// c

pp	#define A 
--	TODO
pp	 
co	// 
al	TODO

pp	# define foo

pp	#define

pp	#define A
op	(

pp	#define A 
er	@
pp	 
er	$
pp	 
er	`
pp	 
er	\\
pp	 
op	#
--	x
pp	 
op	##
--	y

pp	#undef L

pp	#undef foo 
--	bar
pp	 
cf	if

pp	#if L if x

pp	#ifdef L

pp	#error if L

pp	#pragma once L

pp	#include <a.h

pp	#include "a.h

pp	#include L

pp	#include 
im	<a.h>
pp	 
er	if L // c

pp	#include 
im	"a.h"
pp	 
co	/* c */
pp	 
er	L

pp	#include

pp	#include_next 
im	<a.h>

pp	#include 
im	<a b.h>
pp	 
er	x

pp	#include 'x'

pp	#include x.h

pp	#
er	INCLUDE <a>

pp	#
er	IF x

pp	#
er	ELIF x

pp	#
er	ELSE

pp	#elif x

pp	#
er	if

pp	#else 
er	x if

pp	#endif 
er	x

pp	#line 3 "x"

pp	# 3 "x"

pp	#
er	foo if

pp	#embed 
im	"x"

pp	#warning "x" if

pp	#elifdef L

pp	#define A 
st	"a

pp	#define A 
ch	'a

st	"
er	\\1
st	 
er	\\1
st	2 
er	\\1
st	23 
er	\\1
st	234 
sc	\\0
st	 
er	\\8
st	 
sc	\\x1
st	 
sc	\\x12
st	 
sc	\\x123
st	 
er	\\x
st	g 
sc	\\u1234
st	 
er	\\u123
st	 
sc	\\U00012345
st	 
sc	\\e
st	 
er	\\E
st	 
sc	\\?
st	 
er	\\c
st	 
er	\\`
st	"

st	"
sc	% %
st	d 
sc	%-5d
st	 
sc	%s%%
st	 %y %l %5 
sc	%.3f
st	 
sc	%*d
st	 %I64d 
sc	%ld
st	 
sc	%lld
st	 
sc	%hhx
st	 
sc	%n
st	 
sc	%p
st	 
sc	%a
st	"

ch	'
sc	\\n
ch	'

ch	'\\
er	12
ch	'

ch	'\\
er	1234
ch	'

ch	'
sc	\\n
er	\\n
ch	'

ch	'
sc	\\x41
ch	'

ch	'a'
--	b

ch	'
er	'
--	a
ch	'

--	\\ x

fl	1.5
er	e
op	+

fl	1.5e+3

fl	1e5

dv	1
er	e

dv	0
er	x

fl	0x1.p1

fl	0x1.8

fl	0x.8p1

fl	.5

op	.

fl	.5
er	.5

fl	1.5
er	.5

fl	5.
er	.

bn	0b1
er	.2

bn	0x1'F

bn	0'1

fl	1.5
bu	l

fl	1.5
bu	f

fl	1.5
bu	F

fl	1.5
er	u

dv	1
bu	u

dv	1
bu	U

dv	1
bu	ULL

dv	1
bu	LLU

dv	1
bu	lu

dv	1
er	Ll

dv	1
bu	ull
op	;

dv	1
bu	u
er	.

fl	1.
bu	f

fl	0.
bu	f

fl	0.5

fl	00.5

fl	0e1

fl	1'0.5

dv	0
er	b

dv	1
bu	L
st	"a"

dv	1
--	 
dv	2

dv	1
er	'

dv	1
er	'a'

fl	0xF.f

fl	1.e3

st	"
sc	\\0
st	 
sc	\\01
st	 
sc	\\012
st	 
sc	\\033
st	 
sc	\\0333
st	 
sc	\\07
st	x 
sc	\\00
st	"

dt	foo_t
--	 
dt	Foo_t
--	 footype 
dt	my_type
--	 
dt	My_type
--	 Mytype 
dt	x_type
--	 
dt	x_t
--	 _t 
va	t_
--	 
va	g_x
--	 gx 
va	m_x
--	 
va	s_x
--	 l_x 
va	a_
--	 A_ Ab_ 
va	aB_
--	 a__ 
va	ab_c_
--	 _a_ _a A_B_ 
va	x_1_
--	 x_1 
va	m_
--	 
va	m_X
--	 io_x

dt	get_type
--	 
dt	value_type
--	 
dt	size_type
--	 Get_Type Type T_ t_x p_x c_x k_x kX eX

er	$
--	 
er	@
--	 
er	`
--	 
er	$
--	a a
er	$
--	 \\ é a_é

op	[[
at	noreturn
op	]]
--	 
op	[[
at	a
op	::
at	b
op	(
st	"x"
op	,
at	 
dv	1
op	)]]
--	 
op	[[
at	 x

at	std
op	::
at	string std
op	::
at	foo
op	<
at	int
op	>
at	 std 
op	::
at	std
op	::
at	x

op	::
at	a a
op	::
at	b A
op	::
at	B
op	<
at	int
op	>::
at	c

at	assert
op	(
at	x
op	)
at	 __FILE__ __func__ __cplusplus linux __unix__ 
--	NULL
at	 nullptr errno 
--	EOF
at	 stdin

dv	1
op	_km
at	 
dv	1
er	.5_km
at	 
st	"a"
op	_s
at	 
st	"a"
bu	s
at	 
dv	1
bu	s
at	 
dv	1
er	.5h
at	 
dv	1
bu	min
at	 
dv	1
bu	ms
at	 
dv	1
bu	us
at	 
dv	1
bu	ns
at	 
dv	1
bu	i
at	 
dv	1
bu	il
at	 
dv	1
bu	if
at	 
dv	1
er	.5i
at	 
bn	0x1
op	_a
at	 
dv	1
bu	z
at	 
dv	1
bu	uz
at	 
dv	1
bu	zu

at	'a'_c

at	R
st	"(a)b)"
at	 R
st	"x(a)"
at	b
op	)
at	x
st	" u8R"
op	(
at	z
op	)
st	" LR"
op	(
at	z
op	)
st	"_s

at	template
op	<
at	typename T
op	>
at	 concept C 
op	=
at	 requires 
op	{
at	 a; 
op	}
at	;

at	x 
op	<=>
at	 y; x
op	->*
at	y; 
op	.*

op	#
at	include 
op	<
at	a
op	>
at	 
co	// c

op	#
at	  define X
op	(
at	a
op	)
at	 
op	#
at	a

op	#
at	pragma omp x 
co	// c

op	#
at	pragma 
--	TODO
at	 
st	"x"

op	#
at	error foo 
st	"x"
at	 
co	/* c */

op	#
at	line 
dv	3
at	 
st	"x"
at	 z

op	#
at	ifdef A B

op	#
at	ifndef A 
co	// c

op	#
at	if defined
op	(
at	A
op	)
at	 
op	&&
at	 
dv	1
at	 
co	/* x */
at	 
op	||
at	 
st	"s"

op	#
at	undef A

op	#
at	if 
dv	0

op	#
at	else

op	#
at	endif 
co	// A

op	#
at	import 
op	<
at	a
op	>

op	#
at	ident 
st	"x"

op	#
at	warning x

op	#
at	assert x

dv	1
bu	d
at	 
dv	1
bu	y
at	 
dv	1
er	sv
at	 
dv	2
bu	d
at	 
dv	1
er	.5d
at	 
st	"a"
bu	sv
at	 
st	"a"
at	x 
st	"a"
at	sx

bn	0x1
er	p
at	 
bn	0x1
er	p
op	+
at	 
dv	0
er	x
at	 
dv	0
er	x.
at	 
dv	0
er	x.1

bn	01'2
at	 
bn	01
er	'

bn	0b1'0

dv	1
op	__a
at	 
dv	1
op	_

dv	1
bu	u
er	'a'

op	#
at	undef foo 
op	+
at	 
st	"x"
at	 
dv	1
at	 
co	// c

op	#
at	undef std
op	::
at	x @

op	#
at	define A std
op	::
at	x __FILE__ assert foo_t m_x 
st	"a"
op	_s

op	#
at	define

op	#
at	define A

op	#
at	include L x

op	#
at	include 
op	<
at	a

op	#
at	include 
op	<
at	a
op	>
at	 
co	// c

op	#
at	include 
op	<
at	a
op	>
at	x

op	#
at	include 
st	"a"

op	#
at	ifdef

op	#
at	elif

op	#
at	if  
co	// c

op	#
at	else 
co	// c

op	#
at	else
co	/**/
at	x

op	#
at	endif x 
co	// y

op	#
at	 if x

op	#
at	embed 
op	<
at	a
op	>
at	 x
op	(
dv	1
op	)

op	#
at	embed 
st	"a

op	#
at	elifdef

op	#
at	elifndef x

op	#
at	error

op	#
at	line

op	#
at	pragma

op	[[
at	a
op	]]
--	 
op	[[
at	 
st	"x"
at	 
dv	1
at	 a
op	.
at	b 
op	[
at	c
op	]
at	 
op	]]
--	 y

ch	'\\
er	x
ch	'
--	 
ch	'\\
er	u12
ch	'
--	 
ch	'\\
er	u1234
ch	'
--	 
ch	'
sc	\\0
ch	'
--	 
ch	'
sc	\\012
ch	'
--	 
ch	'
sc	\\01
er	a
ch	'

ch	'a
er	b

ch	'
sc	\\n
er	ab
ch	'

st	"
sc	%-+ #05.3lu
st	 
sc	%%
st	 
sc	%5%
st	 %.* 
sc	%.*s
st	 
sc	%ls
st	 
sc	%Lf
st	 
sc	%jd
st	 
sc	%zd
st	 
sc	%td
st	 %S %C %m"

--	a
er	#b

--	a 
er	@
--	 b

--	x\\y

"#,
)];
