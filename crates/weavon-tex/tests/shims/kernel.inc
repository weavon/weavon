\input latex.inc \input fonts.inc
\catcode`\@=11 \catcode`\%=14
% The LaTeX commands that the files of `packs/latex/shims` use, for an engine
% that has only the primitives. `\input kernel.inc` replaces LaTeX in a test.
\def\say#1{}\def\mean#1{}
\rm
\chardef\@ne=1 \chardef\tw@=2 \chardef\thr@@=3 \countdef\m@ne=20 \m@ne=-1
\countdef\count@=255 \dimendef\dimen@=0 \dimendef\z@=20 \z@=0pt
\dimendef\p@=21 \p@=1pt \dimendef\maxdimen=22 \maxdimen=16383.99999pt
\skipdef\z@skip=20 \z@skip=0pt \dimendef\jot=23 \jot=3pt
\def\newwrite#1{\chardef#1=3 }

\def\@empty{}\def\@height{height}\def\@depth{depth}\def\@width{width}\def\@plus{plus}
\let\bgroup={ \let\egroup=} \let\@@par=\par \let\@sptoken= \space@
\let\@ifnextchar=\ifnext@
\long\def\@gobble#1{}\long\def\@firstofone#1{#1}
\long\def\@firstoftwo#1#2{#1}\long\def\@secondoftwo#1#2{#2}
\def\@namedef#1{\expandafter\def\csname#1\endcsname}
\def\@nameuse#1{\csname#1\endcsname}
\def\if@name#1{\ifcsname#1\endcsname
  \expandafter\@firstoftwo\else\expandafter\@secondoftwo\fi}
\long\def\@ifundefined#1#2#3{\if@name{#1}{#3}{#2}}
\def\@ifpackageloaded#1{\if@name{loaded@#1}}
\edef\@backslashchar{\expandafter\@gobble\string\\}
\def\@makeother#1{\catcode`#1=12 }
\def\dospecials{\do\ \do\\\do\{\do\}\do\$\do\&\do\#\do\^\do\_\do\%\do\~}
{\catcode`p=12 \catcode`t=12 \gdef\value@#1pt{#1}}
\def\strip@pt#1{\expandafter\value@\the#1}

% The body of a loop can have a loop when it is in a group.
\let\repeat=\fi
\def\loop#1\repeat{\def\again@{#1\expandafter\again@\fi}\again@}
\def\last@item{\last@item}
\long\def\@for#1:=#2\do#3{\edef\list@{#2}\expandafter\collect@\list@,\last@item,\end@list{#1}{#3}}
\long\def\@tfor#1:=#2\do#3{\take@{#1}{#3}#2\last@item}
\long\def\collect@#1\end@list#2#3{\item@{#2}{#3}#1}
\long\def\item@#1#2#3,{\def\item@@{#3}%
  \ifx\item@@\last@item\else
    \ifx\item@@\@empty\else\def#1{#3}#2\fi
    \after@item{\item@{#1}{#2}}\fi}
\long\def\take@#1#2#3{\def\item@@{#3}%
  \ifx\item@@\last@item\else\def#1{#3}#2\after@item{\take@{#1}{#2}}\fi}
\long\def\after@item#1\fi{\fi#1}
\newif\ifin@
\def\in@#1#2{%
  \def\find@##1#1##2\end@find{\def\item@@{##2}}\find@#2\mark@#1\end@find
  \ifx\item@@\@empty\in@false\else\in@true\fi}
\let\mark@=\relax

% The packages
\let\NeedsTeXFormat=\@gobble
\def\ProvidesPackage#1{\option@{}{\version@}}\def\version@[#1]{}
\def\DeclareOption{\ifstar@{\def\other@option}{\option@code}}
\def\option@code#1{\@namedef{option@#1}}
\def\run@option{\if@name{option@\CurrentOption}{\@nameuse{option@\CurrentOption}}{\other@option}}
\def\ExecuteOptions#1{\@for\CurrentOption:=#1\do{\run@option}}
\def\ProcessOptions{\@for\CurrentOption:=\options@\do{\run@option}}
\def\PassOptionsToPackage#1#2{%
  \edef\list@{\if@name{passed@#2}{\@nameuse{passed@#2},}{}#1}%
  \expandafter\let\csname passed@#2\endcsname=\list@}
\def\usepackage{\option@{}{\use@}}
\let\RequirePackage=\usepackage
\def\use@[#1]#2{\@ifpackageloaded{#2}{}{%
  \@namedef{loaded@#2}{}\PassOptionsToPackage{#1}{#2}%
  \edef\options@{\@nameuse{passed@#2}}\def\other@option{}%
  \edef\restore@{\catcode64=\the\catcode64 }\catcode64=11
  \expandafter\load@\expandafter{\restore@}{#2.sty}}}
\def\load@#1#2{\input{#2}#1}
\def\IfFileExists#1{\openin1=#1 \ifeof1 \expandafter\@secondoftwo
  \else\closein1 \expandafter\@firstoftwo\fi}
\def\PackageWarning#1#2{\immediate\write16{#1 warning, #2}}
\def\PackageError#1#2#3{\errmessage{#1 error, #2}}
\def\@ehc{}

% The environments and the text
\def\begin#1{\begingroup\csname#1\endcsname}
\def\end#1{\csname end#1\endcsname\endgroup}
\def\leavevmode{\ifvmode\indent\fi}
\def\nobreak{\penalty10000 }\def\nobreakspace{\nobreak\ }
\def\hspace#1{\hskip#1\relax}
\def\hb@xt@{\hbox to}\def\llap#1{\hb@xt@\z@{\hss#1}}\def\rlap#1{\hb@xt@\z@{#1\hss}}
\def\mbox#1{\leavevmode\hbox{#1}}
\def\,{\ifmmode\mskip\thinmuskip\else\kern2pt \fi}
\def\downbracefill{\leaders\hrule height1pt\hfill}\let\upbracefill=\downbracefill
\def\f@series{m}\def\f@size{10}\def\sf@size{7}\let\check@mathfonts=\relax
\def\bfseries{\def\f@series{b}}
\def\fontsize#1#2{\edef\f@size{#1}}
\def\selectfont{\font\font@=wvtext at \f@size pt \font@}
\def\m@th{\mathsurround=0pt }\def\mathrm#1{{\fam0 #1}}
\@namedef{\string\color @red}{}
\def\color#1{\special{color push #1}\aftergroup\pop@color}
\def\pop@color{\special{color pop}}

% A math alphabet has the font of its shape for 10pt.
\def\DeclareFontFamily#1#2#3{}
\def\DeclareFontShape#1#2#3#4#5#6{\@namedef{shape@#2}{#5}}
\def\DeclareMathAlphabet#1#2#3#4#5{%
  \def#1##1{\expandafter\expandafter\expandafter\size@
    \csname shape@#3\endcsname\end@size{\fam8 ##1}}}
\def\size@#1<10>{\next@size}
\def\next@size{\ifnext@<{\skip@size}{\font@name}}
\def\skip@size<#1>{\next@size}
\def\font@name#1\end@size{\font\font@=#1 \textfont8=\font@}

\count@=128 \loop\ifnum\count@<256 \catcode\count@=13 \advance\count@1 \repeat
\endlinechar=13 \catcode13=5
