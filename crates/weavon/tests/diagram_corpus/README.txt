# Mermaid diagram corpus

Each `.mmd` file has one entry in `manifest.json`.

| Field | Meaning |
| --- | --- |
| `file` | The file name in this folder. |
| `kind` | The code block class that `render_diagram_svg` receives. |
| `source` | Where the diagram came from, or `Original, written for Weavon`. |
| `licence` | The licence of the diagram text. |
| `expect` | `ok` or `error`. |
| `error_contains` | For an error, a stable part of the message. |
| `notes` | What the file covers. |

Rules:

- Prefer original diagrams. Do not copy test data from another project without recording its source and licence.
- One diagram per file.
- Keep each file small, so a failure names one feature.
- Add the manifest entry in the same change as the file.
