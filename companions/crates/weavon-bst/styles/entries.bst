ENTRY
  { author editor journal title booktitle year month edition publisher
    address chapter pages type school institution howpublished key
    volume number series note organization }
  { serial }
  { label ranking }

INTEGERS { emitted idx total scan plural previous.dash }
STRINGS { line people person all.names page.range symbol widest }

FUNCTION {blank} { duplicate$ empty$ { pop$ "" } 'skip$ if$ }
FUNCTION {emphasis} { blank duplicate$ empty$ 'skip$ { "{\em " swap$ * "}" * } if$ }
FUNCTION {sentence.title} { title blank "t" change.case$ }
FUNCTION {compact} { duplicate$ text.length$ #3 < { "~" } { " " } if$ swap$ * }

FUNCTION {flush}
{ line empty$ 'skip$
    { emitted #0 > { "\newblock " write$ } 'skip$ if$
      line add.period$ write$ newline$
      #1 'emitted := "" 'line := }
  if$
}

FUNCTION {field}
{ duplicate$ empty$ 'pop$
    { line empty$ 'skip$ { line ", " * swap$ * } if$ 'line := }
  if$
}

FUNCTION {block} { field flush }
FUNCTION {tail.sentence}
{ duplicate$ empty$ 'pop$
    { line empty$ 'skip$ { line add.period$ " " * swap$ * } if$ 'line := }
  if$
}

FUNCTION {format.people}
{ 'people := people num.names$ 'total :=
  #1 'idx := "" 'all.names :=
  { total idx < #0 = }
  { people idx person.pattern format.name$ 'person :=
    idx #1 >
      { idx total =
          { total #2 > { all.names "," * 'all.names := } 'skip$ if$
            person "others" =
              { " et~al." }
              { " and " person * }
            if$ }
          { ", " person * }
        if$ all.names swap$ * 'all.names := }
      { person 'all.names := }
    if$
    idx #1 + 'idx := }
  while$
  all.names
}
FUNCTION {by.author} { author blank format.people block }
FUNCTION {editors}
{ editor blank format.people
  total #0 > { total #1 > { ", editors" } { ", editor" } if$ * } 'skip$ if$
}
FUNCTION {book.byline} { author empty$ { editors block } 'by.author if$ }
FUNCTION {date}
{ month empty$ { year blank }
    { month year empty$ 'skip$ { " " * year * } if$ }
  if$ field
}
FUNCTION {edition.field}
{ edition empty$ 'skip$
    { edition line empty$ { "t" } { "l" } if$ change.case$ " edition" * field }
  if$
}
FUNCTION {volume.field}
{ volume empty$ 'skip$
    { line empty$ { "Volume" } { "volume" } if$ volume compact *
      series empty$ 'skip$ { " of " * series emphasis * } if$ field }
  if$
}
FUNCTION {series.field}
{ volume empty$
    { number empty$ { series field }
        { line empty$ { "Number" } { "number" } if$ number compact *
          series empty$ 'skip$ { " in " * series * } if$ field }
      if$ }
    'skip$
  if$
}
FUNCTION {range}
{ #0 'plural := #1 'scan := #0 'previous.dash := "" 'page.range :=
  { pages scan #1 substring$ "" = #0 = }
  { pages scan #1 substring$ 'symbol :=
    symbol "-" =
      { #1 'plural :=
        previous.dash #0 = { pages scan #1 + #1 substring$ "-" = 'skip$
            { page.range "-" * 'page.range := } if$ } 'skip$ if$
        #1 'previous.dash := }
      { #0 'previous.dash :=
        symbol "," = symbol "+" = + #0 > { #1 'plural := } 'skip$ if$ }
    if$
    page.range symbol * 'page.range := scan #1 + 'scan := }
  while$
  page.range
}
FUNCTION {page.field}
{ pages empty$ 'skip$
    { range plural #0 > { "pages" } { "page" } if$ swap$ compact * field }
  if$
}
FUNCTION {chapter.field}
{ chapter empty$ 'skip$
    { type empty$ { "chapter" } { type "l" change.case$ } if$ chapter compact * field }
  if$
  page.field
}
FUNCTION {imprint} { publisher field address field edition.field date }
FUNCTION {contained}
{ booktitle empty$ 'skip$
    { "In " editor empty$ 'skip$ { editors * ", " * } if$ booktitle emphasis * field }
  if$
  volume.field series.field
}
FUNCTION {reference}
{ duplicate$ #-1 #1 substring$ " " = 'skip$ { " " * } if$ "\cite{" * crossref * "}" * }
FUNCTION {ref.editor}
{ editor #1 "{vv~}{ll}" format.name$
  editor num.names$ #1 >
    { editor num.names$ #2 >
        { " et~al." * }
        { editor #2 "{vv~}{ll}" format.name$ duplicate$ "others" =
            { pop$ " et~al." * } { " and " swap$ * * } if$ }
      if$ }
    'skip$
  if$
}
FUNCTION {ref.book}
{ "In "
  editor empty$ editor blank author blank = + #0 >
    { key empty$
        { booktitle empty$ { "" } { "{\em " booktitle * "\/}" * } if$ }
        { key } if$ }
    'ref.editor if$
  * reference field
}
FUNCTION {ref.volume}
{ volume empty$ { "In " } { "Volume" volume compact * " of " * } if$
  editor empty$ editor blank author blank = + #0 >
    { key empty$ { series emphasis } { key } if$ }
    'ref.editor if$
  * reference field
}
FUNCTION {article}
{ by.author sentence.title block
  crossref missing$
    { journal emphasis field
      volume empty$ number empty$ + #2 =
        { page.field }
        { volume blank number empty$ 'skip$ { "(" * number * ")" * } if$
          pages empty$ 'skip$ { ":" * range * } if$ field }
      if$ date }
    { "In " key empty$ { "{\em " journal blank * "\/}" * } { key } if$ * reference field
      page.field }
  if$
}
FUNCTION {book}
{ book.byline title emphasis field
  crossref missing$
    { volume.field flush series.field imprint }
    { flush ref.volume edition.field }
  if$
}
FUNCTION {booklet}
{ by.author sentence.title field
  howpublished empty$ address empty$ + #2 = 'skip$ 'flush if$
  howpublished field address field date }
FUNCTION {inbook}
{ book.byline title emphasis field
  crossref missing$
    { volume.field chapter.field flush series.field imprint }
    { chapter.field flush ref.volume edition.field }
  if$
}
FUNCTION {incollection}
{ by.author sentence.title block
  crossref missing$
    { contained chapter.field
      publisher tail.sentence address field edition.field date }
    { ref.book chapter.field }
  if$
}
FUNCTION {inproceedings}
{ by.author sentence.title block
  crossref missing$
    { contained page.field
      address empty$
        { organization empty$ { publisher tail.sentence } { organization tail.sentence publisher field } if$ date }
        { address field date
          organization empty$ { publisher tail.sentence } { organization tail.sentence publisher field } if$ }
      if$ }
    { ref.book page.field }
  if$
}
FUNCTION {conference} { inproceedings }
FUNCTION {manual}
{ author empty$
    { organization empty$ 'skip$ { organization field address field flush } if$ }
    'by.author if$
  title emphasis block
  author empty$ { organization empty$ { address field } 'skip$ if$ }
    { organization field address field } if$
  edition.field date
}
FUNCTION {thesis}
{ type empty$ 'skip$ { pop$ type "t" change.case$ } if$ field school field address field date }
FUNCTION {mastersthesis}
{ by.author sentence.title block "Master's thesis" thesis }
FUNCTION {phdthesis}
{ by.author title emphasis block "PhD thesis" thesis }
FUNCTION {misc}
{ author blank format.people field
  title empty$ howpublished empty$ + #2 = 'skip$ 'flush if$
  sentence.title field howpublished empty$ 'skip$ 'flush if$
  howpublished field date }
FUNCTION {default.type} { misc }
FUNCTION {proceedings}
{ editor empty$ { organization block } { editors block } if$
  title emphasis field volume.field flush series.field
  address empty$
    { editor empty$ 'skip$ { organization field } if$ publisher field date }
    { address field date
      editor empty$ organization empty$ + #0 >
        { publisher tail.sentence }
        { organization tail.sentence publisher field }
      if$ }
  if$
}
FUNCTION {techreport}
{ by.author sentence.title block
  type empty$ { "Technical Report" } { type } if$
  number empty$ { "t" change.case$ } { number compact * } if$
  field institution field address field date
}
FUNCTION {unpublished}
{ by.author sentence.title block note field date }

FUNCTION {finish.entry}
{ flush type$ "unpublished" = 'skip$ { note block } if$ }

FUNCTION {count.entry}
{ idx #1 + 'idx := idx 'serial := }
FUNCTION {measure}
{ label width$ widest width$ > { label 'widest := } 'skip$ if$ }
FUNCTION {open.list}
{ preamble$ empty$ 'skip$ { preamble$ write$ newline$ } if$
  "\begin{thebibliography}{" widest * "}" * write$ newline$
}
FUNCTION {open.item}
{ newline$ "\bibitem" write$ #0 'emitted := "" 'line := }
FUNCTION {emit}
{ "{" cite$ * "}" * write$ newline$ call.type$ finish.entry }
FUNCTION {close.list}
{ newline$ "\end{thebibliography}" write$ newline$ }
READ
