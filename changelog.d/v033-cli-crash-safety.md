### Fixed

- `weavon build` runs one build at a time in an output folder. A second build of the same folder waits for the first one.
- `weavon build` finishes the work of a build that stopped in the middle. The next build knows each file that the stopped build wrote, and it removes the temporary files.
- A new version of an output file keeps the access mode of the old file. An output with a long file name no longer gives an error.
- `weavon build` uses `SOURCE_DATE_EPOCH` also for a project with no trust record.
- A preview page that does not read its updates no longer delays the other pages of `weavon preview`.
- `weavon preview` no longer stops when a pipe or a device takes the place of the previewed file. The page shows the error, and it shows the document again after the next change of the file.
- `weavon preview` answers a page only when the page comes from the same address and port. A page of a different local port gets the status 403.
- `weavon preview` stays available when many clients open a connection and do not send a complete request. It closes such a client after two seconds.
- `weavon preview` gives the place of a closed page to the next page at once. Before, a page could get the status 503 after some fast reloads.
- `weavon preview` sends a scroll or cursor position from a WebSocket client to the other clients only when the message is valid JSON with a valid line number.
- `weavon /dev/stdin < FILE` gives the same output as `weavon - < FILE` on macOS. Before, the output was empty. Commands with more than one output, and paths such as `/dev/fd/3`, are also correct.
- A command with more than one output that must read a pipe such as `/dev/stdin` two times now stops with an error that asks for a file. Standard input as `-` gives the same error.
- With `--compat=pandoc`, the program ends with exit code 1 when the reader of its output closes the pipe, as Pandoc does.
