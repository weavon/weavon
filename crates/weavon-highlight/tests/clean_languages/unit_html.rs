use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"names and attributes"#,
        r#"html"#,
        false,
        r#"<div:a id=b *c #d (e)="f" [g]="h">
<svg:rect @i 1 "j" /k l='m &amp; n'>
<x:y z=a"b'c`d=e<f>g</x:y>"#,
        r#"dt	<
kw	div
ot	:a id
op	=
st	b
ot	 *c #d (e)
op	=
st	"f"
ot	 [g]
op	=
st	"h"
dt	>

dt	<
kw	svg
ot	:rect 
er	@
ot	i 
er	1
ot	 
er	"
ot	j
er	"
ot	 
er	/
ot	k l
op	=
st	'm 
dv	&amp;
st	 n'
dt	>

dt	<
kw	x:y
ot	 z
op	=
st	a
er	"
st	b
er	'
st	c
er	`
st	d
er	=
st	e
er	<
st	f
dt	>
--	g
dt	</
kw	x:y
dt	>

"#,
    ),
    (
        r#"events"#,
        r#"vue"#,
        false,
        r#"<template>
  <a:b @click="c" :d="e" @f/>
  <p g="h" "i /j>k</p>
</template>"#,
        r#"dt	<
kw	template
dt	>

--	  
dt	<
kw	a:b
ot	 @click
op	=
st	"c"
ot	 :d
op	=
st	"e"
ot	 @f
dt	/>

--	  
dt	<
kw	p
ot	 g
op	=
st	"h"
ot	 
er	"
ot	i 
er	/
ot	j
dt	>
--	k
dt	</
kw	p
dt	>

dt	</
kw	template
dt	>

"#,
    ),
    (
        r#"keys"#,
        r#"ini"#,
        false,
        r#"a = 1
b c = d
[e]
f.g = true ; h"#,
        r#"dt	a 
ot	=
st	 
dv	1

dt	b c 
ot	=
st	 d

kw	[e]

dt	f.g 
ot	=
st	 true ; h

"#,
    ),
];
