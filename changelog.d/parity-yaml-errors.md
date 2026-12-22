### Fixed

- Report the error text and the position of Pandoc for YAML metadata that is not valid.
- Read YAML metadata with a value whose anchor and tag are on separate lines, and with an anchor name that has a Unicode space.
- Refuse a tab between a YAML indicator and a block collection, and a key of more than one line in a flow sequence, as Pandoc does.
- Report a collection as a YAML key when an alias in the key names an anchor of a later position in the same key.
- Count the tags and the inner anchor names of a YAML node that an alias copies, as Pandoc does, and limit the size of the report of YAML errors.
