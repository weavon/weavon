# Integrations

Weavon fits into the tools you already use. Each section below takes one step, and most of them work with no change to your scripts, because Weavon answers to the name `pandoc` and writes the same output as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

## GitHub Actions

Add one step to a workflow. It installs `weavon` on Linux, macOS and Windows runners and puts it on the PATH for the steps that follow.

```yaml
- uses: weavon/weavon@v0.3.3
  with:
    as-pandoc: true
```

With `as-pandoc: true`, the step also puts a `pandoc` command on the PATH that runs Weavon. Your existing Pandoc, Quarto and Make steps then use Weavon with no other change. The `version` input picks a release, for example `v0.3.3` or `latest`. The step sets two outputs, `version` with the installed version and `path` with the full path of the program.

## Homebrew

Install from the Weavon tap on macOS or Linux. Homebrew also installs the completions for bash, zsh and fish.

```sh
brew install weavon/tap/weavon
```

## Scoop

Add the Weavon bucket and install on Windows.

```powershell
scoop bucket add weavon https://github.com/weavon/scoop-bucket
scoop install weavon/weavon
```

## mise

Install the prebuilt program from the GitHub release on macOS, Linux or Windows. Before it installs the program, mise checks the SHA-256 checksum of the download.

```sh
mise use -g github:weavon/weavon
```

## Cargo and crates.io

Install the program from crates.io. A source install skips Zopfli compression of the embedded data, so the build stays fast. The release workflow sets `WEAVON_ZOPFLI=1` to get a slightly smaller program.

```sh
cargo install --locked weavon-cli
```

To use Weavon in a Rust program, add the `weavon` library crate. Turn off the default features and select only the format groups that you need.

```sh
cargo add weavon --no-default-features --features format-markdown,format-html
```

## C and other languages

Each release has prebuilt archives of the C library `weavon-c` with the header `weavon.h`. Call `weavon_convert_ex` with a `WeavonConvertOptions` struct, and fill the struct with `weavon_convert_options_default` first. Set `timeout_ms` for a time limit, or pass a token from `weavon_cancel_token_new` to cancel the conversion from another thread. A cancelled call returns status 5 (`WEAVON_ERR_CANCELLED`), and a call that passes its time limit returns status 6 (`WEAVON_ERR_TIMEOUT`).

## Docker

The Dockerfile builds `ghcr.io/weavon/weavon` from `scratch` with a static musl binary. The image has no shell, system certificate bundle or TeX installation. Weavon uses its built-in PDF engine. Mount the current folder at `/data` and give the usual arguments.

```sh
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/data" ghcr.io/weavon/weavon notes.md -o notes.pdf
```

The image also has a `pandoc` command, so a script that runs `pandoc` in a container works when you set the entry point.

```sh
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/data" --entrypoint pandoc ghcr.io/weavon/weavon notes.md -o notes.html
```

The published image uses the release program, which stops on a panic. To build an image from your own checkout, set `WEAVON_SOURCE=source`. This build uses the `dist-lib` profile, which keeps `panic = "unwind"`, so the HTTP server can catch a panic in one request and keep running.

```sh
docker build --build-arg WEAVON_SOURCE=source -t weavon:dev .
```

## pre-commit

Add the Weavon hooks to `.pre-commit-config.yaml`. The hooks run the `weavon` program on your PATH, so pre-commit installs no Python or Node environment for them.

```yaml
repos:
  - repo: https://github.com/weavon/weavon
    rev: v0.3.3
    hooks:
      - id: weavon-lint
      - id: weavon-fmt
```

`weavon-lint` checks Markdown, reStructuredText, Org, HTML and LaTeX files. `weavon-fmt` fails when a Markdown file is not in the canonical form. Use `weavon-fmt-write` in place of `weavon-fmt` to format the files in place.

## VS Code

Install the extension from `plugins/vscode`. It adds commands to convert the open document, export a PDF with no TeX, lint the document into the Problems panel, format Markdown, and write a redline against an older file. The [extension README](../plugins/vscode/README.md) has the details.

