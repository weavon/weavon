# Folder search

Weavon finds words in the documents of a folder, prints the address of the best block, and reads one block or a whole document within a token limit. A search index makes a repeated search read no document again.

## Sub-features

- `grep-live` reads the files of a folder and prints the address of each hit, such as `library/report.md#b2`.
- `index-update` builds `DIR/.weavon/index`, and a new run reads again only the files that changed.
- `grep-index` searches the index, and sees a changed file only after the next `weavon index`.
- `read-part` prints the block at an address that `grep` gave.
- `read-limit` shortens a document to `--max-tokens` and prints the address of each omitted part.

## How to get to it (user POV)

- Run `weavon grep QUERY DIR` with optional `--json` and `--index`.
- Run `weavon index DIR`.
- Run `weavon read FILE#PART` or `weavon read FILE --max-tokens N`.

## Driving it with verify-weavon

Preconditions:

- `.claude/skills/verify/scripts/verify-weavon doctor` reports the path and version of the `weavon` program that you built.

- **Run the search suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive search`. All 4 checks report `PASS`, and `<evidence-dir>/search/` has `grep.json`, `index.jsonl`, and `read-limited.txt`.
- **Search the files.** `weavon grep 'quarterly revenue' library --json` gives one hit with the address `library/report.md#b2`. A word that no file holds exits 1 with empty stdout.
- **Build and update the index.** The first `weavon index library --json` reports 3 added files, the second reports 3 unchanged files, and a run after one edit reports 1 changed and 2 unchanged files. The index then finds the new words and no longer finds the old words.
- **Read an address.** `weavon read 'library/contract.docx#b2'` prints `Pay within 30 days.` A part that does not exist exits 6.
- **Read within a limit.** `weavon read library/long.md --max-tokens 60` ends with `blocks omitted -> read library/long.md#b` and a block number.

## Gotchas

- `weavon grep --index` exits 6 when the folder has no index. Exit 1 means that the search ran and found nothing.
- Quote an address in the shell, because some shells treat `#` as the start of a comment.
- `weavon grep` finds a document only when it holds each word of the query. Add `--any` to accept one word.
