### Fixed

- The DOCX reader gives a horizontal rule only for a paragraph whose direct border is a bottom border and no other side, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. A box border no longer adds a rule. At the start of the body, an empty paragraph with a run drops its rule.
