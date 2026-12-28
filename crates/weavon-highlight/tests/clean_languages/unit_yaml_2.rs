use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"yaml/quoted-and-shell-7"#,
        r#"yaml"#,
        false,
        r#"a: |
  y="b-${c}-$d""#,
        r#"fu	a
kw	:
at	 
ch	|

at	  y="b-${c}-$d"

"#,
    ),
    (
        r#"yaml/quoted-and-shell-8"#,
        r#"yaml"#,
        false,
        r#"a: |
  y="b-${c}: d""#,
        r#"fu	a
kw	:
at	 
ch	|

at	  
fu	y="b-${c}
kw	:
at	 d"

"#,
    ),
    (
        r#"yaml/quoted-and-shell-9"#,
        r#"yaml"#,
        false,
        r#"a: |
  if x; then
    y="b-${c}"
  fi"#,
        r#"fu	a
kw	:
at	 
ch	|

at	  if x; then

at	    y="b-${c}"

at	  fi

"#,
    ),
    (
        r#"yaml/quoted-and-shell-10"#,
        r#"yaml"#,
        false,
        r#"a: |
  b: c
    y={d}"#,
        r#"fu	a
kw	:
at	 
ch	|

at	  
fu	b
kw	:
at	 c

at	    y={d}

"#,
    ),
    (
        r#"yaml/quoted-and-shell-11"#,
        r#"yaml"#,
        false,
        r#"a: |
  y {d} e: f"#,
        r#"fu	a
kw	:
at	 
ch	|

at	  
fu	y {d} e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/quoted-and-shell-12"#,
        r#"yaml"#,
        false,
        r#"a:
  y {d} e: f"#,
        r#"fu	a
kw	:

at	  
fu	y {d} e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/quoted-and-shell-13"#,
        r#"yaml"#,
        false,
        r#"a:
  y {d} e"#,
        r#"fu	a
kw	:

at	  y {d} e

"#,
    ),
    (
        r#"yaml/quoted-and-shell-14"#,
        r#"yaml"#,
        false,
        r#"a:
  y {d}"#,
        r#"fu	a
kw	:

at	  y {d}

"#,
    ),
    (
        r#"yaml/quoted-and-shell-15"#,
        r#"yaml"#,
        false,
        r#"y {d} e"#,
        r#"at	y {d} e

"#,
    ),
    (
        r#"yaml/quoted-and-shell-16"#,
        r#"yaml"#,
        false,
        r#"y [d] e"#,
        r#"at	y [d] e

"#,
    ),
    (
        r#"yaml/quoted-and-shell-17"#,
        r#"yaml"#,
        false,
        r#"y ${d}-$e"#,
        r#"at	y ${d}-$e

"#,
    ),
    (
        r#"yaml/block-scalars-1"#,
        r#"yaml"#,
        false,
        r#"a: "b" - c"#,
        r#"fu	a
kw	:
at	 
st	"b"
at	 
kw	- 
at	c

"#,
    ),
    (
        r#"yaml/block-scalars-2"#,
        r#"yaml"#,
        false,
        r#"a: "b" |"#,
        r#"fu	a
kw	:
at	 
st	"b"
at	 
ch	|

"#,
    ),
    (
        r#"yaml/block-scalars-3"#,
        r#"yaml"#,
        false,
        r#""b" |"#,
        r#"st	"b"
at	 
ch	|

"#,
    ),
    (
        r#"yaml/block-scalars-4"#,
        r#"yaml"#,
        false,
        r#""b" > c"#,
        r#"st	"b"
at	 
ch	> 
er	c

"#,
    ),
    (
        r#"yaml/block-scalars-5"#,
        r#"yaml"#,
        false,
        r#""b" % c"#,
        r#"st	"b"
at	 
er	%
at	 c

"#,
    ),
    (
        r#"yaml/block-scalars-6"#,
        r#"yaml"#,
        false,
        r#"a: "b" % c"#,
        r#"fu	a
kw	:
at	 
st	"b"
at	 
er	%
at	 c

"#,
    ),
    (
        r#"yaml/block-scalars-7"#,
        r#"yaml"#,
        false,
        r#"- |
  b
  c: d
e: f"#,
        r#"kw	- 
ch	|

at	  b

at	  
fu	c
kw	:
at	 d

fu	e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/block-scalars-8"#,
        r#"yaml"#,
        false,
        r#"  > x
  b
 c: d
e: f
g"#,
        r#"at	  
ch	> 
er	x

--	  b

at	 
fu	c
kw	:
at	 d

fu	e
kw	:
at	 f

at	g

"#,
    ),
    (
        r#"yaml/block-scalars-9"#,
        r#"yaml"#,
        false,
        r#"|
b
c"#,
        r#"ch	|

at	b

at	c

"#,
    ),
    (
        r#"yaml/block-scalars-10"#,
        r#"yaml"#,
        false,
        r#"  |
b
c

d: e
# x"#,
        r#"at	  
ch	|

at	b

at	c


fu	d
kw	:
at	 e

co	# x

"#,
    ),
    (
        r#"yaml/block-scalars-11"#,
        r#"yaml"#,
        false,
        r#"a:
  |
  b
  c: d"#,
        r#"fu	a
kw	:

at	  
ch	|

--	  b

at	  
fu	c
kw	:
at	 d

"#,
    ),
    (
        r#"yaml/block-scalars-12"#,
        r#"yaml"#,
        false,
        r#"a:
  > "x"
 b: c
 "d" e"#,
        r#"fu	a
kw	:

at	  
ch	> 
er	"x"

--	 b: c

at	 
st	"d"
at	 e

"#,
    ),
    (
        r#"yaml/block-scalars-13"#,
        r#"yaml"#,
        false,
        r#"a: > x
  b"#,
        r#"fu	a
kw	:
at	 
ch	> 
er	x

at	  b

"#,
    ),
    (
        r#"yaml/block-scalars-14"#,
        r#"yaml"#,
        false,
        r#"- > x
  b: c"#,
        r#"kw	- 
ch	> 
er	x

at	  
fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/block-scalars-15"#,
        r#"yaml"#,
        false,
        r#"? |
  b: c"#,
        r#"kw	? 
ch	|

at	  
fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/block-scalars-16"#,
        r#"yaml"#,
        false,
        r#"? a
: |
  b: c"#,
        r#"kw	? 
fu	a

kw	: 
ch	|

at	  
fu	b
kw	:
at	 c

"#,
    ),
    (
        r#"yaml/block-scalars-17"#,
        r#"yaml"#,
        false,
        r#"--- >
 a: b
 # c
d: e
---
f: g"#,
        r#"pp	--- 
ch	>

--	 a: b

at	 
co	# c

fu	d
kw	:
at	 e

pp	---

fu	f
kw	:
at	 g

"#,
    ),
    (
        r#"yaml/block-scalars-18"#,
        r#"yaml"#,
        false,
        r#"a: b
|
c: d
---
x: y"#,
        r#"fu	a
kw	:
at	 b

ch	|

fu	c
kw	:
at	 d

pp	---

fu	x
kw	:
at	 
ch	y

"#,
    ),
    (
        r#"yaml/error-colon-1"#,
        r#"yaml"#,
        false,
        r#"a: b: |
  c
  d e
f: g"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

--	  c

at	  d e

fu	f
kw	:
at	 g

"#,
    ),
    (
        r#"yaml/error-colon-2"#,
        r#"yaml"#,
        false,
        r#"a: b: | x
  c
  d e: f"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	| 
er	x

--	  c

at	  
fu	d e
kw	:
at	 f

"#,
    ),
    (
        r#"yaml/error-colon-4"#,
        r#"yaml"#,
        false,
        r#"a: b: >-
  c"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	>-

--	  c

"#,
    ),
    (
        r#"yaml/error-colon-5"#,
        r#"yaml"#,
        false,
        r#"a: b: |
  "c"
  d"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

--	  "c"

at	  d

"#,
    ),
    (
        r#"yaml/error-colon-6"#,
        r#"yaml"#,
        false,
        r#"a: b: |
  # c
  d"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

--	  # c

at	  d

"#,
    ),
    (
        r#"yaml/error-colon-7"#,
        r#"yaml"#,
        false,
        r#"a: b: |
c: d
e"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

fu	c
kw	:
at	 d

at	e

"#,
    ),
    (
        r#"yaml/error-colon-8"#,
        r#"yaml"#,
        false,
        r#"a: b: |
c
e: f
g"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

at	c

fu	e
kw	:
at	 f

at	g

"#,
    ),
    (
        r#"yaml/error-colon-9"#,
        r#"yaml"#,
        false,
        r#"a: b: |
- c"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|

kw	- 
at	c

"#,
    ),
    (
        r#"yaml/error-colon-10"#,
        r#"yaml"#,
        false,
        r#""a": b: |
   c d - e: f"#,
        r#"fu	"a"
kw	:
at	 b
er	: 
ch	|

--	   c d - e: f

"#,
    ),
    (
        r#"yaml/error-colon-11"#,
        r#"yaml"#,
        false,
        r#"{a: b: |
 c, d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b
er	: |

fu	 
at	c
kw	,
at	 d
kw	}

