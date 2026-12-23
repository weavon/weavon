\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\^=7 \catcode`\~=13
\catcode`\@=11 \newlinechar=10 \def\space{ }
\protected\def\say#1{\immediate\write16{>>#1}}
\protected\long\def\show@#1{\immediate\write16{>>[\detokenize{#1}]}}
\protected\def\mean#1{\immediate\write16{>>\string#1=\meaning#1}}
