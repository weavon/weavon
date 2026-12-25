use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"csv/text after a closing quote"#,
        r#"csv"#,
        false,
        r#"a,"b"c,d
e,"f""g"h"i,j
k,"l" ,m
"n"o,p"#,
        r#"--	a,
va	"b"
er	c
va	,
st	d

--	e,
va	"f""g"
er	h"i
va	,
st	j

--	k,
va	"l"
er	 
va	,
st	m

--	"n"
er	o
--	,
va	p

"#,
    ),
    (
        r#"csv/quote inside a field without quotes"#,
        r#"csv"#,
        false,
        r#"a,b"c,d
e"f"g,h"i"
j"k,l"#,
        r#"--	a,
va	b"c,
st	d

--	e"f"g,
va	h"i"

--	j"k,
va	l

"#,
    ),
    (
        r#"csv/quoted field with line ends"#,
        r#"csv"#,
        false,
        r#"a,"b
c,d
""e",f
g,"h
i"j,k
l,"m"#,
        r#"--	a,
va	"b

va	c,d

va	""e",
st	f

--	g,
va	"h

va	i"
er	j
va	,
st	k

--	l,
va	"m

"#,
    ),
    (
        r#"csv/doubled quotes at the end of a line"#,
        r#"csv"#,
        false,
        r#"a,"b""
c,d",e
f,""",g
h""#,
        r#"--	a,
va	"b""

va	c,d",
st	e

--	f,
va	""",g

va	h"

"#,
    ),
    (
        r#"csv/spaces before a quote"#,
        r#"csv"#,
        false,
        r#"a, "b,c",d
  "e"f,g
h,	"i,j"
k , "l" , m"#,
        r#"--	a,
va	 "b,c",
st	d

--	  "e"
er	f
--	,
va	g

--	h,
va	\t"i,j"

--	k ,
va	 "l"
er	 
va	,
st	 m

"#,
    ),
    (
        r#"csv/more than ten fields"#,
        r#"csv"#,
        false,
        r#"0,1,2,3,4,5,6,7,8,9,10,"11"x,"12
0,1"#,
        r#"--	0,
va	1,
st	2,
bu	3,
pp	4,
ch	5,
fu	6,
bn	7,
op	8,
dt	9,
--	10,
va	"11"
er	x
va	,
st	"12

st	0,1

"#,
    ),
    (
        r#"csv/semicolon as separator"#,
        r#"csv"#,
        false,
        r#"a;"b,c"d;e
"f;g";h"i;j
k;"l
m"n;o"#,
        r#"--	a;
va	"b,c"
er	d
va	;
st	e

--	"f;g";
va	h"i;
st	j

--	k;
va	"l

va	m"
er	n
va	;
st	o

"#,
    ),
    (
        r#"csv/pipe as separator has no quotes"#,
        r#"csv"#,
        false,
        r#"a|"b|c"|d
"e"|f"g|h
"i
|"j"k|"#,
        r#"--	a|
va	"b|
st	c"|
bu	d

--	"e"|
va	f"g|
st	h

--	"i

--	|
va	"j"k|

"#,
    ),
    (
        r#"csv/pipe after a quoted first field"#,
        r#"csv"#,
        false,
        r#""a"|b|c
d|e"#,
        r#"--	"a"|b|c

--	d|
va	e

"#,
    ),
    (
        r#"csv/space as separator"#,
        r#"csv"#,
        false,
        r#"a b "c d" e
f  g
 h i"#,
        r#"--	a 
va	b 
st	"c 
bu	d" 
pp	e

--	f  
va	g

--	 
va	h 
st	i

"#,
    ),
    (
        r#"csv/space before the first field"#,
        r#"csv"#,
        false,
        r#"  a b
c d"#,
        r#"--	  a b

--	c 
va	d

"#,
    ),
    (
        r#"csv/separator in a later line"#,
        r#"csv"#,
        false,
        r#"a
"b"c,d

e,f
g;h"#,
        r#"--	a

--	"b"c,d


--	e,
va	f

--	g;h

"#,
    ),
    (
        r#"csv/quoted first field before each separator"#,
        r#"csv"#,
        false,
        r#""a;b","c"
"d"e,f"#,
        r#"--	"a;b",
va	"c"

--	"d"
er	e
--	,
va	f

"#,
    ),
    (
        r#"csv/empty fields"#,
        r#"csv"#,
        false,
        r#""",,""
,"",
;"";"#,
        r#"--	"",
va	,
st	""

--	,
va	"",

--	;"";

"#,
    ),
];