"#,
    ),
    (
        r#"yaml/error-colon-12"#,
        r#"yaml"#,
        false,
        r#"{a: b: |c, d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b
er	: |
at	c
kw	,
at	 d
kw	}

"#,
    ),
    (
        r#"yaml/error-colon-13"#,
        r#"yaml"#,
        false,
        r#"a: b: |-2 c"#,
        r#"fu	a
kw	:
at	 b
er	: 
ch	|-2 
er	c

"#,
    ),
    (
        r#"yaml/flow-errors-1"#,
        r#"yaml"#,
        false,
        r#""b" |
 c"#,
        r#"st	"b"
at	 
ch	|

--	 c

"#,
    ),
    (
        r#"yaml/flow-errors-3"#,
        r#"yaml"#,
        false,
        r#"a: "b": |
 c"#,
        r#"fu	a
kw	:
at	 
st	"b"
er	: 
ch	|

--	 c

"#,
    ),
    (
        r#"yaml/flow-errors-4"#,
        r#"yaml"#,
        false,
        r#""b": |
 c"#,
        r#"fu	"b"
kw	:
at	 
ch	|

at	 c

"#,
    ),
    (
        r#"yaml/flow-errors-5"#,
        r#"yaml"#,
        false,
        r#"[a: b: |
 c, d]"#,
        r#"kw	[
