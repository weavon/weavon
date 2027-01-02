# Weavon privacy policy

Last updated 2 January 2027.

Weavon converts documents on your own computer. The converter on [weavon.org](https://weavon.org/) runs inside your browser.

You do not need a Weavon account. Weavon does not send your documents, usage statistics, or crash reports to the maintainers. It has no analytics, advertising, or background update checks.

## What Weavon reads

Weavon reads the documents that you pass to it, along with the resources needed to convert them. Those resources can include images, fonts, templates, references, and project settings.

Documents often hold personal details such as names, comments, author metadata, and revision history. Converted output can keep those details, so review your output before sharing it.

## When Weavon uses the network

Weavon connects to other computers in the cases below. Each remote server sees your IP address and the web address that Weavon requests, including any query parameters. By default, each request from the converter also names either Weavon or Pandoc with a version number. Each service handles those requests under its own privacy policy.

Headers that you add with `--request-header` go to the server that you name, and they can also go to any server that the document names. Do not put a password or token in a header when you convert a document that you do not trust.

- **Web addresses that you pass.** Weavon downloads an input file or a citation style when you pass its web address.
- **Files that a document names.** A local document can link to images, citation styles, or HTML frames on the web. Weavon can download those files during conversion. For example, it can include a remote image in a PDF, Word document, ODT, EPUB, PowerPoint, notebook, or ICML file. It can also download linked files when you use `--embed-resources`. Use the offline or sandbox settings below when you convert a document that you do not trust.
- **Citation lookup.** Automatic lookup is off by default. With `--resolve-citations=update`, Weavon sends missing DOI identifiers to Crossref, arXiv identifiers to arXiv, PubMed identifiers to NCBI, and ISBNs to Open Library. Weavon may also request author records from Open Library. An MCP client can request the same lookups when you start `weavon mcp` with `--allow-network` and `--allow-write` without `--sandbox`. The MCP server saves results in `weavon-citations.lock.json` in the project folder. The native command line uses the same filename by default, and you can choose another file with `--citations-lockfile`. Use `--resolve-citations=lockfile` to reuse saved results offline.
- **WebTeX math.** This option is off by default. With `--math-method=webtex`, Weavon puts each formula into a web address. The default service is `latex.codecogs.com`, and you can choose another service. Weavon or the reader's browser requests the formula image from that service.
- **Installers, fonts, and packs.** The installation scripts look up the latest release on GitHub unless you specify a version. They download release files from GitHub by default, and you can choose another address with `WEAVON_RELEASE_BASE_URL` or the PowerShell option `-ReleaseBaseUrl`. Optional font downloads through `weavon setup` come from GitHub or Google. After you supply a trusted root key, Weavon downloads the signed pack index from GitHub or from the address in `WEAVON_PACK_URL`. It then downloads plugins and text recognition packs from the addresses listed in that index. You can install local copies offline with `--from DIR`.

Some web pages that Weavon creates contact other hosts when someone opens them in a browser. Pages using MathJax or KaTeX load scripts from `cdn.jsdelivr.net` by default. Slides made with reveal.js load from `unpkg.com` by default, Slidy slides load from `www.w3.org`, and DZSlides slides load a font from `fonts.googleapis.com`. The command `weavon preview --format slides` also loads reveal.js from `unpkg.com`.

## Local servers and other programs

The server example in the README starts Weavon on your own computer. The address `http://localhost:3030` points to that same computer, so the example sends your Markdown file to your local Weavon process and saves the PDF that comes back.

By default, `weavon server` and `weavon preview` accept connections only from your own computer. The native server keeps aggregate request and conversion counts in memory and serves them at `/metrics`. It never sends those counts to the maintainers.

Other computers can connect if you use `--host` to expose the server to your network. In Pandoc compatibility mode, the server listens on all network interfaces by default. If you send documents to a server that someone else runs, that operator receives your documents under their own rules.

Editor extensions, the language server `weavon lsp`, and `weavon mcp` exchange documents and file paths with the tools that you connect. Both `weavon lsp` and `weavon mcp` use standard input and output by default, and they also support local connections for previews or MCP HTTP requests. When you connect `weavon mcp` to an AI client, that client receives the document text that it asks for and may send it to its own model provider.

Programs that embed Weavon through Python, Node, or WebAssembly can supply their own file and network callbacks. Filters, text recognition tools, and external PDF programs that you run follow their own privacy rules.

## What stays on your computer

Weavon writes converted files where you tell it to. Some commands also write local files to support editing, search, caching, and setup. Weavon does not send these files to the maintainers. They stay on your computer until you delete them or a later command replaces them. Deleting a source document does not delete its copies.

- **Build output and cache.** `weavon build` stores parsed documents, rendered diagrams, and cross-reference data in `.weavon-cache` to speed up later builds. Newer versions also store build records and diagnostics there. Build output folders hold a `.weavon-generated` record with file paths and hashes, and a `.weavon-output` marker file. Pass `--no-cache` to skip the build cache.
- **Search index.** `weavon index` stores document text, paths, and entities in `.weavon/index` inside the indexed folder. `weavon grep` can read that index or search in memory without saving one.
- **In-place undo backups.** When you use `--in-place` on the command line or `in_place` through `weavon mcp`, Weavon saves a full copy of the original file in a `.undo` file beside the document. On the command line, newer versions also write a hidden record ending in `.undo.weavon`. That backup still holds any text that you removed or redacted. Delete those backup files when you no longer need them.
- **Edit request records.** Some versions of Weavon save edit request hashes in `.weavon-request-*` files in the working folder so Weavon can recognize a repeated request.
- **Logs, lockfiles, and reports.** Citation lockfiles hold the references that you looked up. Optional logs, reports, and dependency files can hold file paths and details from your documents.
- **Trusted projects and greeting marker.** `weavon trust` stores the paths and hashes of trusted project configs and scripts. Weavon also writes an empty `welcomed` file after showing its first terminal greeting. Both live in `%LOCALAPPDATA%\weavon` on Windows, and in `~/.local/state/weavon` or the `weavon` folder inside `XDG_STATE_HOME` on macOS and Linux.
- **System font cache.** By default, Weavon stores an index of your installed fonts inside `%LOCALAPPDATA%\weavon\cache` on Windows, `~/Library/Caches/weavon` on macOS, and `~/.cache/weavon` or the `weavon` folder inside `XDG_CACHE_HOME` on Linux. Set `WEAVON_FONT_CACHE` to choose another cache file. Set `WEAVON_NO_SYSTEM_FONTS=1` to disable system font discovery.
- **Downloaded fonts and packs.** Setup saves these files in the `fonts` and `packs` folders of your Pandoc user data directory unless you pick another folder.
- **Git integration.** `weavon setup git` configures Git text conversion so Git can cache text extracted from your documents under Git's own storage rules.

Weavon removes its temporary files when a command finishes. If a command stops early, temporary files can remain on disk.

## How to control access and delete data

Use these options to limit network and file access.

- In native mode, pass `--offline` to block network requests during conversion. Set `WEAVON_OFFLINE=1` to apply this setting to native conversions and stop `weavon setup` downloads.
- In Pandoc compatibility mode, use `--sandbox`. This mode does not support `--offline` and ignores `WEAVON_OFFLINE`.
- In either mode, `--sandbox` restricts file reads and blocks remote resources named inside documents. It still downloads a web address that you pass directly as an input.
- In native mode, pass `--no-config` to ignore project configuration files.
- To keep MCP citation lookups offline, leave out `--allow-network`.

None of these options control external programs or your web browser.

After a command finishes, you can delete its output files, `.weavon-cache`, `.weavon/index`, citation lockfiles, logs, reports, and undo backups directly. Run `weavon trust --list` to inspect trusted projects. Run `weavon trust --remove` to remove the current project's record. Use `--undo` with `weavon setup` to remove a Pandoc link, a plugin, or a text recognition pack. To remove an installed font, delete its file from the `fonts` folder.

## Website and browser converter

GitHub Pages hosts [weavon.org](https://weavon.org/). When you visit the site, GitHub logs and stores your IP address for security as explained in the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

Our site code sets no cookies and loads no analytics or advertising scripts. It uses local browser storage only to remember your color theme and selected install tab, and you can clear both in your browser settings.

The homepage converter, the [playground](https://weavon.org/playground.html), and the [PDF editor](https://weavon.org/pdf-reflow.html) run inside your browser using WebAssembly. They do not upload your documents, and files that you download stay on your device until you remove them.

## Downloads and support

Package managers and release hosts such as WinGet, GitHub, Homebrew, npm, and PyPI handle your downloads under their own privacy policies.

Anything that you post in a public GitHub issue or discussion is visible to everyone. Remove private document contents, personal details, and local paths before sharing examples, logs, or the output of `weavon doctor`.

## Changes and contact

We publish updates on [the privacy page on weavon.org](https://weavon.org/privacy.html) with a new date at the top, and the GitHub repository keeps the history of earlier versions.

For general privacy questions, open a [GitHub issue](https://github.com/weavon/weavon/issues) without including personal details. To report a security concern in private, use [GitHub private vulnerability reporting](https://github.com/weavon/weavon/security/advisories/new).
