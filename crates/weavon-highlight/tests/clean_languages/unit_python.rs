use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"python/docstrings"#,
        r#"python"#,
        false,
        r#"f"{a.b}{a.b()}{a[1].c}{'x'.y}{a!r}{a:>{w}}{a:.2f}{a.b:x}{a, b}{a+b}{a=}{(a.b)}{[a.b for x in y]}"
f"{a:{w}.{p}f} {a:%Y-%m} {x!r:>5} {{}} {a{b}} {'a' if x.y else "b"}"
f'{d["k"]}' rf"{a.b}\d" fr'{a.b}' F"{a.b}" Rf"{a.b}"
f"{a.b:x.y}" f"{lambda x: 1}" f"{ a . b }" f"{1.5}" f"{.5}" f"{...}"
"%X {%X} {} {0} {a} {a.b} {a[0]} {a!r} {a:>5} {a:%Y} { } {a b} {a-b} {-a} {.a} {#a} {~a}"
"{a.b.c} {a[x.y]} {a:{b}} {0:{1}} {a[b]!r:x} {:x} {!r} {a: >5} {a:} {a!s} {a!z} {a:\n}"
"%s %d %-5s %5.2f %(name)s %% %5% %c %a %20b %y % d %i %Z %"
"a%20b 50%% 5% x %.f %*d %.*f %#x %+d %ld %hd %Lf %lld"
'%' "a%" "%%s" "%s%%" "100%"
"\u{%X}" "\u12" "\x4" "\N{DASH}" "\N" "\q \777 \8"
r"[a[\[\]b]" r"[^\]]" r"[\w.-]" r"[]a]" r"[^]a]" r"[a-z\d]+" r"[\n]" r"[[:x:]]" r"[a
r"[\-a]" r"[\]" r"[a]b]" r"\[a\]" r"[=:,\[\]]"
r"(?P<n>a)(?P=n)(?=x)(?!x)(?<=x)(?<!x)(?#c)(?i)(?>x)(?i:x)(?:x)"
r"a{2,3}b{,3}c{2}d{x}e{}*?+?" r"\bx\B\A\Z\d\D\w\W\s\S\1\12\k\g<1>"
r"a|b^c$.d" r"{a}" r"%s %d" rb"[a]\d" br"x" R"[a]" Rb"x" bR"x"
b"%s {a} \x41 \u1234 \N{DASH} \'" B"x" u"\n" U"x" ur"x""#,
        r#"ss	f"
sc	{
--	a
sc	.
--	b
sc	}{
--	a
sc	.
--	b()
sc	}{
--	a[
dv	1
--	]
sc	.
--	c
sc	}{
st	'x'
sc	.
--	y
sc	}{
--	a
sc	!r}{
--	a
sc	:
op	>
--	{w}
sc	}{
--	a
sc	:.2f}{
--	a
sc	.
--	b
sc	:x}{
--	a
sc	,
--	 b
sc	}{
--	a
op	+
--	b
sc	}{
--	a
op	=
sc	}{
--	(a.b)
sc	}{
--	[a.b 
cf	for
--	 x 
kw	in
--	 y]
sc	}
ss	"

ss	f"
sc	{
--	a
sc	:
--	{w}
sc	.
--	{p}f
sc	}
ss	 
sc	{
--	a
sc	:
op	%
--	Y
op	-%
--	m
sc	}
ss	 
sc	{
--	x
sc	!r:>5}
ss	 
ch	{{}}
ss	 
sc	{
--	a{b}
sc	}
ss	 
sc	{
st	'a'
--	 
cf	if
--	 x
sc	.
--	y 
cf	else
--	 
st	"b"
sc	}
ss	"

ss	f'
sc	{
--	d[
st	"k"
--	]
sc	}
ss	'
--	 
vs	rf"
sc	{
--	a
sc	.
--	b
sc	}
dv	\\d
vs	"
--	 
vs	fr'
sc	{
--	a
sc	.
--	b
sc	}
vs	'
--	 
ss	F"
sc	{
--	a
sc	.
--	b
sc	}
ss	"
--	 
vs	Rf"
sc	{
--	a
sc	.
--	b
sc	}
vs	"

