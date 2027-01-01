### Changed

- Convert large documents in less time. Weavon reads the paragraphs of CommonMark and writes LaTeX, JSON, and the footnotes of HTML on more than one thread.
- Copy Pandoc JSON to JSON without a full read also when the file names an earlier Pandoc API version, for example 1.23.
- Read long LaTeX documents in native mode in less time.
- Start in less time on Apple silicon.
