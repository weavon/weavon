\input setup.inc
\endlinechar=-1 \catcode`\%=14
% The definition commands of a LaTeX preamble for an engine that has only the
% primitives. Each definition prints its meaning.
\catcode`\$=3 \catcode`\&=4 \catcode`\_=8 \catcode9=10
\protected\def~{ }
\def\:{\let\space@= }\: %
\long\def\first@#1#2{#1}

% \ifnext@ C {YES}{NO} looks at the next token that is not a space.
% \option@ {DEFAULT}{MACRO} calls the macro with an argument in brackets.
\long\def\ifnext@#1#2#3{\let\want@=#1\def\yes@{#2}\def\no@{#3}\look@}
\def\look@{\futurelet\next@\compare@}
\def\compare@{
  \ifx\next@\space@\let\do@=\skip@
  \else\ifx\next@\want@\let\do@=\yes@
  \else\let\do@=\no@\fi\fi\do@}
\expandafter\def\expandafter\skip@\space{\look@}
\long\def\ifstar@#1#2{\ifnext@*{\first@{#1}}{#2}}
\long\def\option@#1#2{\ifnext@[{#2}{#2[#1]}}

% A command with an optional argument has a second macro, whose name is the
% text of the command.
\let\after@=\relax
\def\newcommand{\ifstar@{\let\long@=\relax\command@}{\let\long@=\long\command@}}
\let\renewcommand=\newcommand
\let\providecommand=\newcommand
\let\DeclareRobustCommand=\newcommand
\def\command@#1{\option@0{\counted@{#1}}}
\def\counted@#1[#2]{\ifnext@[{\default@#1{#2}}{\define@#1\relax{#2}}}
\def\default@#1#2[#3]{
  \edef#1{\noexpand\option@{\unexpanded{#3}}{\expandafter\noexpand\csname\string#1\endcsname}}
  \mean#1\expandafter\define@\csname\string#1\endcsname[{#2}}
\long\def\define@#1#2#3#4{
  \edef\head@{\long@\def\noexpand#1\parameters@#2{#3}}\head@{#4}\mean#1\after@}
\def\parameters@#1#2{
  \ifnum#2>0 \ifx[#1[####1]\else####1\fi\fi\ifnum#2>1 ####2\fi\ifnum#2>2 ####3\fi
  \ifnum#2>3 ####4\fi\ifnum#2>4 ####5\fi\ifnum#2>5 ####6\fi
  \ifnum#2>6 ####7\fi\ifnum#2>7 ####8\fi\ifnum#2>8 ####9\fi}
\def\DeclareMathOperator{\ifstar@{\operator@*}{\operator@{}}}
\def\operator@#1#2#3{\protected\def#2{\operatorname#1{#3}}\mean#2}

\def\newenvironment{\ifstar@\environment@\environment@}
\let\renewenvironment=\newenvironment
\def\environment@#1{\let\long@=\long
  \def\after@{\let\after@=\relax\expandafter\define@\csname end#1\endcsname\relax0}
  \expandafter\command@\csname#1\endcsname}
\def\newtheorem{\ifstar@\theorem@\theorem@}
\def\theorem@#1{\option@{#1}{\shared@{#1}}}
\def\shared@#1[#2]#3{\option@{}{\within@{#1}{#2}{#3}}}
\def\within@#1#2#3[#4]{\say{theorem #1/#2/#3/#4}
  \expandafter\def\csname#1\endcsname{\par#3 }}
\def\begin#1{\say{begin #1}\csname#1\endcsname}
\let\end@=\end
\def\end#1{\say{end #1}\csname end#1\endcsname}
\def\document{\end@}

% The first register of each kind is 30.
\count10=29 \count11=29 \count12=29 \count13=29 \count14=29
\def\new@#1#2#3#4{
  \global\advance\count#1 1 \global#2#4=\count#1 \say{\string#4=\string#3\the\count#1}}
\def\newcount{\new@{10}\countdef\count}
\def\newdimen{\new@{11}\dimendef\dimen}
\def\newskip{\new@{12}\skipdef\skip}
\def\newbox{\new@{13}\chardef\box}
\def\newtoks{\new@{14}\toksdef\toks}
\let\newlength=\newskip
\def\setlength#1#2{#1=#2\relax}
\def\addtolength#1#2{\advance#1by#2\relax}
\def\newcounter#1{\option@{}{\counter@{#1}}}
\def\counter@#1[#2]{\expandafter\newcount\csname c@#1\endcsname
  \expandafter\def\csname the#1\endcsname{\number\value{#1}}}
\def\value#1{\csname c@#1\endcsname}
\def\setcounter#1#2{\value{#1}=#2\relax}
\def\addtocounter#1#2{\advance\value{#1}by#2\relax}
\def\newif#1{
  \begingroup\escapechar=-1 \xdef\name@{\expandafter\noif@\string#1}\endgroup
  \let#1=\iffalse
  \expandafter\edef\csname\name@ true\endcsname{\let\noexpand#1=\noexpand\iftrue}
  \expandafter\edef\csname\name@ false\endcsname{\let\noexpand#1=\noexpand\iffalse}
  \mean#1}
\def\noif@#1#2{}

\long\def\ignore@[#1]#2{}
\def\ignored@{\option@{}\ignore@}
\let\documentclass=\ignored@ \let\usepackage=\ignored@ \let\RequirePackage=\ignored@
\let\title=\ignored@ \let\author=\ignored@ \let\date=\ignored@
\let\hypersetup=\ignored@ \let\geometry=\ignored@ \let\pagestyle=\ignored@
\let\bibliographystyle=\ignored@ \let\theoremstyle=\ignored@ \let\graphicspath=\ignored@
\def\definecolor#1#2#3{}
\long\def\AtBeginDocument#1{#1}
\def\makeatletter{\catcode`\@=11 }
\def\makeatother{\catcode`\@=12 }
\let\input@=\input
\let\bgroup@={ \let\egroup@=}
\def\input{\ifnext@\bgroup@\file@\word@}
\def\word@#1 {\file@{#1}}
\def\file@#1{\openin1=#1 \ifeof1 \say{no file #1}\else\closein1 \input@#1 \fi}
\endlinechar=13 \makeatother