ss	f"
sc	{
--	a
sc	.
--	b
sc	:
--	x
sc	.
--	y
sc	}
ss	"
--	 
ss	f"
sc	{
kw	lambda
--	 x
sc	: 1}
ss	"
--	 
ss	f"
sc	{
--	 a 
sc	.
--	 b 
sc	}
ss	"
--	 
ss	f"
sc	{
fl	1.5
sc	}
ss	"
--	 
ss	f"
sc	{
fl	.5
sc	}
ss	"
--	 
ss	f"
sc	{...}
ss	"

co	"%X {%X} {} {0} {a} {a.b} {a[0]} {a!r} {a:>5} {a:%Y} { } {a b} {a-b} {-a} {.a} {#a} {~a}"

co	"{a.b.c} {a[x.y]} {a:{b}} {0:{1}} {a[b]!r:x} {:x} {!r} {a: >5} {a:} {a!s} {a!z} {a:
ch	\\n
co	}"

co	"%s %d %-5s %5.2f %(name)s %% %5% %c %a %20b %y % d %i %Z %"

co	"a%20b 50%% 5% x %.f %*d %.*f %#x %+d %ld %hd %Lf %lld"

co	'%'
--	 
st	"a%"
--	 
st	"
sc	%%
st	s"
--	 
st	"
sc	%s%%
st	"
--	 
st	"100%"

co	"
er	\\
co	u{%X}"
--	 
st	"
er	\\
st	u12"
--	 
st	"
er	\\
st	x4"
--	 
st	"
ch	\\N{DASH}
st	"
--	 
st	"
er	\\
st	N"
--	 
st	"
er	\\
st	q 
ch	\\777
st	 
er	\\
st	8"

