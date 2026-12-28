use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"yaml/nodes-1"#,
        r#"yaml"#,
        false,
        r#"a: b
  c"#,
        r#"fu	a
kw	:
at	 b

at	  c

"#,
    ),
    (
        r#"yaml/nodes-2"#,
        r#"yaml"#,
        false,
        r#"a: b
  c: d"#,
        r#"fu	a
kw	:
at	 b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-3"#,
        r#"yaml"#,
        false,
        r#"a: b
  1"#,
        r#"fu	a
kw	:
at	 b

at	  
dv	1

"#,
    ),
    (
        r#"yaml/nodes-4"#,
        r#"yaml"#,
        false,
        r#"a: b
 # c"#,
        r#"fu	a
kw	:
at	 b

at	 
co	# c

"#,
    ),
    (
        r#"yaml/nodes-5"#,
        r#"yaml"#,
        false,
        r#"a: b
  c #d
  - e
f: g"#,
        r#"fu	a
kw	:
at	 b

at	  c
co	 #d

at	  
kw	- 
at	e

fu	f
kw	:
at	 g

"#,
    ),
    (
        r#"yaml/nodes-6"#,
        r#"yaml"#,
        false,
        r#"a:
  b: c
  1"#,
        r#"fu	a
kw	:

at	  
fu	b
kw	:
at	 c

at	  
dv	1

"#,
    ),
    (
        r#"yaml/nodes-7"#,
        r#"yaml"#,
        false,
        r#"a:
  b
  c: d"#,
        r#"fu	a
kw	:

at	  b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-8"#,
        r#"yaml"#,
        false,
        r#"a
b: c"#,
        r#"at	a

fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/nodes-9"#,
        r#"yaml"#,
        false,
        r#"a: "b
  c: d
  e" f
g: h"#,
        r#"fu	a
kw	:
at	 
st	"b

st	  c: d

st	  e"
at	 f

fu	g
kw	:
at	 h

"#,
    ),
    (
        r#"yaml/nodes-10"#,
        r#"yaml"#,
        false,
        r#"a: 'b
  c: d'
g: h"#,
        r#"fu	a
kw	:
at	 
st	'b

st	  c: d'

fu	g
kw	:
at	 h

"#,
    ),
    (
        r#"yaml/nodes-11"#,
        r#"yaml"#,
        false,
        r#"a: "b"
  c: d"#,
        r#"fu	a
kw	:
at	 
st	"b"

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-12"#,
        r#"yaml"#,
        false,
        r#"a: |
  b: c
  d
  - e

  "f
e: g"#,
        r#"fu	a
kw	:
at	 
ch	|

at	  
fu	b
kw	:
at	 c

at	  d

at	  
kw	- 
at	e


at	  
st	"f

st	e: g

"#,
    ),
    (
        r#"yaml/nodes-13"#,
        r#"yaml"#,
        false,
        r#"a: |
  # b
  %c
  \d "e""#,
        r#"fu	a
kw	:
at	 
ch	|

at	  
co	# b

at	  
er	%
at	c

at	  \\d "e"

"#,
    ),
    (
        r#"yaml/nodes-14"#,
        r#"yaml"#,
        false,
        r#"a: |
    if [ "$x" = 1 ]; then
      echo 'a' && b: c | d > e
    fi
  }
b: c"#,
        r#"fu	a
kw	:
at	 
ch	|

at	    if [ "$x" = 1 ]; then

at	      
fu	echo 'a' && b
kw	:
at	 c | d > e

at	    fi

at	  
er	}

fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/nodes-15"#,
        r#"yaml"#,
        false,
        r#"- |
  a: b
- c"#,
        r#"kw	- 
ch	|

at	  
fu	a
kw	:
at	 b

kw	- 
at	c

"#,
    ),
    (
        r#"yaml/nodes-16"#,
        r#"yaml"#,
        false,
        r#"- a: |
    b
  c: d"#,
        r#"kw	- 
fu	a
kw	:
at	 
ch	|

at	    b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-17"#,
        r#"yaml"#,
        false,
        r#"a: >-
  b c
  d"#,
        r#"fu	a
kw	:
at	 
ch	>-

at	  b c

at	  d

"#,
    ),
    (
        r#"yaml/nodes-18"#,
        r#"yaml"#,
        false,
        r#"[a,
 b: c,
 d]
e: f"#,
        r#"kw	[
at	a
kw	,

at	 
fu	b
kw	:
fu	 
at	c
kw	,

at	 d
kw	]