## Neovim

Add the plugin from `plugins/weavon.nvim` with lazy.nvim. It adds `:WeavonConvert`, `:WeavonPdf`, `:WeavonLint`, `:WeavonFmt` and `:WeavonDiff`, and it shows lint findings as native diagnostics.

```lua
{
  "weavon/weavon",
  config = function(plugin)
    vim.opt.rtp:append(plugin.dir .. "/plugins/weavon.nvim")
    require("weavon").setup({})
  end,
}
```

## Vim

Add only the `plugins/vim-weavon` folder to the runtime path with a Vim package. Do not add `weavon/weavon` with vim-plug, because vim-plug clones the whole Weavon repository into its plugin folder. The plugin adds the same five commands as the Neovim plugin and shows lint findings as signs and in the quickfix list. It also adds `:WeavonPreview`, which starts the live preview server for the current file. The Neovim plugin has no preview command yet. In Vim, `g:weavon_preview_args` passes extra arguments such as `-f markdown+x_diagrams`, and `g:weavon_preview_sync` keeps the Vim cursor and window in sync with the preview. The [plugin README](../plugins/vim-weavon/README.md) has the details. PDF styling uses `g:weavon_pdf_args`, the same options that `weavon` accepts.

```sh
mkdir -p ~/.vim/pack/weavon/start
ln -s /path/to/weavon/plugins/vim-weavon ~/.vim/pack/weavon/start/vim-weavon
```

## Quarto, R Markdown and Make

These tools run a program named `pandoc`. Weavon runs in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> mode when you start it with that name, so a link is all you need.

```sh
ln -s "$(command -v weavon)" ~/.local/bin/pandoc
```

Make and plain shell scripts find the link on the PATH. Quarto ships its own Pandoc, so point it at the link with `QUARTO_PANDOC`. R Markdown looks in the folder that `RSTUDIO_PANDOC` names.

```sh
export QUARTO_PANDOC="$HOME/.local/bin/pandoc"
export RSTUDIO_PANDOC="$HOME/.local/bin"
```

On Linux and macOS, `install.sh --as-pandoc` makes the link for you. On Windows, run `weavon setup pandoc` after `install.ps1`.

## Python and pypandoc

The `weavon.compat` module provides a pypandoc-style interface for in-process conversion with no `pandoc` binary and no subprocess.

```python
from weavon import compat as pypandoc

html = pypandoc.convert_text("# Hello", "html", format="md")
pypandoc.convert_file("report.md", "docx", outputfile="report.docx")
pypandoc.convert_file("report.md", "pdf", outputfile="report.pdf")
```

`weavon.compat` provides `convert_text`, `convert_file`, `get_pandoc_version`, `get_pandoc_formats`, and `get_pandoc_path`, and writes output that matches <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A PDF comes from the built-in engine, so it needs no TeX. With the native extension, `extra_args` and `filters` take the conversion options of Pandoc, for example `--citeproc`, `--template`, `--lua-filter` and `--reference-doc`. Without the extension, `weavon.compat` takes only the options of the C library, and each other option raises `CompatError` (a `RuntimeError` subclass). Use the `weavon` CLI for an option that writes files, or use `weavon.parse`, `weavon.walk`, and `weavon.render` for in-process Python AST filters. The [Python README](../bindings/python/README.md) shows how to install the package.

The prebuilt Linux wheels are `manylinux_2_28` wheels (needing glibc 2.28 or newer, such as Ubuntu 20.04, Debian 10, or RHEL 8 and newer), alongside a source distribution (`sdist`) for older or non-glibc systems. You can also build the C library from source as the Python README shows.

Give `timeout_ms` to set a time limit for a conversion. A conversion that passes its time limit raises `WeavonTimeoutError`, and a cancelled conversion raises `WeavonCancelledError`.

## Vite, Rollup and Node.js

