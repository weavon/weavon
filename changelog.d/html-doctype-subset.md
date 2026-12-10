### Fixed

- Skip the internal DTD subset of an HTML DOCTYPE in native mode, so that its end no longer shows as text. Compat mode keeps the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> output.