fu	e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/nodes-19"#,
        r#"yaml"#,
        false,
        r#"{a: b,
 c:
  d,
 "e":
  f}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b
kw	,

at	 
fu	c
kw	:

fu	  
at	d
kw	,

at	 
fu	"e"
kw	:

fu	  
at	f
kw	}

"#,
    ),
    (
        r#"yaml/nodes-20"#,
        r#"yaml"#,
        false,
        r#"{a: b
 c: d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b

at	 c
er	: 
at	d
kw	}

"#,
    ),
    (
        r#"yaml/nodes-21"#,
        r#"yaml"#,
        false,
        r#"{a: "b
  c", d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
st	"b

st	  c"
kw	,
at	 d
kw	}

"#,
    ),
    (
        r#"yaml/nodes-22"#,
        r#"yaml"#,
        false,
        r#"[a
 b
 "c"
 1
]"#,
        r#"kw	[
at	a

at	 b

at	 "c"

at	 1

kw	]

"#,
    ),
    (
        r#"yaml/nodes-23"#,
        r#"yaml"#,
        false,
        r#"- a
  b
- c:
  - d"#,
        r#"kw	- 
at	a

at	  b

kw	- 
fu	c
kw	:

at	  
kw	- 
at	d

"#,
    ),
    (
        r#"yaml/nodes-24"#,
        r#"yaml"#,
        false,
        r#"? a
  b
: c"#,
        r#"kw	? 
fu	a

at	  b

kw	: 
at	c

"#,
    ),
    (
        r#"yaml/nodes-25"#,
        r#"yaml"#,
        false,
        r#"? a
: b"#,
        r#"kw	? 
fu	a

kw	: 
at	b

"#,
    ),
    (
        r#"yaml/nodes-26"#,
        r#"yaml"#,
        false,
        r#"a: &b
  c: d"#,
        r#"fu	a
kw	:
at	 
ot	&b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-27"#,
        r#"yaml"#,
        false,
        r#"a: !t
  - b"#,
        r#"fu	a
kw	:
at	 
ot	!t

at	  
kw	- 
at	b

"#,
    ),
    (
        r#"yaml/nodes-28"#,
        r#"yaml"#,
        false,
        r#"a:
  "b": c
  'd':"#,
        r#"fu	a
kw	:

at	  
fu	"b"
kw	:
at	 c

at	  
fu	'd'
kw	:

"#,
    ),
    (
        r#"yaml/nodes-29"#,
        r#"yaml"#,
        false,
        r#"a: b:
  c"#,
        r#"fu	a
kw	:
at	 b
er	:

at	  c

"#,
    ),
    (
        r#"yaml/nodes-30"#,
        r#"yaml"#,
        false,
        r#"a: [b
c: d"#,
        r#"fu	a
kw	:
at	 
kw	[
at	b

at	c
er	: 
at	d

"#,
    ),
    (
        r#"yaml/nodes-31"#,
        r#"yaml"#,
        false,
        r#"a: {b
c: d}"#,
        r#"fu	a
kw	:
at	 
kw	{
at	b

at	c
er	: 
at	d
kw	}

"#,
    ),
    (
        r#"yaml/nodes-32"#,
        r#"yaml"#,
        false,
        r#"--- |
  a"#,
        r#"pp	--- 
ch	|

--	  a

"#,
    ),
    (
        r#"yaml/nodes-33"#,
        r#"yaml"#,
        false,
        r#"%YAML 1.2
---
a
...
b
---
c: d"#,
        r#"pp	%YAML 1.2

pp	---

at	a

co	...

er	b

er	---

er	c: d

"#,
    ),
    (
        r#"yaml/nodes-34"#,
        r#"yaml"#,
        false,
        r#"a: b
...
c: d
---
e: f"#,
        r#"fu	a
kw	:
at	 b

co	...

er	c: d

er	---

er	e: f

"#,
    ),
    (
        r#"yaml/nodes-35"#,
        r#"yaml"#,
        false,
        r#""a
b": c
d: e"#,
        r#"st	"a

st	b"
kw	: 
at	c

fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-36"#,
        r#"yaml"#,
        false,
        r#"a: b # c
  d: e"#,
        r#"fu	a
kw	:
at	 b
co	 # c

at	  
fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-37"#,
        r#"yaml"#,
        false,
        r#"a: "x" # c
  d: e"#,
        r#"fu	a
kw	:
at	 
st	"x"
at	 
co	# c

at	  
fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-38"#,
        r#"yaml"#,
        false,
        r#"a: "x"
b"#,
        r#"fu	a
kw	:
at	 
st	"x"

at	b

"#,
    ),
    (
        r#"yaml/nodes-39"#,
        r#"yaml"#,
        false,
        r#"a: [b]
  c: d"#,
        r#"fu	a
kw	:
at	 
kw	[
at	b
kw	]

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-40"#,
        r#"yaml"#,
        false,
        r#"a: [b] c
  d: e"#,
        r#"fu	a
kw	:
at	 
kw	[
at	b
kw	]
at	 c

at	  
fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-41"#,
        r#"yaml"#,
        false,
        r#"[a] b
  d: e"#,
        r#"kw	[
at	a
kw	]
at	 b

