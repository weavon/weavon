### Fixed

- Syntax definition files and citation styles use one XML parser. An entity of a syntax definition can contain elements, and the errors of both files have the text and the place that Pandoc gives.
- When an element of a citation style has two attributes with the same name and different prefixes, such as `xml:lang` and `lang`, the last one counts, as in Pandoc.
