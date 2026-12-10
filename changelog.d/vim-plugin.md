### Added

- Add `plugins/vim-weavon`, a Vim plugin in traditional Vimscript that mirrors
  `plugins/weavon.nvim` with buffer conversion, PDF export, lint findings as
  signs and quickfix entries, Markdown formatting, and redlines.
- Let `g:weavon_pdf_args` pass PDF styling options such as
  `-V pdf-css=print.css` and `--pdf-preset` to every PDF conversion. The
  plugin keeps the embedded engine and ignores `--pdf-engine` in that list.
