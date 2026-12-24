use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"blocks"#,
        r#"markdown"#,
        false,
        r#"Title: A page
Author: B

# Head *one*

Text *a* **b** ***c*** `d` ~~e~~ [f](g "h") <http://i.example> &amp; <b class="c">j</b>
> quote *a*
> more

- item *a*
  text
* [ ] open
* [x] done `b`

1. first
2. second

    code *a*

| a | *b* |
|---|:---:|
| c | d |

***

[ref]: http://example.org "Title"

![image](a.png) <!-- comment
end -->"#,
        r#"an	Title:
co	 A page

an	Author:
co	 B


fu	# Head *one*


--	Text *a* **b** ***c*** 
in	`d`
--	 ~~e~~ 
co	[
ot	f
co	](g "h")
--	 
ot	<http://i.example>
--	 
dv	&amp;
--	 
dt	<
kw	b
ot	 class
op	=
st	"c"
dt	>
--	j
dt	</
kw	b
dt	>

at	> quote *a*

at	> more


ss	- 
--	item *a*

--	  text

ss	* 
va	[ ]
--	 open

ss	* 
va	[x]
--	 done 
in	`b`


ss	1. 
--	first

ss	2. 
--	second


--	    code *a*


pp	|
--	 a 
pp	|
--	 *b* 
pp	|

pp	|---|:---:|

pp	|
--	 c 
pp	|
--	 d 
pp	|


--	***


ot	[ref]: http://example.org "Title"


al	![image](a.png)
--	 
co	<!-- comment

co	end -->

"#,
    ),
    (
        r#"lists and lines"#,
        r#"markdown"#,
        false,
        r#"- one
- two

  text

text

    code

a
===

b
---"#,
        r#"ss	- 
--	one

ss	- 
--	two


--	  text


--	text


in	    code


--	a

fu	===


--	b

--	---

"#,
    ),
    (
        r#"fences"#,
        r#"markdown"#,
        false,
        r#"```python
def f(x):
    return x  # c
```

~~~ json
{"a": [1, true]}
~~~

```unknown
a = 1
```

````html
<p class="a">b</p>
```
````

```yaml
a: [1, b]
```

```zsh
a $(b)
c
```

text"#,
        r#"in	```python

kw	def
--	 f(x):

--	    
cf	return
--	 x  
co	# c

in	```


in	~~~ json

fu	{
dt	"a"
fu	:
--	 
ot	[
dv	1
ot	,
--	 
kw	true
ot	]
fu	}

in	~~~


in	```unknown

in	a = 1

in	```


in	````html

dt	<
kw	p
ot	 class
op	=
st	"a"
dt	>
--	b
dt	</
kw	p
dt	>

--	```

in	````


in	```yaml

fu	a
kw	:
at	 
kw	[
dv	1
kw	,
at	 b
kw	]

in	```


in	```zsh

ex	a
--	 
va	$(
ex	b
va	)

ex	c

in	```


--	text

"#,
    ),
    (
        r#"shell fences"#,
        r#"markdown"#,
        false,
        r#"```sh
f() { a; }
```

text"#,
        r#"in	```sh

fu	f()
--	 
kw	{
--	 
ex	a
kw	;
--	 
kw	}

kw	```


ex	text

"#,
    ),
    (
        r#"shell test fences"#,
        r#"markdown"#,
        false,
        r#"```sh
if [ "$a" = b ]; then
  c
fi
```

text"#,
        r#"in	```sh

cf	if
--	 
bu	[
--	 
st	"
va	$a
st	"
--	 
ot	=
--	 b 
bu	]
kw	;
--	 
cf	then

--	  
ex	c

cf	fi

kw	```


ex	text

"#,
    ),
    (
        r#"shell test at the line end"#,
        r#"markdown"#,
        false,
        r#"```sh
[ a = b ]
c && d
```

*text*"#,
        r#"in	```sh

bu	[
--	 a 
ot	=
--	 b 
bu	]

ex	c
--	 
kw	&&
--	 
ex	d

in	```


--	*text*

"#,
    ),
];