co	r"[a[
er	\\
co	[
er	\\
co	]b]"
--	 
vs	r"
pp	[^
ch	\\]
pp	]
vs	"
--	 
vs	r"
pp	[
dv	\\w
pp	.-]
vs	"
--	 
vs	r"
pp	[]a]
vs	"
--	 
vs	r"
pp	[^]a]
vs	"
--	 
vs	r"
pp	[a-z
dv	\\d
pp	]
op	+
vs	"
--	 
vs	r"
pp	[
ch	\\n
pp	]
vs	"
--	 
vs	r"
pp	[
ex	[:x:]
pp	]
vs	"
--	 
vs	r"
pp	[a

er	r"[\\-a]" r"[\\]" r"[a]b]" r"\\[a\\]" r"[=:,\\[\\]]"

er	r"(?P<n>a)(?P=n)(?=x)(?!x)(?<=x)(?<!x)(?#c)(?i)(?>x)(?i:x)(?:x)"

er	r"a{2,3}b{,3}c{2}d{x}e{}*?+?" r"\\bx\\B\\A\\Z\\d\\D\\w\\W\\s\\S\\1\\12\\k\\g<1>"

er	r"a|b^c$.d" r"{a}" r"%s %d" rb"[a]\\d" br"x" R"[a]" Rb"x" bR"x"

er	b"%s {a} \\x41 \\u1234 \\N{DASH} \\'" B"x" u"\\n" U"x" ur"x"

"#,
    ),
    (
        r#"python/strings"#,
        r#"python"#,
        false,
        r#"x = "%X {%X} {} {0} {a} {a.b} {a[0]} {a!r} {a:>5} {a:%Y} { } {a b} {a-b} {-a} {.a} {#a} {~a}"
x = "{a.b.c} {a[x.y]} {a:{b}} {0:{1}} {a[b]!r:x} {:x} {!r} {a: >5} {a:} {a!s} {a!z} {a:\n}"
x = "%s %d %-5s %5.2f %(name)s %% %5% %c %a %20b %y % d %i %Z %"
x = "a%20b 50%% 5% x %.f %*d %.*f %#x %+d %ld %hd %Lf %lld"
x = '%' "a%" "%%s" "%s%%" "100%"
x = "\u{%X}" "\u12" "\x4" "\N{DASH}" "\N" "\q \777 \8"
x = r"[a[\[\]b]" r"[^\]]" r"[\w.-]" r"[]a]" r"[^]a]" r"[a-z\d]+" r"[\n]" r"[[:x:]]" r"[a
x = r"[\-a]" r"[\]" r"[a]b]" r"\[a\]" r"[=:,\[\]]"
x = r"(?P<n>a)(?P=n)(?=x)(?!x)(?<=x)(?<!x)(?#c)(?i)(?>x)(?i:x)(?:x)"
x = r"a{2,3}b{,3}c{2}d{x}e{}*?+?" r"\bx\B\A\Z\d\D\w\W\s\S\1\12\k\g<1>"
x = r"a|b^c$.d" r"{a}" r"%s %d" rb"[a]\d" br"x" R"[a]" Rb"x" bR"x"
x = b"%s {a} \x41 \u1234 \N{DASH} \'" B"x" u"\n" U"x" ur"x"
x = r"[']" r'["]' r'[a' 1 r"[a\"b]" r"[a\\]" rf"[{a.b}]{a}[^x{b}]" rf"[a" ur"[a]\d" uR"[a]" r"[(|)*+?.^$]"
x = r"[a-\x41\u1234\1\12\N{X}\-\k\n\b\B\S]" r"[\[\]\\]" r"[[]" r"[]" r"[^]" r"[[:alpha:][:x]" r"[.%s{a}]"
x = r"a\" r'\'' r"(?P<n" r"(?P=n)(?P>n)(?'n'x)(?<n>a)(?#c)(?i)(?i:x)(?>x)(?&x)(?R)" r"\g<1>\g{1}\k<n>\k'n'\g1"
x = f"{a:x}{a:0>5}{a: >5}{a:,}{a:_}{a:,.2f}{a:%}{a:.1%}{a:+}{a:#x}{a:5s}{a:<{w}}{a!r:>{w}}{a:*^30}{a:}"
x = f"{a!s}{a!a:x}{a!x}{a != b}{a:=5}{a:=^5}{a::<5}{a:{w}}{a:02}{a:02d}{a:é>5}{a:xx}{a!r }{a !r}"
x = f"""{a
.b:
x}"""
x = "{:>10} {:,} {:.2f} {:*^5} {:{w}} {a.b[c].d!r:>5} {0.x} {0[a]} {a[ b]} {a:{b}.{c}} {a:d d} {a: d}"
x = '{"a": 1}' '{a: 1}' '{a,b}' '{a;}' '{1a}' '{a1}' '{_a}' '{a!}' '{a:' '{a}}' '{{a}' '{}}'"#,
        r#"--	x 
op	=
--	 
st	"
sc	%X
st	 {
sc	%X
st	} 
sc	{}
st	 
sc	{0}
st	 
sc	{a}
st	 
sc	{a.b}
st	 
sc	{a[0]}
st	 
sc	{a!r}
st	 
sc	{a:>5}
st	 {a:%Y} { } {a b} {a-b} {-a} {.a} {#a} {~a}"

--	x 
op	=
--	 
st	"
sc	{a.b.c}
st	 
sc	{a[x.y]}
st	 {a:
sc	{b}
st	} {0:
sc	{1}
st	} 
sc	{a[b]!r:x}
st	 
sc	{:x}
st	 
sc	{!r}
st	 
sc	{a: >5}
st	 
sc	{a:}
st	 
sc	{a!s}
st	 {a!z} {a:
ch	\\n
st	}"

--	x 
op	=
--	 
st	"
sc	%s
st	 
sc	%d
st	 
sc	%-5s
st	 
sc	%5.2f
st	 
sc	%(name)s
st	 
sc	%%
st	 
sc	%5%
st	 
sc	%c
st	 %a %20b %y 
sc	% d
st	 
sc	%i
st	 %Z %"

--	x 
op	=
--	 
st	"a%20b 50
sc	%%
st	 5
sc	% x
st	 %.f 
sc	%*d
st	 
sc	%.*f
st	 
sc	%#x
st	 
sc	%+d
st	 
sc	%ld
st	 
sc	%hd
st	 
sc	%Lf
st	 %lld"

--	x 
op	=
--	 
st	'%'
--	 
st	"a%"
--	 
st	"
sc	%%
st	s"
--	 
st	"
sc	%s%%
st	"
--	 
st	"100%"

--	x 
op	=
--	 
st	"
er	\\
st	u{
sc	%X
st	}"
--	 
st	"
er	\\
st	u12"
--	 
st	"
er	\\
st	x4"
--	 
st	"
ch	\\N{DASH}
st	"
--	 
st	"
er	\\
st	N"
--	 
st	"
er	\\
st	q 
ch	\\777
st	 
er	\\
st	8"

--	x 
op	=
--	 
vs	r"
pp	[a[
ch	\\[\\]
pp	b]
vs	"
--	 
vs	r"
pp	[^
ch	\\]
pp	]
vs	"
--	 
vs	r"
pp	[
dv	\\w
pp	.-]
vs	"
--	 
vs	r"
pp	[]a]
vs	"
--	 
vs	r"
pp	[^]a]
vs	"
--	 
vs	r"
pp	[a-z
dv	\\d
pp	]
op	+
vs	"
--	 
vs	r"
pp	[
ch	\\n
pp	]
vs	"
--	 
vs	r"
pp	[
ex	[:x:]
pp	]
vs	"
--	 
vs	r"
pp	[a

er	x = r"[\\-a]" r"[\\]" r"[a]b]" r"\\[a\\]" r"[=:,\\[\\]]"

--	x 
op	=
--	 
vs	r"
kw	(
fu	?P<n>
vs	a
kw	)
va	(?P=n)
ex	(
fu	?=
vs	x
ex	)(
fu	?!
vs	x
ex	)
kw	(
fu	?<
vs	=x
kw	)(
fu	?<
vs	!x
kw	)
co	(?#c)
fu	(?i)
ex	(
fu	?>
vs	x
ex	)(
fu	?i:
vs	x
ex	)
--	(?:
vs	x
--	)
vs	"

--	x 
op	=
--	 
vs	r"a
op	{2,3}
vs	b
op	{,3}
vs	c
op	{2}
vs	d{x}e{}
op	*?+?
vs	"
--	 
vs	r"
dv	\\b
vs	x
dv	\\B\\A\\Z\\d\\D\\w\\W\\s\\S
ch	\\1\\12
er	\\
vs	k
va	\\g<1>
vs	"

--	x 
op	=
--	 
vs	r"a
cf	|
vs	b
dv	^
vs	c
dv	$.
vs	d"
--	 
vs	r"{a}"
--	 
vs	r"%s %d"
--	 
vs	rb"
pp	[a]
dv	\\d
vs	"
--	 
vs	br"x"
--	 
vs	R"[a]"
--	 
vs	Rb"x"
--	 
vs	bR"x"

--	x 
op	=
--	 
st	b"%s {a} 
ch	\\x41
st	 
er	\\
st	u1234 
er	\\
st	N{DASH} 
ch	\\'
st	"
--	 
st	B"x"
--	 
st	u"
ch	\\n
st	"
--	 
st	U"x"
--	 
vs	ur"x"

--	x 
op	=
--	 
vs	r"
pp	[']
vs	"
--	 
vs	r'
pp	["]
vs	'
--	 
vs	r'
pp	[a
vs	'
--	 
dv	1
--	 
vs	r"
pp	[a
ch	\\"
pp	b]
vs	"
--	 
vs	r"
pp	[a
ch	\\\\
pp	]
vs	"
--	 
vs	rf"
pp	[
sc	{
--	a
sc	.
--	b
sc	}
pp	]
sc	{
--	a
sc	}
pp	[^x
sc	{
--	b
sc	}
pp	]
vs	"
--	 
vs	rf"
pp	[a
vs	"
--	 
vs	ur"[a]\\d"
--	 
vs	uR"[a]"
--	 
vs	r"
pp	[(|)*+?.^$]
vs	"

--	x 
op	=
--	 
vs	r"
pp	[a-
ch	\\x41\\u1234\\1\\12\\N{X}\\-
er	\\
pp	k
ch	\\n\\b
dv	\\B\\S
pp	]
vs	"
--	 
vs	r"
pp	[
ch	\\[\\]\\\\
pp	]
vs	"
--	 
vs	r"
pp	[[]
vs	"
--	 
vs	r"
pp	[]
vs	"
--	 
vs	r"
pp	[^]
vs	"
--	 
vs	r"
pp	[
ex	[:alpha:]
pp	[:x]
vs	"
--	 
vs	r"
pp	[.%s{a}]
vs	"

--	x 
op	=
--	 
vs	r"a
ch	\\"
vs	 r'
ch	\\'
vs	' r"
--	(?P
op	<
--	n
st	" r"
--	(?P
op	=
--	n)(?P
op	>
--	n)(?
st	'n'
--	x)(?
op	<
--	n
op	>
--	a)(?
co	#c)(?i)(?i:x)(?>x)(?&x)(?R)" r"\\g<1>\\g{1}\\k<n>\\k'n'\\g1"

--	x 
op	=
--	 
ss	f"
sc	{
--	a
sc	:x}{
--	a
sc	:0>5}{
--	a
sc	: >5}{
--	a
sc	:,}{
--	a
sc	:_}{
--	a
sc	:,.2f}{
--	a
sc	:%}{
--	a
sc	:.1%}{
--	a
sc	:+}{
--	a
sc	:#x}{
--	a
sc	:5s}{
--	a
sc	:
op	<
--	{w}
sc	}{
--	a
op	!
--	r
sc	:
op	>
--	{w}
sc	}{
--	a
sc	:*^30}{
--	a
sc	:}
ss	"

--	x 
op	=
--	 
ss	f"
sc	{
--	a
sc	!s}{
--	a
sc	!a:x}{
--	a
op	!
--	x
sc	}{
--	a 
op	!=
--	 b
sc	}{
--	a
sc	:=5}{
--	a
sc	:=^5}{
--	a
sc	::<5}{
--	a
sc	:
--	{w}
sc	}{
--	a
sc	:02}{
--	a
sc	:02d}{
--	a
sc	:é>5}{
--	a
sc	:
--	xx
sc	}{
--	a
op	!
--	r 
sc	}{
--	a 
sc	!r}
ss	"

--	x 
op	=
--	 
ss	f"""
sc	{
--	a

sc	.
--	b
sc	:

--	x
sc	}
ss	"""

--	x 
op	=
--	 
st	"
sc	{:>10}
st	 
sc	{:,}
st	 
sc	{:.2f}
st	 
sc	{:*^5}
st	 {:
sc	{w}
st	} 
sc	{a.b[c].d!r:>5}
st	 
sc	{0.x}
st	 
sc	{0[a]}
st	 {a[ b]} {a:
sc	{b}
st	.
sc	{c}
st	} {a:d d} 
sc	{a: d}
st	"

--	x 
op	=
--	 
st	'{"a": 1}'
--	 
st	'
sc	{a: 1}
st	'
--	 
st	'{a,b}'
--	 
st	'{a;}'
--	 
st	'
sc	{1a}
st	'
--	 
st	'
sc	{a1}
st	'
--	 
st	'
sc	{_a}
st	'
--	 
st	'{a!}'
--	 
st	'{a:'
--	 
st	'
sc	{a}
st	}'
--	 
st	'
sc	{{
st	a}'
--	 
st	'
sc	{}
st	}'

"#,
    ),
    (
        r#"python/numbers"#,
        r#"python"#,
        false,
        r#"x = "%.0f %.f %.3s %*.*f" 0xg 0b2 0o8 0x 1x 1_0 1__0 1_ 00 0_0 007 0.5x 1e5x 1jx 1.e5 1.x 1..x .5.5 0l 5L
x = 1 \
x = '''%s''' "" '' """a"" """
x = a[1:2] if b else c; print(x); exec("a"); async def f(): await x
@a.b.c(1) x @ y
@ a
print(match, case); match x: 
match = 1
case [1, 2]:
case _:
type X = int
x $ y ? z ` é
class A(B, metaclass=C): pass
def __init__(self, *args, **kw) -> None: ...
from . import x as y; import a.b
raise ValueError from e; assert x, "y"; del x; global x; nonlocal y; yield x; lambda x: y
a != b <= c >= d == e << f >> g // h ** i += 1 -= 2 := 3 -> x ~x a&b|c^d
print >>f, x; x <> y
# TODO x FIXME: y
x = u'a' U'b' f'a}b' f'}}' rf'}' f'\{a}' f'%s'"#,
        r#"--	x 
op	=
--	 
st	"%.0f %.f 
sc	%.3s
st	 
sc	%*.*f
st	"
--	 
dv	0
er	xg
--	 
dv	0
er	b2
--	 
dv	0
er	o8
--	 
dv	0
er	x
--	 
dv	1
er	x
--	 
dv	1_0
--	 
dv	1
er	__0
--	 
dv	1
er	_
--	 
dv	00
--	 
dv	0_0
--	 
dv	00
er	7
--	 
fl	0.5
er	x
--	 
fl	1e5
er	x
--	 
ot	1j
er	x
--	 
fl	1.e5
--	 
fl	1.
er	x
--	 
fl	1.
--	.x 
fl	.5.5
--	 
dv	0l
--	 
dv	5L

--	x 
op	=
--	 
dv	1
--	 
op	\\

--	x 
op	=
--	 
st	'''
sc	%s
st	'''
--	 
st	""
--	 
st	''
--	 
st	"""a"" """

--	x 
op	=
--	 a[
dv	1
--	:
dv	2
--	] 
cf	if
--	 b 
cf	else
--	 c
op	;
--	 
bu	print
--	(x)
op	;
--	 
bu	exec
--	(
st	"a"
--	)
op	;
--	 
cf	async
--	 
kw	def
--	 f(): 
cf	await
--	 x

at	@a.b.c
--	(
dv	1
--	) x 
op	@
--	 y

op	@
--	 a

bu	print
--	(match, case)
op	;
--	 match x: 

--	match 
op	=
--	 
dv	1

cf	case
--	 [
dv	1
--	, 
dv	2
--	]:

cf	case
--	 _:

bu	type
--	 X 
op	=
--	 
bu	int

--	x $ y ? z ` é

kw	class
--	 A(B, metaclass
op	=
--	C): 
cf	pass

kw	def
--	 
fu	__init__
--	(
va	self
--	, 
op	*
--	args, 
op	**
--	kw) 
op	->
--	 
va	None
--	: ...

im	from
--	 . 
im	import
--	 x 
im	as
--	 y
op	;
--	 
im	import
--	 a.b

cf	raise
--	 
pp	ValueError
--	 
im	from
--	 e
op	;
--	 
cf	assert
--	 x, 
st	"y"
op	;
--	 
kw	del
--	 x
op	;
--	 
kw	global
--	 x
op	;
--	 
kw	nonlocal
--	 y
op	;
--	 
cf	yield
--	 x
op	;
--	 
kw	lambda
--	 x: y

--	a 
op	!=
--	 b 
op	<=
--	 c 
op	>=
--	 d 
op	==
--	 e 
op	<<
--	 f 
op	>>
--	 g 
op	//
--	 h 
op	**
--	 i 
op	+=
--	 
dv	1
--	 
op	-=
--	 
dv	2
--	 
op	:=
--	 
dv	3
--	 
op	->
--	 x 
op	~
--	x a
op	&
--	b
op	|
--	c
op	^
--	d

bu	print
--	 
op	>>
--	f, x
op	;
--	 x 
op	<>
--	 y

co	# 
al	TODO
co	 x 
al	FIXME
co	: y

--	x 
op	=
--	 
st	u'a'
--	 
st	U'b'
--	 
ss	f'a
er	}
ss	b'
--	 
ss	f'
ch	}}
ss	'
--	 
vs	rf'
er	}
vs	'
--	 
ss	f'
er	\\
sc	{
--	a
sc	}
ss	'
--	 
ss	f'%s'

"#,
    ),
    (
        r#"python/comments"#,
        r#"python"#,
        false,
        r#"x = "%.0f %.2f %.10s %0.3f %05d %5.0f %-.2e %r"
"""a TODO x noqa: E {{{ }}} FIXME"""
'a TODO x TODO:' "b"
# noqa: E1 {{{ }}} x_TODO TODO_x TODOx NOTE HACK
"""TODO"""
"""a_TODO aTODO (TODO)"""
x = r"a)b" r"(a))" r"|)" 1
x = t"{a}" tr"{a}\d" T'x' tR"[a]""#,
        r#"--	x 
op	=
--	 
st	"%.0f 
sc	%.2f
st	 
sc	%.10s
st	 
sc	%0.3f
st	 
sc	%05d
st	 %5.0f 
sc	%-.2e
st	 
sc	%r
st	"

co	"""a 
al	TODO
co	 x 
al	noqa:
co	 E 
re	{{{
co	 
re	}}}
co	 FIXME"""

co	'a 
al	TODO
co	 x 
al	TODO
co	:'
--	 
st	"b"

co	# 
al	noqa:
co	 E1 
re	{{{
co	 
re	}}}
co	 x_TODO TODO_x TODOx 
al	NOTE
co	 
al	HACK

co	"""TODO"""

co	"""a_TODO aTODO (
al	TODO
co	)"""

--	x 
op	=
--	 
vs	r"a
er	)
vs	b"
--	 
vs	r"
kw	(
vs	a
kw	)
er	)
vs	"
--	 
vs	r"
cf	|
er	)
vs	"
--	 
dv	1

--	x 
op	=
--	 
ss	t"
sc	{
--	a
sc	}
ss	"
--	 
vs	tr"
sc	{
--	a
sc	}
vs	\\d"
--	 
ss	T'x'
--	 
vs	tR"[a]"

"#,
    ),
    (
        r#"python/unfinished"#,
        r#"python"#,
        false,
        r#"x = "a
b"
y = f(1)
"b"
x = "a
x = 1
y = f(1)
"b"
x = "a
x = 1 + (2)
y = f(1)
"b"
x = "a
  x = 1
y = f(1)
"b"
x = "a
x
y = f(1)
"b"
x = "a
x y z
y = f(1)
"b"
x = "a
(a)
y = f(1)
"b"
x = "a
a(b)c(d)
y = f(1)
"b"
x = "a
a[b] = "c"
y = f(1)
"b"
x = "a
"abc"
y = f(1)
"b"
x = "a
x = "abc"
y = f(1)
"b"
x = "a
x = 'a' (b)
y = f(1)
"b""#,
        r#"--	x 
op	=
--	 
st	"a

er	b"

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x = 1

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x = 1 + 
--	(
dv	2
--	)

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	  x = 1

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x y z

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	(a)

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	a(b)c(d)

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	a[b] = "c"

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	"abc"

er	y = f
--	(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x = "abc"

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

--	x 
op	=
--	 
st	"a

er	x = 'a' (b)

--	y 
op	=
--	 f(
dv	1
--	)

co	"b"

"#,
    ),
];
