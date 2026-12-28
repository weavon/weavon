# Write email-safe HTML and MIME packages

Use [email-html.lua](../../tools/recipes/email-html.lua) and [email_html.py](../../tools/recipes/email_html.py) to turn a document into inline-CSS HTML and a `multipart/alternative` MIME `.eml` package with embedded `Content-ID` images.

## Render HTML directly with Lua

Run `weavon` with `-t tools/recipes/email-html.lua` to write standalone HTML with inline styles and Outlook conditional table wrappers.

```sh
weavon issue.md -t tools/recipes/email-html.lua -o issue.html
```

The writer avoids external stylesheets, `<script>`, `<form>`, `<iframe>`, and CSS flex or grid layout.
Every layout table carries `role="presentation"`, `cellpadding="0"`, `cellspacing="0"`, and `border="0"`.

## Package a MIME email with inline images

Use [email_html.py](../../tools/recipes/email_html.py) to build an `.eml` file that pairs the HTML output with a `text/plain` alternative, embeds local images as `cid:` parts, checks the Outlook, Gmail, and Apple Mail rule matrix, and prints a byte-size report.

```sh
python3 tools/recipes/email_html.py issue.md \
  --from editor@example.org --to reader@example.org \
  --subject "Issue 14" --report size-report.json -o issue.eml
```

The JSON report records HTML bytes, plain-text bytes, image count and bytes, total `.eml` bytes, whether the HTML exceeds the 102,400-byte Gmail clipping threshold, and the per-client check results.

## Test

The [email HTML tests](../../tools/recipes/tests/test_email_html.py) render a Markdown issue with a local PNG image through `weavon` and `email-html.lua`, package `issue.eml`, and verify the Outlook, Gmail, and Apple Mail checks.
They also test planted rule violations including scripts, flex layout, missing plain text, unresolved `cid:` links, and oversized HTML.
