### Fixed

- Add `.csl` to a `--csl` value only when the whole value has no dot, as Pandoc does. Weavon then looks for that one name. For example, `dir` gives `dir.csl`, and `x.y/t` and `~/.config/dir` keep their names.
