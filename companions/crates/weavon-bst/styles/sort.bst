STRINGS { sort.names sort.org sort.title sorted }
FUNCTION {fold} { purify$ "l" change.case$ }
FUNCTION {discard.article}
{ 'sort.title :=
  sort.title #1 #4 substring$ "l" change.case$ "the " =
    { sort.title #5 global.max$ substring$ }
    { sort.title #1 #3 substring$ "l" change.case$ "an " =
        { sort.title #4 global.max$ substring$ }
        { sort.title #1 #2 substring$ "l" change.case$ "a " =
            { sort.title #3 global.max$ substring$ }
            { sort.title }
          if$ }
      if$ }
  if$
}
FUNCTION {choose.names}
{ "" 'sort.org := author blank 'sort.names :=
  type$ "proceedings" = { editor blank 'sort.names := } 'skip$ if$
  sort.names empty$
    { type$ "book" = type$ "inbook" = + #0 >
        { editor blank 'sort.names := } 'skip$ if$ }
    'skip$
  if$
  sort.names empty$
    { type$ "manual" = type$ "proceedings" = + #0 >
        { organization blank discard.article 'sort.org := } 'skip$ if$
      sort.org empty$ { key blank 'sort.org := } 'skip$ if$ }
    'skip$
  if$
}
FUNCTION {person.order}
{ sort.names empty$ { sort.org fold }
    { "" 'sorted := #1 'idx := sort.names num.names$ 'total :=
      { idx total > #0 = }
      { idx #1 > { sorted "   " * 'sorted := } 'skip$ if$
        sort.names idx "{vv{ } }{ll{ }}{  ff{ }}{  jj{ }}" format.name$
        duplicate$ "others" = { pop$ "zzzzz" } 'fold if$
        sorted swap$ * 'sorted :=
        idx #1 + 'idx := }
      while$ sorted }
  if$
}
FUNCTION {order}
{ person.order "    " * year blank fold * "    " * title blank discard.article fold * }