Add the plugin to `vite.config.js`. Each Markdown or HTML file that you import becomes an ES module with the HTML, the front matter and the source text.

```js
import { weavonPlugin } from "weavon/vite";

export default { plugins: [weavonPlugin()] };
```

```js
import { html, meta } from "./posts/first.md";

document.querySelector("main").innerHTML = html;
document.title = meta.title;
```

The WebAssembly module of the npm package reads <!-- fact:native_inputs -->67<!-- /fact --> formats and writes <!-- fact:native_outputs -->86<!-- /fact --> formats, with no npm dependency and no subprocess. An async call runs in a Worker thread, so a cancel stops it. The optional native Node-API addon in `bindings/node/native` takes the same options, and it also runs Lua filters. The `weavon/vite` plugin loads the packaged `weavon_wasm.wasm` automatically, or reads the path in `WEAVON_WASM_PATH` or the `wasm` option. The same plugin object works in Rollup. The [Node.js README](../bindings/node/README.md) shows how to use Weavon directly in Node.js.

## Terminal document viewers

Terminal viewers such as `clview` need fast startup and predictable memory so opening a Markdown, Word DOCX, HTML, or LaTeX file feels instant in a pager. In the <!-- fact:measured_version_v -->v0.3.3<!-- /fact --> measurements on Apple Silicon ARM64, the stripped `weavon` binary starts in <!-- fact:cold_start_ms -->5.26 ms<!-- /fact --> (<!-- fact:cold_start_rss_mib -->2.5 MiB<!-- /fact --> peak RSS) and converts a <!-- fact:wall_input_docx -->106 KB<!-- /fact --> DOCX file to Pandoc JSON in <!-- fact:wall.docx-json.weavon_ms -->34.19 ms<!-- /fact --> (<!-- fact:wall.docx-json.weavon_rss_mib -->15.7 MiB<!-- /fact --> peak RSS) or <!-- fact:wall_input_text -->1 MB<!-- /fact --> of CommonMark to JSON in <!-- fact:wall.cm-json.weavon_ms -->26.00 ms<!-- /fact --> (<!-- fact:wall.cm-json.weavon_rss_mib -->20.7 MiB<!-- /fact --> peak RSS).

Pick the output representation that fits your terminal renderer.

- **Pandoc JSON AST (`-t json`).** Parse once with Weavon and render headings, tables, code blocks, and inline styles directly to ANSI escape sequences in your viewer.
- **Plain text or ANSI.** Use `-t plain --columns=80` for a pager or `-t ansi` for colors and links. Native text output shows control characters and bidirectional overrides as visible symbols on a terminal. Files and pipes keep the original text. The native ANSI writer also cleans document text and link targets in files and pipes. Raw `{=ansi}` accepts only SGR styling codes and resets styles at block boundaries. `--compat=pandoc` keeps Pandoc's output.
- **Clean HTML (`-t html`).** Useful when your viewer wraps an HTML-to-terminal renderer or supports Sixel or Kitty image layouts.

```sh
# Parse DOCX, ODT, EPUB, or LaTeX into a typed Pandoc JSON AST over stdout.
weavon report.docx -t json --sandbox

# Render wrapped plain text sized to the current terminal width.
weavon notes.md -t plain --columns="${COLUMNS:-80}" --sandbox

# Extract clean Markdown from HTML or born-digital PDF for a terminal Markdown viewer.
weavon extract paper.pdf --format markdown
```

For interactive scrolling or multi-file browsing where even a few milliseconds of subprocess startup matter, link the `weavon` Rust crate directly (enabling only the format feature flags you need, such as `format-markdown` and `format-office`) or call the `weavon-c` C ABI in process. Every `weavon-c` call runs sandboxed in memory with a 64 MiB buffer limit and spawns no child processes.

## Sandboxed Electron and desktop apps

Desktop apps built on Electron or Tauri (such as `montree`) often export user documents to PDF inside a restricted renderer or utility process with no TeX Live installation, no shell access, and untrusted Markdown input.

