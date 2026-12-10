### Embedded PDF

- Resolve a CSS `font-family` name to an installed system font in native mode.
  A name that no `mainfont`, `monofont`, `CJKmainfont`, or `pdf-font` face
  covers loads the regular face of that installed family, so a style sheet can
  name more families than the four metadata slots hold. `--sandbox` and
  `WEAVON_NO_SYSTEM_FONTS` keep the bundled faces. The `body` and `p` rules now
  apply their `font-family` list to the text, as headings and divs already did.
