### Fixed

- The HTML, ODT, DocBook, and JATS readers write the TeX that Pandoc writes for MathML scripts before and after a base, actions, labelled rows, empty rows, and error elements.
- The HTML reader counts one nesting level for each MathML element, and it no longer drops a formula at the nesting limit.
- The HTML reader applies the deadline, the cancellation, and the XML memory limit to MathML, and the deadline to long elements.
