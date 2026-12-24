use super::Case;

pub(super) const CASES: &[Case] = &[(
    r#"css/values"#,
    r#"css"#,
    false,
    r#"a { padding: 0.5m; margin: 1.5.5px -1px +2em .5em 1e3 1e3px 1px2 10 10% 0x; }
a { width: env(safe-area-inset-left, 0px) env(x); }
@media (hover: hover) and (min-width: 900px) { a { color: red } }
@media (prefers-color-scheme: dark) and (any-hover: none), print { a { b: c } }
@media screen and (hover) {} @media not all and (width >= 600px) {}
@media hover) x { }
a { color: red
a { b { color: red } & c { d: e } }
a { &:hover { x: y } }
.a .b { fill: red; } .c {
.a { { fill: red }
a: b; c: d { e: f }
a { x: foo(1, 2) bar } a { x: .5 } a { x: a.b }
a { transform: translateX(-31px) rotate(-17deg); }
a { x: calc(1px + (2 * var(--x))) } a { x: min(1px, 2em) }
a { x: (1px) } a { --x: 1px } a { --x: {a:b} }
a { filter: progid:DXImageTransform.Microsoft.gradient(startColorstr='#80000000',endColorstr='#80000000'); }
a { b: c } }
a { grid-area: 1 / 2 / 3; font: 12px/1.5 "x", serif; }
a::before { content: "\201C" attr(x) '\''; }
a[href^="x"] , a[b=c i] { }
@import url("x.css") screen; @import "x" layer(a); @charset "utf-8"; @layer a, b; @namespace svg url(x);
@font-face { font-family: x; src: url(x) format("woff"), local("y"); }
@supports (display: grid) and (not (display: inline-grid)) { a { b: c } }
@container x (min-width: 1px) { a { b: c } }
@page :first { margin: 1in }
@keyframes x { from { a: b } 50% { c: d } to { e: f } } @-webkit-keyframes y { from { a: b } }
a:not(.b):nth-child(2n+1 of .x):is(a, b):where(.c) > d ~ e + f || g { }
a { color: #fff #ffff #12345 #abcdef #xyz #fffg; }
a { color: red !important; b: c ! important; d: e !x }
/* a TODO */ // b
<!-- a { b: c } -->
a { x: U+0025-00FF, u+4??; y: 1fr auto minmax(0, 1fr) [a] }
a) b(c) { d: e }
@medi (max-width: 740px) { a { b: c } }
@media (foo: 1px) and (1px <= width) { a { b: c } }
a { b: c { d: e } } a { : c } a {:hover { b: c } }
a { b : c; b /* x */ : d }
@media print { a { b: c } } } a { b: c }"#,
    r#"--	a { 
kw	padding
ch	:
--	 
dv	0.5m
op	;
--	 
kw	margin
ch	:
--	 
dv	1.5.5
dt	px
--	 
dv	-1
dt	px
--	 
dv	+2
dt	em
--	 
dv	.5
dt	em
--	 
dv	1e3
--	 
dv	1e3
dt	px
--	 
dv	1px2 10
--	 
dv	10
dt	%
--	 
dv	0
dt	x
op	;
--	 }

--	a { 
kw	width
ch	:
--	 
fu	env(
--	safe-area-inset-left
op	,
--	 
dv	0
dt	px
fu	)
--	 
fu	env(
--	x
fu	)
op	;
--	 }

im	@media
--	 
fu	(
kw	hover
ch	:
--	 
kw	hover
fu	)
--	 
kw	and
--	 
fu	(
kw	min-width
ch	:
--	 
dv	900
dt	px
fu	)
--	 { a { 
kw	color
ch	:
--	 
cn	red
--	 } }

im	@media
--	 
fu	(
kw	prefers-color-scheme
ch	:
--	 
dv	dark
fu	)
--	 
kw	and
--	 
fu	(
kw	any-hover
ch	:
--	 
dv	none
fu	)
--	, 
an	print
--	 { a { b
ch	:
--	 
dv	c 
--	} }

im	@media
--	 
an	screen
--	 
kw	and
--	 
fu	(
kw	hover
fu	)
--	 {} 
im	@media
--	 
kw	not
--	 
an	all
--	 
kw	and
--	 
fu	(
kw	width
--	 
op	>=
--	 
dv	600
dt	px
fu	)
--	 {}

im	@media
--	 hover) x { }

