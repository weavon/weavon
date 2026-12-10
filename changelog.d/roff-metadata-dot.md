### <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compatibility

- The man and ms writers put `\&` before a leading `.` of a metadata value
  only where the value starts an output line. A value from `-M` gets the
  `\&` too. The man title keeps its `\&` in the `.TH` line.
- A metadata string other than the title, for example from `-M`, is words
  in the man and ms writers: a line break, a tab, or a run of spaces gives
  one space. A line of the title that starts with `.` gets `\&`.