at	  
fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-42"#,
        r#"yaml"#,
        false,
        r#"a: 1
  b: c"#,
        r#"fu	a
kw	:
at	 
dv	1

at	  
fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/nodes-43"#,
        r#"yaml"#,
        false,
        r#"a: *b
  c: d"#,
        r#"fu	a
kw	:
at	 
ot	*b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-44"#,
        r#"yaml"#,
        false,
        r#"&a
b: c"#,
        r#"ot	&a

fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/nodes-45"#,
        r#"yaml"#,
        false,
        r#"!t
b: c"#,
        r#"ot	!t

fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/nodes-46"#,
        r#"yaml"#,
        false,
        r#"a: @b
  c: d"#,
        r#"fu	a
kw	:
at	 @b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-47"#,
        r#"yaml"#,
        false,
        r#""a" b
  c: d"#,
        r#"st	"a"
at	 b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-48"#,
        r#"yaml"#,
        false,
        r#"a: }
  c: d"#,
        r#"fu	a
kw	:
at	 
er	}

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-49"#,
        r#"yaml"#,
        false,
        r#"	a: b
c: d"#,
        r#"al	\t
at	a
er	: 
at	b

fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-50"#,
        r#"yaml"#,
        false,
        r#"a:	b
c: d"#,
        r#"at	a
er	:\t
at	b

fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-51"#,
        r#"yaml"#,
        false,
        r#"a: | x
c: d"#,
        r#"fu	a
kw	:
at	 
ch	| 
er	x

fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-52"#,
        r#"yaml"#,
        false,
        r#"- 	a: b"#,
        r#"kw	- 
al	\t
fu	a
kw	:
at	 b

"#,
    ),
    (
        r#"yaml/nodes-53"#,
        r#"yaml"#,
        false,
        r#"a: b: c
  d: e"#,
        r#"fu	a
kw	:
at	 b
er	: 
at	c

at	  
fu	d
kw	:
at	 e

"#,
    ),
    (
        r#"yaml/nodes-54"#,
        r#"yaml"#,
        false,
        r#"a b
  c d
  e: f"#,
        r#"at	a b

at	  c d

at	  
fu	e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/nodes-55"#,
        r#"yaml"#,
        false,
        r#"- a b
  c: d"#,
        r#"kw	- 
at	a b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-56"#,
        r#"yaml"#,
        false,
        r#"a: b

  c: d"#,
        r#"fu	a
kw	:
at	 b


at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/nodes-57"#,
        r#"yaml"#,
        false,
        r#"a:

  c: d"#,
        r#"fu	a
kw	:


at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/quoted-and-shell-1"#,
        r#"yaml"#,
        false,
        r#""a" -b"#,
        r#"st	"a"
at	 -b

"#,
    ),
    (
        r#"yaml/quoted-and-shell-2"#,
        r#"yaml"#,
        false,
        r#""a" - b"#,
        r#"st	"a"
at	 - b

"#,
    ),
    (
        r#"yaml/quoted-and-shell-3"#,
        r#"yaml"#,
        false,
        r#"  "a" -b "c""#,
        r#"at	  
st	"a"
at	 -b "c"

"#,
    ),
    (
        r#"yaml/quoted-and-shell-4"#,
        r#"yaml"#,
        false,
        r#""a" "b" - c"#,
        r#"st	"a"
at	 
st	"b"
at	 - c

"#,
    ),
    (
        r#"yaml/quoted-and-shell-5"#,
        r#"yaml"#,
        false,
        r#"a: |
  x "$y/${z}""#,
        r#"fu	a
kw	:
at	 
ch	|

at	  x "$y/${z}"

"#,
    ),
    (
        r#"yaml/quoted-and-shell-6"#,
        r#"yaml"#,
        false,
        r#"a: |
  x
  y="b-${c}-$d""#,
        r#"fu	a
kw	:
at	 
ch	|

at	  x

at	  y="b-${c}-$d"

"#,
    ),
];
