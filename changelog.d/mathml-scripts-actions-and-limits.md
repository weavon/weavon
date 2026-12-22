### Fixed

- The HTML, ODT, DocBook, and JATS readers write the TeX that Pandoc writes for MathML scripts before and after a base, actions, labelled rows, empty rows, and error elements.
- The same readers write `\left`, `\middle`, and `\right` for MathML fences where Pandoc does. A fence in a script has none of them, and a fence around a table gets a matrix environment such as `pmatrix`.
- The ODT, DocBook, and JATS readers keep a MathML formula without content as an empty formula, as Pandoc does.
- The DocBook and JATS readers get the math type from the element around the MathML formula, and not from its `display` attribute. The DocBook reader reads a `math` element outside an equation as text, as Pandoc does.
- The HTML reader counts one nesting level for each MathML element, and it no longer drops a formula at the nesting limit.
- The HTML reader applies the deadline, the cancellation, and the XML memory limit to MathML, and the deadline to long elements.
