INTEGERS { plus.used run.length }
STRINGS { stem previous following }

FUNCTION {plus}
{ #1 'plus.used := stem "{\etalchar{+}}" * 'stem := }
FUNCTION {initials}
{ sort.names idx "{v{}}{l{}}" format.name$ }
FUNCTION {name.stem}
{ sort.names num.names$ 'total := #1 'idx :=
  total #1 =
    { initials 'stem :=
      stem text.length$ #2 <
        { sort.names idx "{ll}" format.name$ #3 text.prefix$ 'stem := } 'skip$ if$ }
    { "" 'stem :=
      { idx total > #0 = }
      { idx #4 = sort.names idx "{ll}" format.name$ "others" = + #0 >
          { plus total 'idx := }
          { stem initials * 'stem := }
        if$
        idx #1 + 'idx := }
      while$ }
  if$
}
FUNCTION {alpha.index}
{ choose.names
  sort.names empty$
    { sort.org empty$ { cite$ } { sort.org } if$ #3 text.prefix$ 'stem := }
    'name.stem
  if$
  stem year blank purify$ #-1 #2 substring$ * 'label :=
  stem fold year blank fold * "    " * order * 'ranking :=
  label "    " * ranking * 'sort.key$ :=
}
FUNCTION {restore.order} { ranking 'sort.key$ := }
FUNCTION {forward.count}
{ label previous = { run.length #1 + } { #1 } if$ 'run.length :=
  run.length 'serial := label 'previous := }
FUNCTION {suffix}
{ serial 'idx := "" 'stem :=
  { idx #0 > }
  { #0 'scan :=
    { idx #26 > } { idx #26 - 'idx := scan #1 + 'scan := } while$
    idx #96 + int.to.chr$ stem * 'stem := scan 'idx := }
  while$ stem
}
FUNCTION {unique.label}
{ label following = serial #1 > + #0 > label 'following :=
  { label suffix * 'label := } 'skip$ if$ }
FUNCTION {alpha.open}
{ plus.used #0 > { "\newcommand{\etalchar}[1]{$^{#1}$}" write$ newline$ } 'skip$ if$
  open.list }
FUNCTION {print.alpha}
{ open.item "[" label * "]" * write$ emit }

ITERATE {alpha.index}
SORT
ITERATE {forward.count}
REVERSE {unique.label}
ITERATE {restore.order}
SORT
ITERATE {measure}
EXECUTE {alpha.open}
ITERATE {print.alpha}
EXECUTE {close.list}