fu	a
kw	:
fu	 
at	b
er	: |

fu	 
at	c
kw	,
at	 d
kw	]

"#,
    ),
    (
        r#"yaml/flow-errors-6"#,
        r#"yaml"#,
        false,
        r#"[a
 b: |
 c, d]"#,
        r#"kw	[
at	a

at	 b
er	: |

fu	 
at	c
kw	,
at	 d
kw	]

"#,
    ),
    (
        r#"yaml/flow-errors-7"#,
        r#"yaml"#,
        false,
        r#"{a
 b: |
 c, d}"#,
        r#"kw	{
at	a

at	 b
er	: |

fu	 
at	c
kw	,
at	 d
kw	}

"#,
    ),
    (
        r#"yaml/flow-errors-8"#,
        r#"yaml"#,
        false,
        r#"{a: b: 1, d: e: "x", f: g: [1], h: i: - 2}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b
er	: 
dv	1
kw	,
at	 
fu	d
kw	:
fu	 
at	e
er	: 
st	"x"
kw	,
at	 
fu	f
kw	:
fu	 
at	g
er	: 
kw	[
dv	1
kw	],
at	 
fu	h
kw	:
fu	 
at	i
er	: - 
dv	2
kw	}

"#,
    ),
    (
        r#"yaml/flow-errors-9"#,
        r#"yaml"#,
        false,
        r#"{a: b: *x, c: d: &y z, e: f: !!int 3}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b
er	: 
ot	*x
kw	,
at	 
fu	c
kw	:
fu	 
at	d
er	: 
ot	&y
fu	 
at	z
kw	,
at	 
fu	e
kw	:
fu	 
at	f
er	: 
ot	!!int
fu	 
dv	3
kw	}

"#,
    ),
    (
        r#"yaml/flow-errors-10"#,
        r#"yaml"#,
        false,
        r#"[a, b: c: 1, d: e: "x"]"#,
        r#"kw	[
at	a
kw	,
at	 
fu	b
kw	:
fu	 
at	c
er	: 
dv	1
kw	,
at	 
fu	d
kw	:
fu	 
at	e
er	: 
st	"x"
kw	]

