use super::Case;

pub(super) const CASES: &[Case] = &[
    (
        r#"tables"#,
        r#"latex"#,
        false,
        r#"\begin{tabular}{l|c}
a & \textbf{b & c} \\ \hline
$d & e$ & f \& \ref{g} % &
\begin{itemize} \item a & \end{itemize}
\begin{tabular}[t]{l} a & b \end{tabular} & c
\end{tabular} & d"#,
        r#"kw	\\begin
--	{
ex	tabular
--	}{l|c}

--	a 
op	&
--	 
fu	\\textbf
--	{b 
op	&
--	 c} 
fu	\\\\
--	 
fu	\\hline

ss	$d & e$
--	 
op	&
--	 f 
fu	\\&
--	 
kw	\\ref
--	{
ex	g
--	} 
co	% &

kw	\\begin
--	{
ex	itemize
--	} 
fu	\\item
--	 a 
op	&
--	 
kw	\\end
--	{itemize}

kw	\\begin
--	{
ex	tabular
--	}[t]{l} a 
op	&
--	 b 
kw	\\end
--	{
ex	tabular
--	} 
op	&
--	 c

kw	\\end
--	{
ex	tabular
--	} & d

"#,
    ),
    (
        r#"math"#,
        r#"latex"#,
        false,
        r#"$a \text{b \c $d$ {e} % f
} g \mbox {h} \textbf i \text{j}$ k \item one\end{x}
\begin{equation} a \begin{array}{c} b & c \end{array} $d$ \$ \end{equation}
\begin{alignat*}{2}
a & \text{if } b \\
\end{alignat*} $$ a $b$ $$ \begin{vmatrix} a \end{vmatrix}
\begin{a-b} \begin{a*b} \begin{1a} \hspace*{1em} \newcommand*{\a}[1]{b}
\iffalse a \b{c}
d \fi e"#,
        r#"ss	$a 
sc	\\text
--	{b 
sc	\\c
--	 
ss	$d$
--	 {e} 
co	% f

--	}
ss	 g 
sc	\\mbox
--	 {h}
ss	 
sc	\\textbf
--	 
sc	i
--	 
sc	\\text
--	{j}
ss	$
--	 k 
fu	\\item
--	 one
kw	\\end
--	{
ex	x
--	}

kw	\\begin
--	{
ex	equation
--	}
ss	 a 
kw	\\begin
--	{
ex	array
--	}
ss	{c} b & c 
kw	\\end
--	{
ex	array
--	}
ss	 
er	$
ss	d
er	$
ss	 
sc	\\$
ss	 
kw	\\end
--	{
ex	equation
--	}

kw	\\begin
--	{
ex	alignat*
--	}{2}

ss	a & 
sc	\\text
--	{if }
ss	 b 
sc	\\\\

kw	\\end
--	{
ex	alignat*
--	} 
ss	$$ a 
er	$
ss	b
er	$
ss	 $$
--	 
kw	\\begin
--	{
ex	vmatrix
--	}
ss	 a 
kw	\\end
--	{
ex	vmatrix
--	}

kw	\\begin
--	{
ex	a
er	-b
--	} 
kw	\\begin
--	{
ex	a*
er	b
--	} 
kw	\\begin
--	{
er	1
--	a} 
fu	\\hspace*
--	{1em} 
fu	\\newcommand*
--	{
ex	\\a
--	}[1]{b}

co	\\iffalse a \\b{c}

co	d \\fi
--	 e

"#,
    ),
    (
        r#"verbatim"#,
        r#"latex"#,
        false,
        r#"\begin{Verbatim}[a=b, c={d}] e
f \g
\end{Verbatim} h
\begin{lstlisting}[caption=a]
def f(): return 1
\end{lstlisting}
\begin{lstlisting}[language=foo] x
def f(): return 1
\end{lstlisting}
\begin{minted}[a=b]{foo} x
c \d
\end{minted} e
\begin{minted}{ruby}
def a; end
\end{minted}"#,
        r#"kw	\\begin
--	{
ex	Verbatim
--	}[a=b, c={d}]
vs	 e

vs	f \\g

kw	\\end
--	{
ex	Verbatim
--	} h

kw	\\begin
--	{
ex	lstlisting
--	}[caption=a]

vs	def f(): return 1

kw	\\end
--	{
ex	lstlisting
--	}

kw	\\begin
--	{
ex	lstlisting
--	}[language=foo] 
er	x

vs	def f(): return 1

kw	\\end
--	{
ex	lstlisting
--	}

kw	\\begin
--	{
ex	minted
--	}[a=b]{foo} 
er	x

vs	c \\d

kw	\\end
--	{
ex	minted
--	} e

kw	\\begin
--	{
ex	minted
--	}{ruby}

cf	def
--	 a; 
cf	end

kw	\\end
--	{
ex	minted
--	}

"#,
    ),
    (
        r#"a listing with an open option"#,
        r#"latex"#,
        false,
        r#"\begin{lstlisting}[language=Python, caption={a}]
def f(): return 1
\end{lstlisting} \textbf{x}"#,
        r#"kw	\\begin
--	{
ex	lstlisting
--	}[language=Python, caption={a}
er	]

kw	def
--	 f(): 
cf	return
--	 
dv	1

kw	\\end
--	{
ex	lstlisting
--	} 
fu	\\textbf
--	{x}

"#,
    ),
    (
        r#"a listing with a language"#,
        r#"latex"#,
        false,
        r#"\begin{lstlisting}[language=Python]
def f(): return 1
\end{lstlisting} x
After def \textbf{x} $a$ 'b'"#,
        r#"kw	\\begin
--	{
ex	lstlisting
--	}[language=Python]

--	def f(): return 1

--	\\end{lstlisting} 
er	x

--	After 
kw	def
--	 \\textbf{x} $a$ 
st	'b'

"#,
    ),
];
