### Fixed

- Read each groff character name that Pandoc knows in man and mdoc. The readers knew only a part of them and gave U+FFFD for the others, so `\[lB]x\[rB]` lost its brackets and `\(:o` lost its letter.
- Read the names that the man writer uses with `--ascii`, with `\C'name'` for the long ones, so that `ö` and `α` come back from a man page that Weavon wrote.
- Follow Pandoc for `\(hy`, `\(ne`, `\(lt`, `\(ua` and `\[u41]` in man and mdoc, and give U+FFFD for `\(ge`, `\(le`, `\(gt` and `\(el`, which are not groff names.