"#,
    ),
    (
        r#"yaml/flow-errors-11"#,
        r#"yaml"#,
        false,
        r#"{a: b "c": d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b "c"
er	: 
at	d
kw	}

"#,
    ),
    (
        r#"yaml/flow-errors-12"#,
        r#"yaml"#,
        false,
        r#"{a: b "c": "d", e: 1 "f, g": 1}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b "c"
er	: 
st	"d"
kw	,
at	 
fu	e
kw	:
fu	 
at	1 "f
kw	,
at	 
fu	g"
kw	:
fu	 
dv	1
kw	}

"#,
    ),
    (
        r#"yaml/flow-errors-13"#,
        r#"yaml"#,
        false,
        r#"{a: "b" "c": 1}"#,
        r#"kw	{
fu	a
kw	:
fu	 
st	"b"
at	 
fu	"c"
kw	:
fu	 
dv	1
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-1"#,
        r#"yaml"#,
        false,
        r#"{a: [1] b: c, d: {e: 1} f}"#,
        r#"kw	{
fu	a
kw	:
fu	 
kw	[
dv	1
kw	]
at	 
fu	b
kw	:
fu	 
at	c
kw	,
at	 
fu	d
kw	:
fu	 
kw	{
fu	e
kw	:
fu	 
dv	1
kw	}
at	 f
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-2"#,
        r#"yaml"#,
        false,
        r#"{a: [1]
 b: c}"#,
        r#"kw	{
fu	a
kw	:
fu	 
kw	[
dv	1
kw	]

at	 
fu	b
kw	:
fu	 
at	c
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-3"#,
        r#"yaml"#,
        false,
        r#"{a: b
 1: 2}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b

at	 1
er	: 
dv	2
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-4"#,
        r#"yaml"#,
        false,
        r#"{a: "b" c: d}"#,
        r#"kw	{
fu	a
kw	:
fu	 
st	"b"
at	 
fu	c
kw	:
fu	 
at	d
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-5"#,
        r#"yaml"#,
        false,
        r#"{a: "b" 1}"#,
        r#"kw	{
fu	a
kw	:
fu	 
st	"b"
at	 1
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-6"#,
        r#"yaml"#,
        false,
        r#"{a: b [c] d: e}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b 
kw	[
at	c
kw	]
at	 
fu	d
kw	:
fu	 
at	e
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-7"#,
        r#"yaml"#,
        false,
        r#"{a: b [c] 1}"#,
        r#"kw	{
fu	a
kw	:
fu	 
at	b 
kw	[
at	c
kw	]
at	 1
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-8"#,
        r#"yaml"#,
        false,
        r#"[a [b] c: d, "x" y: z, "x" 1, [b] 1]"#,
        r#"kw	[
at	a 
kw	[
at	b
kw	]
at	 
fu	c
kw	:
fu	 
at	d
kw	,
at	 
st	"x"
at	 
fu	y
kw	:
fu	 
at	z
kw	,
at	 
st	"x"
at	 
dv	1
kw	,
at	 
kw	[
at	b
kw	]
at	 
dv	1
kw	]

"#,
    ),
    (
        r#"yaml/flow-nodes-9"#,
        r#"yaml"#,
        false,
        r#"{a [b] c: d, "x" y: z, "x" 1, [b] 1, "a" "b"}"#,
        r#"kw	{
at	a 
kw	[
at	b
kw	]
at	 
fu	c
kw	:
fu	 
at	d
kw	,
at	 
st	"x"
at	 
fu	y
kw	:
fu	 
at	z
kw	,
at	 
st	"x"
at	 1
kw	,
at	 
kw	[
at	b
kw	]
at	 1
kw	,
at	 
st	"a"
at	 
st	"b"
kw	}

"#,
    ),
    (
        r#"yaml/flow-nodes-10"#,
        r#"yaml"#,
        false,
        r#"{a: 1"#,
        r#"kw	{
fu	a
kw	:
fu	 
dv	1

"#,
    ),
    (
        r#"yaml/flow-nodes-11"#,
        r#"yaml"#,
        false,
        r#"{a: 1 # c
b: 2}"#,
        r#"kw	{
fu	a
kw	:
fu	 
dv	1
at	 
co	# c

fu	b
kw	:
fu	 
dv	2
kw	}

"#,
    ),
];
