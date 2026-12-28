use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"heredocs"#,
        r#"ruby"#,
        false,
        r#"x = <<~EOS
  a #{b + "c"} #@d # e
  EOS
f(<<-'EOS', 1)
  a #{b} \n
  EOS
a <<~EOS, b
return <<EOS"#,
        r#"--	x 
op	=
--	 
op	<<~
cf	EOS

do	  a 
sc	#{
--	b 
op	+
--	 
st	"c"
sc	}
do	 
sc	#@d
do	 
st	#
do	 e

do	  
cf	EOS

--	f(
op	<<-
cf	'EOS'
do	, 1)

do	  a #{b} \\n

do	  
cf	EOS

--	a 
op	<<~
cn	EOS
--	, b

cf	return
--	 
op	<<
cn	EOS

"#,
    ),
    (
        r#"the end of a heredoc"#,
        r#"ruby"#,
        false,
        r#"x = <<EOS
  EOS
EOS
y = <<A
\n
A
z"#,
        r#"--	x 
op	=
--	 
op	<<
cf	EOS

do	  EOS

cf	EOS

--	y 
op	=
--	 
op	<<
cf	A

sc	\\n

do	A

do	z

"#,
    ),
    (
        r#"values and members"#,
        r#"ruby"#,
        false,
        r#"a. b end.c [1] /2/ puts /a/ if /a/ {} /a/ :a %w(a) %w(b)
@ $ @a $-w 1..2 a...b a.
  b"#,
        r#"--	a
at	.
--	 
at	b
--	 
cf	end
at	.c
--	 
kw	[
dv	1
kw	]
--	 
op	/
dv	2
op	/
--	 
fu	puts
--	 
op	/
--	a
op	/
--	 
cf	if
--	 
ss	/a/
--	 
op	{}
--	 
op	/
--	a
op	/
--	 
wa	:a
--	 
op	%
--	w(a) 
op	%
--	w(b)

er	@
--	 
er	$
--	 
ot	@a
--	 
va	$-w
--	 
dv	1
op	..
dv	2
--	 a
op	...
--	b a
at	.

--	  
at	b

"#,
    ),
    (
        r#"expressions"#,
        r#"rhtml"#,
        false,
        r#"<%= link_to "a", b_path(c), class: "d", data: { e: 'f' } %>
<%= "a #{b "c"} \n #@d" + "e" %> f <% a / b % c ? d : e %>
<% a A::B c::d ?a /b\/#{c}/i 'ab' `d` %w(a) %r{b}i # c %>
<%== a %> <% if !b %><% else %> <% end -%>
a < b <!x> <?y?> <a b=c "d e=5%>
% a = b
c"#,
        r#"dt	<%=
ex	 
fu	link_to
ex	 
st	"a"
ex	, b_path(c), 
kw	class
ex	: 
st	"d"
ex	, data: 
ch	{
ex	 e: 
ch	'f'
ex	 
ch	}
ex	 
dt	%>

dt	<%=
ex	 
st	"a 
sc	#{
--	b 
st	"c"
sc	}
st	 \\n 
sc	#@d
st	"
ex	 
ch	+
ex	 
st	"e"
ex	 
dt	%>
--	 f 
dt	<%
ex	 a
ch	 / 
ex	b
ch	 % 
ex	c
ch	 ? 
ex	d
ch	 : 
ex	e 
dt	%>

dt	<%
ex	 a A
ch	::
cn	B
ex	 c
ch	::
at	d
dv	 ?a
ex	 
ss	/b\\/
sc	#{
--	c
sc	}
ss	/i
ex	 
vs	'ab'
ex	 
in	`d`
ot	 %w(
st	a
ot	) %r{
ss	b
ot	}i
co	 # c %>

ch	<%==
ex	 a 
dt	%>
--	 
dt	<%
ex	 
kw	if
ch	 !
ex	b 
dt	%><%
kw	 else 
dt	%>
--	 
dt	<%
ex	 
kw	end
ex	 
dt	-%>

--	a 
er	<
--	 b 
er	<
--	!x> 
kw	<?y?>
--	 
kw	<a
--	 
er	b
ot	=
st	c
--	 
er	"d
--	 
er	e
ot	=
st	5%
kw	>

dt	%
ex	 a 
ch	=
ex	 b

--	c

