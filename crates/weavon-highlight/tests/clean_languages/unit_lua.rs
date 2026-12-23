use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"lua/blocks"#,
        r#"lua"#,
        false,
        r#"#!/usr/bin/env lua
local a <const>, b = 1, 2
local function f(x) return x end
repeat x = x + 1 until x > 3
while x do x = nil end
for i = 1, 3 do print(i) end
if a then b() elseif c then d() else e() end
return { f = function(...) return ... end }"#,
        r#"co	#!/usr/bin/env lua

kw	local
--	 
va	a
--	 
at	<const>
op	,
--	 
va	b
--	 
op	=
--	 
dv	1
op	,
--	 
dv	2

kw	local
--	 
kw	function
--	 f
op	(
va	x
op	)
--	 
cf	return
--	 
va	x
--	 
kw	end

cf	repeat
--	 
va	x
--	 
op	=
--	 
va	x
--	 
op	+
--	 
dv	1
--	 
cf	until
--	 
va	x
--	 
op	>
--	 
dv	3

cf	while
--	 
va	x
--	 
cf	do
--	 
va	x
--	 
op	=
--	 
kw	nil
--	 
cf	end

cf	for
--	 
va	i
--	 
op	=
--	 
dv	1
op	,
--	 
dv	3
--	 
cf	do
--	 
fu	print
op	(
va	i
op	)
--	 
cf	end

cf	if
--	 
va	a
--	 
cf	then
--	 b
op	()
--	 
cf	elseif
--	 
va	c
--	 
cf	then
--	 d
op	()
--	 
cf	else
--	 e
op	()
--	 
cf	end

cf	return
--	 
op	{
--	 
va	f
--	 
op	=
--	 
kw	function
op	(...)
--	 
cf	return
--	 
op	...
--	 
kw	end
--	 
op	}

"#,
    ),
    (
        r#"lua/errors"#,
        r#"lua"#,
        false,
        r#"x != y
x += 1
x -= 1
x++
end
until
s = "open
n = 0x1Fg"#,
        r#"va	x
--	 
er	!=
--	 
va	y

va	x
--	 
er	+=
--	 
dv	1

va	x
--	 
er	-=
--	 
dv	1

va	x
er	++

cf	end

cf	until

va	s
--	 
op	=
--	 
st	"open

er	n
--	 
op	=
--	 
dv	0x1F
er	g

"#,
    ),
    (
        r#"lua/strings"#,
        r#"lua"#,
        false,
        r#"s = "a\n\x41\u{41}\z \q" .. 'b\'c'
t = [[long
string]]
u = [==[a ]] b]==]
--- @param x number
--[[ long TODO
comment ]]
goto done
::done::
print(_G, _ENV, _VERSION, #t)"#,
        r#"va	s
--	 
op	=
--	 
st	"a
sc	\\n\\x41\\u{41}\\z
st	 
er	\\
st	q"
--	 
op	..
--	 
st	'b
sc	\\'
st	c'

va	t
--	 
op	=
--	 
vs	[[long

vs	string]]

va	u
--	 
op	=
--	 
vs	[==[a ]] b]==]

co	--- 
an	@param
co	 
cv	x
co	 number

co	--[[ long 
al	TODO

co	comment ]]

cf	goto
--	 
va	done

op	::
va	done
op	::

fu	print
op	(
va	_G
op	,
--	 
va	_ENV
op	,
--	 
va	_VERSION
op	,
--	 
op	#
va	t
op	)

"#,
    ),
];
