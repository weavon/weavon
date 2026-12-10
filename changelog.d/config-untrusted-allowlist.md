### Security

- A found `weavon.yaml` applies its settings that need trust only after you
  trust it with `weavon trust`. The record holds the path and the SHA-256 of
  the file, of each local script that it names, and of each Lua file in the
  folder of the file and of each Lua script. When one of these files changes,
  only the data settings apply, and the warning names the changed file and
  `weavon trust`. `weavon trust --list` shows each record, and
  `weavon trust --remove` removes one.
- `--config PATH` trusts the named file for one run.
- A `weavon.yaml` file that you did not trust applies only pure data settings.
  Each other setting is skipped with one warning, and `weavon build` stops.
- `from` and `to` with a Lua reader or writer script, for example
  `to: custom.lua`, need trust.
- `variables` and most `metadata` keys need trust, because their values can
  add raw markup or name files outside the project. The `metadata` keys
  `lang`, `title`, `author`, `date`, `subtitle`, and `keywords` with a plain
  value are data, because each default template escapes them.
- `base-url`, `clean`, and `main-content` need trust, because they change
  links or remove text.
- `emit-llms-txt`, `optimize-assets`, and `max-image-width` need trust. The
  book `title` and `author` as plain text, `search`, and the `x_include`
  extension of `from` are data.
- The trust warning names the top-level key, for example
  `'variables' needs trust and was skipped`, and not each entry.
- A trusted Lua script runs from the bytes that the trust check hashed. In a
  trusted project, `require`, `dofile`, `loadfile`, and `package.loadlib`
  load a Lua file of the project only when the record holds it, and load no
  native library from the project. A script that reads a file with `io.open`
  and runs it with `load` is not checked.
- Weavon reads `weavon.yaml` one time for each load, and `weavon build` reads
  it one time for the full build. It no longer reads the file a second time
  for `pdf-preset`, `pdf-standard`, `pdf-fallback`, and `docx-live-fields`.
- A book with `targets` stops when its `weavon.yaml` names `filters` or
  `lua-filters`, because a book does not run them. A warning names each other
  setting that a book does not use.
- Each file that `weavon init` writes has only data settings, so it needs no
  record, and each template builds with `weavon build`. The starter file sets
  `metadata: lang: en`.
- A found `weavon.yaml` of another user, or in a folder that each user can
  write, is no longer skipped. Its data settings apply, and its other
  settings need a trust record.

### Removed

- `--trust-config` is removed. Run `weavon trust` in the project, or pass
  `--config PATH` to trust one file for one run. A run with `--trust-config`
  stops with a message that names both.