"#,
    ),
    (
        r#"disabled code"#,
        r#"c"#,
        false,
        r#"#if 0
int a; /* b */ "c"
#if 1
# define X
#endif
TODO /* d
#endif
e */
#else // f
int b;
#endif
#if 0 && A
int c;
#endif"#,
        r#"pp	#if 0

co	int a; /* b */ 
st	"c"

co	#if 1

co	# define X

co	#endif

al	TODO
co	 /* d

co	#endif

co	e */

pp	#else
--	 
co	// f

dt	int
--	 b
op	;

pp	#endif

pp	#if 0 && A

dt	int
--	 c
op	;

pp	#endif

"#,
    ),
    (
        r#"disabled code"#,
        r#"cpp"#,
        false,
        r#"  #if 0 // a
int a; "c"
#ifdef A
#else
#endif
  #endif
#if 0
#elif 1
int b;
#endif"#,
        r#"--	  
pp	#if 0 
co	// a

co	int a; "c"

co	#ifdef A

co	#else

co	#endif

co	  
pp	#endif

pp	#if 0

pp	#elif 1

dt	int
--	 b
op	;

pp	#endif

"#,
    ),
    (
        r#"optional values"#,
        r#"javascript"#,
        false,
        r#"x = { a: { b: c?.d ?? e, f: g, h: i }, j: k ?? { l: m }, n: o }
function document(a) { document(b) }"#,
        r#"--	x 
op	=
--	 { 
dt	a
op	:
--	 { 
dt	b
op	:
--	 c
op	?.
at	d
--	 
op	??
--	 e
op	,
--	 f
op	:
--	 g
op	,
--	 
dt	h
op	:
--	 i }
op	,
--	 
dt	j
op	:
--	 k 
op	??
--	 { 
dt	l
op	:
--	 m }
op	,
--	 
dt	n
op	:
--	 o }

kw	function
--	 
fu	document
--	(a) { 
bu	document
--	(b) }

"#,
    ),
    (
        r#"quoted keys"#,
        r#"toml"#,
        false,
        r#"[target.'cfg(a = "b")'.c]
[['a'. "b"]]
['a"#,
        r#"kw	[target.'
dt	cfg(a = "b")'
kw	.c]

kw	[['
dt	a'
kw	.
--	 
kw	"
dt	b"
kw	]]

kw	['
dt	a

"#,
    ),
    (
        r#"declarations and tags"#,
        r#"xml"#,
        false,
        r#"<!DOCTYPE d [<!ENTITY e "a &amp; %c; <d>
f"> <!ATTLIST a b CDATA 'c &d;'>]>
<a="b"> <a<b> <a b = "c" d e='f'/>"#,
        r#"dt	<!DOCTYPE
--	 
dt	d
--	 
dt	[<!ENTITY
--	 
dt	e
--	 
st	"a 
dv	&amp;
st	 
dv	%c;
st	 
er	<
st	d>

st	f"
dt	>
--	 
dt	<!ATTLIST
--	 
dt	a
--	 b CDATA 
st	'c 
dv	&d;
st	'
dt	>]>

--	<
kw	a
er	=
st	"b"
--	> <
kw	a
er	<b
--	> <
kw	a
--	 
ot	b
--	 
ot	=
--	 
st	"c"
--	 
ot	d
--	 
er	e
ot	=
st	'f'
--	/>

"#,
    ),
    (
        r#"arithmetic and patterns"#,
        r#"bash"#,
        false,
        r#"(( $# > ${x} + $(a) + "c" + $1 + x[1] ))
let x=a+1 "y = 2" z[1]-=$b; c
echo ${x#"~"} ${x%'a'} "${x#"$a"b}"
case "$a" in \
  b | \
  c) d ;;
esac"#,
        r#"kw	((
--	 
va	$#
--	 
op	>
--	 
va	${x}
--	 
op	+
--	 
va	$(
ex	a
va	)
--	 
op	+
--	 
st	"c"
--	 
op	+
--	 
va	$1
--	 
op	+
--	 
va	x
op	[
dv	1
op	]
--	 
kw	))

bu	let
--	 
va	x
op	=
va	a
op	+
dv	1
--	 
st	"y = 2"
--	 
va	z
op	[
dv	1
op	]-=
va	$b
kw	;
--	 
ex	c

bu	echo
--	 
va	${x
op	#
st	"~"
va	}
--	 
va	${x
op	%
st	'a'
va	}
--	 
st	"
va	${x
op	#
st	"
va	$a
st	"
--	b
va	}
st	"

cf	case
--	 
st	"
va	$a
st	"
--	 
kw	in
--	 
dt	\\

--	  
ss	b
--	 
kw	|
--	 
dt	\\

--	  
ss	c
kw	)
--	 
ex	d
--	 
cf	;;

cf	esac

"#,
    ),
];