--	a { 
kw	color
ch	:
--	 
cn	red

dv	a 
--	{ 
dv	b 
--	{ 
dv	color
--	: 
cn	red
--	 } 
op	&
--	 c { d
ch	:
--	 
dv	e 
--	} }

--	a { 
op	&
in	:hover
--	 { x
ch	:
--	 
dv	y 
--	} }

fu	.a
--	 
fu	.b
--	 { 
kw	fill
ch	:
--	 
cn	red
op	;
--	 } 
fu	.c
--	 {

fu	.a
--	 { { 
kw	fill
ch	:
--	 
cn	red
--	 }

--	a
ch	:
--	 
dv	b
op	;
--	 c
ch	:
--	 
dv	d 
--	{ 
dv	e
--	: 
dv	f 
--	}

--	a { x
ch	:
--	 foo
fu	(
dv	1
op	,
--	 
dv	2
fu	)
--	 
dv	bar 
--	} a { x
ch	:
--	 
dv	.5
--	 } a { x
ch	:
--	 
dv	a
--	.
dv	b 
--	}

--	a { 
kw	transform
ch	:
--	 
fu	translateX(
dv	-31
dt	px
fu	)
--	 
fu	rotate(
dv	-17
dt	deg
fu	)
op	;
--	 }

--	a { x
ch	:
--	 
fu	calc(
dv	1
dt	px
--	 
op	+
--	 (
dv	2
--	 
op	*
--	 
fu	var(
va	--x
fu	)
--	)
fu	)
--	 } a { x
ch	:
--	 
fu	min(
dv	1
dt	px
op	,
--	 
dv	2
dt	em
fu	)
--	 }

--	a { x
ch	:
--	 
fu	(
dv	1
dt	px
fu	)
--	 } a { 
va	--x
ch	:
--	 
dv	1
dt	px
--	 } a { 
va	--x
ch	:
--	 {
dv	a
--	:
dv	b
--	} }

--	a { 
kw	filter
ch	:
--	 
dv	progid
--	:
dv	DXImageTransform
--	.
dv	Microsoft
--	.gradient
fu	(
dv	startColorstr
--	=
st	'#80000000'
op	,
dv	endColorstr
--	=
st	'#80000000'
fu	)
op	;
--	 }

--	a { b
ch	:
--	 
dv	c 
--	} }

--	a { 
kw	grid-area
ch	:
--	 
dv	1
--	 / 
dv	2
--	 / 
dv	3
op	;
--	 
kw	font
ch	:
--	 
dv	12
dt	px
--	/
dv	1.5
--	 
st	"x"
op	,
--	 
dv	serif
op	;
--	 }

--	a
in	::before
--	 { 
kw	content
ch	:
--	 
st	"
sc	\\201C
st	"
--	 
fu	attr(
dv	x
fu	)
--	 
st	'
sc	\\'
st	'
op	;
--	 }

--	a
ex	[
ss	href
op	^=
st	"x"
ex	]
--	 
op	,
--	 a
ex	[
ss	b
op	=
st	c 
op	i
ex	]
--	 { }

im	@import
--	 
fu	url(
st	"x.css"
fu	)
--	 
an	screen
op	;
--	 
im	@import
--	 
st	"x"
--	 layer
fu	(
dv	a
fu	)
op	;
--	 
im	@charset
--	 
st	"utf-8"
op	;
--	 
im	@layer
--	 a
op	,
--	 b
op	;
--	 
im	@namespace
--	 svg 
fu	url(
st	x
fu	)
op	;

im	@font-face
--	 { 
kw	font-family
ch	:
--	 
dv	x
op	;
--	 
kw	src
ch	:
--	 
fu	url(
st	x
fu	)
--	 
fu	format(
st	"woff"
fu	)
op	,
--	 
fu	local(
st	"y"
fu	)
op	;
--	 }

im	@supports
--	 
fu	(
kw	display
ch	:
--	 
dv	grid
fu	)
--	 
kw	and
--	 
fu	(
kw	not
--	 
fu	(
kw	display
ch	:
--	 
dv	inline-grid
fu	))
--	 { a { b
ch	:
--	 
dv	c 
--	} }

im	@container
--	 x 
fu	(
kw	min-width
ch	:
--	 
dv	1
dt	px
fu	)
--	 { a { b
ch	:
--	 
dv	c 
--	} }

im	@page
--	 
in	:first
--	 { 
kw	margin
ch	:
--	 
dv	1
dt	in
--	 }

im	@keyframes
--	 x { 
dv	from
--	 { a
ch	:
--	 
dv	b 
--	} 
dv	50%
--	 { c
ch	:
--	 
dv	d 
--	} 
dv	to
--	 { e
ch	:
--	 
dv	f 
--	} } 
im	@-webkit-keyframes
--	 y { from { a
ch	:
--	 
dv	b 
--	} }

--	a
in	:not(
fu	.b
in	):nth-child(
dv	2
dt	n
op	+
dv	1
--	 
kw	of
--	 
fu	.x
in	):is(
--	a
op	,
--	 b
in	):where(
fu	.c
in	)
--	 
op	>
--	 d 
op	~
--	 e 
op	+
--	 f 
op	||
--	 g { }

--	a { 
kw	color
ch	:
--	 
cn	#fff
--	 
cn	#ffff
--	 
cn	#1234
dv	5
--	 
cn	#abcdef
--	 #
dv	xyz 
cn	#fff
dv	g
op	;
--	 }

--	a { 
kw	color
ch	:
--	 
cn	red
--	 
at	!important
op	;
--	 b
ch	:
--	 
dv	c 
at	!
--	 
dv	important
op	;
--	 d
ch	:
--	 
dv	e 
at	!
dv	x 
--	}

co	/* a 
al	TODO
co	 */
--	 
er	// b

--	<!-- a { b
ch	:
--	 
dv	c 
--	} --
op	>

--	a { x
ch	:
--	 
dv	U+0025-00FF
op	,
--	 
dv	u+4
--	??
op	;
--	 y
ch	:
--	 
dv	1
dt	fr
--	 
bu	auto
--	 
fu	minmax(
dv	0
op	,
--	 
dv	1
dt	fr
fu	)
--	 [
dv	a
--	] }

--	a) b
in	(
--	c
in	)
--	 { d
ch	:
--	 
dv	e 
--	}

im	@medi
--	 
fu	(
kw	max-width
ch	:
--	 
dv	740
dt	px
fu	)
--	 { a { b
ch	:
--	 
dv	c 
--	} }

im	@media
--	 
fu	(
dv	foo
ch	:
--	 
dv	1
dt	px
fu	)
--	 
kw	and
--	 
fu	(
dv	1
dt	px
--	 
op	<=
--	 
kw	width
fu	)
--	 { a { b
ch	:
--	 
dv	c 
--	} }

--	a { b
ch	:
--	 
dv	c 
--	{ 
dv	d
--	: 
dv	e 
--	} } a { 
in	:
--	 c } a {
in	:hover
--	 { b
ch	:
--	 
dv	c 
--	} }

--	a { b 
ch	:
--	 
dv	c
op	;
--	 b 
co	/* x */
--	 
ch	:
--	 
dv	d 
--	}

im	@media
--	 
an	print
--	 { a { b
ch	:
--	 
dv	c 
--	} } } a { b
ch	:
--	 
dv	c 
--	}

"#,
)];