Run Weavon by absolute executable path with `--pdf-engine=embedded` and `--sandbox`, and pass an empty `PATH` so the child process cannot launch external tools.

```sh
PATH="" /path/to/weavon document.md \
  --pdf-engine=embedded \
  --sandbox \
  -o output.pdf
```

Key integration details for sandboxed desktop exports.

- **Zero subprocesses and offline execution.** `--pdf-engine=embedded` renders PDF 1.7, `PDF/A-2u`, and `PDF/UA-1` in pure Rust inside the `weavon` process. It does not invoke TeX, Chromium, or network fetches.
- **Bundled fonts, `.ttc` collections, and sandbox font allowlisting.** Bundled Croscore Arimo and Cousine subsets cover Latin text with no extra setup. Under `--sandbox`, caller-supplied CLI flags `-V mainfont=...`, `-V monofont=...`, `-V CJKmainfont=...`, and `-V pdf-font=...` (along with installed font packs in the canonical user data directory) are allowlisted exclusively to the embedded PDF font loader. TrueType and OpenType collections (`.ttc` and `.otc`, including macOS `PingFang.ttc` and `Hiragino`, with optional `#N` face index selection) and CID-keyed CFF OpenType fonts are supported directly.
- **Trust boundary between document metadata and caller CLI flags.** Treat YAML front matter inside the user's document as untrusted. Under `--sandbox`, document metadata fields such as `pdf-font` or `pdf-css` cannot read arbitrary paths from the user's filesystem, and the document cannot read an environment variable. `weavon --sandbox` itself still uses `SOURCE_DATE_EPOCH` for the dates in the output, so repeated runs give the same bytes. `weavon build --sandbox` ignores the variable and uses the current time. Caller-allowlisted font paths cannot be read as document inputs, includes, images, or templates. Never forward unsanitized user text into `-V` arguments or shell strings. Spawn `weavon` with an argument array (`child_process.execFile`).

```js
// Electron main or utility process (no shell, empty PATH, explicit argument array).
import { execFile } from "node:child_process";

export function exportPdf(weavonBin, inputPath, outputPath, cjkFontPath) {
  const args = [
    inputPath,
    "--pdf-engine=embedded",
    "--sandbox",
    ...(cjkFontPath ? ["-V", `CJKmainfont=${cjkFontPath}`] : []),
    "-o",
    outputPath,
  ];
  return new Promise((resolve, reject) => {
    execFile(weavonBin, args, { env: { PATH: "" } }, (err) =>
      err ? reject(err) : resolve(outputPath),
    );
  });
}
```

## Publish a release to the package managers

Download the release checksums. Set `SOURCE_SHA256` to the SHA-256 of the source tarball for the tag. Set `RELEASE_DATE` to the release date in `YYYY-MM-DD` format.

```sh
gh release download v0.3.3 --pattern SHA256SUMS.txt
python3 packaging/update_manifests.py v0.3.3 SHA256SUMS.txt \
  --source-sha256 "$SOURCE_SHA256" --release-date "$RELEASE_DATE"
```

The command updates both Homebrew formulas, the Scoop and WinGet manifests, and the Arch User Repository (AUR) package. Without `--source-sha256`, the command leaves the Homebrew core formula unchanged.

Publish the files through each package manager.

- Copy `packaging/homebrew/weavon.rb` to `weavon/homebrew-tap` and `packaging/scoop/weavon.json` to `weavon/scoop-bucket`.
- Submit `packaging/homebrew-core/weavon.rb` to `Homebrew/homebrew-core`.
- Submit the manifests in `packaging/winget/` to `microsoft/winget-pkgs`.
- In `packaging/aur/`, run `makepkg --printsrcinfo > .SRCINFO`. Publish `PKGBUILD` and `.SRCINFO` to the `weavon-bin` AUR repository.

The Container image workflow waits for both musl archives and their checksums before it builds and pushes the image.
