\newlinechar=-1 \def\hfilneg{\hskip0pt plus-1fil }\def\frenchspacing{\sfcode`.=1000 \sfcode`,=1000 \sfcode`;=1000 }
\catcode`\~=13 \def~{\penalty10000\ }
\count100=1000 \dimen100=60pt \skip100=5pt plus 1pt \count101=500 \dimen101=100pt \skip101=2pt
\patterns{1fi f1fi ff1i 1ca 1cu 1ti 1ta a1ff l1i e1n 1ph 1li of2 1ce. ba1b2 2mp 1wa 1s1t}
\output={\immediate\write16{>>out \number\outputpenalty: \the\pagegoal: \the\insertpenalties: \the\badness:[\topmark][\firstmark][\botmark][\topmarks2][\botmarks2]}\setbox9\box255 \shipout\vbox{\unvbox9 \ifvoid100\else\hrule\unvbox100 \fi\ifvoid101\else\hrule\unvbox101 \fi}}
\setbox1\hbox{one}\setbox2\vbox{\hbox{two}\hbox{three}}
